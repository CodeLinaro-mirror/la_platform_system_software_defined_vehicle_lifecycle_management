// Copyright (C) 2023 The Android Open Source Project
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

package google.sdv.lifecycle;
/**
 * Defines states of a service bundle that implements the IService API.
 * The changes between one state to another are performed based on calls
 * to the different Lifecycle APIs calls.
 */
@Backing(type="int")
enum IServiceBundleState {
    /**
     * The service bundle is in a created state.
     * This state is reached if the onCreate API or onStop API was called and the service bundle
     * finished its routine successfully.
     */
    CREATED = 1,
    /**
     * The service bundle is in a started state.
     * This state is reached if the onStart API was called and the service bundle finished its
     * onStart routine.
     */
    STARTED = 2,
}
