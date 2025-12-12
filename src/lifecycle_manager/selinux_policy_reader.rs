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

use std::collections::HashMap;
use std::ffi::CString;
use std::fs::File;
use std::io;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;

/// Parser for service bundle SELinux context file that has a mapping
///  between service bundles and their configured SELinux domain.
pub struct ServiceBundleSELinuxContextFileParser {
    policy_file_path: PathBuf,
}

impl ServiceBundleSELinuxContextFileParser {
    pub fn new(policy_file_path: PathBuf) -> Self {
        ServiceBundleSELinuxContextFileParser { policy_file_path }
    }

    /// Parses the service bundle SELinux context file, ignoring empty lines and comments.
    /// If the context file doesn't exist, empty mapping is returned. All other parsing errors
    /// lead to failed result to be returned.
    /// Returns a map that contains joint package name and service bundle name as a key and
    /// respective policy domain as a value.
    pub fn parse(&self) -> io::Result<HashMap<String, CString>> {
        if !self.policy_file_path.exists() {
            return Ok(HashMap::new());
        }

        let file = File::open(&self.policy_file_path)?;

        let lines: io::Result<Vec<String>> = BufReader::new(file).lines().collect();

        let mut selinux_context_map = HashMap::new();
        for line in lines? {
            let to_skip = line.is_empty() || line.trim().starts_with("#");
            if to_skip {
                continue;
            }

            // lines have the following format: packageName.BundleName<any number of whitespaces>selinux_domain
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() != 2 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "wrong format"));
            }

            let selinux_domain_name = CString::new(parts[1])?;
            // key format is packageName.BundleName
            let package_name_and_bundle_name = parts[0].to_string();
            selinux_context_map.insert(package_name_and_bundle_name, selinux_domain_name);
        }

        Ok(selinux_context_map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parsing_selinux_context_file_returns_empty_mapping_when_given_non_existing_file() {
        let path = PathBuf::from("/non_existing/path");
        let parser = ServiceBundleSELinuxContextFileParser::new(path);
        let result = parser.parse();
        assert!(result.is_ok());
        assert!(result.unwrap().is_empty());
    }

    #[test]
    fn test_parsing_selinux_context_file_succeeds_when_given_empty_file() {
        // GIVEN
        let path = PathBuf::from(
            "/data/local/tmp/sdv_lifecycle_unit_tests/x86_64/tests/config/service_bundle_selinux_context_empty",
        );
        let parser = ServiceBundleSELinuxContextFileParser::new(path);

        // WHEN
        let result = parser.parse();

        // THEN
        assert!(result.is_ok());
        assert!(result.unwrap().is_empty())
    }

    #[test]
    fn test_parsing_selinux_context_file_fails_when_given_malformed_file_missing_domain() {
        // GIVEN
        let path = PathBuf::from(
            "/data/local/tmp/sdv_core_core_services_unit_lifecycle_test/x86_64/tests/config/service_bundle_selinux_context_wrong_format_one",
        );
        let parser = ServiceBundleSELinuxContextFileParser::new(path);

        // WHEN
        let result = parser.parse();

        // THEN
        assert!(result.is_err());
    }

    #[test]
    fn test_parsing_selinux_context_file_fails_when_given_malformed_file_extra_line() {
        // GIVEN
        let path = PathBuf::from(
            "/data/local/tmp/sdv_core_core_services_unit_lifecycle_test/x86_64/tests/config/service_bundle_selinux_context_wrong_format_two",
        );
        let parser = ServiceBundleSELinuxContextFileParser::new(path);

        // WHEN
        let result = parser.parse();

        // THEN
        assert!(result.is_err());
    }

    #[test]
    fn test_parsing_selinux_context_file_succeeds_when_given_proper_file() {
        // GIVEN
        let path = PathBuf::from(
            "/data/local/tmp/sdv_core_core_services_unit_lifecycle_test/x86_64/tests/config/service_bundle_selinux_context",
        );
        let parser = ServiceBundleSELinuxContextFileParser::new(path);

        // WHEN
        let result = parser.parse();

        // THEN
        assert!(result.is_ok());

        let result = result.unwrap();
        assert_eq!(result.len(), 3);

        let result1 = result.get("com.sdv.oem.test.Test1");
        assert_eq!(result1, Some(c"u:r:test1_bundle:s0".to_owned()).as_ref());

        let result2 = result.get("com.sdv.oem.test.Test2");
        assert_eq!(result2, Some(c"u:r:test2_bundle:s0".to_owned()).as_ref());

        let result3 = result.get("com.sdv.oem.test.Test3");
        assert_eq!(result3, Some(c"u:r:test3_bundle:s0".to_owned()).as_ref());
    }
}
