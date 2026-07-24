// Copyright (C) 2026 The Android Open Source Project
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#![allow(non_snake_case)]
//! Identity Registry management

use crate::lifecycle_manager::agent::Agent;
use crate::lifecycle_manager::error::to_binder_error;
use binder::{BinderFeatures, Interface, Result as BinderResult};
use google_sdv_identity::aidl::google::sdv::identity::LocalServiceFqin::LocalServiceFqin;
use google_sdv_identity::aidl::google::sdv::identity::ProcessIdentifier::ProcessIdentifier;
use google_sdv_lifecycle_manager::aidl::google::sdv::lifecycle::internal::IIdentityRegistry::{
    BnIdentityRegistry, BpIdentityRegistry, IIdentityRegistry,
};
use log::debug;
use sdv_status_rs::{SdvResult, SdvStatus, SdvStatusCode};
use std::sync::Arc;

pub struct IdentityRegistryService {
    agent: Arc<Agent>,
}

impl IdentityRegistryService {
    pub fn new(agent: Arc<Agent>) -> IdentityRegistryService {
        IdentityRegistryService { agent }
    }

    pub fn add(agent: Arc<Agent>) -> SdvResult<()> {
        crate::log_method_name!();
        let descriptor =
            <BpIdentityRegistry as IIdentityRegistry>::get_descriptor().to_owned() + "/default";

        let service = IdentityRegistryService::new(agent);
        let binder_service = BnIdentityRegistry::new_binder(service, BinderFeatures::default());

        debug!("Registering binder service {descriptor}");
        binder::add_service(&descriptor, binder_service.as_binder()).map_err(|e| {
            SdvStatus::with_cause_and_message(
                SdvStatusCode::Internal,
                e,
                "Failed to register identity registry service",
            )
        })
    }
}

impl Interface for IdentityRegistryService {}

impl IIdentityRegistry for IdentityRegistryService {
    fn getIdentityOfProcess(
        &self,
        process_identifier: &ProcessIdentifier,
    ) -> BinderResult<LocalServiceFqin> {
        crate::log_method_name!();
        self.agent.get_identity_of_process(process_identifier).map_err(to_binder_error)
    }
}
