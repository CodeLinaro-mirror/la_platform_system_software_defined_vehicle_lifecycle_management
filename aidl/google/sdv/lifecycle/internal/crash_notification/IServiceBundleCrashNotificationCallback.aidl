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

package google.sdv.lifecycle.internal.crash_notification;
import google.sdv.identity.ServiceFqin;

/**
 * Interface that defines crash notification callback
 * that will be invoked on the client interested to
 * receive service bundles crash notifications.
 */
interface IServiceBundleCrashNotificationCallback {
    /*
     * Callback to be invoked when service bundle crash is detected
     * for the provided FQIN.
     * @param fqin FQIN of the service bundle that crashed.
     */
    oneway void onServiceBundleCrash(in ServiceFqin fqin);
}
