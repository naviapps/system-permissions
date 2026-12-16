//! Native scheduling and typed completion for a permission state store.
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard};

use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
use permissions_core::{
    Descriptor, Error, OperationError, Options, PermissionResult, Platform, ResultChange,
    ScopedAdmission, ScopedWork, Snapshot, Store, WorkKind,
};

use crate::{API_UNAVAILABLE, access_async};

/// Tracks canonical permission scopes and runs macOS permission operations.
/// Commit completed batches on the same publication queue used to change tracking.
#[derive(Clone, Default)]
pub struct MacosStore(Arc<Mutex<Store>>);

impl MacosStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Share an existing deterministic store with a host's other entry points.
    pub fn from_state(state: Arc<Mutex<Store>>) -> Self {
        Self(state)
    }

    pub fn track(&self, permissions: &[Descriptor]) -> Result<Snapshot, Error> {
        self.lock()?.track(permissions)
    }

    pub fn get(&self, permission: &Descriptor) -> Result<Option<PermissionResult>, Error> {
        self.lock()?.get(permission)
    }

    /// Reserve passive refreshes on the calling queue, skipping pending requests.
    /// Native effects run off the main thread and use platform defaults.
    /// Completion does not publish and may run inline or on a native queue.
    /// Callbacks run on any thread and must return promptly without panicking.
    pub fn refresh_all(
        &self,
        cancelled: impl Fn() -> bool + Send + 'static,
        complete: impl FnOnce(Result<RefreshBatch, Error>) + Send + 'static,
    ) {
        self.refresh_all_with(LiveAccess, cancelled, complete);
    }

    fn refresh_all_with(
        &self,
        provider: impl Access,
        cancelled: impl Fn() -> bool + Send + 'static,
        complete: impl FnOnce(Result<RefreshBatch, Error>) + Send + 'static,
    ) {
        let work = if cancelled() {
            Ok(Vec::new())
        } else {
            self.lock()
                .and_then(|mut store| store.admit_all_refreshes_with_permissions())
        };
        let (tokens, permissions): (Vec<_>, Vec<_>) = match work {
            Ok(work) => work.into_iter().unzip(),
            Err(error) => return complete(Err(error)),
        };
        let batch = RefreshBatch {
            store: self.clone(),
            observations: vec![Some(API_UNAVAILABLE); tokens.len()],
            tokens,
        };
        let pending = Arc::new(Pending::new(batch, cancelled, move |batch| {
            complete(Ok(batch));
        }));
        for (position, permission) in permissions.into_iter().enumerate() {
            if pending.cancelled() {
                break;
            }
            let cancellation = Arc::clone(&pending);
            let completion = Arc::clone(&pending);
            provider.perform(
                AccessWork {
                    permission,
                    options: None,
                    kind: WorkKind::Refresh,
                },
                move || cancellation.cancelled(),
                move |result| {
                    completion.update(|batch| {
                        batch.observations[position] = Some(result.unwrap_or(API_UNAVAILABLE));
                    });
                },
            );
        }
    }

    /// Reserve one tracked refresh or explicit request on the calling queue.
    /// An isolated scope, such as add-only Photos, never changes tracked state.
    /// Applies the same callback contract as [Self::refresh_all].
    pub fn access_scoped(
        &self,
        permission: &Descriptor,
        options: Option<&Options>,
        kind: WorkKind,
        cancelled: impl Fn() -> bool + Send + 'static,
        complete: impl FnOnce(Result<ScopedBatch, Error>) + Send + 'static,
    ) {
        self.access_scoped_with(LiveAccess, permission, options, kind, cancelled, complete);
    }

    fn access_scoped_with(
        &self,
        provider: impl Access,
        permission: &Descriptor,
        options: Option<&Options>,
        kind: WorkKind,
        cancelled: impl Fn() -> bool + Send + 'static,
        complete: impl FnOnce(Result<ScopedBatch, Error>) + Send + 'static,
    ) {
        let already_cancelled = cancelled();
        let (admission, work) = match self.admit(permission, options, kind, already_cancelled) {
            Ok(work) => work,
            Err(error) => return complete(Err(error)),
        };
        let batch = ScopedBatch {
            store: self.clone(),
            permission: permission.clone(),
            admission,
            observation: if already_cancelled {
                PermissionResult::unknown()
            } else {
                API_UNAVAILABLE
            },
        };
        let Some(work) = work.filter(|_| !already_cancelled) else {
            return complete(Ok(batch));
        };
        let pending = Arc::new(Pending::new(batch, cancelled, move |batch| {
            complete(Ok(batch));
        }));
        let cancellation = Arc::clone(&pending);
        provider.perform(
            work,
            move || cancellation.cancelled(),
            move |result| {
                pending.update(|batch| {
                    batch.observation = result.map_or_else(access_error, |result| {
                        if result.validate().is_ok() {
                            result
                        } else {
                            API_UNAVAILABLE
                        }
                    });
                });
            },
        );
    }

    fn admit(
        &self,
        permission: &Descriptor,
        options: Option<&Options>,
        kind: WorkKind,
        cancelled: bool,
    ) -> Result<(ScopedAdmission, Option<AccessWork>), Error> {
        let mut store = self.lock()?;
        let (admission, work) = match options {
            Some(options) => {
                let (admission, permission) =
                    store.admit_scoped_with_permission(permission, options, kind, cancelled)?;
                let work = permission.map(|permission| ScopedWork {
                    permission,
                    options: options.clone(),
                });
                (admission, work)
            }
            None => store.admit_scoped_default_with_permission(
                permission,
                Platform::Macos,
                kind,
                cancelled,
            )?,
        };
        Ok((
            admission,
            work.map(|work| AccessWork {
                permission: work.permission.clone(),
                options: Some(work.options),
                kind,
            }),
        ))
    }

    fn lock(&self) -> Result<MutexGuard<'_, Store>, Error> {
        self.0.lock().map_err(|_| Error::StorePoisoned)
    }
}

/// One changed result at its position in the current tracking order.
#[derive(Debug, PartialEq, Eq)]
pub struct StoreChange {
    pub index: usize,
    pub result: PermissionResult,
}

fn owned_changes(changes: Vec<ResultChange<'_>>) -> Vec<StoreChange> {
    changes
        .into_iter()
        .map(|change| StoreChange {
            index: change.index,
            result: change.result.clone(),
        })
        .collect()
}

/// A set of observations ready for the host's publication queue.
/// Dropping it retires its reservations without publishing.
pub struct RefreshBatch {
    store: MacosStore,
    tokens: Vec<u64>,
    observations: Vec<Option<PermissionResult>>,
}

impl RefreshBatch {
    /// Commit as a single batch in tracking order, ignoring stale reservations.
    /// Cancellation retires the reservations without publishing.
    pub fn complete(mut self, cancelled: bool) -> Result<Vec<StoreChange>, Error> {
        let mut store = self.store.lock()?;
        let tokens = std::mem::take(&mut self.tokens);
        let observations = (!cancelled).then(|| std::mem::take(&mut self.observations));
        store
            .complete_reservations(&tokens, observations)
            .map(owned_changes)
    }
}

impl Drop for RefreshBatch {
    fn drop(&mut self) {
        if !self.tokens.is_empty()
            && let Ok(mut store) = self.store.lock()
        {
            let _ = store.finish_many(&self.tokens);
        }
    }
}

/// The scoped result and any changes committed in the tracked store.
#[derive(Debug, PartialEq, Eq)]
pub struct ScopedCompletion {
    pub result: Option<PermissionResult>,
    pub changes: Vec<StoreChange>,
}

/// An observation ready for the host's publication queue.
/// Dropping it retires its reservation without publishing.
pub struct ScopedBatch {
    store: MacosStore,
    permission: Descriptor,
    admission: ScopedAdmission,
    observation: PermissionResult,
}

impl ScopedBatch {
    /// Commit the observation if its reservation is current and the host has
    /// not cancelled. Stored and suppressed scopes return the current result.
    pub fn complete(mut self, cancelled: bool) -> Result<ScopedCompletion, Error> {
        let mut changes = Vec::new();
        let result = match self.admission {
            ScopedAdmission::Untracked => None,
            ScopedAdmission::InvalidOptions if !cancelled => {
                Some(access_error(Error::InvalidOptions))
            }
            ScopedAdmission::Isolated => Some(if cancelled {
                PermissionResult::unknown()
            } else {
                std::mem::replace(&mut self.observation, API_UNAVAILABLE)
            }),
            ScopedAdmission::Stored { token } => {
                let mut store = self.store.lock()?;
                let observations = (!cancelled).then(|| {
                    vec![Some(std::mem::replace(
                        &mut self.observation,
                        API_UNAVAILABLE,
                    ))]
                });
                changes = owned_changes(store.complete_reservations(&[token], observations)?);
                self.admission = ScopedAdmission::Suppressed;
                store.get(&self.permission)?
            }
            ScopedAdmission::InvalidOptions | ScopedAdmission::Suppressed => {
                self.store.get(&self.permission)?
            }
        };
        Ok(ScopedCompletion { result, changes })
    }
}

impl Drop for ScopedBatch {
    fn drop(&mut self) {
        if let ScopedAdmission::Stored { token } = self.admission
            && let Ok(mut store) = self.store.lock()
        {
            let _ = store.finish(token);
        }
    }
}

fn access_error(error: Error) -> PermissionResult {
    PermissionResult::Failed {
        error: match error {
            Error::InvalidOptions
            | Error::InvalidDescriptor
            | Error::InvalidTargetApplication
            | Error::InputTooLarge => OperationError::InvalidOptions,
            _ => OperationError::ApiUnavailable,
        },
    }
}

/// Observe or explicitly request access without tracking the permission.
/// The operation uses the same queue and native access as [MacosStore].
/// Applies the same callback contract as [MacosStore::refresh_all].
pub fn access_live(
    permission: &Descriptor,
    options: Option<&Options>,
    kind: WorkKind,
    cancelled: impl Fn() -> bool + Send + 'static,
    complete: impl FnOnce(Result<PermissionResult, Error>) + Send + 'static,
) {
    let pending = Arc::new(Pending::new(Ok(API_UNAVAILABLE), cancelled, complete));
    let cancellation = Arc::clone(&pending);
    LiveAccess.perform(
        AccessWork {
            permission: permission.clone(),
            options: options.cloned(),
            kind,
        },
        move || cancellation.cancelled(),
        move |result| pending.update(|value| *value = result),
    );
}

struct AccessWork {
    permission: Descriptor,
    options: Option<Options>,
    kind: WorkKind,
}

trait Access {
    fn perform(
        &self,
        work: AccessWork,
        cancelled: impl Fn() -> bool + Send + 'static,
        observed: impl Fn(Result<PermissionResult, Error>) + Send + Sync + 'static,
    );
}

struct LiveAccess;

impl Access for LiveAccess {
    fn perform(
        &self,
        work: AccessWork,
        cancelled: impl Fn() -> bool + Send + 'static,
        observed: impl Fn(Result<PermissionResult, Error>) + Send + Sync + 'static,
    ) {
        let queue = DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(
            DispatchQoS::Default,
        ));
        queue.exec_async(move || {
            let observed = Arc::new(observed);
            let callback = Arc::clone(&observed);
            let result = catch_unwind(AssertUnwindSafe(|| {
                access_async(
                    &work.permission,
                    work.options.as_ref(),
                    work.kind == WorkKind::Request,
                    cancelled,
                    move |result| callback(Ok(result)),
                )
            }))
            .unwrap_or(Err(Error::Panic));
            if let Err(error) = result {
                observed(Err(error));
            }
        });
    }
}

struct Pending<B, C, F: FnOnce(B)> {
    work: Mutex<Option<(B, F)>>,
    cancelled: Mutex<C>,
}

impl<B, C: Fn() -> bool, F: FnOnce(B)> Pending<B, C, F> {
    fn new(batch: B, cancelled: C, complete: F) -> Self {
        Self {
            work: Mutex::new(Some((batch, complete))),
            cancelled: Mutex::new(cancelled),
        }
    }

    fn cancelled(&self) -> bool {
        self.cancelled.lock().expect("cancellation query lock")()
    }

    fn update(&self, update: impl FnOnce(&mut B)) {
        let mut work = self.work.lock().expect("observation lock");
        update(&mut work.as_mut().expect("pending batch").0);
    }
}

impl<B, C, F: FnOnce(B)> Drop for Pending<B, C, F> {
    fn drop(&mut self) {
        // Each scope retains the batch until its callback is used or discarded.
        // Any missing observation leaves the default result in place.
        let (batch, complete) = self
            .work
            .get_mut()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
            .expect("pending batch");
        complete(batch);
    }
}

#[cfg(test)]
mod tests;
