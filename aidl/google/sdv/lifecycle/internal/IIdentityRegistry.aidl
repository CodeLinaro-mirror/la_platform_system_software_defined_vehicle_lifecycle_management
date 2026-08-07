// Copyright (C) 2026 The Android Open Source Project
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

package google.sdv.lifecycle.internal;

import google.sdv.identity.LocalServiceFqin;
import google.sdv.identity.ProcessIdentifier;

interface IIdentityRegistry {
    /**
     * Returns the identity of the given process.
     *
     * Throws an EX_ILLEGAL_ARGUMENT binder exception if the (UID,PID) specified is unknown.
     */
    LocalServiceFqin getIdentityOfProcess(in ProcessIdentifier processIdentifier);
}
