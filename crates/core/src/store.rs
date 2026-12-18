use crate::{
    Descriptor, Error, OperationError, Options, PermissionResult, PhotoAccessLevel, Platform,
    metadata::default_options_for, model::unique_usage_keys,
};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{HashMap, HashSet};

/// Maximum number of entries accepted by a store batch.
pub const MAX_PERMISSIONS: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ValueEntry {
    pub permission: Descriptor,
    pub result: PermissionResult,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub values: Vec<ValueEntry>,
}

#[derive(Debug, Clone)]
pub struct Update {
    pub permission: Descriptor,
    pub token: u64,
    pub result: PermissionResult,
}

impl<'de> Deserialize<'de> for Update {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fields {
            permission: Descriptor,
            token: u64,
            result: PermissionResult,
        }

        let Fields {
            permission,
            token,
            result,
        } = crate::model::object(deserializer)?;
        Ok(Self {
            permission,
            token,
            result,
        })
    }
}

impl Update {
    fn validate(&self) -> Result<(), Error> {
        self.permission.validate()?;
        self.result.validate()?;
        if self.token == 0 {
            return Err(Error::InvalidToken);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ApplyOutcome {
    pub changed: bool,
    /// Number of current, tracked updates accepted, including unchanged results.
    pub accepted: usize,
}

/// Typed store work. Explicit requests take priority over passive refresh admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkKind {
    Refresh,
    Request,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefreshAdmission {
    pub index: usize,
    pub token: u64,
}

/// A changed result associated with its position in the current tracking order.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ResultChange<'a> {
    pub index: usize,
    pub result: &'a PermissionResult,
}

/// Admission for an SDK operation whose result may belong to a separate scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ScopedAdmission {
    Untracked,
    InvalidOptions,
    Isolated,
    Suppressed,
    Stored { token: u64 },
}

impl ScopedAdmission {
    fn runs_provider(self) -> bool {
        matches!(self, Self::Isolated | Self::Stored { .. })
    }
}

/// A canonical tracked scope with the resolved platform options for native work.
pub struct ScopedWork<'a> {
    pub permission: &'a Descriptor,
    pub options: Options,
}

impl<'de> Deserialize<'de> for WorkKind {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        match String::deserialize(decoder)?.as_str() {
            "refresh" => Ok(Self::Refresh),
            "request" => Ok(Self::Request),
            other => Err(serde::de::Error::unknown_variant(
                other,
                &["refresh", "request"],
            )),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Reservation {
    token: u64,
    kind: Option<WorkKind>,
}

#[derive(Debug)]
struct Entry {
    value: ValueEntry,
    reservation: Option<Reservation>,
}

impl Entry {
    fn request_pending(&self) -> bool {
        self.reservation.and_then(|work| work.kind) == Some(WorkKind::Request)
    }

    fn has_token(&self, token: u64) -> bool {
        self.reservation.is_some_and(|work| work.token == token)
    }

    fn finish(&mut self, matches: impl FnOnce(u64) -> bool) -> bool {
        if self.reservation.is_some_and(|work| matches(work.token)) {
            self.reservation = None;
            true
        } else {
            false
        }
    }
}

fn matches_metadata(first: &Descriptor, second: &Descriptor) -> bool {
    match (&first.custom, &second.custom) {
        (Some(first), Some(second)) => {
            first.capability == second.capability
                && (first.usage_description_keys == second.usage_description_keys
                    || unique_usage_keys(&first.usage_description_keys)
                        .eq(unique_usage_keys(&second.usage_description_keys)))
        }
        (None, None) => true,
        _ => false,
    }
}

/// Only Automation carries a target. Keep its exact targets separate from permission IDs.
#[derive(Debug, Default)]
struct Indices {
    ids: HashMap<String, usize>,
    targets: HashMap<String, usize>,
}

impl Indices {
    fn get(&self, permission: &Descriptor) -> Option<usize> {
        match &permission.target_application {
            Some(target) => self.targets.get(target),
            None => self.ids.get(&permission.id),
        }
        .copied()
    }

    fn insert(&mut self, permission: &Descriptor, index: usize) {
        match &permission.target_application {
            Some(target) => self.targets.insert(target.clone(), index),
            None => self.ids.insert(permission.id.clone(), index),
        };
    }
}

/// Deterministic owned state; synchronization and native scheduling belong outside core.
#[derive(Debug, Default)]
pub struct Store {
    entries: Vec<Entry>,
    indices: Indices,
    last_token: u64,
}
impl Store {
    pub fn new() -> Self {
        Self::default()
    }

    /// Atomically replace tracking, deduplicating in first-occurrence order.
    /// Retained entries keep results/work tokens; removed entries cannot revive on re-add.
    pub fn track(&mut self, permissions: &[Descriptor]) -> Result<Snapshot, Error> {
        let (permissions, indices) = self.unique_permissions(permissions)?;
        // Retained entries leave an empty slot until the entire replacement is validated.
        let mut entries: Vec<_> = permissions
            .into_iter()
            .map(|permission| {
                self.indices.get(permission).is_none().then(|| Entry {
                    value: ValueEntry {
                        permission: permission.canonicalized(),
                        result: PermissionResult::unknown(),
                    },
                    reservation: None,
                })
            })
            .collect();
        for entry in std::mem::take(&mut self.entries) {
            if let Some(index) = indices.get(&entry.value.permission) {
                entries[index] = Some(entry);
            }
        }
        self.entries = entries
            .into_iter()
            .map(|entry| entry.expect("tracked entry"))
            .collect();
        self.indices = indices;
        Ok(self.snapshot())
    }

    /// Validate an ordered set while comparing each duplicate to its first descriptor.
    fn unique_permissions<'a>(
        &self,
        permissions: &'a [Descriptor],
    ) -> Result<(Vec<&'a Descriptor>, Indices), Error> {
        if permissions.len() > MAX_PERMISSIONS {
            return Err(Error::LimitExceeded);
        }
        let mut unique = Vec::new();
        let mut indices = Indices::default();
        for permission in permissions {
            permission.validate()?;
            if let Some(index) = indices.get(permission) {
                if !matches_metadata(unique[index], permission) {
                    return Err(Error::InconsistentMetadata);
                }
            } else {
                self.validated_index(permission)?;
                indices.insert(permission, unique.len());
                unique.push(permission);
            }
        }
        Ok((unique, indices))
    }

    fn index(&self, permission: &Descriptor) -> Result<Option<usize>, Error> {
        permission.validate()?;
        self.validated_index(permission)
    }

    fn validated_index(&self, permission: &Descriptor) -> Result<Option<usize>, Error> {
        match self.indices.get(permission) {
            Some(index) if !matches_metadata(&self.entries[index].value.permission, permission) => {
                Err(Error::InconsistentMetadata)
            }
            index => Ok(index),
        }
    }

    pub fn get(&self, permission: &Descriptor) -> Result<Option<PermissionResult>, Error> {
        Ok(self.result(permission)?.cloned())
    }

    fn result(&self, permission: &Descriptor) -> Result<Option<&PermissionResult>, Error> {
        Ok(self
            .index(permission)?
            .map(|i| &self.entries[i].value.result))
    }

    /// Begins manually ordered work, superseding prior work and typed request priority.
    /// Tokens remain reusable by apply until superseded or explicitly finished.
    pub fn begin(&mut self, permission: &Descriptor) -> Result<Option<u64>, Error> {
        let Some(index) = self.index(permission)? else {
            return Ok(None);
        };
        self.reserve(index, None).map(Some)
    }

    /// Admits typed work without invoking a provider. A current typed request suppresses
    /// refreshes for its permission; a new request always supersedes previous work.
    /// None denotes an untracked permission or a suppressed refresh. Descriptor and
    /// tracked metadata validation still occur before suppression.
    pub fn admit(&mut self, permission: &Descriptor, kind: WorkKind) -> Result<Option<u64>, Error> {
        let Some(index) = self.index(permission)? else {
            return Ok(None);
        };
        self.admit_tracked(index, kind)
    }

    /// Rejects mismatched options before reserving work. Add-only Photos operations
    /// observe a separate scope and never replace a read/write reservation or result.
    pub fn admit_scoped(
        &mut self,
        permission: &Descriptor,
        options: &Options,
        kind: WorkKind,
        cancelled: bool,
    ) -> Result<ScopedAdmission, Error> {
        self.admit_scoped_with_permission(permission, options, kind, cancelled)
            .map(|(admission, _)| admission)
    }

    /// Includes the canonical tracked descriptor when the provider may run.
    pub fn admit_scoped_with_permission(
        &mut self,
        permission: &Descriptor,
        options: &Options,
        kind: WorkKind,
        cancelled: bool,
    ) -> Result<(ScopedAdmission, Option<&Descriptor>), Error> {
        let Some(index) = self.index(permission)? else {
            return Ok((ScopedAdmission::Untracked, None));
        };
        let admission = self.admit_tracked_scope(index, options, kind, cancelled)?;
        let permission = admission
            .runs_provider()
            .then_some(&self.entries[index].value.permission);
        Ok((admission, permission))
    }

    /// Resolves platform defaults and includes the canonical tracked descriptor
    /// alongside the options when the provider may run.
    pub fn admit_scoped_default_with_permission(
        &mut self,
        permission: &Descriptor,
        platform: Platform,
        kind: WorkKind,
        cancelled: bool,
    ) -> Result<(ScopedAdmission, Option<ScopedWork<'_>>), Error> {
        let descriptor = permission.validate()?;
        let Some(index) = self.validated_index(permission)? else {
            return Ok((ScopedAdmission::Untracked, None));
        };
        let options = default_options_for(&descriptor, platform);
        let admission = self.admit_tracked_scope(index, &options, kind, cancelled)?;
        let work = admission.runs_provider().then_some(ScopedWork {
            permission: &self.entries[index].value.permission,
            options,
        });
        Ok((admission, work))
    }

    fn admit_tracked_scope(
        &mut self,
        index: usize,
        options: &Options,
        kind: WorkKind,
        cancelled: bool,
    ) -> Result<ScopedAdmission, Error> {
        match options.validate_for_validated(&self.entries[index].value.permission) {
            Err(Error::InvalidOptions) => return Ok(ScopedAdmission::InvalidOptions),
            result => result?,
        }
        if matches!(
            options,
            Options::Photos {
                photo_access_level: PhotoAccessLevel::AddOnly
            }
        ) {
            return Ok(ScopedAdmission::Isolated);
        }
        if cancelled {
            return Ok(ScopedAdmission::Suppressed);
        }
        Ok(match self.admit_tracked(index, kind)? {
            Some(token) => ScopedAdmission::Stored { token },
            None => ScopedAdmission::Suppressed,
        })
    }

    fn admit_tracked(&mut self, index: usize, kind: WorkKind) -> Result<Option<u64>, Error> {
        if kind == WorkKind::Refresh && self.entries[index].request_pending() {
            return Ok(None);
        }
        self.reserve(index, Some(kind)).map(Some)
    }

    /// Admits refreshes in tracking order, leaving scopes with pending requests untouched.
    /// Token exhaustion leaves every scope unchanged.
    pub fn admit_all_refreshes(&mut self) -> Result<Vec<RefreshAdmission>, Error> {
        let count = self
            .entries
            .iter()
            .filter(|entry| !entry.request_pending())
            .count();
        self.last_token
            .checked_add(count as u64)
            .ok_or(Error::TokenExhausted)?;
        let mut admissions = Vec::with_capacity(count);
        for index in 0..self.entries.len() {
            if self.entries[index].request_pending() {
                continue;
            }
            let token = self.reserve(index, Some(WorkKind::Refresh))?;
            admissions.push(RefreshAdmission { index, token });
        }
        Ok(admissions)
    }

    /// Captures the canonical descriptors alongside their reservations for native providers.
    pub fn admit_all_refreshes_with_permissions(
        &mut self,
    ) -> Result<Vec<(u64, Descriptor)>, Error> {
        Ok(self
            .admit_all_refreshes()?
            .into_iter()
            .map(|admission| {
                (
                    admission.token,
                    self.entries[admission.index].value.permission.clone(),
                )
            })
            .collect())
    }

    fn reserve(&mut self, index: usize, kind: Option<WorkKind>) -> Result<u64, Error> {
        // One sequence across every reservation prevents removal/re-add ABA races.
        let token = self
            .last_token
            .checked_add(1)
            .ok_or(Error::TokenExhausted)?;
        self.entries[index].reservation = Some(Reservation { token, kind });
        self.last_token = token;
        Ok(token)
    }

    /// Retires matching current work without changing its result or reviving older work.
    /// Cleanup needs no descriptor and a stale nonzero token is a harmless no-op.
    pub fn finish(&mut self, token: u64) -> Result<bool, Error> {
        if token == 0 {
            return Err(Error::InvalidToken);
        }
        Ok(self
            .entries
            .iter_mut()
            .any(|entry| entry.finish(|current| current == token)))
    }

    /// Retires matching current work in one pass. Stale or repeated tokens are harmless;
    /// a zero token or oversized batch changes no reservations.
    pub fn finish_many(&mut self, tokens: &[u64]) -> Result<usize, Error> {
        match tokens {
            [] => return Ok(0),
            [token] => return self.finish(*token).map(usize::from),
            _ => {}
        }
        if tokens.len() > MAX_PERMISSIONS {
            return Err(Error::LimitExceeded);
        }
        let tokens: HashSet<_> = tokens.iter().copied().collect();
        if tokens.contains(&0) {
            return Err(Error::InvalidToken);
        }
        Ok(self
            .entries
            .iter_mut()
            .map(|entry| usize::from(entry.finish(|current| tokens.contains(&current))))
            .sum())
    }

    /// Retire the caller's reservations and optionally publish their observations.
    /// Results correspond to tokens by position. A missing result retires the
    /// reservation without writing. An absent batch abandons every reservation.
    /// A wrong result count also retires the batch and publishes nothing. An invalid
    /// token list changes nothing. Tokens must have been issued by this store.
    pub fn complete_reservations(
        &mut self,
        tokens: &[u64],
        results: Option<Vec<Option<PermissionResult>>>,
    ) -> Result<Vec<ResultChange<'_>>, Error> {
        if tokens.len() > MAX_PERMISSIONS {
            return Err(Error::LimitExceeded);
        }
        let positions: HashMap<_, _> = tokens.iter().copied().zip(0..).collect();
        if positions.len() != tokens.len() || positions.contains_key(&0) {
            return Err(Error::InvalidToken);
        }

        let wrong_count = results
            .as_ref()
            .is_some_and(|results| results.len() != tokens.len());
        let mut results = if wrong_count { None } else { results };
        let mut changes = Vec::new();
        for (index, entry) in self.entries.iter_mut().enumerate() {
            let Some(&position) = entry
                .reservation
                .and_then(|work| positions.get(&work.token))
            else {
                continue;
            };
            entry.reservation = None;
            let Some(mut result) = results
                .as_mut()
                .and_then(|results| results[position].take())
            else {
                continue;
            };
            if result.validate().is_err() {
                result = PermissionResult::Failed {
                    error: OperationError::ApiUnavailable,
                };
            }
            if entry.value.result != result {
                entry.value.result = result;
                changes.push(ResultChange {
                    index,
                    result: &entry.value.result,
                });
            }
        }
        if wrong_count {
            return Err(Error::InvalidResult);
        }
        Ok(changes)
    }

    /// Validate the entire batch (including stale/cancelled entries) before committing.
    /// Cancellation never restores an older token superseded by begin or admit.
    pub fn apply(&mut self, updates: &[Update], cancelled: bool) -> Result<ApplyOutcome, Error> {
        if updates.len() > MAX_PERMISSIONS {
            return Err(Error::LimitExceeded);
        }
        let mut seen = HashSet::new();
        let mut pending = Vec::new();
        for update in updates {
            update.validate()?;
            let permission = &update.permission;
            let identity = (
                permission.id.as_str(),
                permission.target_application.as_deref(),
            );
            if !seen.insert(identity) {
                return Err(Error::DuplicateUpdate);
            }
            if let Some(index) = self.validated_index(permission)?
                && self.entries[index].has_token(update.token)
            {
                pending.push((index, &update.result));
            }
        }
        if cancelled {
            return Ok(ApplyOutcome {
                changed: false,
                accepted: 0,
            });
        }
        let mut changed = false;
        let accepted = pending.len();
        for (index, result) in pending {
            let stored = &mut self.entries[index].value.result;
            if *stored != *result {
                stored.clone_from(result);
                changed = true;
            }
        }
        Ok(ApplyOutcome { changed, accepted })
    }

    /// Validate a completed scoped operation, retire its reservation if current,
    /// and return the stored result. A stale completion can only read the result.
    /// Cancellation retires current work without changing the result.
    pub fn complete_scoped(
        &mut self,
        update: Update,
        cancelled: bool,
    ) -> Result<Option<&PermissionResult>, Error> {
        update.validate()?;
        let Some(index) = self.validated_index(&update.permission)? else {
            return Ok(None);
        };
        let entry = &mut self.entries[index];
        if entry.finish(|token| token == update.token) && !cancelled {
            entry.value.result = update.result;
        }
        Ok((!cancelled).then_some(&entry.value.result))
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            values: self
                .entries
                .iter()
                .map(|entry| entry.value.clone())
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn token_exhaustion_does_not_overwrite_current_work() {
        let permission = Descriptor::built_in("camera").unwrap();
        let mut store = Store::new();
        store.track(std::slice::from_ref(&permission)).unwrap();
        let current = store.begin(&permission).unwrap().unwrap();
        store.last_token = u64::MAX;
        assert_eq!(store.begin(&permission), Err(Error::TokenExhausted));
        assert!(store.entries[0].has_token(current));
        assert!(!store.entries[0].request_pending());
    }

    #[test]
    fn typed_exhaustion_preserves_priority_and_does_not_reserve_suppressed_work() {
        let permission = Descriptor::built_in("camera").unwrap();
        let mut store = Store::new();
        store.track(std::slice::from_ref(&permission)).unwrap();
        let token = store
            .admit(&permission, WorkKind::Request)
            .unwrap()
            .unwrap();
        store.last_token = u64::MAX;
        assert_eq!(store.begin(&permission), Err(Error::TokenExhausted));
        assert_eq!(
            store.admit(&permission, WorkKind::Request),
            Err(Error::TokenExhausted)
        );
        assert_eq!(store.admit(&permission, WorkKind::Refresh), Ok(None));
        assert!(store.entries[0].has_token(token));
        assert!(store.entries[0].request_pending());
        assert_eq!(store.finish(token), Ok(true));
        assert_eq!(
            store.admit(&permission, WorkKind::Refresh),
            Err(Error::TokenExhausted)
        );
        assert!(store.entries[0].reservation.is_none());
    }

    #[test]
    fn batch_exhaustion_preserves_every_current_token() {
        let camera = Descriptor::built_in("camera").unwrap();
        let microphone = Descriptor::built_in("microphone").unwrap();
        let mut store = Store::new();
        store.track(&[camera.clone(), microphone]).unwrap();
        let camera_token = store.begin(&camera).unwrap().unwrap();
        store.last_token = u64::MAX - 1;

        assert_eq!(store.admit_all_refreshes(), Err(Error::TokenExhausted));
        assert_eq!(store.last_token, u64::MAX - 1);
        assert!(store.entries[0].has_token(camera_token));
        assert!(!store.entries[0].request_pending());
        assert!(store.entries[1].reservation.is_none());
    }
}
