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

import google.sdv.identity.ServiceFqin;
import google.sdv.lifecycle.IServiceBundleState;

/**
 * Interface for managing the lifecycle of services.
 * The `ILifecycleManager` interface is used by Android to interact with services.
 * It defines methods for launching, stopping, killing and checking if a service is
 * running.
 *
 * LM does not handle thread safety for these API calls, hence it does not lock calls by service
 * bundle FQIN. Users of this API must ensure that multiple calls are not being executed in parallel
 * on the same FQIN.
 *
 * **Common Error conditions**
 * - `ResponseCode::PERMISSION_DENIED` - if the callers do not have permission.
 * - `ResponseCode::INTERNAL_ERROR` - something internal failed, info in the error msg.
 */
interface ILifecycleManager {
    /**
     * Transitions a service bundle with the given FQIN to the CREATED state.
     *
     * This method takes into account the current state of the service bundle and performs the
     * following calls:
     * - If service bundle is not running: launches the process and then calls onCreate after
     * service bundle has registered.
     * - If service is in CREATED state: no call is done. Service bundle is already in the desired
     * state.
     * - If service is in STARTED state: onStop is called.
     *
     * The caller must have permission to launch service bundles.
     *
     * **Error conditions**
     * - `ResponseCode::OPERATION_FAILED` - if the service bundle could not be launched.
     * - `ResponseCode::FILE_NOT_FOUND` - if the service binary file was not found.
     *
     * @param fqin FQIN of the service bundle.
     */
    void launchService(in ServiceFqin fqin);

    /**
     * Attempts to gracefully shutdown a service bundle with the given FQIN if it’s running,
     * bringing the service bundle to a DESTROYED state.
     *
     * This method takes into account the current state of the service bundle and performs the
     * following calls:
     * - If service bundle is not running: no call is done. Service bundle is already in the
     * desired state.
     * - If service is in CREATED state: onDestroy is called.
     * - If service is in STARTED state: onStop is called, followed by an onDestroy.
     *
     * If this fails, the service bundle may be forcefully stopped by calling killService().
     * The caller must have permission to stop services.
     *
     * **Error conditions**
     * - `ResponseCode::OPERATION_FAILED` - if the service bundle could not be shutdown and is still
     * running.
     *
     * @param fqin FQIN of the service bundle.
     */
    void shutdownService(in ServiceFqin fqin);

    /**
     * Forcefully stops a service bundle with the given fqin.
     * The caller must have permission to kill services.
     *
     * **Error conditions**
     * - `ResponseCode::OPERATION_FAILED` - if the service bundle could not be killed and is still
     * running.
     *
     * @param fqin FQIN of the service bundle.
     */
    void killService(in ServiceFqin fqin);

    /**
     * Returns the current state of a service bundle with the given FQIN.
     * The caller must have permission to check services.
     *
     * **Error conditions**
     * - `ResponseCode::SERVICE_NOT_FOUND` - the service bundle was not found or it is not running.
     *
     * @param fqin FQIN of the service bundle.
     * @return IServiceBundleState state of the service bundle.
     */
    IServiceBundleState getServiceBundleState(in ServiceFqin fqin);

    /**
     * @deprecated Checks if a service bundle with the given fqin is running.
     * The caller must have permission to check services.
     *
     * **Error conditions**
     *
     * @param fqin of the service bundle to check.
     * @return true if the service bundle is running, false otherwise.
     */
    boolean isServiceRunning(in ServiceFqin fqin);

    /**
     * Transitions a service bundle with the given FQIN to the STARTED state.
     *
     * This method takes into account the current state of the service bundle and performs the
     * following calls:
     * - If service bundle is not running: launches the process and then calls onCreate after
     * service bundle has registered. If the creation is successful, proceed to call onStart.
     * - If service is in CREATED state: onStart is called.
     * - If service is in STARTED state: no call is done. Service bundle is already in the desired
     * state.
     *
     * The caller must have permission to start services.
     *
     * **Error conditions**
     * - `ResponseCode::OPERATION_FAILED` - if the service bundle could not be started.
     *
     * @param fqin of a service is the path to the binary file of the service.
     */
    void startService(in ServiceFqin fqin);

    /**
     * Transitions a service bundle with the given FQIN to the CREATED (STOPPED) state.
     *
     * This method takes into account the current state of the service bundle and performs the
     * following calls:
     * - If service bundle is not running: launches the process and then calls onCreate after
     * service bundle has registered.
     * - If service is in CREATED (STOPPED) state: no call is done. Service bundle is already in the
     * desired state.
     * - If service is in STARTED state: onStop is called.
     *
     * If this fails, the service bundle may be forcefully stopped by calling killService().
     * The caller must have permission to stop services.
     *
     * **Error conditions**
     * - `ResponseCode::OPERATION_FAILED` - if the service bundle could not be stopped and is still
     * running.
     *
     * @param fqin of the service bundle to stop.
     */
    void stopService(in ServiceFqin fqin);
}
