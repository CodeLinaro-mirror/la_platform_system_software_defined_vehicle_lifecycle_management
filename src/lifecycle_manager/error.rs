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

use binder::Status;
use google_sdv_lifecycle_manager::aidl::google::sdv::lifecycle::ResponseCode::ResponseCode;

use sdv_status_rs::{SdvStatus, SdvStatusCode};

/// Converts internal SdvStatus to binder status which is used
/// in the LM public API for orchestrator.
pub fn to_binder_error(sdv_status: SdvStatus) -> binder::Status {
    let response_code = match sdv_status.status_code() {
        SdvStatusCode::NotFound => ResponseCode::SERVICE_NOT_FOUND,
        SdvStatusCode::PermissionDenied => ResponseCode::PERMISSION_DENIED,
        SdvStatusCode::DataLoss => ResponseCode::VALUE_CORRUPTED,
        SdvStatusCode::InvalidArgument => ResponseCode::INVALID_ARGUMENT,
        _ => ResponseCode::INTERNAL_ERROR,
    };

    Status::new_service_specific_error(response_code.0, None)
}
