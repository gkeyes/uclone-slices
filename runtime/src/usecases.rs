mod account_io;

use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read as _;

use thiserror::Error;

use crate::model::{
    AccountIoIntent, AccountIoToken, ArchiveAccountKind, ArchiveScope, ArchivedState, BindingState,
    Capabilities, DisplayName, ModelError, ObservedView, PackageAggregate, PackageBinding,
    PackageInspection, PackageName, PackageSnapshot, RebindIntent, RestoreItemResult,
    RestoreItemState, RestoreMapping, RestoreTarget, SeedMode, SigningIdentity, SlotId, TrashHold,
    TrashIntent,
};
#[cfg(test)]
use crate::model::{
    AccountIoPhase, AccountIoScope, ArchiveAccountId, ArchiveDomain, PackageEnabledState,
    RestorePath, RestorePolicy, TransferId,
};
use crate::ports::{AdapterError, AndroidOps, PackageStore, SlotStorage};

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum RuntimeError {
    #[error("invalid request")]
    InvalidRequest,
    #[error("package was not found")]
    NotFound,
    #[error("package state conflicts with the requested operation")]
    StateConflict,
    #[error("installed package identity does not match the protected registration")]
    IdentityMismatch,
    #[error("runtime operation failed")]
    OperationFailed,
    #[error("package account I/O is busy")]
    IoBusy,
    #[error("insufficient storage")]
    InsufficientStorage,
}

#[derive(Debug)]
pub struct Runtime<P, S, A> {
    packages: P,
    slots: S,
    android: A,
}

#[derive(Debug, Clone, Copy)]
enum UnenrollContext {
    Request,
    Recovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadyLoadContext {
    Interactive,
    Boot,
    Preparation,
}

impl ReadyLoadContext {
    const fn operation(self) -> &'static str {
        match self {
            Self::Interactive => "load",
            Self::Boot => "reconcile_boot",
            Self::Preparation => "prepare_default_account",
        }
    }
}

impl UnenrollContext {
    fn operation(self) -> &'static str {
        match self {
            Self::Request => "unenroll",
            Self::Recovery => "recover",
        }
    }

    fn map_adapter(self, package: &PackageName, step: &str, error: AdapterError) -> RuntimeError {
        log_adapter(self.operation(), package, step, &error);
        match self {
            Self::Request => adapter_error(error),
            Self::Recovery => RuntimeError::StateConflict,
        }
    }

    fn view_failure(self, package: &PackageName) -> RuntimeError {
        eprintln!(
            "op={} package={package} step=verify_unenroll_base error=view_is_not_base",
            self.operation()
        );
        match self {
            Self::Request => RuntimeError::OperationFailed,
            Self::Recovery => RuntimeError::StateConflict,
        }
    }
}

impl<P, S, A> Runtime<P, S, A>
where
    P: PackageStore,
    S: SlotStorage,
    A: AndroidOps,
{
    pub fn new(packages: P, slots: S, android: A) -> Self {
        Self {
            packages,
            slots,
            android,
        }
    }

    pub fn probe(&mut self) -> Result<Capabilities, RuntimeError> {
        self.android.probe().map_err(adapter_error)
    }

    pub fn list_packages(&mut self) -> Result<Vec<PackageSnapshot>, RuntimeError> {
        let names = self.packages.list().map_err(adapter_error)?;
        let inspections = self.android.inspect_many(&names);
        let mut snapshots = Vec::with_capacity(names.len());
        for (package, inspection) in inspections {
            let snapshot = inspection.map_err(adapter_error).and_then(|inspection| {
                self.package_snapshot_with_inspection(
                    &package,
                    inspection,
                    ReadyLoadContext::Interactive,
                )
            });
            match snapshot {
                Ok(snapshot) => snapshots.push(snapshot),
                Err(error) => {
                    eprintln!("op=list_packages package={package} step=load_package error={error}");
                    // One unreadable package is logged and left out, as in 0.2.7; it must not
                    // empty the whole list. Its own requests keep failing closed.
                    match self.packages.load(&package) {
                        Ok(Some(aggregate)) => match aggregate.unavailable_snapshot() {
                            Ok(snapshot) => snapshots.push(snapshot),
                            Err(unavailable) => eprintln!(
                                "op=list_packages package={package} step=unavailable_snapshot error={unavailable}"
                            ),
                        },
                        // Recovery may have completed an explicit unenrollment.
                        Ok(None) => {}
                        Err(unreadable) => eprintln!(
                            "op=list_packages package={package} step=load_aggregate error={unreadable}"
                        ),
                    }
                }
            }
        }
        Ok(snapshots)
    }

    pub fn get_package(&mut self, package: &PackageName) -> Result<PackageSnapshot, RuntimeError> {
        self.package_snapshot(package)
    }

    /// Recovers interrupted account I/O, then converges every package. A package that fails
    /// to converge is logged and skipped; it keeps failing closed on its own requests. A failed
    /// account-I/O recovery is reported as an error after the remaining packages are processed,
    /// so the caller does not mark this boot as reconciled and retries the recovery.
    pub fn reconcile_boot(&mut self) -> Result<(), RuntimeError> {
        let recovered = self.recover_account_io_intents();
        self.restamp_renumbered_apks()?;
        let names = self.packages.list().map_err(adapter_error)?;
        for package in names {
            if let Err(error) = self.package_snapshot_with_context(&package, ReadyLoadContext::Boot)
            {
                eprintln!(
                    "op=reconcile_boot package={package} step=reconcile_package error={error}"
                );
            }
        }
        self.purge_trash("reconcile_boot");
        recovered
    }

    pub fn enroll(
        &mut self,
        package: PackageName,
        signing: Option<SigningIdentity>,
    ) -> Result<PackageSnapshot, RuntimeError> {
        if package.as_str() == crate::layout::MANAGER_PACKAGE {
            return Err(RuntimeError::StateConflict);
        }
        self.ensure_no_account_io(&package)?;
        if let Some(signing) = &signing {
            signing.validate().map_err(model_error)?;
        }
        if self
            .packages
            .load(&package)
            .map_err(adapter_error)?
            .is_some()
        {
            return self.get_package(&package);
        }
        let inspection = self
            .android
            .inspect(&package)
            .map_err(|error| logged_adapter("enroll", &package, "inspect", error))?;
        let observed = self
            .android
            .observe_view(&package)
            .map_err(|error| logged_adapter("enroll", &package, "observe_base", error))?;
        if observed != ObservedView::Base {
            return Err(RuntimeError::StateConflict);
        }
        let aggregate = PackageAggregate::enrolled(package.clone(), inspection.identity);
        self.packages
            .save(&aggregate)
            .map_err(|error| logged_adapter("enroll", &package, "save", error))?;
        let binding_state = if let Some(signing) = signing {
            let binding = PackageBinding::v1(signing).map_err(model_error)?;
            self.packages
                .save_binding(&package, &binding)
                .map_err(|error| logged_adapter("enroll", &package, "save_binding", error))?;
            BindingState::Ready
        } else {
            BindingState::LegacyUnbound
        };
        aggregate
            .snapshot_with_binding(binding_state)
            .map_err(model_error)
    }

    pub fn rebind_package(
        &mut self,
        package: &PackageName,
        signing: SigningIdentity,
        trust_legacy: bool,
    ) -> Result<PackageSnapshot, RuntimeError> {
        self.ensure_no_account_io(package)?;
        signing.validate().map_err(model_error)?;
        let aggregate = self
            .packages
            .load(package)
            .map_err(adapter_error)?
            .ok_or(RuntimeError::NotFound)?;
        aggregate.validate().map_err(model_error)?;
        if !aggregate.is_ready() {
            return Err(RuntimeError::StateConflict);
        }
        let inspection = self
            .android
            .inspect(package)
            .map_err(|error| logged_adapter("rebind_package", package, "inspect", error))?;
        if aggregate.identity().uid() != inspection.identity.uid() {
            return Err(RuntimeError::IdentityMismatch);
        }

        let persisted_binding = self.packages.load_binding(package).map_err(adapter_error)?;
        let pending = self
            .packages
            .load_rebind_intent(package)
            .map_err(adapter_error)?;
        if let Some(intent) = pending {
            if intent.target_identity != inspection.identity
                || !signing.is_compatible_with(&intent.signing)
            {
                return Err(RuntimeError::IdentityMismatch);
            }
            return self.finish_rebind(aggregate, intent);
        }

        if aggregate.identity() == &inspection.identity {
            if let Some(binding) = persisted_binding {
                if !signing.is_compatible_with(binding.signing()) {
                    return Err(RuntimeError::IdentityMismatch);
                }
                self.validate_rebind_preconditions(&aggregate)?;
                return aggregate
                    .snapshot_with_binding(BindingState::Ready)
                    .map_err(model_error);
            }
            if trust_legacy {
                return Err(RuntimeError::InvalidRequest);
            }
            let complete_pairs = self.validate_rebind_preconditions(&aggregate)?;
            self.packages
                .backup_before_v1_binding(&aggregate, &complete_pairs)
                .map_err(|error| {
                    logged_adapter("rebind_package", package, "backup_legacy", error)
                })?;
            let binding = PackageBinding::v1(signing).map_err(model_error)?;
            self.packages
                .save_binding(package, &binding)
                .map_err(|error| {
                    logged_adapter("rebind_package", package, "save_legacy_binding", error)
                })?;
            return aggregate
                .snapshot_with_binding(BindingState::Ready)
                .map_err(model_error);
        }

        match persisted_binding {
            Some(binding) => {
                if trust_legacy {
                    return Err(RuntimeError::InvalidRequest);
                }
                if !signing.is_compatible_with(binding.signing()) {
                    return Err(RuntimeError::IdentityMismatch);
                }
            }
            None if !trust_legacy => return Err(RuntimeError::StateConflict),
            None => {}
        }

        let complete_pairs = self.validate_rebind_preconditions(&aggregate)?;

        self.packages
            .backup_before_v1_binding(&aggregate, &complete_pairs)
            .map_err(|error| logged_adapter("rebind_package", package, "backup", error))?;
        let intent = RebindIntent {
            package: package.clone(),
            previous_identity: aggregate.identity().clone(),
            target_identity: inspection.identity,
            signing,
            active_slot: aggregate.active_slot().clone(),
        };
        intent.validate().map_err(model_error)?;
        self.packages
            .save_rebind_intent(&intent)
            .map_err(|error| logged_adapter("rebind_package", package, "save_intent", error))?;
        self.finish_rebind(aggregate, intent)
    }

    pub fn unenroll(&mut self, package: &PackageName) -> Result<(), RuntimeError> {
        self.ensure_no_account_io(package)?;
        if self
            .packages
            .load(package)
            .map_err(adapter_error)?
            .is_none()
        {
            return Ok(());
        }
        let mut aggregate = self
            .packages
            .load(package)
            .map_err(adapter_error)?
            .ok_or(RuntimeError::NotFound)?;
        aggregate.validate().map_err(model_error)?;
        if !aggregate.is_unenrolling() {
            aggregate.begin_unenrollment().map_err(model_error)?;
            self.packages
                .save(&aggregate)
                .map_err(|error| logged_adapter("unenroll", package, "save_intent", error))?;
        }
        self.finish_unenrollment(package, UnenrollContext::Request)?;
        self.purge_trash("unenroll");
        Ok(())
    }

    /// Deletes expired trash entries. A failure only delays the deletion to the next purge,
    /// so it is logged and never fails the operation that triggered it.
    fn purge_trash(&mut self, operation: &str) {
        let names = match self.packages.list() {
            Ok(names) => names,
            Err(error) => {
                eprintln!("op={operation} step=purge_trash_list error={error}");
                return;
            }
        };
        // A trash intent exists only while its unenroll is in progress, and the entry it names
        // stays until that unenroll completes. Older entries of the same package still expire;
        // only a package whose intent cannot be read keeps all of its trash.
        let held: Vec<_> = names
            .into_iter()
            .filter_map(|package| match self.packages.load_trash_intent(&package) {
                Ok(intent) => intent.map(|intent| TrashHold::Entry {
                    package: intent.package,
                    name: intent.name,
                }),
                Err(error) => {
                    eprintln!(
                        "op={operation} package={package} step=purge_trash_intent error={error}"
                    );
                    Some(TrashHold::Package(package))
                }
            })
            .collect();
        if let Err(error) = self.slots.purge_trash(&held) {
            eprintln!("op={operation} step=purge_trash error={error}");
        }
    }

    pub fn create_slot(
        &mut self,
        package: &PackageName,
        display_name: DisplayName,
        seed: SeedMode,
    ) -> Result<PackageSnapshot, RuntimeError> {
        let (mut aggregate, inspection) = self.load_ready(package)?;
        let observed = self
            .android
            .observe_view(package)
            .map_err(|error| logged_adapter("create_slot", package, "observe_active", error))?;
        if !observed.matches(aggregate.active_slot())
            || (seed == SeedMode::CloneBase && observed != ObservedView::Base)
        {
            return Err(RuntimeError::StateConflict);
        }
        self.slots
            .ensure_materialize_capacity(package, seed)
            .map_err(|error| logged_adapter("create_slot", package, "check_capacity", error))?;

        let slot = aggregate.reserve_slot(display_name).map_err(model_error)?;
        let target = slot.id().clone();
        aggregate
            .begin_creation(&slot, inspection.was_running)
            .map_err(model_error)?;
        self.packages
            .save(&aggregate)
            .map_err(|error| logged_adapter("create_slot", package, "save_intent", error))?;

        if let Err(error) = self.slots.discard(package, &target) {
            log_adapter("create_slot", package, "discard_stale_target", &error);
            self.rollback_creation(&mut aggregate, &target, false)?;
            return Err(RuntimeError::OperationFailed);
        }
        if let Err(error) = self.android.force_stop(package) {
            log_adapter("create_slot", package, "force_stop", &error);
            self.rollback_creation(&mut aggregate, &target, inspection.was_running)?;
            return Err(RuntimeError::OperationFailed);
        }
        if let Err(error) = self.slots.materialize(package, &slot, seed) {
            log_adapter("create_slot", package, "materialize_pair", &error);
            self.rollback_creation(&mut aggregate, &target, inspection.was_running)?;
            return Err(RuntimeError::OperationFailed);
        }
        if let Err(error) = self.slots.require_complete_pair(package, &target) {
            log_adapter("create_slot", package, "verify_pair", &error);
            self.rollback_creation(&mut aggregate, &target, inspection.was_running)?;
            return Err(RuntimeError::OperationFailed);
        }

        aggregate.finish_creation(slot).map_err(model_error)?;
        self.packages
            .save(&aggregate)
            .map_err(|error| logged_adapter("create_slot", package, "save_commit", error))?;
        if inspection.was_running {
            self.android
                .launch_verified(package, aggregate.active_slot())
                .map_err(|error| logged_adapter("create_slot", package, "restore_launch", error))?;
        }
        aggregate.snapshot().map_err(model_error)
    }

    pub fn rename_slot(
        &mut self,
        package: &PackageName,
        target: &SlotId,
        display_name: DisplayName,
    ) -> Result<PackageSnapshot, RuntimeError> {
        self.ensure_no_account_io(package)?;
        let (mut aggregate, _inspection) = self.load_validated(package)?;
        aggregate
            .rename_slot(target, display_name)
            .map_err(model_error)?;
        self.packages
            .save(&aggregate)
            .map_err(|error| logged_adapter("rename_slot", package, "save", error))?;
        aggregate.snapshot().map_err(model_error)
    }

    pub fn delete_slot(
        &mut self,
        package: &PackageName,
        target: &SlotId,
    ) -> Result<PackageSnapshot, RuntimeError> {
        let (mut aggregate, _inspection) = self.load_ready(package)?;
        aggregate.begin_deletion(target).map_err(model_error)?;
        self.packages
            .save(&aggregate)
            .map_err(|error| logged_adapter("delete_slot", package, "save_intent", error))?;
        self.slots
            .discard(package, target)
            .map_err(|error| logged_adapter("delete_slot", package, "discard", error))?;
        aggregate.finish_deletion(target).map_err(model_error)?;
        self.packages
            .save(&aggregate)
            .map_err(|error| logged_adapter("delete_slot", package, "save_commit", error))?;
        aggregate.snapshot().map_err(model_error)
    }

    pub fn set_launch_after_reboot(
        &mut self,
        package: &PackageName,
        enabled: bool,
    ) -> Result<PackageSnapshot, RuntimeError> {
        let (mut aggregate, _inspection) = self.load_ready(package)?;
        aggregate
            .set_launch_after_reboot(enabled)
            .map_err(model_error)?;
        self.packages
            .save(&aggregate)
            .map_err(|error| logged_adapter("set_launch_after_reboot", package, "save", error))?;
        aggregate.snapshot().map_err(model_error)
    }

    pub fn set_default_slot(
        &mut self,
        package: &PackageName,
        slot: Option<SlotId>,
    ) -> Result<PackageSnapshot, RuntimeError> {
        let (mut aggregate, _inspection) = self.load_ready(package)?;
        aggregate.set_default_slot(slot).map_err(model_error)?;
        self.packages
            .save(&aggregate)
            .map_err(|error| logged_adapter("set_default_slot", package, "save", error))?;
        aggregate.snapshot().map_err(model_error)
    }

    /// Prepares the selected default without starting any App. The authenticated launch
    /// ticket owns the later foreground start; cancellation and rollback never relaunch it.
    pub fn prepare_default_account(
        &mut self,
        package: &PackageName,
        launch_permitted: impl FnMut() -> bool,
    ) -> Result<bool, RuntimeError> {
        let Some(aggregate) = self
            .packages
            .load(package)
            .map_err(|error| logged_adapter("prepare_default_account", package, "load", error))?
        else {
            return Ok(false);
        };
        aggregate.validate().map_err(model_error)?;
        let Some(target) = aggregate.default_slot().cloned() else {
            return Ok(false);
        };
        if aggregate.active_slot() == &target {
            return Ok(false);
        }
        let result = self.activate_slot_when(package, &target, launch_permitted, false)?;
        Ok(result.active_slot == target)
    }

    pub fn activate_slot(
        &mut self,
        package: &PackageName,
        target: &SlotId,
    ) -> Result<PackageSnapshot, RuntimeError> {
        self.activate_slot_when(package, target, || true, true)
    }

    fn activate_slot_when(
        &mut self,
        package: &PackageName,
        target: &SlotId,
        mut permitted: impl FnMut() -> bool,
        launch: bool,
    ) -> Result<PackageSnapshot, RuntimeError> {
        let context = if launch {
            ReadyLoadContext::Interactive
        } else {
            ReadyLoadContext::Preparation
        };
        let (mut aggregate, inspection) = self.load_ready_with_context(package, context)?;
        if !aggregate.has_slot(target) {
            return Err(RuntimeError::NotFound);
        }
        if !target.is_base() {
            self.slots
                .require_complete_pair(package, target)
                .map_err(|error| {
                    logged_conflict("activate_slot", package, "verify_target", error)
                })?;
        }
        let previous = aggregate.active_slot().clone();
        let observed = self
            .android
            .observe_view(package)
            .map_err(|error| logged_adapter("activate_slot", package, "observe_previous", error))?;
        if !observed.matches(&previous) {
            return Err(RuntimeError::StateConflict);
        }
        if !permitted() {
            return aggregate.snapshot().map_err(model_error);
        }
        if &previous == target {
            if launch {
                self.android
                    .launch_verified(package, target)
                    .map_err(|error| {
                        logged_adapter("activate_slot", package, "retry_launch", error)
                    })?;
            }
            return aggregate.snapshot().map_err(model_error);
        }

        aggregate.begin_activation(target).map_err(model_error)?;
        self.packages
            .save(&aggregate)
            .map_err(|error| logged_adapter("activate_slot", package, "save_intent", error))?;
        if !permitted() {
            // The user left while preflight or journal persistence was in flight.
            // Clear only the intent: the app and its paired view have not been touched.
            aggregate.abort_activation(&previous).map_err(model_error)?;
            self.packages.save(&aggregate).map_err(|error| {
                logged_adapter("activate_slot", package, "cancel_departure", error)
            })?;
            return aggregate.snapshot().map_err(model_error);
        }
        if let Err(error) = self.android.force_stop(package) {
            log_adapter("activate_slot", package, "force_stop", &error);
            self.restore_after_failed_stop(
                &mut aggregate,
                &previous,
                inspection.was_running && launch && permitted(),
            )?;
            return Err(RuntimeError::OperationFailed);
        }
        if let Err(error) = self.android.apply_view(package, target) {
            log_adapter("activate_slot", package, "apply_target", &error);
            self.rollback_activation(
                &mut aggregate,
                &previous,
                inspection.was_running && launch && permitted(),
            )?;
            return Err(RuntimeError::OperationFailed);
        }
        let observed = self
            .android
            .observe_view(package)
            .map_err(|error| logged_adapter("activate_slot", package, "verify_target", error));
        if !matches!(observed, Ok(view) if view.matches(target)) {
            self.rollback_activation(
                &mut aggregate,
                &previous,
                inspection.was_running && launch && permitted(),
            )?;
            return Err(RuntimeError::OperationFailed);
        }

        aggregate.finish_activation(target).map_err(model_error)?;
        self.packages
            .save(&aggregate)
            .map_err(|error| logged_adapter("activate_slot", package, "save_commit", error))?;
        if launch {
            self.android
                .launch_verified(package, target)
                .map_err(|error| {
                    logged_adapter("activate_slot", package, "launch_target", error)
                })?;
        }
        aggregate.snapshot().map_err(model_error)
    }

    #[cfg(test)]
    pub(crate) fn into_parts(self) -> (P, S, A) {
        (self.packages, self.slots, self.android)
    }

    fn load_ready(
        &mut self,
        package: &PackageName,
    ) -> Result<(PackageAggregate, PackageInspection), RuntimeError> {
        self.load_ready_with_context(package, ReadyLoadContext::Interactive)
    }

    fn load_ready_with_context(
        &mut self,
        package: &PackageName,
        context: ReadyLoadContext,
    ) -> Result<(PackageAggregate, PackageInspection), RuntimeError> {
        self.ensure_no_account_io(package)?;
        let (aggregate, inspection) = self.load_validated(package)?;
        self.finish_ready_load(aggregate, inspection, context)
    }

    fn finish_ready_load(
        &mut self,
        mut aggregate: PackageAggregate,
        inspection: PackageInspection,
        context: ReadyLoadContext,
    ) -> Result<(PackageAggregate, PackageInspection), RuntimeError> {
        let package = aggregate.package().clone();
        if aggregate.is_unenrolling() {
            self.finish_unenrollment(&package, UnenrollContext::Recovery)?;
            return Err(RuntimeError::NotFound);
        }
        let recovering_activation = aggregate.pending_activation().is_some();
        self.recover(&mut aggregate, context)?;
        if recovering_activation {
            return Err(RuntimeError::StateConflict);
        }
        self.converge_ready_view(&package, &aggregate, context)?;
        Ok((aggregate, inspection))
    }

    fn package_snapshot(&mut self, package: &PackageName) -> Result<PackageSnapshot, RuntimeError> {
        self.package_snapshot_with_context(package, ReadyLoadContext::Interactive)
    }

    /// Runs at daemon start, as soon as launches can be served, and again in boot convergence
    /// for a package whose interrupted operation was recovered in between.
    pub fn restamp_renumbered_apks(&mut self) -> Result<(), RuntimeError> {
        for package in self.packages.list().map_err(adapter_error)? {
            if let Err(error) = self.restamp_renumbered_apk(&package) {
                eprintln!("op=restamp_apk package={package} error={error}");
            }
        }
        Ok(())
    }

    /// A reboot can renumber /data. The APK at the same path with the same inode is the same
    /// file, so its stamp is refreshed here without a signer, before any process starts. Without
    /// this, background starts (services, pushes, jobs) stay refused until the App is opened.
    fn restamp_renumbered_apk(&mut self, package: &PackageName) -> Result<(), RuntimeError> {
        let Some(mut aggregate) = self.packages.load(package).map_err(adapter_error)? else {
            return Ok(());
        };
        if !aggregate.is_ready()
            || self.ensure_no_account_io(package).is_err()
            || self
                .packages
                .load_rebind_intent(package)
                .map_err(adapter_error)?
                .is_some()
        {
            return Ok(());
        }
        let inspection = self
            .android
            .inspect(package)
            .map_err(|error| logged_adapter("restamp_apk", package, "inspect", error))?;
        if !aggregate
            .identity()
            .only_device_differs(&inspection.identity)
        {
            return Ok(());
        }
        aggregate
            .rebind_identity(inspection.identity)
            .map_err(model_error)?;
        self.packages
            .save(&aggregate)
            .map_err(|error| logged_adapter("restamp_apk", package, "save", error))
    }

    fn package_snapshot_with_context(
        &mut self,
        package: &PackageName,
        context: ReadyLoadContext,
    ) -> Result<PackageSnapshot, RuntimeError> {
        let inspection = self
            .android
            .inspect(package)
            .map_err(|error| logged_adapter("load", package, "inspect", error))?;
        self.package_snapshot_with_inspection(package, inspection, context)
    }

    fn package_snapshot_with_inspection(
        &mut self,
        package: &PackageName,
        inspection: PackageInspection,
        context: ReadyLoadContext,
    ) -> Result<PackageSnapshot, RuntimeError> {
        let aggregate = self
            .packages
            .load(package)
            .map_err(adapter_error)?
            .ok_or(RuntimeError::NotFound)?;
        aggregate.validate().map_err(model_error)?;
        let binding = self.packages.load_binding(package).map_err(adapter_error)?;
        let intent = self
            .packages
            .load_rebind_intent(package)
            .map_err(adapter_error)?;
        if intent.is_some() || aggregate.identity() != &inspection.identity {
            let state =
                if binding.is_some() || aggregate.identity().uid() != inspection.identity.uid() {
                    BindingState::RebindRequired
                } else {
                    BindingState::LegacyConfirmationRequired
                };
            return aggregate.snapshot_with_binding(state).map_err(model_error);
        }
        let state = if binding.is_some() {
            BindingState::Ready
        } else {
            BindingState::LegacyUnbound
        };
        if self
            .packages
            .load_account_io_intent(package)
            .map_err(adapter_error)?
            .is_some()
        {
            return aggregate.snapshot_with_binding(state).map_err(model_error);
        }
        let (aggregate, _inspection) = self.finish_ready_load(aggregate, inspection, context)?;
        aggregate.snapshot_with_binding(state).map_err(model_error)
    }

    fn validate_rebind_preconditions(
        &mut self,
        aggregate: &PackageAggregate,
    ) -> Result<Vec<SlotId>, RuntimeError> {
        if !aggregate.is_ready() {
            return Err(RuntimeError::StateConflict);
        }
        let package = aggregate.package();
        let complete_pairs = aggregate
            .snapshot()
            .map_err(model_error)?
            .slots
            .into_iter()
            .filter_map(|slot| (!slot.id.is_base()).then_some(slot.id))
            .collect::<Vec<_>>();
        for slot in &complete_pairs {
            self.slots
                .require_complete_pair(package, slot)
                .map_err(|error| {
                    logged_conflict("rebind_package", package, "verify_slot_pair", error)
                })?;
        }
        let observed = self
            .android
            .observe_view(package)
            .map_err(|error| logged_conflict("rebind_package", package, "observe_view", error))?;
        if observed != ObservedView::Base && !observed.matches(aggregate.active_slot()) {
            return Err(RuntimeError::StateConflict);
        }
        Ok(complete_pairs)
    }

    fn finish_rebind(
        &mut self,
        mut aggregate: PackageAggregate,
        intent: RebindIntent,
    ) -> Result<PackageSnapshot, RuntimeError> {
        let package = &intent.package;
        self.android
            .force_stop(package)
            .map_err(|error| logged_adapter("rebind_package", package, "force_stop", error))?;
        let base = SlotId::base();
        self.android
            .apply_view(package, &base)
            .map_err(|error| logged_adapter("rebind_package", package, "apply_base", error))?;
        let base_view = self
            .android
            .observe_view(package)
            .map_err(|error| logged_adapter("rebind_package", package, "verify_base", error))?;
        if base_view != ObservedView::Base {
            return Err(RuntimeError::OperationFailed);
        }
        if aggregate.identity() != &intent.target_identity {
            aggregate
                .rebind_identity(intent.target_identity.clone())
                .map_err(model_error)?;
            self.packages.save(&aggregate).map_err(|error| {
                logged_adapter("rebind_package", package, "save_identity", error)
            })?;
        }
        let binding = PackageBinding::v1(intent.signing).map_err(model_error)?;
        self.packages
            .save_binding(package, &binding)
            .map_err(|error| logged_adapter("rebind_package", package, "save_binding", error))?;
        if !intent.active_slot.is_base() {
            self.slots
                .require_complete_pair(package, &intent.active_slot)
                .map_err(|error| {
                    logged_conflict("rebind_package", package, "verify_active_pair", error)
                })?;
            self.android
                .apply_view(package, &intent.active_slot)
                .map_err(|error| {
                    logged_adapter("rebind_package", package, "restore_active", error)
                })?;
            let restored = self.android.observe_view(package).map_err(|error| {
                logged_adapter("rebind_package", package, "verify_active", error)
            })?;
            if !restored.matches(&intent.active_slot) {
                return Err(RuntimeError::OperationFailed);
            }
        }
        self.packages
            .clear_rebind_intent(package)
            .map_err(|error| logged_adapter("rebind_package", package, "clear_intent", error))?;
        aggregate
            .snapshot_with_binding(BindingState::Ready)
            .map_err(model_error)
    }

    fn load_validated(
        &mut self,
        package: &PackageName,
    ) -> Result<(PackageAggregate, PackageInspection), RuntimeError> {
        let aggregate = self
            .packages
            .load(package)
            .map_err(adapter_error)?
            .ok_or(RuntimeError::NotFound)?;
        aggregate.validate().map_err(|error| {
            eprintln!("op=load package={package} step=validate_persisted error={error}");
            RuntimeError::StateConflict
        })?;
        let inspection = self
            .android
            .inspect(package)
            .map_err(|error| logged_adapter("load", package, "inspect", error))?;
        if aggregate.identity() != &inspection.identity {
            eprintln!(
                "op=load package={package} step=verify_identity error=package_identity_changed"
            );
            return Err(RuntimeError::StateConflict);
        }
        Ok((aggregate, inspection))
    }

    fn converge_ready_view(
        &mut self,
        package: &PackageName,
        aggregate: &PackageAggregate,
        context: ReadyLoadContext,
    ) -> Result<(), RuntimeError> {
        let operation = context.operation();
        let observed = self
            .android
            .observe_view(package)
            .map_err(|error| logged_adapter(operation, package, "observe_ready", error))?;
        if !aggregate.is_ready() {
            return Err(RuntimeError::StateConflict);
        }
        if !observed.matches(aggregate.active_slot()) {
            if observed != ObservedView::Base || aggregate.active_slot().is_base() {
                return Err(RuntimeError::StateConflict);
            }
            self.slots
                .require_complete_pair(package, aggregate.active_slot())
                .map_err(|error| logged_conflict(operation, package, "verify_ready_slot", error))?;
            self.android.force_stop(package).map_err(|error| {
                logged_conflict(operation, package, "stop_for_ready_restore", error)
            })?;
            self.android
                .apply_view(package, aggregate.active_slot())
                .map_err(|error| {
                    logged_conflict(operation, package, "apply_ready_restore", error)
                })?;
            let restored = self.android.observe_view(package).map_err(|error| {
                logged_conflict(operation, package, "verify_ready_restore", error)
            })?;
            if !restored.matches(aggregate.active_slot()) {
                eprintln!(
                    "op={operation} package={package} step=verify_ready_restore error=view_not_restored"
                );
                return Err(RuntimeError::StateConflict);
            }
            if context == ReadyLoadContext::Boot && aggregate.launch_after_reboot() {
                self.android
                    .launch_verified(package, aggregate.active_slot())
                    .map_err(|error| {
                        logged_conflict(operation, package, "launch_ready_restore", error)
                    })?;
            }
        }
        Ok(())
    }

    fn recover(
        &mut self,
        aggregate: &mut PackageAggregate,
        context: ReadyLoadContext,
    ) -> Result<(), RuntimeError> {
        if let Some(target) = aggregate.pending_deletion().cloned() {
            let package = aggregate.package().clone();
            let observed = self
                .android
                .observe_view(&package)
                .map_err(|error| logged_conflict("recover", &package, "observe_deleting", error))?;
            if observed == ObservedView::Inconsistent || observed.matches(&target) {
                return Err(RuntimeError::StateConflict);
            }
            self.slots
                .discard(&package, &target)
                .map_err(|error| logged_conflict("recover", &package, "discard_deleting", error))?;
            aggregate.finish_deletion(&target).map_err(model_error)?;
            self.packages
                .save(aggregate)
                .map_err(|error| logged_conflict("recover", &package, "save_deleting", error))?;
        }

        if let Some((target, restore_running)) = aggregate
            .pending_creation()
            .map(|(target, restore)| (target.clone(), restore))
        {
            let package = aggregate.package().clone();
            self.slots
                .discard(&package, &target)
                .map_err(|error| logged_conflict("recover", &package, "discard_creating", error))?;
            let observed = self
                .android
                .observe_view(&package)
                .map_err(|error| logged_conflict("recover", &package, "observe_creating", error))?;
            if !observed.matches(aggregate.active_slot()) {
                return Err(RuntimeError::StateConflict);
            }
            aggregate.abort_creation(&target).map_err(model_error)?;
            self.packages
                .save(aggregate)
                .map_err(|error| logged_conflict("recover", &package, "save_creating", error))?;
            if restore_running && context == ReadyLoadContext::Interactive {
                self.android
                    .launch_verified(&package, aggregate.active_slot())
                    .map_err(|error| {
                        logged_conflict("recover", &package, "restore_creating", error)
                    })?;
            }
        }

        if let Some((previous, target)) = aggregate
            .pending_activation()
            .map(|(previous, target)| (previous.clone(), target.clone()))
        {
            let package = aggregate.package().clone();
            let observed = self.android.observe_view(&package).map_err(|error| {
                logged_conflict("recover", &package, "observe_activating", error)
            })?;
            if observed.matches(&target) {
                aggregate.finish_activation(&target).map_err(model_error)?;
            } else {
                if !observed.matches(&previous) {
                    self.android.force_stop(&package).map_err(|error| {
                        logged_conflict("recover", &package, "force_stop_rollback", error)
                    })?;
                    self.android
                        .apply_view(&package, &previous)
                        .map_err(|error| {
                            logged_conflict("recover", &package, "apply_previous", error)
                        })?;
                    let rolled_back = self.android.observe_view(&package).map_err(|error| {
                        logged_conflict("recover", &package, "verify_previous", error)
                    })?;
                    if !rolled_back.matches(&previous) {
                        return Err(RuntimeError::StateConflict);
                    }
                }
                aggregate.abort_activation(&previous).map_err(model_error)?;
            }
            self.packages
                .save(aggregate)
                .map_err(|error| logged_conflict("recover", &package, "save_activating", error))?;
            if context == ReadyLoadContext::Interactive {
                self.android
                    .launch_verified(&package, aggregate.active_slot())
                    .map_err(|error| {
                        logged_conflict("recover", &package, "launch_committed", error)
                    })?;
            }
        }

        Ok(())
    }

    fn finish_unenrollment(
        &mut self,
        package: &PackageName,
        context: UnenrollContext,
    ) -> Result<(), RuntimeError> {
        self.android
            .force_stop(package)
            .map_err(|error| context.map_adapter(package, "force_stop_unenroll", error))?;
        let base = SlotId::base();
        self.android
            .apply_view(package, &base)
            .map_err(|error| context.map_adapter(package, "apply_unenroll_base", error))?;
        let observed = self
            .android
            .observe_view(package)
            .map_err(|error| context.map_adapter(package, "verify_unenroll_base", error))?;
        if observed != ObservedView::Base {
            return Err(context.view_failure(package));
        }
        let (ce, de) = self
            .slots
            .stage_package_trash(package)
            .map_err(|error| context.map_adapter(package, "stage_unenroll_trash", error))?;
        let intent = match self
            .packages
            .load_trash_intent(package)
            .map_err(|error| context.map_adapter(package, "load_unenroll_trash", error))?
        {
            Some(intent) => intent,
            None => {
                let name = self
                    .slots
                    .reserve_trash_name(package)
                    .map_err(|error| context.map_adapter(package, "name_unenroll_trash", error))?;
                let intent = TrashIntent {
                    package: package.clone(),
                    name,
                    ce,
                    de,
                };
                self.packages
                    .save_trash_intent(&intent)
                    .map_err(|error| context.map_adapter(package, "save_unenroll_trash", error))?;
                intent
            }
        };
        self.slots
            .finalize_package_trash(&intent)
            .map_err(|error| context.map_adapter(package, "finalize_unenroll_trash", error))?;
        self.packages
            .remove(package)
            .map_err(|error| context.map_adapter(package, "remove_unenroll_state", error))
    }

    fn rollback_creation(
        &mut self,
        aggregate: &mut PackageAggregate,
        target: &SlotId,
        restore_running: bool,
    ) -> Result<(), RuntimeError> {
        let package = aggregate.package().clone();
        self.slots
            .discard(&package, target)
            .map_err(|error| logged_adapter("create_slot", &package, "rollback_discard", error))?;
        aggregate.abort_creation(target).map_err(model_error)?;
        self.packages
            .save(aggregate)
            .map_err(|error| logged_adapter("create_slot", &package, "rollback_save", error))?;
        if restore_running {
            self.android
                .launch_verified(&package, aggregate.active_slot())
                .map_err(|error| {
                    logged_adapter("create_slot", &package, "rollback_launch", error)
                })?;
        }
        Ok(())
    }

    fn rollback_activation(
        &mut self,
        aggregate: &mut PackageAggregate,
        previous: &SlotId,
        restore_running: bool,
    ) -> Result<(), RuntimeError> {
        let package = aggregate.package().clone();
        if let Err(error) = self.android.apply_view(&package, previous) {
            log_adapter("activate_slot", &package, "rollback_apply", &error);
            return Err(RuntimeError::OperationFailed);
        }
        let observed = self
            .android
            .observe_view(&package)
            .map_err(|error| logged_adapter("activate_slot", &package, "rollback_verify", error))?;
        if !observed.matches(previous) {
            return Err(RuntimeError::OperationFailed);
        }
        aggregate.abort_activation(previous).map_err(model_error)?;
        self.packages
            .save(aggregate)
            .map_err(|error| logged_adapter("activate_slot", &package, "rollback_save", error))?;
        if restore_running {
            self.android
                .launch_verified(&package, previous)
                .map_err(|error| {
                    logged_adapter("activate_slot", &package, "rollback_launch", error)
                })?;
        }
        Ok(())
    }

    fn restore_after_failed_stop(
        &mut self,
        aggregate: &mut PackageAggregate,
        previous: &SlotId,
        restore_running: bool,
    ) -> Result<(), RuntimeError> {
        let package = aggregate.package().clone();
        let observed = self.android.observe_view(&package).map_err(|error| {
            logged_adapter("activate_slot", &package, "failed_stop_observe", error)
        })?;
        if !observed.matches(previous) {
            return Err(RuntimeError::OperationFailed);
        }
        aggregate.abort_activation(previous).map_err(model_error)?;
        self.packages.save(aggregate).map_err(|error| {
            logged_adapter("activate_slot", &package, "failed_stop_save", error)
        })?;
        if restore_running {
            self.android
                .launch_verified(&package, previous)
                .map_err(|error| {
                    logged_adapter("activate_slot", &package, "failed_stop_launch", error)
                })?;
        }
        Ok(())
    }
}

fn generate_account_io_token() -> Result<AccountIoToken, RuntimeError> {
    let mut bytes = [0_u8; 16];
    File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut bytes))
        .map_err(|error| {
            eprintln!("op=account_io step=generate_token error={error}");
            RuntimeError::OperationFailed
        })?;
    Ok(AccountIoToken::from_bytes(bytes))
}

fn validate_restore_mapping_rules(
    mappings: &[RestoreMapping],
    archived_state: &ArchivedState,
) -> Result<(), RuntimeError> {
    let source_ids = mappings
        .iter()
        .map(|mapping| &mapping.archive_account_id)
        .collect::<BTreeSet<_>>();
    if source_ids.len() != mappings.len() {
        return Err(RuntimeError::InvalidRequest);
    }
    if mappings
        .iter()
        .any(|mapping| mapping.restore_policy.validate().is_err())
    {
        return Err(RuntimeError::InvalidRequest);
    }
    let existing_targets = mappings
        .iter()
        .filter_map(|mapping| match &mapping.target {
            RestoreTarget::Existing { slot } => Some(slot),
            RestoreTarget::New => None,
        })
        .collect::<BTreeSet<_>>();
    let existing_count = mappings
        .iter()
        .filter(|mapping| matches!(mapping.target, RestoreTarget::Existing { .. }))
        .count();
    if existing_targets.len() != existing_count {
        return Err(RuntimeError::InvalidRequest);
    }
    if let Some(active) = &archived_state.active_account_id
        && !source_ids.contains(active)
    {
        return Err(RuntimeError::InvalidRequest);
    }
    if mappings.iter().any(|mapping| match &mapping.target {
        RestoreTarget::Existing { slot } => {
            (mapping.archive_kind == ArchiveAccountKind::Base) != slot.is_base()
        }
        RestoreTarget::New => mapping.archive_kind == ArchiveAccountKind::Base,
    }) {
        return Err(RuntimeError::InvalidRequest);
    }
    match archived_state.scope {
        ArchiveScope::Account => {
            if mappings.len() != 1 {
                return Err(RuntimeError::InvalidRequest);
            }
        }
        ArchiveScope::AllAccounts => {
            let base_mappings = mappings
                .iter()
                .filter(|mapping| mapping.archive_kind == ArchiveAccountKind::Base)
                .count();
            if base_mappings != 1 {
                return Err(RuntimeError::InvalidRequest);
            }
        }
    }
    Ok(())
}

fn add_skipped_restore_results(intent: &mut AccountIoIntent) {
    let completed = intent
        .completed
        .iter()
        .map(|result| result.archive_account_id.clone())
        .collect::<BTreeSet<_>>();
    for mapping in &intent.mappings {
        if !completed.contains(&mapping.archive_account_id) {
            intent.completed.push(RestoreItemResult {
                archive_account_id: mapping.archive_account_id.clone(),
                target_slot: Some(mapping.target_slot.clone()),
                state: RestoreItemState::Skipped,
            });
        }
    }
}

fn model_error(error: ModelError) -> RuntimeError {
    match error {
        ModelError::InvalidPackage
        | ModelError::InvalidSlot
        | ModelError::InvalidDisplayName
        | ModelError::InvalidSigningIdentity => RuntimeError::InvalidRequest,
        ModelError::SlotNotFound => RuntimeError::NotFound,
        ModelError::InvalidState | ModelError::StateConflict => RuntimeError::StateConflict,
    }
}

fn adapter_error(error: AdapterError) -> RuntimeError {
    if error.is_insufficient_storage() {
        RuntimeError::InsufficientStorage
    } else if error.is_state_conflict() {
        RuntimeError::StateConflict
    } else {
        RuntimeError::OperationFailed
    }
}

fn logged_adapter(
    operation: &str,
    package: &PackageName,
    step: &str,
    error: AdapterError,
) -> RuntimeError {
    log_adapter(operation, package, step, &error);
    adapter_error(error)
}

fn logged_conflict(
    operation: &str,
    package: &PackageName,
    step: &str,
    error: AdapterError,
) -> RuntimeError {
    log_adapter(operation, package, step, &error);
    RuntimeError::StateConflict
}

fn log_adapter(operation: &str, package: &PackageName, step: &str, error: &AdapterError) {
    eprintln!("op={operation} package={package} step={step} error={error}");
}

#[cfg(test)]
mod tests;
