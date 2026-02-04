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

//! Lifecycle client library exposes Rust API for OEM service bundles
//! to be notified about creation, start, stop or destruction events.
//!
//! Service bundles need to implement [`service_bundle::ServiceBundle`] trait and
//! register the service to receive lifecycle events by calling [`register_service_bundle`] macro.

pub mod service_bundle;

mod log_initializer;

/// It's an internal implementation detail that may change at any time.
/// Users must not depend on this symbol being exported from this library.
#[doc(hidden)]
pub use log_initializer::init_logger as _init_logger;

/// Exports the ASDV_Context as a type dependency to help clients to avoid `sdv_comms_bindgen` crate dependency.
pub type _AsdvContext = sdv_comms_bindgen::ASDV_Context;
/// Exports the ContextRef as a type dependency to help clients to avoid `sdv_comms` crate dependency.
pub type _ContextRef = sdv_comms::ContextRef;

/// Registers service bundle to receive lifecycle events.
///
/// Takes name of the type that extends [`service_bundle::ServiceBundle`] as a parameter.
///
/// Example usage:
/// register_service_bundle!(MyServiceBundle);
///
/// where MyServiceBundle is the struct that implements [`service_bundle::ServiceBundle`] trait.
///
/// Macro exposes a set of C functions to be called dynamically
/// when service bundle dynamic library is loaded.
#[macro_export]
macro_rules! register_service_bundle {
    ($service_bundle_type:ty) => {
        use $crate::_AsdvContext as ASDV_Context;
        use $crate::_ContextRef as ContextRef;
        use $crate::service_bundle::ServiceBundle;

        // Suppress the camel case warning in the macro user's code.
        #[allow(non_camel_case_types)]
        // Use C structure representation for passing through an FFI boundary.
        #[repr(C)]
        /// Opaque type that represents service bundle.
        pub struct ASDV_ServiceBundle {
            _data: [u8; 0],
            _marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
        }

        // Disable standard symbol name mangling to load the function by its name.
        #[no_mangle]
        // Suppress the camel case warning in the macro user's code.
        #[allow(non_camel_case_types)]
        /// Creates service bundle by calling new function on it.
        /// Provides a pointer to context object as an argument to 'new' function.
        /// `_` parameter is ignored and added here for signature compatibility reasons.
        ///
        /// # Safety
        ///
        /// Caller must ensure to pass valid non null pointer to ASDV_Context struct.
        pub unsafe extern "C" fn ASDV_ServiceBundle_create(
            ctx: *const ASDV_Context,
            _: *const ::std::os::raw::c_char,
        ) -> *mut ASDV_ServiceBundle {
            let ctx = ContextRef::from_raw(&*ctx);

            $crate::_init_logger(&ctx);

            let service_bundle = <$service_bundle_type>::new(ctx);
            Box::into_raw(Box::new(service_bundle)) as *mut ASDV_ServiceBundle
        }

        // Disable standard symbol name mangling to load the function by its name.
        #[no_mangle]
        // Suppress the camel case warning in the macro user's code.
        #[allow(non_camel_case_types)]
        /// Starts service bundle by executing on_start function on it.
        /// `_` parameter is ignored and added here for signature compatibility reasons.
        ///
        /// # Safety
        ///
        /// Caller must ensure to pass the instance of ASDV_ServiceBundle created by
        /// calling ASDV_ServiceBundle_create function. Caller must not call this function
        /// concurrently with others that use the same instance of ASDV_ServiceBundle, including
        /// this function itself. Function have &mut access to the `bundle` argument that have to be
        /// exclusive.
        pub unsafe extern "C" fn ASDV_ServiceBundle_start(
            bundle: *mut ASDV_ServiceBundle,
            _: *const ::std::os::raw::c_char,
        ) {
            if !bundle.is_null() {
                let mut bundle = &mut *(bundle as *mut $service_bundle_type);
                bundle.on_start()
            }
        }

        // Disable standard symbol name mangling to load the function by its name.
        #[no_mangle]
        // Suppress the camel case warning in the macro user's code.
        #[allow(non_camel_case_types)]
        /// Stops service bundle by executing on_stop function on it.
        /// `_` parameter is ignored and added here for signature compatibility reasons.
        ///
        /// # Safety
        ///
        /// Caller must ensure to pass the instance of ASDV_ServiceBundle created by
        /// calling ASDV_ServiceBundle_create function. Caller must not call this function
        /// concurrently with others that use the same instance of ASDV_ServiceBundle, including
        /// this function itself. Function have &mut access to the `bundle` argument that have to be
        /// exclusive.
        pub unsafe extern "C" fn ASDV_ServiceBundle_stop(
            bundle: *mut ASDV_ServiceBundle,
            _: *const ::std::os::raw::c_char,
        ) {
            if !bundle.is_null() {
                let mut bundle = &mut *(bundle as *mut $service_bundle_type);
                bundle.on_stop()
            }
        }

        // Disable standard symbol name mangling to load the function by its name.
        #[no_mangle]
        // Suppress the camel case warning in the macro user's code.
        #[allow(non_camel_case_types)]
        /// Destroys service bundle by executing drop function on it.
        /// `_` parameter is ignored and added here for signature compatibility reasons.
        ///
        /// # Safety
        ///
        /// Caller must ensure to pass the instance of ASDV_ServiceBundle created by
        /// calling ASDV_ServiceBundle_create function.
        pub unsafe extern "C" fn ASDV_ServiceBundle_destroy(
            bundle: *mut ASDV_ServiceBundle,
            _: *const ::std::os::raw::c_char,
        ) {
            if !bundle.is_null() {
                // SAFETY:
                // - We require `bundle` to be created by calling ASDV_ServiceBundle_create
                // function, which ensures `Box::from_raw` safety requirements are satisfied.
                // - We call Box::from_raw once here which doesn't lead to double free.
                drop(unsafe { Box::from_raw(bundle as *mut $service_bundle_type) });
            }
        }
    };
}

/// Registers multiple service bundles.
///
/// Takes a list of tuples where the first element is a string literal representing the name of the
/// service bundle and the second element is the type that extends [`service_bundle::ServiceBundle`].
///
/// Example usage:
/// register_service_bundles!(
///     ("MyServiceBundle1", MyServiceBundle1),
///     ("MyServiceBundle2", MyServiceBundle2)
/// );
///
/// where `MyServiceBundle1` and `MyServiceBundle2` are the structs that implement
/// [`service_bundle::ServiceBundle`] trait.
///
/// Macro exposes a set of C functions to be called dynamically
/// when service bundle dynamic library is loaded. The `name` parameter of the C functions
/// is used to determine the concrete type of service bundle.
#[macro_export]
macro_rules! register_service_bundles {
    ($(($name:expr, $service_bundle_type:ty)),+ $(,)?) => {
        use $crate::_AsdvContext as ASDV_Context;
        use $crate::_ContextRef as ContextRef;
        use $crate::service_bundle::ServiceBundle;

        // Suppress the camel case warning in the macro user's code.
        #[allow(non_camel_case_types)]
        // Use C structure representation for passing through an FFI boundary.
        #[repr(C)]
        /// Opaque type that represents service bundle.
        pub struct ASDV_ServiceBundle {
            _data: [u8; 0],
            _marker: core::marker::PhantomData<(*mut u8, core::marker::PhantomPinned)>,
        }

        // Disable standard symbol name mangling to load the function by its name.
        #[no_mangle]
        // Suppress the camel case warning in the macro user's code.
        #[allow(non_camel_case_types)]
        /// Creates service bundle of a specified `name` by calling new function on it.
        /// Provides a pointer to context object as an argument to 'new' function.
        ///
        /// # Safety
        ///
        /// `ctx`: Caller must ensure to pass valid non null pointer to ASDV_Context struct.
        /// `name`: Caller must ensure to pass a pointer that satisfies `CStr::from_ptr` safety requirements.
        pub unsafe extern "C" fn ASDV_ServiceBundle_create(
            ctx: *const ASDV_Context,
            name: *const ::std::os::raw::c_char,
        ) -> *mut ASDV_ServiceBundle {
            let ctx = ContextRef::from_raw(&*ctx);
            match ::std::ffi::CStr::from_ptr(name).to_str().unwrap() {
                $(
                    $name => {
                        $crate::_init_logger(&ctx);

                        let service_bundle = <$service_bundle_type>::new(ctx);
                        Box::into_raw(Box::new(service_bundle)) as *mut ASDV_ServiceBundle
                    },
                )*
                _ => {
                    std::ptr::null_mut()
                }
            }
        }

        // Disable standard symbol name mangling to load the function by its name.
        #[no_mangle]
        // Suppress the camel case warning in the macro user's code.
        #[allow(non_camel_case_types)]
        /// Starts service bundle by executing on_start function on it.
        /// Uses `name` argument to determine the concrete type of service bundle.
        ///
        /// # Safety
        ///
        /// `bundle`: Caller must ensure to pass the instance of ASDV_ServiceBundle created by
        /// calling ASDV_ServiceBundle_create function. Caller must not call this function
        /// concurrently with others that use the same instance of ASDV_ServiceBundle, including
        /// this function itself. Function have &mut access to the `bundle` argument that have to be
        /// exclusive.
        /// `name`: Caller must ensure to pass a pointer that satisfies `CStr::from_ptr` safety requirements.
        pub unsafe extern "C" fn ASDV_ServiceBundle_start(
            bundle: *mut ASDV_ServiceBundle,
            name: *const ::std::os::raw::c_char,
        ) {
            if !bundle.is_null() {
                match ::std::ffi::CStr::from_ptr(name).to_str().unwrap() {
                    $(
                        $name => {
                            let bundle = &mut *(bundle as *mut $service_bundle_type);
                            bundle.on_start();
                        },
                    )*
                    _ => { return; }
                }
            }
        }

        // Disable standard symbol name mangling to load the function by its name.
        #[no_mangle]
        // Suppress the camel case warning in the macro user's code.
        #[allow(non_camel_case_types)]
        /// Stops service bundle by executing on_stop function on it.
        /// Uses `name` argument to determine the concrete type of service bundle.
        ///
        /// # Safety
        ///
        /// `bundle`: Caller must ensure to pass the instance of ASDV_ServiceBundle created by
        /// calling ASDV_ServiceBundle_create function. Caller must not call this function
        /// concurrently with others that use the same instance of ASDV_ServiceBundle, including
        /// this function itself. Function have &mut access to the `bundle` argument that have to be
        /// exclusive.
        /// `name`: Caller must ensure to pass a pointer that satisfies `CStr::from_ptr` safety requirements.
        pub unsafe extern "C" fn ASDV_ServiceBundle_stop(
            bundle: *mut ASDV_ServiceBundle,
            name: *const ::std::os::raw::c_char,
        ) {
            if !bundle.is_null() {
                match ::std::ffi::CStr::from_ptr(name).to_str().unwrap() {
                    $(
                        $name => {
                            let bundle = &mut *(bundle as *mut $service_bundle_type);
                            bundle.on_stop();
                        },
                    )*
                    _ => { return; }
                }
            }
        }

        // Disable standard symbol name mangling to load the function by its name.
        #[no_mangle]
        // Suppress the camel case warning in the macro user's code.
        #[allow(non_camel_case_types)]
        /// Destroys service bundle by executing drop function on it.
        /// Uses `name` argument to determine the concrete type of service bundle.
        ///
        /// # Safety
        ///
        /// `bundle`: Caller must ensure to pass the instance of ASDV_ServiceBundle created by
        /// calling ASDV_ServiceBundle_create function.
        /// `name`: Caller must ensure to pass a pointer that satisfies `CStr::from_ptr` safety requirements.
        pub unsafe extern "C" fn ASDV_ServiceBundle_destroy(
            bundle: *mut ASDV_ServiceBundle,
            name: *const ::std::os::raw::c_char,
        ) {
            if !bundle.is_null() {
                match ::std::ffi::CStr::from_ptr(name).to_str().unwrap() {
                    $(
                        $name => {
                            let bundle = &mut *(bundle as *mut $service_bundle_type);
                            // SAFETY:
                            // - We require `bundle` to be created by calling ASDV_ServiceBundle_create
                            // function, which ensures `Box::from_raw` safety requirements are satisfied.
                            // - We call Box::from_raw once here which doesn't lead to double free.
                            drop(unsafe { Box::from_raw(bundle) });
                        },
                    )*
                    _ => { return; }
                }
            }
        }
    };
}
