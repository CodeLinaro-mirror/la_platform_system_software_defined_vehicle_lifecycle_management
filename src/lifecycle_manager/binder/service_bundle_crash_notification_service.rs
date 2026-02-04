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
#![allow(non_snake_case)]

use crate::lifecycle_manager::agent::Agent;
use binder::{BinderFeatures, Interface, Result as BinderResult, Strong};
use google_sdv_lifecycle_crash_notification_aidl::aidl::google::sdv::lifecycle::internal::crash_notification::IServiceBundleCrashNotificationCallback::IServiceBundleCrashNotificationCallback;
use google_sdv_lifecycle_crash_notification_aidl::aidl::google::sdv::lifecycle::internal::crash_notification::IServiceBundleCrashNotificationService::{
    BnServiceBundleCrashNotificationService, BpServiceBundleCrashNotificationService,
    IServiceBundleCrashNotificationService,
};
use log::{debug, error};
use sdv_status_rs::{SdvResult, SdvStatus, SdvStatusCode};
use std::sync::Arc;

use binder::ThreadState;

use crate::lifecycle_manager::error::to_binder_error;

pub struct ServiceBundleCrashNotificationService {
    agent: Arc<Agent>,
}

impl ServiceBundleCrashNotificationService {
    fn new(agent: Arc<Agent>) -> ServiceBundleCrashNotificationService {
        ServiceBundleCrashNotificationService { agent }
    }

    pub fn register_as_binder_service(agent: Arc<Agent>) -> SdvResult<()> {
        crate::log_method_name!();

        let descriptor =
            <BpServiceBundleCrashNotificationService as IServiceBundleCrashNotificationService>::get_descriptor().to_owned() + "/default";

        let sb_crash_notification_service = ServiceBundleCrashNotificationService::new(agent);

        let sb_crash_notification_service_binder =
            BnServiceBundleCrashNotificationService::new_binder(
                sb_crash_notification_service,
                BinderFeatures::default(),
            );
        debug!("Registering binder service {descriptor}");
        binder::add_service(&descriptor, sb_crash_notification_service_binder.as_binder()).map_err(
            |e| {
                SdvStatus::with_cause_and_message(
                    SdvStatusCode::Internal,
                    e,
                    "Failed to register service bundle crash notification binder service",
                )
            },
        )
    }
}

impl Interface for ServiceBundleCrashNotificationService {}

impl IServiceBundleCrashNotificationService for ServiceBundleCrashNotificationService {
    fn subscribe(
        &self,
        notification_callback: &Strong<dyn IServiceBundleCrashNotificationCallback>,
    ) -> BinderResult<()> {
        let caller_uid = ThreadState::get_calling_uid();
        self.agent
            .subscribe_to_crash_notification(caller_uid, notification_callback.clone())
            .inspect_err(|e| {
                error!("Failed to subscribe to service bundles crash notification. Error: {e}")
            })
            .map_err(to_binder_error)
    }

    fn unsubscribe(&self) -> BinderResult<()> {
        let caller_uid = ThreadState::get_calling_uid();
        self.agent
            .unsubscribe_to_crash_notification(caller_uid)
            .inspect_err(|e| {
                error!("Failed to unsubscribe to service bundles crash notification. Error: {e}")
            })
            .map_err(to_binder_error)
    }
}
