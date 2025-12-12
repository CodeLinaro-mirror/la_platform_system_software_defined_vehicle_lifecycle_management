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
 * Used as exception codes by ILifecycleManager.
 */
@Backing(type="int")
enum ResponseCode {
    /**
     * The service specified in the parameter was not found.
     */
    SERVICE_NOT_FOUND = 1,
    /**
     * Indicates that the caller does not have the permissions for the attempted request.
     */
    PERMISSION_DENIED = 2,
    /**
     * The `OPERATION_FAILED` response value indicates that the operation failed.
     * This could be due to a number of reasons, such as:
     * - The operation was not valid.
     * - The operation was not supported.
     * - There was an error during the operation.
     * - The operation was interrupted.
     *
     * If you receive this response value, you should check the error message for more
     * information about the specific reason for the failure. You can also try to retry the
     * operation or contact the service provider for further assistance.
     */
    OPERATION_FAILED = 3,
    /**
     * Indicates that a value being processed is corrupted.
     */
    VALUE_CORRUPTED = 4,
    /**
     * Indicates that an invalid argument was passed to an API call.
     */
    INVALID_ARGUMENT = 5,
    /**
     * Indicates that an internal error occurred inside the service.
     */
    INTERNAL_ERROR = 6,
}
