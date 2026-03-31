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
use binder::Strong;
use google_sdv_lifecycle_test::aidl::google::sdv::lifecycle::test::IServiceCallbackVerifier::IServiceCallbackVerifier;
use google_sdv_lifecycle_test::aidl::google::sdv::lifecycle::test::ISigtermReceivedCallback::ISigtermReceivedCallback;
use std::sync::{Arc, Mutex};

/// Binder interface that is called from the integration test suite
/// to verify that certain lifecycle methods were called inside the service bundle.
#[derive(Default)]
pub struct ServiceCallbackVerifier {
    callback_state: Arc<Mutex<CallbackState>>,
}

impl ServiceCallbackVerifier {
    pub fn new(callback_state: Arc<Mutex<CallbackState>>) -> Self {
        Self { callback_state }
    }
}

impl binder::Interface for ServiceCallbackVerifier {}

impl IServiceCallbackVerifier for ServiceCallbackVerifier {
    fn onCreateCalled(&self) -> binder::Result<bool> {
        Ok(self.callback_state.lock().unwrap().on_create_called)
    }

    fn onStartCalled(&self) -> binder::Result<bool> {
        Ok(self.callback_state.lock().unwrap().on_start_called)
    }

    fn onStopCalled(&self) -> binder::Result<bool> {
        Ok(self.callback_state.lock().unwrap().on_stop_called)
    }

    fn registerSigtermReceivedCallback(
        &self,
        callback: &Strong<dyn ISigtermReceivedCallback>,
    ) -> binder::Result<()> {
        self.callback_state.lock().unwrap().sigterm_received_callback = Some(callback.clone());
        Ok(())
    }
}
