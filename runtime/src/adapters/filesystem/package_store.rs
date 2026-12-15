use std::fs::{self, File};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{io_error, read_optional_json, write_json_atomic};
use crate::model::{
    AccountIoIntent, PackageAggregate, PackageBinding, PackageName, RebindIntent,
    RestoreBatchResult, SlotId, TrashIntent,
};
use crate::ports::{AdapterError, PackageStore};

#[derive(Debug)]
pub(crate) struct FilePackageStore {
    packages_root: PathBuf,
}

impl FilePackageStore {
    pub(crate) fn open(runtime_root: impl Into<PathBuf>) -> Result<Self, AdapterError> {
        let packages_root = runtime_root.into().join("packages");
        fs::create_dir_all(&packages_root).map_err(io_error)?;
        Ok(Self { packages_root })
    }

    fn aggregate_path(&self, package: &PackageName) -> PathBuf {
        self.packages_root
            .join(package.as_str())
            .join("aggregate.json")
    }

    fn binding_path(&self, package: &PackageName) -> PathBuf {
        self.packages_root
            .join(package.as_str())
            .join("binding-v1.json")
    }

    fn rebind_intent_path(&self, package: &PackageName) -> PathBuf {
        self.packages_root
            .join(package.as_str())
            .join("rebind-intent.json")
    }

    fn trash_intent_path(&self, package: &PackageName) -> PathBuf {
        self.packages_root
            .join(package.as_str())
            .join("trash-intent.json")
    }

    fn account_io_intent_path(&self, package: &PackageName) -> PathBuf {
        self.packages_root
            .join(package.as_str())
            .join("account-io-intent-v1.json")
    }

    fn account_io_result_path(&self, package: &PackageName) -> PathBuf {
        self.packages_root
            .join(package.as_str())
            .join("account-io-result-v1.json")
    }

    fn backup_path(&self, package: &PackageName) -> Result<PathBuf, AdapterError> {
        let runtime_root = self
            .packages_root
            .parent()
            .ok_or_else(|| AdapterError::new("packages root has no parent"))?;
        Ok(runtime_root
            .join("state-backups")
            .join("pre-0.1.7")
            .join(package.as_str())
            .join("aggregate.json"))
    }

    fn backup_slot_manifest_path(&self, package: &PackageName) -> Result<PathBuf, AdapterError> {
        Ok(self.backup_path(package)?.with_file_name("slot-pairs.json"))
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct SlotPairBackup {
    ce: Vec<SlotId>,
    de: Vec<SlotId>,
}

impl PackageStore for FilePackageStore {
    fn list(&self) -> Result<Vec<PackageName>, AdapterError> {
        let mut packages = Vec::new();
        for entry in fs::read_dir(&self.packages_root).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            if !entry.file_type().map_err(io_error)?.is_dir() {
                continue;
            }
            if !entry.path().join("aggregate.json").is_file() {
                continue;
            }
            // One foreign or damaged directory must not hide every healthy package.
            match package_directory_name(&entry) {
                Ok(package) => packages.push(package),
                Err(error) => eprintln!(
                    "op=list_packages path={} step=skip_package_directory error={error}",
                    entry.path().display()
                ),
            }
        }
        packages.sort();
        Ok(packages)
    }

    fn load(&self, package: &PackageName) -> Result<Option<PackageAggregate>, AdapterError> {
        let path = self.aggregate_path(package);
        match fs::read(path) {
            Ok(bytes) => {
                let aggregate: PackageAggregate = serde_json::from_slice(&bytes)
                    .map_err(|error| AdapterError::state_conflict(error.to_string()))?;
                aggregate
                    .validate()
                    .map_err(|error| AdapterError::state_conflict(error.to_string()))?;
                (aggregate.package() == package)
                    .then_some(Some(aggregate))
                    .ok_or_else(|| {
                        AdapterError::state_conflict("aggregate package does not match its path")
                    })
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(io_error(error)),
        }
    }

    fn save(&mut self, aggregate: &PackageAggregate) -> Result<(), AdapterError> {
        aggregate
            .validate()
            .map_err(|error| AdapterError::state_conflict(error.to_string()))?;
        write_json_atomic(&self.aggregate_path(aggregate.package()), aggregate)
    }

    fn load_binding(&self, package: &PackageName) -> Result<Option<PackageBinding>, AdapterError> {
        let binding = read_optional_json::<PackageBinding>(&self.binding_path(package))?;
        if let Some(binding) = &binding {
            binding
                .validate()
                .map_err(|error| AdapterError::state_conflict(error.to_string()))?;
        }
        Ok(binding)
    }

    fn save_binding(
        &mut self,
        package: &PackageName,
        binding: &PackageBinding,
    ) -> Result<(), AdapterError> {
        binding
            .validate()
            .map_err(|error| AdapterError::state_conflict(error.to_string()))?;
        write_json_atomic(&self.binding_path(package), binding)
    }

    fn load_rebind_intent(
        &self,
        package: &PackageName,
    ) -> Result<Option<RebindIntent>, AdapterError> {
        let intent = read_optional_json::<RebindIntent>(&self.rebind_intent_path(package))?;
        if let Some(intent) = &intent {
            intent
                .validate()
                .map_err(|error| AdapterError::state_conflict(error.to_string()))?;
            if &intent.package != package {
                return Err(AdapterError::state_conflict(
                    "rebind intent package does not match its path",
                ));
            }
        }
        Ok(intent)
    }

    fn save_rebind_intent(&mut self, intent: &RebindIntent) -> Result<(), AdapterError> {
        intent
            .validate()
            .map_err(|error| AdapterError::state_conflict(error.to_string()))?;
        write_json_atomic(&self.rebind_intent_path(&intent.package), intent)
    }

    fn clear_rebind_intent(&mut self, package: &PackageName) -> Result<(), AdapterError> {
        match fs::remove_file(self.rebind_intent_path(package)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(io_error(error)),
        }
    }

    fn load_trash_intent(
        &self,
        package: &PackageName,
    ) -> Result<Option<TrashIntent>, AdapterError> {
        let intent = read_optional_json::<TrashIntent>(&self.trash_intent_path(package))?;
        if let Some(intent) = &intent {
            intent
                .validate()
                .map_err(|error| AdapterError::state_conflict(error.to_string()))?;
            if &intent.package != package {
                return Err(AdapterError::state_conflict(
                    "trash intent package does not match its path",
                ));
            }
        }
        Ok(intent)
    }

    fn save_trash_intent(&mut self, intent: &TrashIntent) -> Result<(), AdapterError> {
        intent
            .validate()
            .map_err(|error| AdapterError::state_conflict(error.to_string()))?;
        write_json_atomic(&self.trash_intent_path(&intent.package), intent)
    }

    fn list_account_io_intents(&self) -> Result<Vec<AccountIoIntent>, AdapterError> {
        let mut intents = Vec::new();
        for entry in fs::read_dir(&self.packages_root).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            if !entry.file_type().map_err(io_error)?.is_dir() {
                continue;
            }
            // An unreadable intent stays on disk and keeps blocking its own package through
            // `load_account_io_intent`; it must not block the leases of other packages.
            let intent = package_directory_name(&entry)
                .and_then(|package| self.load_account_io_intent(&package));
            match intent {
                Ok(Some(intent)) => intents.push(intent),
                Ok(None) => {}
                Err(error) => eprintln!(
                    "op=list_account_io path={} step=skip_unreadable_intent error={error}",
                    entry.path().display()
                ),
            }
        }
        intents.sort_by(|left, right| left.package.cmp(&right.package));
        Ok(intents)
    }

    fn load_account_io_intent(
        &self,
        package: &PackageName,
    ) -> Result<Option<AccountIoIntent>, AdapterError> {
        let intent = read_optional_json::<AccountIoIntent>(&self.account_io_intent_path(package))?;
        if let Some(intent) = &intent {
            intent
                .validate()
                .map_err(|error| AdapterError::state_conflict(error.to_string()))?;
            if &intent.package != package {
                return Err(AdapterError::state_conflict(
                    "account I/O intent package does not match its path",
                ));
            }
        }
        Ok(intent)
    }

    fn save_account_io_intent(&mut self, intent: &AccountIoIntent) -> Result<(), AdapterError> {
        intent
            .validate()
            .map_err(|error| AdapterError::state_conflict(error.to_string()))?;
        write_json_atomic(&self.account_io_intent_path(&intent.package), intent)
    }

    fn clear_account_io_intent(&mut self, package: &PackageName) -> Result<(), AdapterError> {
        remove_file_and_sync_parent(&self.account_io_intent_path(package))
    }

    fn save_account_io_result(
        &mut self,
        package: &PackageName,
        result: &RestoreBatchResult,
    ) -> Result<(), AdapterError> {
        if &result.package != package {
            return Err(AdapterError::state_conflict(
                "account I/O result package does not match its path",
            ));
        }
        write_json_atomic(&self.account_io_result_path(package), result)
    }

    fn backup_before_v1_binding(
        &mut self,
        aggregate: &PackageAggregate,
        complete_pairs: &[SlotId],
    ) -> Result<(), AdapterError> {
        let aggregate_path = self.backup_path(aggregate.package())?;
        if !aggregate_path.is_file() {
            write_json_atomic(&aggregate_path, aggregate)?;
        }
        let manifest_path = self.backup_slot_manifest_path(aggregate.package())?;
        if !manifest_path.is_file() {
            let manifest = SlotPairBackup {
                ce: complete_pairs.to_vec(),
                de: complete_pairs.to_vec(),
            };
            write_json_atomic(&manifest_path, &manifest)?;
        }
        Ok(())
    }

    fn remove(&mut self, package: &PackageName) -> Result<(), AdapterError> {
        let package_root = self
            .aggregate_path(package)
            .parent()
            .ok_or_else(|| AdapterError::new("aggregate path has no parent"))?
            .to_path_buf();
        match fs::remove_dir_all(package_root) {
            Ok(()) => {
                File::open(&self.packages_root)
                    .and_then(|directory| directory.sync_all())
                    .map_err(io_error)?;
                Ok(())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(io_error(error)),
        }
    }
}

fn package_directory_name(entry: &fs::DirEntry) -> Result<PackageName, AdapterError> {
    let name = entry
        .file_name()
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| AdapterError::state_conflict("package directory is not UTF-8"))?;
    PackageName::new(name).map_err(|error| AdapterError::state_conflict(error.to_string()))
}

fn remove_file_and_sync_parent(path: &Path) -> Result<(), AdapterError> {
    match fs::remove_file(path) {
        Ok(()) => {
            let parent = path
                .parent()
                .ok_or_else(|| AdapterError::new("state path has no parent"))?;
            File::open(parent)
                .and_then(|directory| directory.sync_all())
                .map_err(io_error)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(error)),
    }
}
