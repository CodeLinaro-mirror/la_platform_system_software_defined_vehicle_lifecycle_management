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
// the AIDL generator doesn't creates the interface with snake case
#![allow(non_snake_case)]
//! Lifecycle management
use crate::lifecycle_manager::agent::Agent;
use crate::lifecycle_manager::service_bundle_crash_handler::ServiceBundleCrashHandler;
use binder::{BinderFeatures, Interface, Result as BinderResult, Strong};
use google_sdv_identity::aidl::google::sdv::identity::ServiceFqin::ServiceFqin;
use google_sdv_lifecycle::aidl::google::sdv::lifecycle::internal::{
    IService::IService,
    IServiceManager::{BnServiceManager, BpServiceManager, IServiceManager},
};
use log::{debug, error};
use sdv_status_rs::{SdvResult, SdvStatus, SdvStatusCode};
use std::sync::Arc;
use tracing::instrument;

use crate::lifecycle_manager::error::to_binder_error;

pub struct ServiceManagerController {
    agent: Arc<Agent>,
}

impl ServiceManagerController {
    pub fn new(agent: Arc<Agent>) -> ServiceManagerController {
        ServiceManagerController { agent }
    }

    pub fn add(service_manager: Arc<Agent>) -> SdvResult<()> {
        crate::log_method_name!();
        let descriptor =
            <BpServiceManager as IServiceManager>::get_descriptor().to_owned() + "/default";

        let service_manager_controller = ServiceManagerController::new(service_manager);

        let service_manager_controller_binder_service =
            BnServiceManager::new_binder(service_manager_controller, BinderFeatures::default());
        debug!("Registering binder service {descriptor}");
        binder::add_service(&descriptor, service_manager_controller_binder_service.as_binder())
            .map_err(|e| {
                SdvStatus::with_cause_and_message(
                    SdvStatusCode::Internal,
                    e,
                    "Failed to register service manager controllers agent",
                )
            })
    }
}

impl Interface for ServiceManagerController {}

impl IServiceManager for ServiceManagerController {
    #[instrument(skip(self))]
    fn registerService(
        &self,
        fqin: &ServiceFqin,
        service: &Strong<dyn IService>,
    ) -> BinderResult<()> {
        crate::log_method_name!();
        let service_bundle_crash_handler = ServiceBundleCrashHandler::new(service.as_binder());
        self.agent
            .register_service(fqin, service.clone(), Box::new(service_bundle_crash_handler))
            .inspect_err(|e| error!("Failed to register service bundle {fqin:?}. Error: {e}"))
            .map_err(to_binder_error)
    }

    #[instrument(skip(self))]
    fn unregisterService(&self, fqin: &ServiceFqin) -> BinderResult<()> {
        crate::log_method_name!();
        self.agent
            .unregister_service(fqin)
            .inspect_err(|e| error!("Failed to unregister service bundle {fqin:?}. Error: {e}"))
            .map_err(to_binder_error)
    }

    #[instrument(skip(self))]
    fn getPid(&self) -> BinderResult<i64> {
        crate::log_method_name!();
        self.agent
            .get_pid()
            .inspect_err(|e| error!("Failed to get PID. Error: {e}"))
            .map_err(to_binder_error)
    }
}
