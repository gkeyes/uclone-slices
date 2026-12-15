use crate::model::{
    AccountIoIntent, AccountIoKind, AccountIoLease, AccountIoPhase, AccountIoScope,
    AccountIoSource, AccountIoStatus, AccountIoToken, ArchiveAccountId, ArchivedState,
    BASE_ACCOUNT_NAME, DisplayName, PackageAggregate, PackageEnabledState, PackageName,
    ResolvedRestoreMapping, RestoreBatchResult, RestoreItemResult, RestoreItemState,
    RestoreMapping, RestoreTarget, SlotId, TransferId,
};
use crate::ports::{AndroidOps, PackageStore, SlotStorage};

use super::{
    Runtime, RuntimeError, adapter_error, add_skipped_restore_results, generate_account_io_token,
    log_adapter, logged_adapter, logged_conflict, model_error, validate_restore_mapping_rules,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Relaunch {
    NotFailed,
    Failed,
}

impl<P, S, A> Runtime<P, S, A>
where
    P: PackageStore,
    S: SlotStorage,
    A: AndroidOps,
{
    pub fn begin_backup_io(
        &mut self,
        package: &PackageName,
        scope: AccountIoScope,
    ) -> Result<AccountIoLease, RuntimeError> {
        self.ensure_no_account_io(package)?;
        let (aggregate, inspection) = self.load_ready(package)?;
        let snapshot = aggregate.snapshot().map_err(model_error)?;
        let requested_slots = match &scope {
            AccountIoScope::Account { slot } => {
                if !aggregate.has_slot(slot) {
                    return Err(RuntimeError::NotFound);
                }
                vec![slot.clone()]
            }
            AccountIoScope::AllAccounts => {
                snapshot.slots.iter().map(|slot| slot.id.clone()).collect()
            }
        };
        for slot in &requested_slots {
            if !slot.is_base() {
                self.slots
                    .require_complete_pair(package, slot)
                    .map_err(|error| {
                        logged_conflict("begin_backup_io", package, "verify_slot_pair", error)
                    })?;
            }
        }
        let maintenance_active = matches!(scope, AccountIoScope::AllAccounts)
            || requested_slots
                .iter()
                .any(|slot| slot.is_base() || slot == aggregate.active_slot());
        let previous_enabled_state = if maintenance_active {
            Some(self.android.read_enabled_state(package).map_err(|error| {
                logged_adapter("begin_backup_io", package, "read_enabled_state", error)
            })?)
        } else {
            None
        };
        let token = generate_account_io_token()?;
        let mut intent = AccountIoIntent {
            schema_version: 2,
            io_token: token.clone(),
            package: package.clone(),
            kind: AccountIoKind::Backup,
            scope: Some(scope),
            transfer_id: None,
            mappings: Vec::new(),
            archived_state: None,
            previous_active_slot: aggregate.active_slot().clone(),
            previous_launch_after_reboot: aggregate.launch_after_reboot(),
            previous_was_running: inspection.was_running,
            previous_enabled_state,
            maintenance_active,
            phase: AccountIoPhase::Preparing,
            completed: Vec::new(),
        };
        self.packages
            .save_account_io_intent(&intent)
            .map_err(|error| logged_adapter("begin_backup_io", package, "save_intent", error))?;

        if maintenance_active {
            if let Err(error) = self
                .android
                .block_launch(package)
                .map_err(|error| logged_adapter("begin_backup_io", package, "block_launch", error))
            {
                return Err(self.abandon_backup_lease(&intent, false, error));
            }
            if let Err(error) = self.apply_view_verified(package, &SlotId::base()) {
                return Err(self.abandon_backup_lease(&intent, true, error));
            }
        }

        let sources = (|| {
            let mut sources = Vec::with_capacity(requested_slots.len());
            for slot in requested_slots {
                let (ce_path, de_path) =
                    self.slots.account_paths(package, &slot).map_err(|error| {
                        logged_adapter("begin_backup_io", package, "resolve_source", error)
                    })?;
                let name = if slot.is_base() {
                    BASE_ACCOUNT_NAME.to_owned()
                } else {
                    snapshot
                        .slots
                        .iter()
                        .find(|candidate| candidate.id == slot)
                        .map(|candidate| candidate.name.clone())
                        .ok_or(RuntimeError::StateConflict)?
                };
                sources.push(AccountIoSource {
                    archive_account_id: ArchiveAccountId::new(slot.as_str().to_owned())
                        .map_err(model_error)?,
                    slot,
                    name,
                    ce_path,
                    de_path,
                });
            }
            Ok::<_, RuntimeError>(sources)
        })();
        let sources = match sources {
            Ok(sources) => sources,
            Err(error) => return Err(self.abandon_backup_lease(&intent, true, error)),
        };
        intent.phase = AccountIoPhase::Ready;
        if let Err(error) = self.packages.save_account_io_intent(&intent) {
            let error = logged_adapter("begin_backup_io", package, "save_ready", error);
            return Err(self.abandon_backup_lease(&intent, true, error));
        }
        Ok(AccountIoLease {
            io_token: token,
            package: package.clone(),
            kind: AccountIoKind::Backup,
            sources,
            staging: Vec::new(),
        })
    }

    pub fn finish_backup_io(&mut self, token: &AccountIoToken) -> Result<(), RuntimeError> {
        let intent = self.account_io_intent_by_token(token)?;
        if intent.kind != AccountIoKind::Backup {
            return Err(RuntimeError::StateConflict);
        }
        self.finish_backup_intent(&intent, false)
    }

    pub fn begin_restore_io(
        &mut self,
        package: &PackageName,
        transfer_id: TransferId,
        mappings: Vec<RestoreMapping>,
        archived_state: ArchivedState,
    ) -> Result<AccountIoLease, RuntimeError> {
        self.ensure_no_account_io(package)?;
        if mappings.is_empty() || mappings.len() > 256 {
            return Err(RuntimeError::InvalidRequest);
        }
        let (mut aggregate, inspection) = self.load_ready(package)?;
        let snapshot = aggregate.snapshot().map_err(model_error)?;
        validate_restore_mapping_rules(&mappings, &archived_state)?;
        let mut resolved = Vec::with_capacity(mappings.len());
        let mut aggregate_changed = false;
        for mapping in mappings {
            let (target_slot, create_slot, previous_name) = match &mapping.target {
                RestoreTarget::Existing { slot } => {
                    if !aggregate.has_slot(slot) {
                        return Err(RuntimeError::NotFound);
                    }
                    let previous_name = snapshot
                        .slots
                        .iter()
                        .find(|candidate| &candidate.id == slot)
                        .and_then(|candidate| {
                            (!slot.is_base())
                                .then(|| DisplayName::new(candidate.name.clone()).ok())
                                .flatten()
                        });
                    (slot.clone(), false, previous_name)
                }
                RestoreTarget::New => {
                    let target = aggregate
                        .reserve_restored_slot(mapping.name.clone())
                        .map_err(model_error)?;
                    aggregate_changed = true;
                    (target, true, None)
                }
            };
            resolved.push(ResolvedRestoreMapping {
                archive_account_id: mapping.archive_account_id,
                archive_kind: mapping.archive_kind,
                name: mapping.name,
                previous_name,
                target_slot,
                create_slot,
                restore_policy: mapping.restore_policy,
            });
        }
        let token = generate_account_io_token()?;
        let intent = AccountIoIntent {
            schema_version: 2,
            io_token: token.clone(),
            package: package.clone(),
            kind: AccountIoKind::Restore,
            scope: None,
            transfer_id: Some(transfer_id.clone()),
            mappings: resolved,
            archived_state: Some(archived_state),
            previous_active_slot: aggregate.active_slot().clone(),
            previous_launch_after_reboot: aggregate.launch_after_reboot(),
            previous_was_running: inspection.was_running,
            previous_enabled_state: None,
            maintenance_active: false,
            phase: AccountIoPhase::Ready,
            completed: Vec::new(),
        };
        self.packages
            .save_account_io_intent(&intent)
            .map_err(|error| logged_adapter("begin_restore_io", package, "save_intent", error))?;
        let account_ids = intent
            .mappings
            .iter()
            .map(|mapping| mapping.archive_account_id.clone())
            .collect::<Vec<_>>();
        let staging =
            match self
                .slots
                .prepare_restore_staging(package, &token, &transfer_id, &account_ids)
            {
                Ok(staging) => staging,
                Err(error) => {
                    let error =
                        logged_adapter("begin_restore_io", package, "prepare_staging", error);
                    return Err(self.abandon_restore_lease(package, &token, error));
                }
            };
        if aggregate_changed && let Err(error) = self.packages.save(&aggregate) {
            let error = logged_adapter("begin_restore_io", package, "reserve_target_slots", error);
            return Err(self.abandon_restore_lease(package, &token, error));
        }
        Ok(AccountIoLease {
            io_token: token,
            package: package.clone(),
            kind: AccountIoKind::Restore,
            sources: Vec::new(),
            staging,
        })
    }

    pub fn commit_restore_account(
        &mut self,
        token: &AccountIoToken,
        archive_account_id: &ArchiveAccountId,
    ) -> Result<RestoreItemResult, RuntimeError> {
        let mut intent = self.account_io_intent_by_token(token)?;
        if intent.kind != AccountIoKind::Restore {
            return Err(RuntimeError::StateConflict);
        }
        if let Some(result) = intent
            .completed
            .iter()
            .find(|result| &result.archive_account_id == archive_account_id)
        {
            return Ok(result.clone());
        }
        let mapping = intent
            .mappings
            .iter()
            .find(|mapping| &mapping.archive_account_id == archive_account_id)
            .cloned()
            .ok_or(RuntimeError::NotFound)?;
        let package = intent.package.clone();
        let transfer_id = intent
            .transfer_id
            .clone()
            .ok_or(RuntimeError::StateConflict)?;
        self.slots
            .validate_staged_account(
                &package,
                token,
                &transfer_id,
                archive_account_id,
                &mapping.restore_policy,
            )
            .map_err(|error| {
                logged_adapter(
                    "commit_restore_account",
                    &package,
                    "validate_staging",
                    error,
                )
            })?;
        let capacity_checked = !mapping.target_slot.is_base()
            || (!intent.maintenance_active && intent.previous_active_slot.is_base());
        if capacity_checked {
            self.slots
                .ensure_restore_capacity(
                    &package,
                    token,
                    &transfer_id,
                    archive_account_id,
                    &mapping.target_slot,
                    &mapping.restore_policy,
                )
                .map_err(|error| {
                    logged_adapter("commit_restore_account", &package, "check_capacity", error)
                })?;
        }
        if !intent.maintenance_active {
            let enabled = self.android.read_enabled_state(&package).map_err(|error| {
                logged_adapter(
                    "commit_restore_account",
                    &package,
                    "read_enabled_state",
                    error,
                )
            })?;
            intent.previous_enabled_state = Some(enabled);
            intent.maintenance_active = true;
            intent.phase = AccountIoPhase::Replacing {
                archive_account_id: archive_account_id.clone(),
                target_slot: mapping.target_slot.clone(),
            };
            self.packages
                .save_account_io_intent(&intent)
                .map_err(|error| {
                    logged_adapter(
                        "commit_restore_account",
                        &package,
                        "save_maintenance_intent",
                        error,
                    )
                })?;
            self.android.block_launch(&package).map_err(|error| {
                logged_adapter("commit_restore_account", &package, "block_launch", error)
            })?;
            self.stop_and_apply_view(&package, &SlotId::base())?;
            self.slots
                .prepare_maintenance(&package, token)
                .map_err(|error| {
                    logged_adapter(
                        "commit_restore_account",
                        &package,
                        "prepare_maintenance",
                        error,
                    )
                })?;
            self.android
                .apply_maintenance_view(&package, token)
                .map_err(|error| {
                    logged_adapter(
                        "commit_restore_account",
                        &package,
                        "apply_maintenance",
                        error,
                    )
                })?;
        } else {
            intent.phase = AccountIoPhase::Replacing {
                archive_account_id: archive_account_id.clone(),
                target_slot: mapping.target_slot.clone(),
            };
            self.packages
                .save_account_io_intent(&intent)
                .map_err(|error| {
                    logged_adapter(
                        "commit_restore_account",
                        &package,
                        "save_replace_intent",
                        error,
                    )
                })?;
        }

        if mapping.target_slot.is_base() {
            self.stop_and_apply_view(&package, &SlotId::base())?;
            if !capacity_checked {
                self.slots
                    .ensure_restore_capacity(
                        &package,
                        token,
                        &transfer_id,
                        archive_account_id,
                        &mapping.target_slot,
                        &mapping.restore_policy,
                    )
                    .map_err(|error| {
                        logged_adapter("commit_restore_account", &package, "check_capacity", error)
                    })?;
            }
        }

        if let Err(error) = self.slots.replace_account(
            &package,
            token,
            &transfer_id,
            archive_account_id,
            &mapping.target_slot,
            &mapping.restore_policy,
        ) {
            if error.is_insufficient_storage() {
                return Err(logged_adapter(
                    "commit_restore_account",
                    &package,
                    "replace_pair",
                    error,
                ));
            }
            log_adapter("commit_restore_account", &package, "replace_pair", &error);
            if let Err(rollback) = self.slots.rollback_account(
                &package,
                token,
                &mapping.target_slot,
                &mapping.restore_policy,
            ) {
                return Err(logged_conflict(
                    "commit_restore_account",
                    &package,
                    "rollback_pair",
                    rollback,
                ));
            }
            return self.record_restore_failure(intent, mapping);
        }

        let original = self
            .packages
            .load(&package)
            .map_err(adapter_error)?
            .ok_or(RuntimeError::NotFound)?;
        let mut aggregate = original.clone();
        let metadata_result = if mapping.create_slot {
            aggregate.install_restored_slot(&mapping.target_slot, mapping.name.clone())
        } else if mapping.target_slot.is_base() {
            Ok(())
        } else {
            aggregate.rename_slot(&mapping.target_slot, mapping.name.clone())
        };
        let metadata_failed = match metadata_result {
            Ok(()) => match self.packages.save(&aggregate) {
                Ok(()) => false,
                Err(error) => {
                    log_adapter("commit_restore_account", &package, "save_metadata", &error);
                    self.restore_original_metadata(&package, &original)?;
                    true
                }
            },
            Err(error) => {
                eprintln!(
                    "op=commit_restore_account package={package} step=apply_metadata error={error}"
                );
                true
            }
        };
        if metadata_failed {
            self.slots
                .rollback_account(
                    &package,
                    token,
                    &mapping.target_slot,
                    &mapping.restore_policy,
                )
                .map_err(|error| {
                    logged_conflict(
                        "commit_restore_account",
                        &package,
                        "rollback_after_metadata",
                        error,
                    )
                })?;
            return self.record_restore_failure(intent, mapping);
        }

        let result = RestoreItemResult {
            archive_account_id: archive_account_id.clone(),
            target_slot: Some(mapping.target_slot.clone()),
            state: RestoreItemState::Restored,
        };
        intent.completed.push(result.clone());
        intent.phase = AccountIoPhase::Ready;
        if let Err(error) = self.packages.save_account_io_intent(&intent) {
            log_adapter("commit_restore_account", &package, "save_success", &error);
            self.restore_original_metadata(&package, &original)?;
            self.slots
                .rollback_account(
                    &package,
                    token,
                    &mapping.target_slot,
                    &mapping.restore_policy,
                )
                .map_err(|rollback| {
                    logged_conflict(
                        "commit_restore_account",
                        &package,
                        "rollback_after_intent",
                        rollback,
                    )
                })?;
            return Err(adapter_error(error));
        }
        self.slots
            .finalize_account(&package, token, &mapping.target_slot)
            .map_err(|error| {
                logged_conflict(
                    "commit_restore_account",
                    &package,
                    "finalize_old_pair",
                    error,
                )
            })?;
        Ok(result)
    }

    pub fn finish_restore_io(
        &mut self,
        token: &AccountIoToken,
    ) -> Result<RestoreBatchResult, RuntimeError> {
        let mut intent = self.account_io_intent_by_token(token)?;
        if intent.kind != AccountIoKind::Restore {
            return Err(RuntimeError::StateConflict);
        }
        let package = intent.package.clone();
        add_skipped_restore_results(&mut intent);
        intent.phase = AccountIoPhase::Finalizing;
        self.packages
            .save_account_io_intent(&intent)
            .map_err(|error| {
                logged_adapter("finish_restore_io", &package, "save_finalizing", error)
            })?;
        self.finalize_restore_intent(intent)
    }

    pub fn abort_account_io(&mut self, token: &AccountIoToken) -> Result<(), RuntimeError> {
        let intent = self.account_io_intent_by_token(token)?;
        match intent.kind {
            AccountIoKind::Backup => self.finish_backup_intent(&intent, true),
            AccountIoKind::Restore => {
                self.abort_restore_intent(intent, true)?;
                Ok(())
            }
        }
    }

    pub fn list_account_io_status(&self) -> Result<Vec<AccountIoStatus>, RuntimeError> {
        self.packages
            .list_account_io_intents()
            .map(|intents| intents.into_iter().map(|intent| intent.status()).collect())
            .map_err(adapter_error)
    }

    pub(super) fn ensure_no_account_io(&self, package: &PackageName) -> Result<(), RuntimeError> {
        if self
            .packages
            .load_account_io_intent(package)
            .map_err(adapter_error)?
            .is_some()
        {
            Err(RuntimeError::IoBusy)
        } else {
            Ok(())
        }
    }

    fn account_io_intent_by_token(
        &self,
        token: &AccountIoToken,
    ) -> Result<AccountIoIntent, RuntimeError> {
        self.packages
            .list_account_io_intents()
            .map_err(adapter_error)?
            .into_iter()
            .find(|intent| &intent.io_token == token)
            .ok_or(RuntimeError::NotFound)
    }

    pub(super) fn stop_and_apply_view(
        &mut self,
        package: &PackageName,
        target: &SlotId,
    ) -> Result<(), RuntimeError> {
        self.android
            .force_stop(package)
            .map_err(|error| logged_adapter("account_io", package, "force_stop", error))?;
        self.apply_view_verified(package, target)
    }

    fn apply_view_verified(
        &mut self,
        package: &PackageName,
        target: &SlotId,
    ) -> Result<(), RuntimeError> {
        self.android
            .apply_view(package, target)
            .map_err(|error| logged_adapter("account_io", package, "apply_view", error))?;
        let observed = self
            .android
            .observe_view(package)
            .map_err(|error| logged_adapter("account_io", package, "verify_view", error))?;
        if !observed.matches(target) {
            return Err(RuntimeError::StateConflict);
        }
        Ok(())
    }

    fn finish_backup_intent(
        &mut self,
        intent: &AccountIoIntent,
        relaunch: bool,
    ) -> Result<(), RuntimeError> {
        match self.release_backup_lease(intent, "finish_backup_io", relaunch, true)? {
            Relaunch::Failed => Err(RuntimeError::OperationFailed),
            Relaunch::NotFailed => Ok(()),
        }
    }

    /// Releases a backup lease: restores the previous view and enabled state, removes
    /// staging and intent, then optionally launches. Launching requires a committed,
    /// lease-free account. Cleanup failures keep the intent and the App stopped; a later
    /// launch failure is reported separately after the lease has already been released.
    fn release_backup_lease(
        &mut self,
        intent: &AccountIoIntent,
        operation: &str,
        relaunch: bool,
        view_changed: bool,
    ) -> Result<Relaunch, RuntimeError> {
        let package = &intent.package;
        let mut relaunched = Relaunch::NotFailed;
        if intent.maintenance_active {
            if view_changed {
                self.stop_and_apply_view(package, &intent.previous_active_slot)?;
            }
            if let Some(enabled) = intent.previous_enabled_state {
                self.android
                    .restore_enabled_state(package, enabled)
                    .map_err(|error| {
                        logged_conflict(operation, package, "restore_enabled_state", error)
                    })?;
            }
        }
        self.slots
            .cleanup_account_io(package, &intent.io_token)
            .map_err(|error| logged_conflict(operation, package, "cleanup", error))?;
        self.packages
            .clear_account_io_intent(package)
            .map_err(|error| logged_conflict(operation, package, "clear_intent", error))?;
        if intent.maintenance_active
            && relaunch
            && intent.previous_was_running
            && intent
                .previous_enabled_state
                .is_none_or(PackageEnabledState::allows_launch)
            && let Err(error) = self
                .android
                .launch_verified(package, &intent.previous_active_slot)
        {
            log_adapter(operation, package, "restore_launch", &error);
            relaunched = Relaunch::Failed;
        }
        Ok(relaunched)
    }

    /// Undoes a backup lease whose setup failed with `error`. When the undo itself fails the
    /// intent stays persisted for abort or boot recovery, and the caller sees a conflict.
    fn abandon_backup_lease(
        &mut self,
        intent: &AccountIoIntent,
        view_changed: bool,
        error: RuntimeError,
    ) -> RuntimeError {
        match self.release_backup_lease(intent, "begin_backup_io", true, view_changed) {
            Ok(_relaunched) => error,
            Err(recovery) => {
                eprintln!(
                    "op=begin_backup_io package={} step=release_lease error={recovery} cause={error}",
                    intent.package
                );
                RuntimeError::StateConflict
            }
        }
    }

    /// Undoes a restore lease whose setup failed with `error`. Staging is removed before the
    /// intent, so a failed cleanup keeps the intent for abort or boot recovery to retry.
    fn abandon_restore_lease(
        &mut self,
        package: &PackageName,
        token: &AccountIoToken,
        error: RuntimeError,
    ) -> RuntimeError {
        if let Err(cleanup) = self.slots.cleanup_account_io(package, token) {
            log_adapter("begin_restore_io", package, "cleanup_staging", &cleanup);
            return RuntimeError::StateConflict;
        }
        if let Err(clear) = self.packages.clear_account_io_intent(package) {
            log_adapter("begin_restore_io", package, "clear_intent", &clear);
            return RuntimeError::StateConflict;
        }
        error
    }

    /// Puts back the aggregate saved before a restore commit. On failure the persisted
    /// `Replacing` intent still describes the pair and metadata, so abort or boot recovery
    /// rolls both back; the caller must not record the item as settled.
    fn restore_original_metadata(
        &mut self,
        package: &PackageName,
        original: &PackageAggregate,
    ) -> Result<(), RuntimeError> {
        self.packages.save(original).map_err(|error| {
            logged_conflict("commit_restore_account", package, "restore_metadata", error)
        })
    }

    fn record_restore_failure(
        &mut self,
        mut intent: AccountIoIntent,
        mapping: ResolvedRestoreMapping,
    ) -> Result<RestoreItemResult, RuntimeError> {
        let result = RestoreItemResult {
            archive_account_id: mapping.archive_account_id,
            target_slot: Some(mapping.target_slot),
            state: RestoreItemState::Failed,
        };
        intent.completed.push(result.clone());
        intent.phase = AccountIoPhase::Ready;
        self.packages
            .save_account_io_intent(&intent)
            .map_err(|error| {
                logged_conflict(
                    "commit_restore_account",
                    &intent.package,
                    "save_failure",
                    error,
                )
            })?;
        Ok(result)
    }

    fn rollback_restore_metadata(
        &mut self,
        intent: &AccountIoIntent,
        mapping: &ResolvedRestoreMapping,
    ) -> Result<(), RuntimeError> {
        let Some(mut aggregate) = self.packages.load(&intent.package).map_err(adapter_error)?
        else {
            return Err(RuntimeError::NotFound);
        };
        if mapping.create_slot {
            if aggregate.has_slot(&mapping.target_slot) {
                aggregate
                    .remove_restored_slot(&mapping.target_slot)
                    .map_err(model_error)?;
            }
        } else if !mapping.target_slot.is_base()
            && let Some(previous_name) = &mapping.previous_name
        {
            aggregate
                .rename_slot(&mapping.target_slot, previous_name.clone())
                .map_err(model_error)?;
        }
        self.packages.save(&aggregate).map_err(|error| {
            logged_conflict(
                "account_io_recovery",
                &intent.package,
                "rollback_metadata",
                error,
            )
        })
    }

    fn finalize_restore_intent(
        &mut self,
        intent: AccountIoIntent,
    ) -> Result<RestoreBatchResult, RuntimeError> {
        let package = intent.package.clone();
        let archived_state = intent
            .archived_state
            .clone()
            .ok_or(RuntimeError::StateConflict)?;
        let restored_active = archived_state
            .active_account_id
            .as_ref()
            .and_then(|active| {
                let restored = intent.completed.iter().any(|result| {
                    &result.archive_account_id == active
                        && result.state == RestoreItemState::Restored
                });
                restored.then(|| {
                    intent
                        .mappings
                        .iter()
                        .find(|mapping| &mapping.archive_account_id == active)
                        .map(|mapping| mapping.target_slot.clone())
                })?
            });
        let (target, launch_after_reboot) = if let Some(target) = restored_active {
            (target, archived_state.launch_after_reboot)
        } else {
            (
                intent.previous_active_slot.clone(),
                intent.previous_launch_after_reboot,
            )
        };

        self.stop_and_apply_view(&package, &target)?;
        let mut aggregate = self
            .packages
            .load(&package)
            .map_err(adapter_error)?
            .ok_or(RuntimeError::NotFound)?;
        aggregate
            .set_restored_active_slot(&target)
            .map_err(model_error)?;
        aggregate
            .set_launch_after_reboot(launch_after_reboot)
            .map_err(model_error)?;
        self.packages.save(&aggregate).map_err(|error| {
            logged_conflict("finish_restore_io", &package, "save_active", error)
        })?;

        if let Some(enabled) = intent.previous_enabled_state {
            self.android
                .restore_enabled_state(&package, enabled)
                .map_err(|error| {
                    logged_conflict(
                        "finish_restore_io",
                        &package,
                        "restore_enabled_state",
                        error,
                    )
                })?;
        }
        let result = RestoreBatchResult {
            package: package.clone(),
            items: intent.completed.clone(),
            active_slot: target,
            launch_after_reboot,
            app_started: false,
        };
        self.packages
            .save_account_io_result(&package, &result)
            .map_err(|error| {
                logged_conflict("finish_restore_io", &package, "save_result", error)
            })?;
        self.slots
            .cleanup_account_io(&package, &intent.io_token)
            .map_err(|error| logged_conflict("finish_restore_io", &package, "cleanup", error))?;
        self.packages
            .clear_account_io_intent(&package)
            .map_err(|error| {
                logged_conflict("finish_restore_io", &package, "clear_intent", error)
            })?;
        Ok(result)
    }

    fn abort_restore_intent(
        &mut self,
        mut intent: AccountIoIntent,
        relaunch: bool,
    ) -> Result<RestoreBatchResult, RuntimeError> {
        if intent.phase == AccountIoPhase::Finalizing {
            return self.finalize_restore_intent(intent);
        }
        let package = intent.package.clone();
        if let AccountIoPhase::Replacing {
            archive_account_id,
            target_slot,
        } = &intent.phase
        {
            let already_committed = intent.completed.iter().any(|result| {
                &result.archive_account_id == archive_account_id
                    && result.state == RestoreItemState::Restored
            });
            if !already_committed {
                let mapping = intent
                    .mappings
                    .iter()
                    .find(|mapping| &mapping.archive_account_id == archive_account_id)
                    .cloned()
                    .ok_or(RuntimeError::StateConflict)?;
                if target_slot.is_base() && intent.maintenance_active {
                    self.stop_and_apply_view(&package, &SlotId::base())?;
                }
                self.slots
                    .rollback_account(
                        &package,
                        &intent.io_token,
                        target_slot,
                        &mapping.restore_policy,
                    )
                    .map_err(|error| {
                        logged_conflict("abort_account_io", &package, "rollback_pair", error)
                    })?;
                self.rollback_restore_metadata(&intent, &mapping)?;
            }
        }
        add_skipped_restore_results(&mut intent);
        intent.phase = AccountIoPhase::Interrupted;
        self.packages
            .save_account_io_intent(&intent)
            .map_err(|error| {
                logged_conflict("abort_account_io", &package, "save_interrupted", error)
            })?;

        if intent.maintenance_active {
            self.stop_and_apply_view(&package, &intent.previous_active_slot)?;
        }
        let mut aggregate = self
            .packages
            .load(&package)
            .map_err(adapter_error)?
            .ok_or(RuntimeError::NotFound)?;
        aggregate
            .set_restored_active_slot(&intent.previous_active_slot)
            .map_err(model_error)?;
        aggregate
            .set_launch_after_reboot(intent.previous_launch_after_reboot)
            .map_err(model_error)?;
        self.packages.save(&aggregate).map_err(|error| {
            logged_conflict("abort_account_io", &package, "save_previous", error)
        })?;
        if let Some(enabled) = intent.previous_enabled_state {
            self.android
                .restore_enabled_state(&package, enabled)
                .map_err(|error| {
                    logged_conflict("abort_account_io", &package, "restore_enabled_state", error)
                })?;
        }
        let mut result = RestoreBatchResult {
            package: package.clone(),
            items: intent.completed.clone(),
            active_slot: intent.previous_active_slot.clone(),
            launch_after_reboot: intent.previous_launch_after_reboot,
            app_started: false,
        };
        self.packages
            .save_account_io_result(&package, &result)
            .map_err(|error| logged_conflict("abort_account_io", &package, "save_result", error))?;
        self.slots
            .cleanup_account_io(&package, &intent.io_token)
            .map_err(|error| logged_conflict("abort_account_io", &package, "cleanup", error))?;
        self.packages
            .clear_account_io_intent(&package)
            .map_err(|error| {
                logged_conflict("abort_account_io", &package, "clear_intent", error)
            })?;
        if relaunch
            && intent.maintenance_active
            && intent.previous_was_running
            && intent
                .previous_enabled_state
                .is_none_or(PackageEnabledState::allows_launch)
        {
            match self
                .android
                .launch_verified(&package, &intent.previous_active_slot)
            {
                Ok(()) => result.app_started = true,
                Err(error) => {
                    log_adapter("abort_account_io", &package, "restore_launch", &error);
                }
            }
        }
        if result.app_started {
            self.packages
                .save_account_io_result(&package, &result)
                .map_err(|error| {
                    logged_adapter("abort_account_io", &package, "save_launch_result", error)
                })?;
        }
        Ok(result)
    }

    pub(super) fn recover_account_io_intents(&mut self) -> Result<(), RuntimeError> {
        let intents = self
            .packages
            .list_account_io_intents()
            .map_err(adapter_error)?;
        let mut outcome = Ok(());
        for intent in intents {
            let package = intent.package.clone();
            let recovery = match intent.kind {
                AccountIoKind::Backup => self.finish_backup_intent(&intent, false),
                AccountIoKind::Restore => {
                    self.abort_restore_intent(intent, false).map(|_result| ())
                }
            };
            if let Err(error) = recovery {
                eprintln!(
                    "op=reconcile_boot package={package} step=recover_account_io error={error}"
                );
                outcome = Err(RuntimeError::StateConflict);
            }
        }
        outcome
    }
}
