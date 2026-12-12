use crate::{
    Descriptor, Error, MAX_PERMISSIONS, Options, PermissionResult, PhotoAccessLevel, StoreRequest,
    model::unique_usage_keys, wire::write_response,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ValueEntry {
    pub permission: Descriptor,
    pub result: PermissionResult,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub values: Vec<ValueEntry>,
}

#[derive(Serialize)]
struct TrackedValues<T> {
    values: T,
}

struct Sequence<I>(I);

impl<I> Serialize for Sequence<I>
where
    I: Iterator + Clone,
    I::Item: Serialize,
{
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.clone())
    }
}

/// A validated poll sample with the preceding result only when it changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
    pub result: PermissionResult,
    pub previous_result: Option<PermissionResult>,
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
    pub permission: Descriptor,
    pub token: u64,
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
    observed: Option<PermissionResult>,
    reservation: Option<Reservation>,
}

impl Entry {
    fn observe(&mut self, result: &PermissionResult) -> Option<PermissionResult> {
        if self.observed.as_ref() == Some(result) {
            None
        } else {
            self.observed.replace(result.clone())
        }
    }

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

fn matches_metadata(canonical: &Descriptor, permission: &Descriptor) -> bool {
    match (&canonical.custom, &permission.custom) {
        (Some(stored), Some(input)) => {
            stored.capability == input.capability
                && (stored.usage_description_keys == input.usage_description_keys
                    || unique_usage_keys(&input.usage_description_keys)
                        .eq(&stored.usage_description_keys))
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
        self.replace_tracking(permissions)?;
        Ok(self.snapshot())
    }

    fn replace_tracking(&mut self, permissions: &[Descriptor]) -> Result<(), Error> {
        if permissions.len() > MAX_PERMISSIONS {
            return Err(Error::LimitExceeded);
        }
        // Retained entries leave an empty slot until the entire replacement is validated.
        let mut entries: Vec<Option<Entry>> = Vec::new();
        let mut indices = Indices::default();
        for permission in permissions {
            permission.validate()?;
            if let Some(index) = indices.get(permission) {
                let entry = entries[index].as_ref().unwrap_or_else(|| {
                    &self.entries[self.indices.get(permission).expect("retained entry")]
                });
                if !matches_metadata(&entry.value.permission, permission) {
                    return Err(Error::InconsistentMetadata);
                }
                continue;
            }
            let retained = self.validated_index(permission)?.is_some();
            indices.insert(permission, entries.len());
            entries.push((!retained).then(|| Entry {
                value: ValueEntry {
                    permission: permission.canonicalized(),
                    result: PermissionResult::unknown(),
                },
                observed: None,
                reservation: None,
            }));
        }
        // Move the retained observations, results and reservations only after
        // validating the entire replacement.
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
        Ok(())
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

    /// Record an independent poll result without using work admission or changing a stored status.
    pub fn record_observation(
        &mut self,
        permission: &Descriptor,
        result: PermissionResult,
    ) -> Result<Option<Observation>, Error> {
        result.validate()?;
        let Some(index) = self.index(permission)? else {
            return Ok(None);
        };
        Ok(Some(Observation {
            previous_result: self.entries[index].observe(&result),
            result,
        }))
    }

    /// Record a sample by its current tracking position. Return the previous
    /// sample only when it changed. Tracking must remain fixed across a poll.
    pub fn record_transition(
        &mut self,
        index: usize,
        result: &PermissionResult,
    ) -> Result<Option<PermissionResult>, Error> {
        result.validate()?;
        let entry = self.entries.get_mut(index).ok_or(Error::InvalidResult)?;
        Ok(entry.observe(result))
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
        match options.validate_for_validated(&self.entries[index].value.permission) {
            Err(Error::InvalidOptions) => return Ok((ScopedAdmission::InvalidOptions, None)),
            result => result?,
        }
        if matches!(
            options,
            Options::Photos {
                photo_access_level: PhotoAccessLevel::AddOnly
            }
        ) {
            return Ok((
                ScopedAdmission::Isolated,
                Some(&self.entries[index].value.permission),
            ));
        }
        if cancelled {
            return Ok((ScopedAdmission::Suppressed, None));
        }
        Ok(match self.admit_tracked(index, kind)? {
            Some(token) => (
                ScopedAdmission::Stored { token },
                Some(&self.entries[index].value.permission),
            ),
            None => (ScopedAdmission::Suppressed, None),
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
        Ok(self
            .reserve_refreshes()?
            .into_iter()
            .map(|(index, token)| RefreshAdmission {
                permission: self.entries[index].value.permission.clone(),
                token,
            })
            .collect())
    }

    fn reserve_refreshes(&mut self) -> Result<Vec<(usize, u64)>, Error> {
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
            admissions.push((index, token));
        }
        Ok(admissions)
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

    /// Validate the entire batch (including stale/cancelled entries) before committing.
    /// Cancellation never restores an older token superseded by begin or admit.
    pub fn apply(&mut self, updates: &[Update], cancelled: bool) -> Result<ApplyOutcome, Error> {
        self.apply_with(updates, cancelled, |_, _| {})
    }

    fn apply_with<'a>(
        &mut self,
        updates: &'a [Update],
        cancelled: bool,
        mut changed_result: impl FnMut(usize, &'a PermissionResult),
    ) -> Result<ApplyOutcome, Error> {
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
                changed_result(index, result);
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
            values: self.values().cloned().collect(),
        }
    }

    fn values(&self) -> impl ExactSizeIterator<Item = &ValueEntry> + Clone {
        self.entries.iter().map(|entry| &entry.value)
    }

    fn write_snapshot<S: Serializer>(&self, serializer: S) -> Result<S::Ok, Error> {
        write_response(
            serializer,
            TrackedValues {
                values: Sequence(self.values()),
            },
        )
    }

    /// Applies a batch and projects the committed state without cloning the snapshot.
    /// For fixed tracking, return only changed state as results in tracking order.
    pub fn apply_snapshot(
        &mut self,
        updates: &[Update],
        cancelled: bool,
        results_only_when_changed: bool,
    ) -> Result<Value, Error> {
        self.write_applied_snapshot(
            updates,
            cancelled,
            results_only_when_changed,
            serde_json::value::Serializer,
        )
    }

    /// Apply and serialize the resulting state directly from the current entries.
    pub fn write_applied_snapshot<S: Serializer>(
        &mut self,
        updates: &[Update],
        cancelled: bool,
        results_only_when_changed: bool,
        serializer: S,
    ) -> Result<S::Ok, Error> {
        let outcome = self.apply(updates, cancelled)?;
        if cancelled || (results_only_when_changed && !outcome.changed) {
            write_response(serializer, ())
        } else if results_only_when_changed {
            write_response(
                serializer,
                Sequence(self.values().map(|value| &value.result)),
            )
        } else {
            self.write_snapshot(serializer)
        }
    }

    pub fn dispatch(&mut self, request: StoreRequest) -> Result<Value, Error> {
        self.write_reply(request, serde_json::value::Serializer)
    }

    /// Dispatch and serialize the typed result without building a JSON value tree.
    pub fn write_reply<S: Serializer>(
        &mut self,
        request: StoreRequest,
        serializer: S,
    ) -> Result<S::Ok, Error> {
        #[derive(Serialize)]
        struct Token {
            token: Option<u64>,
        }

        match request {
            StoreRequest::Track { permissions } => {
                self.replace_tracking(&permissions)?;
                self.write_snapshot(serializer)
            }
            StoreRequest::TrackObservations { permissions } => {
                self.replace_tracking(&permissions)?;
                write_response(
                    serializer,
                    Sequence(self.values().map(|value| &value.permission)),
                )
            }
            StoreRequest::Get { permission } => {
                write_response(serializer, self.result(&permission)?)
            }
            StoreRequest::RecordObservation { permission, result } => {
                write_response(serializer, self.record_observation(&permission, result)?)
            }
            StoreRequest::RecordTransition { index, result } => {
                write_response(serializer, self.record_transition(index, &result)?)
            }
            StoreRequest::Begin { permission } => write_response(
                serializer,
                Token {
                    token: self.begin(&permission)?,
                },
            ),
            StoreRequest::Admit { permission, kind } => write_response(
                serializer,
                Token {
                    token: self.admit(&permission, kind)?,
                },
            ),
            StoreRequest::AdmitScoped {
                permission,
                options,
                kind,
                cancelled,
            } => write_response(
                serializer,
                self.admit_scoped(&permission, &options, kind, cancelled)?,
            ),
            StoreRequest::AdmitScopedPermission {
                permission,
                options,
                kind,
                cancelled,
            } => {
                #[derive(Serialize)]
                struct AdmissionWithPermission<'a> {
                    #[serde(flatten)]
                    admission: ScopedAdmission,
                    #[serde(skip_serializing_if = "Option::is_none")]
                    permission: Option<&'a Descriptor>,
                }

                let (admission, permission) =
                    self.admit_scoped_with_permission(&permission, &options, kind, cancelled)?;
                write_response(
                    serializer,
                    AdmissionWithPermission {
                        admission,
                        permission,
                    },
                )
            }
            StoreRequest::AdmitAllRefreshes {} => {
                #[derive(Serialize)]
                struct Admission<'a> {
                    permission: &'a Descriptor,
                    token: u64,
                }

                let admissions = self.reserve_refreshes()?;
                serializer
                    .collect_seq(admissions.into_iter().map(|(index, token)| Admission {
                        permission: &self.entries[index].value.permission,
                        token,
                    }))
                    .map_err(|_| Error::Panic)
            }
            StoreRequest::Finish { token } => serializer
                .collect_map([("finished", self.finish(token)?)])
                .map_err(|_| Error::Panic),
            StoreRequest::Apply { updates, cancelled } => {
                write_response(serializer, self.apply(&updates, cancelled)?)
            }
            StoreRequest::ApplyChanges { updates, cancelled } => {
                #[derive(Serialize)]
                struct Change<'a> {
                    index: usize,
                    result: &'a PermissionResult,
                }

                let mut changes = Vec::new();
                self.apply_with(&updates, cancelled, |index, result| {
                    changes.push(Change { index, result });
                })?;
                write_response(serializer, changes)
            }
            StoreRequest::CompleteScoped { update, cancelled } => {
                write_response(serializer, self.complete_scoped(update, cancelled)?)
            }
            StoreRequest::Snapshot {} => self.write_snapshot(serializer),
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
