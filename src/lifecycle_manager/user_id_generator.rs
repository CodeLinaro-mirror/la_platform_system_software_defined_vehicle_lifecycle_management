// Copyright (C) 2024-2025 The Android Open Source Project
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

use log::warn;
use sdv_comms_id::ServiceFqin;
use std::cmp;
use std::fs;
use std::ops::RangeInclusive;
use std::os::android::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use walkdir::WalkDir;

use mockall::automock;

use crate::lifecycle_manager::data_dir_utils::get_service_bundle_data_dir_path;

use sdv_status_rs::{SdvResult, SdvStatus, SdvStatusCode};

use sdv_aid::{AID_PRODUCT_RESERVED_END, AID_PRODUCT_RESERVED_START, AID_USER_OFFSET};

const SB_DATA_DIR_ROOT_DEPTH_OFFSET: usize = 2;

// Max user id multiplier to limit the number of user ids generated.
const MAX_USER_ID_MULTIPLIER: u32 = 40_000;

#[automock]
pub trait UserIdGenerator: Send + Sync {
    /// Returns an existing user id for the provided FQIN if it was previously created
    /// or generates the next available user id if the service bundle hasn't been launched before.
    /// An error could be returned if we reach the limit of the number of available user ids
    /// or if the generation of the id failed for some other reason.
    fn get_or_generate_user_id_for_fqin(&self, fqin: &ServiceFqin) -> SdvResult<u32>;
}

#[derive(Debug)]
/// User id generator that gets the owner user id of the existing service bundle
/// data directory if it exists or gets the next available user id among
/// all available data directory owner ids.
///
/// User ids are generated in the following ranges defined by the formula:
/// [AID_PRODUCT_RESERVED_START, AID_PRODUCT_RESERVED_END] + USER_ID_MULTIPLIER * AID_USER_OFFSET
/// where USER_ID_MULTIPLIER >= 1.
///
/// Example of valid ranges: [107_000;107_499], [207_000;207_499], [307_000;307_499], ...
pub struct ComputedUserIdGenerator {
    // represents metadata for user id generation
    user_id: Mutex<UserId>,
    /// root path of the service bundle data directory
    data_dir_root_path: PathBuf,
}

/// Metadata for next user id generation that keeps
/// track of the current range of user ids and provides
/// method to generate next user id.
#[derive(Debug)]
struct UserId {
    /// range of available user ids to use
    user_id_range: RangeInclusive<u32>,
    /// next user id to use when requested
    next_user_id: u32,
    /// multiplier used to calculate next user id range
    user_id_multiplier: u32,
}

impl UserId {
    /// Gets next available user id from current interval.
    ///
    /// If the user id exceeds the allowed interval range, updates the interval
    /// to the next available one.
    ///
    /// Returns error if the generated user id exceeds all available ranges.
    fn get_next_user_id(&mut self) -> SdvResult<u32> {
        if !self.user_id_range.contains(&self.next_user_id) {
            if self.user_id_multiplier >= MAX_USER_ID_MULTIPLIER {
                return Err(SdvStatus::with_message(
                    SdvStatusCode::Internal,
                    "User id limit is reached",
                ));
            }

            self.user_id_multiplier += 1;

            self.user_id_range =
                ComputedUserIdGenerator::calculate_user_id_range(self.user_id_multiplier);
            self.next_user_id = *self.user_id_range.start();
        }

        let previous_user_id = self.next_user_id;
        self.next_user_id += 1;

        Ok(previous_user_id)
    }
}

impl ComputedUserIdGenerator {
    /// Creates a new instance of the user id generator.
    /// Traverses all available data directories of all service bundles and
    /// finds the maximum owner user id value which is used to generate the next available user id.
    pub fn new(sb_data_dirs_root_path: &Path) -> SdvResult<Self> {
        let service_bundle_data_dirs = WalkDir::new(sb_data_dirs_root_path)
            .min_depth(SB_DATA_DIR_ROOT_DEPTH_OFFSET)
            .max_depth(SB_DATA_DIR_ROOT_DEPTH_OFFSET);

        let mut next_user_id: u32 = AID_PRODUCT_RESERVED_START + AID_USER_OFFSET;
        for service_bundle_data_dir in service_bundle_data_dirs {
            let metadata = service_bundle_data_dir.and_then(|d| d.metadata()).map_err(|e| {
                SdvStatus::with_cause_and_message(
                    SdvStatusCode::Internal,
                    e,
                    "Failed to get service bundle data dir metadata",
                )
            })?;

            if !metadata.is_dir() {
                continue;
            }

            let user_id = metadata.st_uid();
            if !Self::verify_user_id_is_valid(user_id) {
                warn!(
                    "Found service bundle data directory with owner id = {user_id} which is outside of allowed id range"
                );

                continue;
            }

            let owner_uid = user_id + 1;
            next_user_id = cmp::max(next_user_id, owner_uid);
        }

        let user_id_multiplier: u32 = next_user_id / AID_USER_OFFSET;
        let user_id_range = Self::calculate_user_id_range(user_id_multiplier);

        Ok(ComputedUserIdGenerator {
            user_id: Mutex::new(UserId { user_id_range, user_id_multiplier, next_user_id }),
            data_dir_root_path: sb_data_dirs_root_path.to_path_buf(),
        })
    }

    fn calculate_user_id_range(multiplier: u32) -> RangeInclusive<u32> {
        let offset = multiplier * AID_USER_OFFSET;
        (AID_PRODUCT_RESERVED_START + offset)..=(AID_PRODUCT_RESERVED_END + offset)
    }

    /// Checks that user id is in the expected user id range defined by
    /// formula [AID_PRODUCT_RESERVED_START, AID_PRODUCT_RESERVED_END] + USER_ID_MULTIPLIER * AID_USER_OFFSET
    /// where USER_ID_MULTIPLIER >= 0.
    ///
    /// Note: we consider range [AID_PRODUCT_RESERVED_START;AID_PRODUCT_RESERVED_END] to be valid
    /// for the purpose of id verification even though we do not generate ids in this range.
    /// This range can be used by OEM for manually created users.
    fn verify_user_id_is_valid(user_id: u32) -> bool {
        if user_id < AID_PRODUCT_RESERVED_START {
            return false;
        }

        let user_id_start_offset = (user_id - AID_PRODUCT_RESERVED_START) % AID_USER_OFFSET;
        let range_width = AID_PRODUCT_RESERVED_END - AID_PRODUCT_RESERVED_START;
        user_id_start_offset <= range_width
    }
}

impl UserIdGenerator for ComputedUserIdGenerator {
    fn get_or_generate_user_id_for_fqin(&self, fqin: &ServiceFqin) -> SdvResult<u32> {
        let service_bundle_data_dir_path =
            get_service_bundle_data_dir_path(&self.data_dir_root_path, fqin);
        if service_bundle_data_dir_path.exists() {
            let user_id =
                fs::metadata(&service_bundle_data_dir_path).map(|d| d.st_uid()).map_err(|e| {
                    SdvStatus::with_cause_and_message(
                        SdvStatusCode::Internal,
                        e,
                        format!(
                            "Failed to get service bundle data dir {} metadata",
                            service_bundle_data_dir_path.display()
                        ),
                    )
                })?;

            if !Self::verify_user_id_is_valid(user_id) {
                return Err(SdvStatus::with_message(
                    SdvStatusCode::Internal,
                    format!(
                        "Service bundle data directory {} has owner id = {user_id} which is outside of allowed id range",
                        service_bundle_data_dir_path.display(),
                    ),
                ));
            }

            return Ok(user_id);
        }

        let mut user_id = self.user_id.lock().unwrap();
        let next_user_id = user_id.get_next_user_id()?;

        Ok(next_user_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::create_dir_all;
    use std::os::unix::fs;
    use std::str::FromStr;
    use tempfile::TempDir;

    #[test]
    fn test_user_id_invalid_ranges() {
        for user_id in (0..AID_PRODUCT_RESERVED_START)
            .chain((AID_PRODUCT_RESERVED_END + 1)..(AID_PRODUCT_RESERVED_START + AID_USER_OFFSET))
        {
            assert!(!ComputedUserIdGenerator::verify_user_id_is_valid(user_id));
        }
    }

    #[test]
    fn test_user_id_valid_ranges() {
        // this range is valid for OEM manually created users
        for user_id in AID_PRODUCT_RESERVED_START..=AID_PRODUCT_RESERVED_END {
            assert!(ComputedUserIdGenerator::verify_user_id_is_valid(user_id));
        }

        // first application valid range
        for user_id in (AID_PRODUCT_RESERVED_START + AID_USER_OFFSET)
            ..=(AID_PRODUCT_RESERVED_END + AID_USER_OFFSET)
        {
            assert!(ComputedUserIdGenerator::verify_user_id_is_valid(user_id));
        }

        // second application valid range
        for user_id in (AID_PRODUCT_RESERVED_START + 2 * AID_USER_OFFSET)
            ..=(AID_PRODUCT_RESERVED_END + 2 * AID_USER_OFFSET)
        {
            assert!(ComputedUserIdGenerator::verify_user_id_is_valid(user_id));
        }
    }

    #[test]
    fn test_generate_user_id_returns_ids_sequentially_when_no_data_dir_exists() {
        let service_bundle_data_dir = TempDir::new().unwrap();
        let user_id_generator =
            ComputedUserIdGenerator::new(Path::new(service_bundle_data_dir.path())).unwrap();
        // test works with the same FQIN because we are not creating data directory for each bundle
        let fqin =
            ServiceFqin::from_str("local-vm:com.google.sdv.lifecycle.test.TestBundle/instance-1")
                .unwrap();

        let first_range = (AID_PRODUCT_RESERVED_START + AID_USER_OFFSET)
            ..=(AID_PRODUCT_RESERVED_END + AID_USER_OFFSET);
        for user_id in first_range {
            assert_eq!(user_id_generator.get_or_generate_user_id_for_fqin(&fqin).unwrap(), user_id);
        }

        let second_range = (AID_PRODUCT_RESERVED_START + 2 * AID_USER_OFFSET)
            ..=(AID_PRODUCT_RESERVED_END + 2 * AID_USER_OFFSET);
        for user_id in second_range {
            assert_eq!(user_id_generator.get_or_generate_user_id_for_fqin(&fqin).unwrap(), user_id);
        }
    }

    #[test]
    fn test_generate_user_id_returns_error_when_reached_user_id_limit() {
        let service_bundle_data_dir = TempDir::new().unwrap();
        let user_id_generator =
            ComputedUserIdGenerator::new(Path::new(service_bundle_data_dir.path())).unwrap();
        // test works with the same FQIN because we are not creating data directory for each bundle
        let fqin =
            ServiceFqin::from_str("local-vm:com.google.sdv.lifecycle.test.TestBundle/instance-1")
                .unwrap();

        let all_possible_ids =
            (AID_PRODUCT_RESERVED_END - AID_PRODUCT_RESERVED_START + 1) * MAX_USER_ID_MULTIPLIER;
        for _i in 1..=all_possible_ids {
            let result = user_id_generator.get_or_generate_user_id_for_fqin(&fqin);
            assert!(result.is_ok());
        }

        let result = user_id_generator.get_or_generate_user_id_for_fqin(&fqin);
        assert!(result.is_err());
    }

    #[test]
    fn test_generate_user_id_returns_valid_user_id_of_the_service_bundle_data_directory_owner() {
        let service_bundle_data_dir = TempDir::new().unwrap();
        let service_bundle_data_dir_full_path = format!(
            "{}/com.google.sdv.lifecycle.test/TestBundle1",
            service_bundle_data_dir.path().display()
        );
        let _ = create_dir_all(&service_bundle_data_dir_full_path);

        fs::chown(&service_bundle_data_dir_full_path, Some(107445), None).unwrap();

        let user_id_generator =
            ComputedUserIdGenerator::new(Path::new(&service_bundle_data_dir.path())).unwrap();
        let fqin =
            ServiceFqin::from_str("local-vm:com.google.sdv.lifecycle.test.TestBundle1/instance-1")
                .unwrap();
        assert_eq!(user_id_generator.get_or_generate_user_id_for_fqin(&fqin).unwrap(), 107445);
    }

    #[test]
    fn test_generate_user_id_returns_error_when_service_bundle_data_directory_owner_has_invalid_id()
    {
        let service_bundle_data_dir = TempDir::new().unwrap();
        let service_bundle_data_dir_full_path = format!(
            "{}/com.google.sdv.lifecycle.test/TestBundle2",
            service_bundle_data_dir.path().display()
        );
        let _ = create_dir_all(&service_bundle_data_dir_full_path);

        fs::chown(&service_bundle_data_dir_full_path, Some(1), None).unwrap();

        let user_id_generator =
            ComputedUserIdGenerator::new(Path::new(&service_bundle_data_dir.path())).unwrap();
        let fqin =
            ServiceFqin::from_str("local-vm:com.google.sdv.lifecycle.test.TestBundle2/instance-1")
                .unwrap();
        assert!(user_id_generator.get_or_generate_user_id_for_fqin(&fqin).is_err());
    }
}
