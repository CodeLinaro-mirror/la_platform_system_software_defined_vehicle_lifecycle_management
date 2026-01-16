// Copyright (C) 2025 The Android Open Source Project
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

package google.sdv.service_bundles.identity;

import google.sdv.identity.ProcessIdentifier;
import google.sdv.service_bundles.identity.LocalServiceFqin;

/**
 * Interface for verifying the local identity within the VM (the FQIN except the sdvVmName) of
 * service bundles.
 */
interface IIdentityVerifier {
    /**
     * Verifies whether the lifecycle manager manages the lifetime of a service bundle process with
     * the given FQIN and process identifier (UID and PID). This method only concerns local service
     * bundles within the VM and doesn't consider service bundles running in other VMs of the SDV
     * mesh.
     *
     * A Note on ProcessIdentifier verification
     *
     * TODO: b/439553564 - In theory, with low probability, for brief moments when a service bundle
     * process has just been created, verify() might fail.
     *
     * Additionally, for brief moments when a service bundle has just been terminated, PID
     * verification might be unreliable. During this transition periods, this method still
     * guarantees that the provided User ID (UID) belongs to a process with the provided
     * sdvPackageName and serviceBundleName. Since only service instances of the same service
     * bundle share the same UID, this confirms the process is legitimate even if the specific
     * serviceInstanceName isn't fully resolved.
     *
     * To summarize the guarantees:
     *
     * 1. It's always verified that the UID can only belong to a service bundle process with the
     *    provided sdvPackageName and serviceBundleName, and there's or there recently was such a
     *    process running with the provided sdvPackageName, serviceBundleName and
     *    serviceInstanceName.
     * 2. Except for those brief process shutdown windows, it's also verified that the PID belongs
     *    to a currently running service bundle with the provided sdvPackageName, serviceBundleName
     *    and serviceInstanceName.
     *
     * @param processIdentifier the process identifier of the service bundle.
     * @param localFqin local FQIN of the service bundle which doesn't contain an sdvVmName.
     * @return Ok if the lifecycle manager could verify that it manages the lifetime of a service
     *         Bundle process with the provided process identifier and local FQIN or an error
     *         otherwise.
     */
    void verify(in ProcessIdentifier processIdentifier, in LocalServiceFqin localFqin);
}
