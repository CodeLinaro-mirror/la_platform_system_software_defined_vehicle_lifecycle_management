/*
 * Copyright (C) 2024 The Android Open Source Project
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

use sdv_comms_id::ServiceFqin;
use std::path::{Path, PathBuf};

/// Creates a data directory path for the service bundle identified by FQIN
pub fn get_service_bundle_data_dir_path(root_path: &Path, fqin: &ServiceFqin) -> PathBuf {
    let mut path = PathBuf::new();
    path.push(root_path);
    path.push(fqin.package_name().name());
    path.push(fqin.service_name().name());
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn test_get_service_bundle_data_dir_path_returns_correct_path() {
        let fqin =
            ServiceFqin::from_str("local-vm:com.google.sdv.lifecycle.test.TestBundle/instance-1")
                .unwrap();
        let root_path = Path::new("/data/service_bundle_data");
        let result = get_service_bundle_data_dir_path(root_path, &fqin);
        assert_eq!(
            result.display().to_string(),
            "/data/service_bundle_data/com.google.sdv.lifecycle.test/TestBundle"
        );
    }
}
