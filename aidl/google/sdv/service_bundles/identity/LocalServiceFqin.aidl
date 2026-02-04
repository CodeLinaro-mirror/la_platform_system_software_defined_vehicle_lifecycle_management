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

/**
 * Describes the elements from the Service Fully Qualified Name (FQIN), see
 * google.sdv.identity.ServiceFqin, which are local to a single VM. Thus, all elements from the
 * FQIN except the sdvVmName.
 */
@RustDerive(Clone=true, PartialEq=true, Eq=true, Hash=true)
parcelable LocalServiceFqin {
    /** The name of the SDV Package Name within which this Service Bundle was deployed. */
    @utf8InCpp String sdvPackageName;

    /** The Service Bundle Name as declared in the Package's Manifest. */
    @utf8InCpp String serviceBundleName;

    /**
     * The Service Instance Name as assigned by the Orchestrator when the Service Bundle was
     * loaded.
     */
    @utf8InCpp String serviceInstanceName;
}
