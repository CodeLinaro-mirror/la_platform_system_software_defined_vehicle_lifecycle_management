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
//! # SDV Lifecycle Manager
//!
//! This application is responsible for managing Service Bundles lifecycle in the SDV system.
//! SDV Agents can use the `ILifecycleManager.aidl` as a central dispatcher
//! for starting and stopping SDV Services bundles.
use crate::lifecycle_manager::agent::Agent;

mod lifecycle_manager;

/// Main function for the lifecycle agent to run.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    sdv_log::init_logger("lifecycle_manager")?;
    log_method_name!();
    if let Err(err) = sdv_tracing::try_init_tracing() {
        log::warn!("Failed to init lifecycle manager tracing: {err}");
    }

    match Agent::start_agent() {
        Ok(()) => Ok(()),
        Err(e) => {
            // Using ":#" ensures that the causes are also logged.
            log::error!("{e:#}");
            Err(Box::new(e))
        }
    }
}
