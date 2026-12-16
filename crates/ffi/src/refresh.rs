//! Coordinates a passive macOS refresh without committing on a framework queue.
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};

use permissions_core::{Descriptor, Error, OperationError, PermissionResult};

use super::{SystemPermissionsCancel, SystemPermissionsResult, SystemPermissionsStore, contained};

const UNAVAILABLE: PermissionResult = PermissionResult::Failed {
    error: OperationError::ApiUnavailable,
};

pub struct SystemPermissionsRefreshBatch(Result<RefreshBatch, Error>);

pub type SystemPermissionsRefreshCompletion =
    Option<unsafe extern "C" fn(context: *mut c_void, batch: *mut SystemPermissionsRefreshBatch)>;

struct RefreshBatch {
    store: SystemPermissionsStore,
    tokens: Vec<u64>,
    observations: Vec<Option<PermissionResult>>,
}

struct Callbacks {
    context: *mut c_void,
    cancelled: unsafe extern "C" fn(*mut c_void) -> bool,
    complete: unsafe extern "C" fn(*mut c_void, *mut SystemPermissionsRefreshBatch),
}

// SAFETY: The caller supplies callbacks and context that can move across queues.
// The PendingRefresh mutex serializes cancellation queries on the shared context.
unsafe impl Send for Callbacks {}

impl Callbacks {
    fn cancelled(&self) -> bool {
        // SAFETY: The callback context stays live until the call to complete.
        unsafe { (self.cancelled)(self.context) }
    }

    fn finish(self, batch: Result<RefreshBatch, Error>) {
        let owner = Box::into_raw(Box::new(SystemPermissionsRefreshBatch(batch)));
        // SAFETY: The caller takes ownership of the batch and can now release the context.
        unsafe { (self.complete)(self.context, owner) }
    }
}

struct PendingRefresh(Mutex<Option<(Callbacks, RefreshBatch)>>);

impl PendingRefresh {
    fn cancelled(&self) -> bool {
        let work = self.0.lock().expect("refresh lock");
        work.as_ref().expect("pending refresh").0.cancelled()
    }

    fn observed(&self, position: usize, result: PermissionResult) {
        let mut work = self.0.lock().expect("refresh lock");
        work.as_mut().expect("pending refresh").1.observations[position] = Some(result);
    }
}

impl Drop for PendingRefresh {
    fn drop(&mut self) {
        // Each dispatched scope retains an Arc until its callback is used or
        // discarded. Default observations cover a missing framework result.
        let work = self
            .0
            .get_mut()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some((callbacks, batch)) = work.take() {
            callbacks.finish(Ok(batch));
        }
    }
}

/// Reserves passive refreshes in the calling thread, skipping pending requests.
/// The macOS adapter observes the admitted scopes off the main thread and uses
/// their default options. No scope can prompt.
///
/// True promises one completion with an owned batch, possibly before the call
/// returns. False means a callback was missing and no work was reserved. The
/// callback receives a batch even when setup fails or no scopes are admitted.
/// Complete the batch with `system_permissions_store_complete_refresh` on the
/// caller's publication queue to commit or abandon its observations.
///
/// # Safety
/// The store must be live until this call returns. The callbacks and context must
/// be valid on any thread until entering completion. Queries may run repeatedly
/// and must return promptly without waiting for completion. Neither callback may
/// unwind into Rust. Completion takes ownership of the batch.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn system_permissions_macos_store_refresh_all_async(
    store: *mut SystemPermissionsStore,
    context: *mut c_void,
    cancelled: SystemPermissionsCancel,
    complete: SystemPermissionsRefreshCompletion,
) -> bool {
    let (Some(cancelled), Some(complete)) = (cancelled, complete) else {
        return false;
    };
    let callbacks = Callbacks {
        context,
        cancelled,
        complete,
    };
    let work = catch_unwind(AssertUnwindSafe(|| {
        let store = unsafe { SystemPermissionsStore::borrow(store)? }.clone();
        let (tokens, permissions): (Vec<_>, Vec<_>) = if callbacks.cancelled() {
            (Vec::new(), Vec::new())
        } else {
            store
                .lock()?
                .admit_all_refreshes_with_permissions()?
                .into_iter()
                .unzip()
        };
        let observations = vec![Some(UNAVAILABLE); tokens.len()];
        Ok((
            RefreshBatch {
                store,
                tokens,
                observations,
            },
            permissions,
        ))
    }))
    .unwrap_or(Err(Error::Panic));
    match work {
        Ok((batch, permissions)) => {
            let pending = Arc::new(PendingRefresh(Mutex::new(Some((callbacks, batch)))));
            for (position, permission) in permissions.into_iter().enumerate() {
                if pending.cancelled() {
                    break;
                }
                let pending = Arc::clone(&pending);
                let _ = catch_unwind(AssertUnwindSafe(|| observe(permission, position, pending)));
            }
        }
        Err(error) => callbacks.finish(Err(error)),
    }
    true
}

#[cfg(target_os = "macos")]
fn observe(permission: Descriptor, position: usize, pending: Arc<PendingRefresh>) {
    use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};

    let queue = DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(
        DispatchQoS::Default,
    ));
    queue.exec_async(move || {
        let completion = Arc::clone(&pending);
        let _ = catch_unwind(AssertUnwindSafe(|| {
            system_permissions_macos::access_async(
                &permission,
                None,
                false,
                move || pending.cancelled(),
                move |result| completion.observed(position, result),
            )
        }));
    });
}

#[cfg(not(target_os = "macos"))]
fn observe(_: Descriptor, position: usize, pending: Arc<PendingRefresh>) {
    pending.observed(position, UNAVAILABLE);
}

/// Consumes an owned refresh batch and returns changed positions in tracking
/// order. A cancelled batch retires its reservations without publishing.
/// Superseded and removed scopes do not publish. The batch keeps its store alive
/// independently of the original C store handle.
///
/// # Safety
/// The batch must be exclusively owned, live, allocated by this library and
/// consumed exactly once. Free the returned result with the usual result API.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn system_permissions_store_complete_refresh(
    batch: *mut SystemPermissionsRefreshBatch,
    cancelled: bool,
) -> *mut SystemPermissionsResult {
    contained(|| {
        if batch.is_null() || !batch.is_aligned() {
            return Err(Error::InvalidBuffer);
        }
        let RefreshBatch {
            store,
            tokens,
            observations,
        } = unsafe { Box::from_raw(batch) }.0?;
        store.complete(&tokens, Ok((!cancelled).then_some(observations)))
    })
}
