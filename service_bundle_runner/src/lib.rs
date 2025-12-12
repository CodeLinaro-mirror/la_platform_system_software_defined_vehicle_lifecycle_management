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

//! Library modules for dynamically loading DLLs from Apexes.
//! When using this library, a linker config needs to be defined for an apex. This includes:
//! 1) "visible": true in the linker.config.json file
//! 2) Defining a linker_config { .. } in the Apex's Android.bp file
//! 3) Including that linker config definition in the Apex's prebuilts: [ .. ] list
//! 4) Defining the native_shared_libs [ .. ] list

/// Module that provides abstractions for loading shared libraries from apexes.
pub mod apex_library_loader;

/// Module that provides abstractions for loading shared libraries.
pub mod library_loader;
