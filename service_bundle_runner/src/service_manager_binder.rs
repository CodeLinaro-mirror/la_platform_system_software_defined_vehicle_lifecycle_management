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
use google_sdv_identity::aidl::google::sdv::identity::ServiceFqin::ServiceFqin;
use google_sdv_lifecycle::aidl::google::sdv::lifecycle::internal::IServiceManager::IServiceManager;
use google_sdv_lifecycle::binder::Strong;

pub struct ServiceManagerBinder {
    service_manager_binder: Strong<dyn IServiceManager>,
    service_fqin: ServiceFqin,
}

impl ServiceManagerBinder {
    pub fn new(
        service_binder: ServiceBinder,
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
    use crate::lifecycle_executor::{BundleCreateFn, BundleLifecycleFn, LifecycleExecutor};
    use crate::mock_library_loader::MockLibraryLoader;
    use google_sdv_identity::aidl::google::sdv::identity::ServiceFqin::ServiceFqin as ServiceFqinAidl;
    use google_sdv_lifecycle::aidl::google::sdv::lifecycle::internal::IService::IService;
    use mockall::mock;
    use mockall::predicate::{always, eq};
    use sdv_comms_ctx::ffi::ASDV_Context;
    use sdv_comms_id::ServiceFqin;
    use std::ffi::CString;
    use std::{ptr, str::FromStr, thread};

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

    fn setup_mock_library() -> MockLibraryLoader {
        unsafe extern "C" fn sample_create(
            _t: *const ASDV_Context,
            _name: *const std::os::raw::c_char,
        ) -> *mut std::os::raw::c_void {
            ptr::dangling_mut::<std::os::raw::c_void>()
        }

        unsafe extern "C" fn sample_lifecycle(
            _t: *mut std::os::raw::c_void,
            _name: *const std::os::raw::c_char,
        ) {
        }

        let mut mock = MockLibraryLoader::new();
        mock.define::<BundleCreateFn>(c"ASDV_ServiceBundle_create", sample_create);
        mock.define::<BundleLifecycleFn>(c"ASDV_ServiceBundle_start", sample_lifecycle);
        mock.define::<BundleLifecycleFn>(c"ASDV_ServiceBundle_stop", sample_lifecycle);
        mock.define::<BundleLifecycleFn>(c"ASDV_ServiceBundle_destroy", sample_lifecycle);
        mock
    }

    #[test]
    fn test_service_manager_binder_registers_service_binder_when_created() {
        // GIVEN

        let fqin = ServiceFqin::from_str("vm:com.package.TestService/instance").unwrap();
        let fqin_clone = fqin.clone();
        let context_handle = thread::spawn(move || {
            sdv_comms_ctx::initialise(fqin_clone).map_err(anyhow::Error::from)
        });

        // Safety: provided mock library exposes ASDV_ServiceBundle_* C API functions
        let (_executor, handle) =
            unsafe { LifecycleExecutor::create_executor_and_handle(setup_mock_library()) }.unwrap();
        let service_binder = ServiceBinder::new(
            Some(context_handle),
            CString::new(fqin.service_name().name()).unwrap(),
            handle,
        );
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
        let fqin = ServiceFqin::from_str("vm:com.package.TestService/instance").unwrap();
        let fqin_clone = fqin.clone();
        let context_handle = thread::spawn(move || {
            sdv_comms_ctx::initialise(fqin_clone).map_err(anyhow::Error::from)
        });

        // Safety: provided mock library exposes ASDV_ServiceBundle_* C API functions
        let (_executor, handle) =
            unsafe { LifecycleExecutor::create_executor_and_handle(setup_mock_library()) }.unwrap();
        let service_binder = ServiceBinder::new(
            Some(context_handle),
            CString::new(fqin.service_name().name()).unwrap(),
            handle,
        );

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
