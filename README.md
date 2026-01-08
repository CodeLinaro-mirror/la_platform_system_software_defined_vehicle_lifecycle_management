<!--
  Copyright (C) 2024 The Android Open Source Project

  Licensed under the Apache License, Version 2.0 (the "License");
  you may not use this file except in compliance with the License.
  You may obtain a copy of the License at

      http://www.apache.org/licenses/LICENSE-2.0

  Unless required by applicable law or agreed to in writing, software
  distributed under the License is distributed on an "AS IS" BASIS,
  WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
  See the License for the specific language governing permissions and
  limitations under the License.
-->

# Lifecycle Manager

This directory contains all code for the Lifecycle Manager.

## Structure

* aidl: IPC AIDL API for internal communication.
* clientlib: Developer facing Rust and CPP API for Service Bundles.
* service_bundle_runner: System runner for service bundles.
* src: Lifecycle Manager agent source code.
* tests: integration tests.

### Samples

Please, follow [Lifecycle Manager samples README.md](../samples/lifecycle/README.md).
