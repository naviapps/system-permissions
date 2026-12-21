use crate::{
    Descriptor, Error, OperationError, Options, PermissionResult, PhotoAccessLevel, Platform,
    metadata::default_options_for, model::unique_usage_keys,
};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;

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

/// Typed store work. Explicit requests take priority over passive refresh admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkKind {
    Refresh,
    Request,
}

/// A changed result associated with its position in the current tracking order.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ResultChange {
    pub index: usize,
    pub result: PermissionResult,
}

/// The scoped result and any changes committed in the tracked store.
#[derive(Debug, PartialEq, Eq)]
pub struct ScopedCompletion {
    pub result: Option<PermissionResult>,
    pub changes: Vec<ResultChange>,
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
#[derive(Debug, PartialEq, Eq)]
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
    kind: WorkKind,
}

#[derive(Debug)]
struct Entry {
    value: ValueEntry,
    reservation: Option<Reservation>,
}

impl Entry {
    fn request_pending(&self) -> bool {
        self.reservation
            .is_some_and(|work| work.kind == WorkKind::Request)
    }

    fn complete(&mut self, index: usize, result: Option<PermissionResult>) -> Option<ResultChange> {
        self.reservation = None;
        let result = validated_observation(result?);
        if self.value.result == result {
            return None;
        }
        self.value.result = result.clone();
        Some(ResultChange { index, result })
    }
}

fn validated_observation(result: PermissionResult) -> PermissionResult {
    if result.validate().is_ok() {
        result
    } else {
        PermissionResult::Failed {
            error: OperationError::ApiUnavailable,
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

    /// Resolves platform defaults and rejects mismatched options before reserving work.
    /// Add-only Photos operations observe a separate scope and never replace a read/write
    /// reservation or result. Includes canonical work when the provider may run.
    pub fn admit_scoped(
        &mut self,
        permission: &Descriptor,
        platform: Platform,
        options: Option<&Options>,
        kind: WorkKind,
        cancelled: bool,
    ) -> Result<(ScopedAdmission, Option<ScopedWork<'_>>), Error> {
        let descriptor = permission.validate()?;
        let Some(index) = self.validated_index(permission)? else {
            return Ok((ScopedAdmission::Untracked, None));
        };
        let options = options
            .cloned()
            .unwrap_or_else(|| default_options_for(&descriptor, platform));
        let admission = self.admit_tracked_scope(index, &options, kind, cancelled)?;
        let work = (admission.runs_provider() && !cancelled).then_some(ScopedWork {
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
        if cancelled || (kind == WorkKind::Refresh && self.entries[index].request_pending()) {
            return Ok(ScopedAdmission::Suppressed);
        }
        let token = self.reserve(index, kind)?;
        Ok(ScopedAdmission::Stored { token })
    }

    /// Admits refreshes in tracking order, leaving scopes with pending requests untouched.
    /// Returns tokens and canonical descriptors for providers.
    /// Token exhaustion leaves every scope unchanged.
    pub fn admit_all_refreshes(&mut self) -> Result<Vec<(u64, Descriptor)>, Error> {
        self.admit_refreshes_matching(|_| true)
    }

    /// Reserves refreshes only for canonical descriptors selected by the provider.
    /// Returns tokens and descriptors in tracking order, skipping pending requests.
    /// Token exhaustion leaves every scope unchanged.
    pub fn admit_refreshes_matching(
        &mut self,
        mut matches: impl FnMut(&Descriptor) -> bool,
    ) -> Result<Vec<(u64, Descriptor)>, Error> {
        let indices: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                (!entry.request_pending() && matches(&entry.value.permission)).then_some(index)
            })
            .collect();
        self.last_token
            .checked_add(indices.len() as u64)
            .ok_or(Error::TokenExhausted)?;
        let mut admissions = Vec::with_capacity(indices.len());
        for index in indices {
            let token = self.reserve(index, WorkKind::Refresh)?;
            admissions.push((token, self.entries[index].value.permission.clone()));
        }
        Ok(admissions)
    }

    fn reserve(&mut self, index: usize, kind: WorkKind) -> Result<u64, Error> {
        // One sequence across every reservation prevents removal/re-add ABA races.
        let token = self
            .last_token
            .checked_add(1)
            .ok_or(Error::TokenExhausted)?;
        self.entries[index].reservation = Some(Reservation { token, kind });
        self.last_token = token;
        Ok(token)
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
    ) -> Result<Vec<ResultChange>, Error> {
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
            let result = results
                .as_mut()
                .and_then(|results| results[position].take());
            changes.extend(entry.complete(index, result));
        }
        if wrong_count {
            return Err(Error::InvalidResult);
        }
        Ok(changes)
    }

    /// Retire a scoped reservation and return the current tracked result and changes.
    /// Supply the observation if the provider ran. Cancellation retires current
    /// work without publication. An isolated result is returned independently of
    /// tracked state. A stale stored completion cannot modify any entry.
    pub fn complete_scoped(
        &mut self,
        permission: &Descriptor,
        admission: ScopedAdmission,
        observation: Option<PermissionResult>,
        cancelled: bool,
    ) -> Result<ScopedCompletion, Error> {
        let mut changes = Vec::new();
        let result = match admission {
            ScopedAdmission::Untracked => None,
            ScopedAdmission::InvalidOptions if !cancelled => Some(PermissionResult::Failed {
                error: OperationError::InvalidOptions,
            }),
            ScopedAdmission::Isolated if cancelled => Some(PermissionResult::unknown()),
            ScopedAdmission::Isolated => Some(validated_observation(observation.unwrap_or(
                PermissionResult::Failed {
                    error: OperationError::ApiUnavailable,
                },
            ))),
            ScopedAdmission::Stored { token } => {
                if token == 0 {
                    return Err(Error::InvalidToken);
                }
                if let Some(index) = self.index(permission)? {
                    let entry = &mut self.entries[index];
                    if entry.reservation.is_some_and(|work| work.token == token) {
                        changes.extend(entry.complete(index, observation.filter(|_| !cancelled)));
                    }
                    Some(entry.value.result.clone())
                } else {
                    None
                }
            }
            ScopedAdmission::InvalidOptions | ScopedAdmission::Suppressed => {
                self.get(permission)?
            }
        };
        Ok(ScopedCompletion { result, changes })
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

    fn admit(
        store: &mut Store,
        permission: &Descriptor,
        kind: WorkKind,
    ) -> Result<ScopedAdmission, Error> {
        store
            .admit_scoped(permission, Platform::Macos, None, kind, false)
            .map(|(admission, _)| admission)
    }

    #[test]
    fn token_exhaustion_preserves_priority_and_does_not_reserve_suppressed_work() {
        let permission = Descriptor::built_in("camera").unwrap();
        let mut store = Store::new();
        store.track(std::slice::from_ref(&permission)).unwrap();
        let ScopedAdmission::Stored { token } =
            admit(&mut store, &permission, WorkKind::Request).unwrap()
        else {
            panic!("missing reservation")
        };
        store.last_token = u64::MAX;
        assert_eq!(
            admit(&mut store, &permission, WorkKind::Request),
            Err(Error::TokenExhausted)
        );
        assert_eq!(
            admit(&mut store, &permission, WorkKind::Refresh),
            Ok(ScopedAdmission::Suppressed)
        );
        assert_eq!(store.entries[0].reservation.unwrap().token, token);
        assert!(store.entries[0].request_pending());
        assert!(
            store
                .complete_reservations(&[token], None)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            admit(&mut store, &permission, WorkKind::Refresh),
            Err(Error::TokenExhausted)
        );
        assert!(store.entries[0].reservation.is_none());
    }

    #[test]
    fn batch_exhaustion_preserves_every_current_token() {
        let camera = Descriptor::built_in("camera").unwrap();
        let microphone = Descriptor::built_in("microphone").unwrap();
        let mut store = Store::new();
        store.track(&[camera.clone(), microphone.clone()]).unwrap();
        let ScopedAdmission::Stored { token } =
            admit(&mut store, &camera, WorkKind::Refresh).unwrap()
        else {
            panic!("missing reservation")
        };
        store.last_token = u64::MAX - 1;

        assert_eq!(store.admit_all_refreshes(), Err(Error::TokenExhausted));
        assert_eq!(store.last_token, u64::MAX - 1);
        assert_eq!(store.entries[0].reservation.unwrap().token, token);
        assert!(!store.entries[0].request_pending());
        assert!(store.entries[1].reservation.is_none());

        assert_eq!(
            store
                .admit_refreshes_matching(|permission| permission == &microphone)
                .unwrap(),
            [(u64::MAX, microphone)],
        );
        assert_eq!(store.entries[0].reservation.unwrap().token, token);
    }
}
