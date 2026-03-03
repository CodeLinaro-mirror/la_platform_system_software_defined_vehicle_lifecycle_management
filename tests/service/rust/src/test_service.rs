/*
 * Copyright (C) 2024 The Android Open Source Project
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

use crate::callback_state::CallbackState;
use log::{debug, error, info};
use sdv_lifecycle_client::service_bundle::ServiceBundle;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::service_callback_verifier::ServiceCallbackVerifier;
use binder::BinderFeatures;
use google_sdv_lifecycle_test::aidl::google::sdv::lifecycle::test::IServiceCallbackVerifier::{
    BnServiceCallbackVerifier, BpServiceCallbackVerifier, IServiceCallbackVerifier,
};

use nix::sys::signal::{self, SigHandler, Signal};
use sdv_comms::ContextRef;

/// Test implementation of the service bundle interface.
pub struct TestServiceBundle {
    callback_state: Arc<Mutex<CallbackState>>,
}

/// Global flag to indicate SIGTERM was received. AtomicBool is async-signal-safe.
static SIGTERM_RECEIVED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_sigterm(_signal: std::os::raw::c_int) {
    // Signal handlers must be async-signal-safe to avoid deadlocks or undefined behavior.
    // Therefore, we only set an atomic flag here and perform the Binder notification in a
    // background thread.
    SIGTERM_RECEIVED.store(true, Ordering::SeqCst);
}

fn watch_sigterm_received(state: Arc<Mutex<CallbackState>>) {
    while !SIGTERM_RECEIVED.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(10));
    }

    info!("Background thread detected SIGTERM, notifying callback...");
    let lock = state.lock().unwrap();
    if let Some(ref callback) = lock.sigterm_received_callback {
        if let Err(e) = callback.onSigtermReceived() {
            error!("Failed to notify SIGTERM received: {e:?}");
        } else {
            info!("Successfully notified test of SIGTERM");
        }
    }
}

impl ServiceBundle for TestServiceBundle {
    fn new(context: ContextRef) -> Self {
        let mut callback_state = CallbackState::new();
        // new method is called as a result of on_create being called so we set it here
        callback_state.on_create_called = true;
        let callback_state = Arc::new(Mutex::new(callback_state));

        // Register SIGTERM handler.
        let handler = SigHandler::Handler(handle_sigterm);
        // SAFETY: If the pointer to the previous signal handler is invalid, undefined behavior
        // could be invoked when casting it back to a SigAction. We are calling this during
        // initialization, and we haven't set any other handlers for SIGTERM, so it should be safe.
        let signal_result = unsafe { signal::signal(Signal::SIGTERM, handler) };
        if let Err(e) = signal_result {
            error!("Failed to register SIGTERM handler: {e:?}");
        }

        // Watch for SIGTERM in a background thread and notify the test.
        let state_clone = callback_state.clone();
        thread::spawn(move || watch_sigterm_received(state_clone));

        info!("TestService created with FQIN: {}", context.get_self_fqin());

        let service_callback_verifier = ServiceCallbackVerifier::new(callback_state.clone());
        let descriptor = <BpServiceCallbackVerifier as IServiceCallbackVerifier>::get_descriptor()
            .to_owned()
            + "/default";
        let service_callback_verifier_binder = BnServiceCallbackVerifier::new_binder(
            service_callback_verifier,
            BinderFeatures::default(),
        );

        binder::add_service(&descriptor, service_callback_verifier_binder.as_binder())
            .expect("Failed to register service callback verifier binder");

        Self { callback_state: callback_state.clone() }
    }

    fn on_start(&mut self) {
        debug!("on_start called");
        self.callback_state.lock().unwrap().on_start_called = true;
    }

    fn on_stop(&mut self) {
        debug!("on_stop called");
        self.callback_state.lock().unwrap().on_stop_called = true;
    }
}
