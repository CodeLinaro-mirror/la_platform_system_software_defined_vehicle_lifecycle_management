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

#![allow(dead_code)]

use crate::library_loader::LibraryLoader;
use apexsupport_bindgen::{dlclose, dlerror, dlsym, AApexSupport_loadLibrary};
use sdv_status_rs::SdvResult;
use sdv_status_rs::SdvStatus;
use sdv_status_rs::SdvStatusCode;
use std::ffi::{c_int, c_void, CStr, CString};
use std::marker;
use std::ops::Deref;

const RTLD_LAZY: c_int = 1;
const RTLD_LOCAL: c_int = 0;

/// Loads dynamic libraries in apexes.
pub struct ApexLibraryLoader {
    handle: *mut c_void,
}

// Safety: LibraryLoader's payload is a non null pointer to a loaded shared library.
// Safe only when caller can guarantee that the calls to get_symbol are synchronized.
unsafe impl Send for ApexLibraryLoader {}

// Safety: LibraryLoader's payload is a non null pointer to a loaded shared library.
// This pointer is only accessed via get_symbol function call which uses dlsym internally and could be called without the lock.
unsafe impl Sync for ApexLibraryLoader {}

impl ApexLibraryLoader {
    /// Creates a library loader for given apex and library path.
    pub fn new(library_path: &str, apex_name: &str) -> SdvResult<Self> {
        let apex_name = CString::new(apex_name).map_err(|e| {
            SdvStatus::with_message(
                SdvStatusCode::Internal,
                format!(
                    "string to c string conversion failed failed for {apex_name} with error {e:?}"
                ),
            )
        })?;
        let library_path = CString::new(library_path).map_err(|e| {
            SdvStatus::with_message(
                SdvStatusCode::Internal,
                format!("string to c string conversion failed for {library_path} with error {e:?}"),
            )
        })?;
        // Safety: We pass the non null nul terminated read only pointers to the library_name and apex_name which are valid for the duration of the call.
        // If the null is returned, we return an error to the user, otherwise the returned handle to the loaded library is kept for the lifecycle of the
        // LibraryLoader until its drop() method is called which makes a call to dlclose() which unloads the library.
        let handle: *mut c_void = unsafe {
            AApexSupport_loadLibrary(
                library_path.as_ptr(),
                apex_name.as_ptr(),
                RTLD_LAZY | RTLD_LOCAL,
            )
        };
        if handle.is_null() {
            // Safety: there are no preconditions to call dlerror(), it returns either NULL if there are no errors or the human readable error string.
            // In the case of null value returned we return immediately and in the case of actual error message we use a borrowed string to print it later
            let dlerror_str = unsafe { dlerror() };
            if dlerror_str.is_null() {
                return Err(SdvStatus::with_message(
                    SdvStatusCode::Internal,
                    "Failed to get error message when the library failed to load",
                ));
            }
            // Safety: we pass non null NUL terminated string obtained from dlerror() call
            // and obtain a borrowed reference to the underlying error value that we use to print the error
            let error = unsafe { CStr::from_ptr(dlerror_str) };
            return Err(SdvStatus::with_message(
                SdvStatusCode::Unavailable,
                format!("Failed to load the library: {error:?}"),
            ));
        }

        Ok(ApexLibraryLoader { handle })
    }
}

impl LibraryLoader for ApexLibraryLoader {
    type Symbol<'lib, T: 'lib + Send + Sync> = Symbol<'lib, T>;
    /// Safety: Callers must specify correct type of the function or variable to be loaded.
    unsafe fn get_symbol<'lib, T: 'static>(
        &'lib self,
        symbol: &CStr,
    ) -> SdvResult<Symbol<'lib, T>> {
        // Safety: we pass the non null handle to the loaded library obtained
        // from the AApexSupport_loadLibrary call in the new() method which is valid for the entire
        // duration of the LibraryLoader lifecycle (until drop method is called). We also pass the
        // read only non null pointer to the owned nul terminated symbol which is valid for the
        // duration of the dlsym() call.
        let symbol = unsafe { dlsym(self.handle, symbol.as_ptr()) };
        if symbol.is_null() {
            return Err(SdvStatus::with_message(
                SdvStatusCode::Unavailable,
                "Failed to read symbol",
            ));
        }

        Ok(Symbol { data: symbol, pd: marker::PhantomData })
    }
}

// Safety: Symbol's payload is a non null pointer to a loaded shared library function.
unsafe impl<T> Send for Symbol<'_, T> {}

// Safety: Symbol's payload is a non null pointer to a loaded shared library function.
unsafe impl<T> Sync for Symbol<'_, T> {}

/// Symbol for a function within a dynamic library.
pub struct Symbol<'lib, T> {
    data: *mut c_void,
    pd: marker::PhantomData<&'lib T>,
}

impl<T> Deref for Symbol<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        // Safety: See the get_symbol function comment. Also lifetimes help us make sure that they symbols loaded
        // do not outlive the library.
        unsafe { &*(&self.data as *const *mut _ as *const T) }
    }
}

impl Drop for ApexLibraryLoader {
    fn drop(&mut self) {
        // Safety: we pass the non null handle to the loaded library obtained
        // from the AApexSupport_loadLibrary call in the new() method. There are no other functions
        // manipulating the handle except dlsym() that could make the handle invalid.
        // We are making sure that library is unloaded when the object that created it goes out of scope and we do not pass
        // references to it outside of the LibraryLoader scope.
        unsafe {
            dlclose(self.handle);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn test_apex_library_loader_fails_when_attempts_to_load_from_non_existing_apex() {
        let lib = ApexLibraryLoader::new(
            "/apex/com.sdv.google.sample.lifecycle.apex/lib64/liboem_rust_multi_bundle_sample.so",
            "com.android.sdv.samples.lm.nonexisting",
        );
        assert!(lib.is_err());
    }

    #[test]
    fn test_apex_library_loader_fails_when_provided_lib_path_with_nul_chars() {
        let lib = ApexLibraryLoader::new(
            "/apex/com.sdv.google.sample.lifecycle.apex\0/lib64/liboem_rust_multi_bundle_sample.so",
            "com.sdv.google.sample.lifecycle.apex",
        );
        assert!(lib.is_err());
    }

    #[test]
    fn test_apex_library_loader_fails_when_provided_apex_name_with_nul_chars() {
        let lib = ApexLibraryLoader::new(
            "/apex/com.sdv.google.sample.lifecycle.apex/lib64/liboem_rust_multi_bundle_sample.so",
            "com.sdv.google.sample.lifecycle\0.apex",
        );
        assert!(lib.is_err());
    }

    #[test]
    fn test_apex_library_loader_fails_when_attempts_to_load_non_existing_library() {
        let lib =
            ApexLibraryLoader::new("lib64/non_existing", "com.sdv.google.sample.lifecycle.apex");
        assert!(lib.is_err());
    }

    #[test]
    fn test_apex_library_loader_loads_library_from_apex_successfully() {
        let lib = ApexLibraryLoader::new(
            "/apex/com.sdv.google.sample.lifecycle.apex/lib64/liboem_rust_multi_bundle_sample.so",
            "com.sdv.google.sample.lifecycle.apex",
        );
        assert!(lib.is_ok());
    }

    #[test]
    fn test_apex_library_loader_fails_to_load_non_existing_symbol() {
        let lib = ApexLibraryLoader::new(
            "/apex/com.sdv.google.sample.lifecycle.apex/lib64/liboem_rust_multi_bundle_sample.so",
            "com.sdv.google.sample.lifecycle.apex",
        );
        assert!(lib.is_ok());

        let lib = lib.unwrap();
        // Safety: test
        let function = unsafe { lib.get_symbol::<extern "C" fn()>(c"something") };

        assert!(function.is_err());
    }

    #[test]
    fn test_apex_library_loader_loads_symbol_successfully() {
        let lib = ApexLibraryLoader::new(
            "/apex/com.sdv.google.sample.lifecycle.apex/lib64/liboem_rust_multi_bundle_sample.so",
            "com.sdv.google.sample.lifecycle.apex",
        );
        assert!(lib.is_ok());

        let lib = lib.unwrap();
        // Safety: test
        let create_fn = unsafe {
            lib.get_symbol::<extern "C" fn() -> *mut std::os::raw::c_void>(
                c"ASDV_ServiceBundle_create",
            )
        };

        assert!(create_fn.is_ok());
    }
}
