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
//! # The lifecycle manager wrapper around the internal binder AIDL provided by lifecycle manager to services.

use crate::service_binder::ServiceBinder;
use anyhow::Result;
use dyn_lib_loader::library_loader::LibraryLoader;
use google_sdv_identity::aidl::google::sdv::identity::ServiceFqin::ServiceFqin;
use google_sdv_lifecycle::aidl::google::sdv::lifecycle::internal::IServiceManager::IServiceManager;
use google_sdv_lifecycle::binder::Strong;

pub struct ServiceManagerBinder {
    service_manager_binder: Strong<dyn IServiceManager>,
    service_fqin: ServiceFqin,
}

impl ServiceManagerBinder {
    pub fn new<L: LibraryLoader + 'static>(
        service_binder: ServiceBinder<L>,
        service_manager_binder: Strong<dyn IServiceManager>,
        service_fqin: ServiceFqin,
    ) -> Result<Self> {
        let service_binder = service_binder.convert_to_binder();
        service_manager_binder.registerService(&service_fqin, &service_binder)?;

        Ok(ServiceManagerBinder { service_manager_binder, service_fqin })
    }
}

impl Drop for ServiceManagerBinder {
    fn drop(&mut self) {
        let _ = self.service_manager_binder.unregisterService(&self.service_fqin);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock_library_loader::MockLibraryLoader;
    use google_sdv_identity::aidl::google::sdv::identity::ServiceFqin::ServiceFqin as ServiceFqinAidl;
    use google_sdv_lifecycle::aidl::google::sdv::lifecycle::internal::IService::IService;
    use mockall::mock;
    use mockall::predicate::{always, eq};
    use sdv_comms_id::ServiceFqin;
    use std::ffi::CString;
    use std::{str::FromStr, thread};

    // creates MockServiceManager type for testing mocked version of ServiceManager
    mock! {
        pub ServiceManager {}

        impl IServiceManager for ServiceManager{
            #[allow(non_snake_case)]
            fn registerService(&self, fqin: &ServiceFqinAidl, service: &Strong<dyn IService>) -> binder::Result<()>;
            #[allow(non_snake_case)]
            fn unregisterService(&self, fqin: &ServiceFqinAidl) -> binder::Result<()>;
            #[allow(non_snake_case)]
            fn getPid(&self) -> binder::Result<i64>;
        }
    }

    impl binder::Interface for MockServiceManager {}

    #[test]
    fn test_service_manager_binder_registers_service_binder_when_created() {
        // GIVEN

        let fqin = ServiceFqin::from_str("local-vm:com.android.sdv.samples.lifecycle.apex.LifecycleRustSampleServiceBundle/instance-1").unwrap();
        let fqin_clone = fqin.clone();
        let context_handle = thread::spawn(move || {
            sdv_comms_ctx::initialise(fqin_clone).map_err(anyhow::Error::from)
        });

        // SAFETY: provided MockLibraryLoader is never used by the `service_binder` functions called from this test.
        let service_binder = unsafe {
            ServiceBinder::new(
                MockLibraryLoader::new(),
                Some(context_handle),
                CString::new(fqin.service_name().name()).unwrap(),
            )
        };
        let mut service_manager_binder_mock = MockServiceManager::new();

        let fqin_aidl = ServiceFqinAidl::from(fqin.clone());
        service_manager_binder_mock
            .expect_registerService()
            .times(1)
            .with(eq(fqin_aidl.clone()), always())
            .returning(|_, _| Ok(()));

        // this also checks that drop method was called to unregister the service, this is required for mock to work
        // and as a side effect we get this logic tested for free
        service_manager_binder_mock
            .expect_unregisterService()
            .times(1)
            .with(eq(fqin_aidl.clone()))
            .returning(|_| Ok(()));

        let _service_manager_binder = ServiceManagerBinder::new(
            service_binder,
            Strong::new(Box::new(service_manager_binder_mock)),
            fqin_aidl,
        );
    }

    #[test]
    fn test_service_manager_binder_cant_be_created_if_constructor_failed() {
        // GIVEN
        let fqin = ServiceFqin::from_str("local-vm:com.android.sdv.samples.lifecycle.apex.LifecycleRustSampleServiceBundle/instance-2").unwrap();
        let fqin_clone = fqin.clone();
        let context_handle = thread::spawn(move || {
            sdv_comms_ctx::initialise(fqin_clone).map_err(anyhow::Error::from)
        });

        // SAFETY: provided MockLibraryLoader is never used by the `service_binder` functions called from this test.
        let service_binder = unsafe {
            ServiceBinder::new(
                MockLibraryLoader::new(),
                Some(context_handle),
                CString::new(fqin.service_name().name()).unwrap(),
            )
        };

        let err_msg = std::ffi::CString::new("Ups!").unwrap();
        let mut service_manager_binder_mock = MockServiceManager::new();
        let fqin_aidl = ServiceFqinAidl::from(fqin.clone());
        service_manager_binder_mock
            .expect_registerService()
            .times(1)
            .with(eq(fqin_aidl.clone()), always())
            .returning(move |_, _| {
                Err(binder::Status::new_service_specific_error(1, Some(&err_msg)))
            });

        // WHEN
        let result = ServiceManagerBinder::new(
            service_binder,
            Strong::new(Box::new(service_manager_binder_mock)),
            fqin_aidl,
        );

        // THEN
        assert!(result.is_err());
    }
}
