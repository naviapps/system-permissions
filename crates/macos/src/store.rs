//! Native scheduling and typed completion for a permission state store.
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard};

use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
use permissions_core::{
    Descriptor, Error, OperationError, Options, PermissionResult, Platform, ScopedAdmission,
    Snapshot, Store, WorkKind,
};

use crate::{API_UNAVAILABLE, access_async};
pub use permissions_core::{ResultChange as StoreChange, ScopedCompletion};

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

    /// Reserve passive refreshes for built-in permissions on the calling queue.
    /// Pending requests and custom permissions keep their current reservations.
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
            self.lock().and_then(|mut store| {
                store.admit_refreshes_matching(|permission| permission.custom.is_none())
            })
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

    /// Reserve a refresh or explicit request for a tracked built-in permission
    /// on the calling queue. Use the portable `Store` for custom provider work.
    /// A tracked custom permission returns its current result without reserving work.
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
        let Some(work) = work else {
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
                    batch.observation = result.unwrap_or_else(access_error);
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
        if permission.custom.is_some() {
            let admission = if store.get(permission)?.is_none() {
                ScopedAdmission::Untracked
            } else {
                match options.unwrap_or(&Options::None).validate_for(permission) {
                    Ok(()) => ScopedAdmission::Suppressed,
                    Err(Error::InvalidOptions) => ScopedAdmission::InvalidOptions,
                    Err(error) => return Err(error),
                }
            };
            return Ok((admission, None));
        }
        let (admission, work) =
            store.admit_scoped(permission, Platform::Macos, options, kind, cancelled)?;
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
        store.complete_reservations(&tokens, observations)
    }
}

impl Drop for RefreshBatch {
    fn drop(&mut self) {
        if !self.tokens.is_empty()
            && let Ok(mut store) = self.store.lock()
        {
            let _ = store.complete_reservations(&self.tokens, None);
        }
    }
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
        let mut store = self.store.lock()?;
        let observation =
            (!cancelled).then(|| std::mem::replace(&mut self.observation, API_UNAVAILABLE));
        let completion =
            store.complete_scoped(&self.permission, self.admission, observation, cancelled)?;
        self.admission = ScopedAdmission::Suppressed;
        Ok(completion)
    }
}

impl Drop for ScopedBatch {
    fn drop(&mut self) {
        if let ScopedAdmission::Stored { token } = self.admission
            && let Ok(mut store) = self.store.lock()
        {
            let _ = store.complete_reservations(&[token], None);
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
