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

use binder::Strong;
use google_sdv_lifecycle_test::aidl::google::sdv::lifecycle::test::ISigtermReceivedCallback::ISigtermReceivedCallback;

/// Contains the state of the service buncle lifecycle callback methods, whether methods were called or not
#[derive(Default)]
pub struct CallbackState {
    pub on_create_called: bool,
    pub on_start_called: bool,
    pub on_stop_called: bool,
    pub sigterm_received_callback: Option<Strong<dyn ISigtermReceivedCallback>>,
}

impl CallbackState {
    pub fn new() -> Self {
        Self::default()
    }
}
