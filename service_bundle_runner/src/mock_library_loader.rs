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
use dyn_lib_loader::library_loader::LibraryLoader;
use sdv_status_rs::SdvResult;
use sdv_status_rs::SdvStatus;
use sdv_status_rs::SdvStatusCode;
use std::any::Any;
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::ops::Deref;
use std::sync::Mutex;

#[derive(Default)]
pub struct MockLibraryLoader {
    mock_symbols: HashMap<CString, Box<dyn Any + Send + Sync>>,
    get_symbol_called: Mutex<bool>,
}
pub struct MockLibrarySymbol<'lib, T: Send + Sync>(&'lib T);
impl<T: Send + Sync> Deref for MockLibrarySymbol<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0
    }
}

impl MockLibraryLoader {
    pub fn new() -> Self {
        Default::default()
    }
    pub fn define<T: Send + Sync + 'static>(&mut self, name: &CStr, x: T) {
        self.mock_symbols.insert(name.to_owned(), Box::new(x) as Box<dyn Any + Send + Sync>);
    }
}

impl Drop for MockLibraryLoader {
    fn drop(&mut self) {
        if !self.mock_symbols.is_empty() {
            let is_symbol_called = self.get_symbol_called.lock().unwrap();
            if !*is_symbol_called {
                panic!("get_symbol mock method is defined but not called");
            }
        }
    }
}

impl LibraryLoader for MockLibraryLoader {
    type Symbol<'lib, T: 'lib + Send + Sync> = MockLibrarySymbol<'lib, T>;
    unsafe fn get_symbol<'lib, T: 'static + Send + Sync>(
        &'lib self,
        symbol: &CStr,
    ) -> SdvResult<Self::Symbol<'lib, T>> {
        match self.mock_symbols.get(symbol) {
            None => Err(SdvStatus::with_message(SdvStatusCode::Unavailable, "Symbol not defined")),
            Some(b) => match b.downcast_ref() {
                None => Err(SdvStatus::with_message(
                    SdvStatusCode::Unavailable,
                    format!("Wrong type on symbol {symbol:?}"),
                )),
                Some(v) => {
                    *self.get_symbol_called.lock().unwrap() = true;
                    Ok(MockLibrarySymbol(v))
                }
            },
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn test_mock_library_loader_get_symbol_resolves_existing_symbol() {
        let mut mock = MockLibraryLoader::new();

        extern "C" fn test_fn() -> i64 {
            42
        }

        mock.define::<extern "C" fn() -> i64>(c"test", test_fn);
        // Safety: test
        let foo = unsafe { mock.get_symbol::<extern "C" fn() -> i64>(c"test") };

        assert!(foo.is_ok());
        let foo = foo.unwrap();
        assert_eq!(foo(), 42);
    }

    #[test]
    fn test_mock_library_loader_get_symbol_fails_resolving_non_existing_symbol() {
        let mock = MockLibraryLoader::new();

        // Safety: test
        let foo = unsafe { mock.get_symbol::<extern "C" fn() -> i64>(c"test") };

        assert!(foo.is_err());
    }
}
