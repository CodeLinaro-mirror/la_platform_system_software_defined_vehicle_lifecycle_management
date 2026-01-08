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
use log::debug;
use sdv_lifecycle_client::service_bundle::ServiceBundle;
use std::sync::{Arc, Mutex};

use crate::service_callback_verifier::ServiceCallbackVerifier;
use binder::BinderFeatures;
use google_sdv_lifecycle_test::aidl::google::sdv::lifecycle::test::IServiceCallbackVerifier::{
    BnServiceCallbackVerifier, BpServiceCallbackVerifier, IServiceCallbackVerifier,
};

use sdv_comms::ContextRef;

/// Test implementation of the service bundle interface.
pub struct TestServiceBundle {
    callback_state: Arc<Mutex<CallbackState>>,
}

impl ServiceBundle for TestServiceBundle {
    fn new(context: ContextRef) -> Self {
        let mut callback_state = CallbackState::new();
        // new method is called as a result of on_create being called so we set it here
        callback_state.on_create_called = true;
        let callback_state = Arc::new(Mutex::new(callback_state));

        log::info!("TestService created with FQIN: {}", context.get_self_fqin());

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
        binder::ProcessState::start_thread_pool();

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
