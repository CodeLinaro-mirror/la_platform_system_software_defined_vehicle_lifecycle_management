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

package google.sdv.lifecycle.test;

import google.sdv.lifecycle.test.ISigtermReceivedCallback;

/**
 * Interface that is used in tests to verify that certain methods were called during service
 * execution.
 */
interface IServiceCallbackVerifier {
    /**
     * Checks whether service onCreate method was called
     */
    boolean onCreateCalled();

    /**
     * Checks whether service onStart method was called
     */
    boolean onStartCalled();

    /**
     * Checks whether service onStop method was called
     */
    boolean onStopCalled();

    /**
     * Registers a callback that is called when SIGTERM signal is received
     */
    void registerSigtermReceivedCallback(in ISigtermReceivedCallback callback);
}
