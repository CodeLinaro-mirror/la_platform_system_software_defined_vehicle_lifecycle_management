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

use binder::{DeathRecipient, IBinder, SpIBinder};
use mockall::automock;
use sdv_status_rs::SdvResult;
use sdv_status_rs::{SdvStatus, SdvStatusCode};

pub type Callback = Box<dyn Fn() + Send + Sync>;

/// Interface for registering/unregistering service bundles crash callbacks.
#[automock]
pub trait IServiceBundleCrashHandler: Send + Sync {
    fn register_crash_callback(&mut self, callback: Callback) -> SdvResult<()>;
    fn unregister_crash_callback(&mut self) -> SdvResult<()>;
}

pub struct ServiceBundleCrashHandler {
    binder: SpIBinder,
    // we have to keep reference to the death recipient to
    // receive crash notifications
    crash_callback: Option<DeathRecipient>,
}

impl ServiceBundleCrashHandler {
    pub fn new(binder: SpIBinder) -> Self {
        Self { binder, crash_callback: None }
    }
}

impl IServiceBundleCrashHandler for ServiceBundleCrashHandler {
    fn register_crash_callback(&mut self, callback: Box<dyn Fn() + Send + Sync>) -> SdvResult<()> {
        let mut death_recipient = DeathRecipient::new(callback);
        self.binder.link_to_death(&mut death_recipient).map_err(|e| {
            SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                "Failed to set service bundle crash handler.".to_owned(),
            )
        })?;

        self.crash_callback = Some(death_recipient);

        Ok(())
    }

    fn unregister_crash_callback(&mut self) -> SdvResult<()> {
        let Some(ref mut callback) = self.crash_callback else {
            return Ok(());
        };

        self.binder.unlink_to_death(callback).map_err(|e| {
            SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                "Failed to remove service bundle crash handler.".to_owned(),
            )
        })
    }
}
