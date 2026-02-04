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

use binder::Result as BinderResult;
use google_sdv_lifecycle_manager::aidl::google::sdv::lifecycle::IServiceBundleState::IServiceBundleState;
use std::fmt;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
/// Enum that represents the different service bundle states.
pub enum ServiceBundleState {
    Created,
    Started,
}

impl ServiceBundleState {
    /// Converts the internal ServiceBundleState to the binder IServiceBundleState.
    pub fn to_binder_result(self) -> BinderResult<IServiceBundleState> {
        match self {
            ServiceBundleState::Created => Ok(IServiceBundleState::CREATED),
            ServiceBundleState::Started => Ok(IServiceBundleState::STARTED),
        }
    }
}

impl fmt::Display for ServiceBundleState {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            ServiceBundleState::Created => write!(f, "CREATED"),
            ServiceBundleState::Started => write!(f, "STARTED"),
        }
    }
}
