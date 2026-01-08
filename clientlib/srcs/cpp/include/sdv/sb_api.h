// Copyright (C) 2024 The Android Open Source Project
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

/**
 * C API that is exposed by service bundle shared library for dynamic loading.
 */
extern "C" {

// Defines opaque service bundle struct.
struct ASDV_ServiceBundle;

// Defines opaque context object struct.
struct ASDV_Context;

// Creates service bundle and returns a pointer to it.
ASDV_ServiceBundle* ASDV_ServiceBundle_create(ASDV_Context* context);

// Starts service bundle by calling onStart function on the provided service bundle parameter.
void ASDV_ServiceBundle_start(ASDV_ServiceBundle* service_bundle);

// Stops service bundle by calling onStop function on the provided service bundle parameter.
void ASDV_ServiceBundle_stop(ASDV_ServiceBundle* service_bundle);

// Destroys service bundle by calling destructor on the provided service bundle parameter.
void ASDV_ServiceBundle_destroy(ASDV_ServiceBundle* service_bundle);
}
