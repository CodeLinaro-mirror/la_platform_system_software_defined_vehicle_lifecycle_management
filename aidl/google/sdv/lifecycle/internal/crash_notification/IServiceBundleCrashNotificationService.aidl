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
import google.sdv.lifecycle.internal.crash_notification.IServiceBundleCrashNotificationCallback;

/**
 * Interface for managing the service bundles crash callbacks.
 * Allows the caller to subscribe/unsubscribe to receive notifications
 * when the service bundles crashes are detected.
 */
interface IServiceBundleCrashNotificationService {
    /**
     * Subscribes to receive service bundle crash notifications.
     * When the service bundle crash is detected for a particular FQIN
     * the provided notification callback is invoked.
     *
     * Caller UID is used to store the provided notification callback. Calling this method
     * twice for the caller with the same UID would overwrite the previously stored callback.
     *
     * @param notificationCallback callback to be invoked when service bundle crash is detected.
     */
    void subscribe(IServiceBundleCrashNotificationCallback notificationCallback);

    /**
     * Unsubscribes caller from receiving service bundle crash notifications.
     * If the caller denoted by UID wasn't subscribed prior to this call, no error is returned.
     */
    void unsubscribe();
}
