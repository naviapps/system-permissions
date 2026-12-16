//! C ownership for the native refresh batch.
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};

use permissions_core::Error;

use super::{SystemPermissionsCancel, SystemPermissionsResult, SystemPermissionsStore, contained};

#[cfg(target_os = "macos")]
use system_permissions_macos::{MacosStore, RefreshBatch};

#[cfg(not(target_os = "macos"))]
struct RefreshBatch {
    store: SystemPermissionsStore,
    tokens: Vec<u64>,
}

pub struct SystemPermissionsRefreshBatch(Result<RefreshBatch, Error>);

pub type SystemPermissionsRefreshCompletion =
    Option<unsafe extern "C" fn(context: *mut c_void, batch: *mut SystemPermissionsRefreshBatch)>;

#[derive(Clone, Copy)]
struct Callbacks {
    context: *mut c_void,
    cancelled: unsafe extern "C" fn(*mut c_void) -> bool,
    complete: unsafe extern "C" fn(*mut c_void, *mut SystemPermissionsRefreshBatch),
}

// SAFETY: The caller supplies callbacks and context that can move across queues.
// The native runtime serializes cancellation queries before entering completion.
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
    let store = catch_unwind(AssertUnwindSafe(|| {
        unsafe { SystemPermissionsStore::borrow(store) }.cloned()
    }))
    .unwrap_or(Err(Error::Panic));
    match store {
        Ok(store) => refresh_all(store, callbacks),
        Err(error) => callbacks.finish(Err(error)),
    }
    true
}

#[cfg(target_os = "macos")]
fn refresh_all(store: SystemPermissionsStore, callbacks: Callbacks) {
    MacosStore::from_state(store.state).refresh_all(
        move || callbacks.cancelled(),
        move |batch| callbacks.finish(batch),
    );
}

#[cfg(not(target_os = "macos"))]
fn refresh_all(store: SystemPermissionsStore, callbacks: Callbacks) {
    let batch = catch_unwind(AssertUnwindSafe(|| {
        let tokens = if callbacks.cancelled() {
            Vec::new()
        } else {
            store
                .lock()?
                .admit_all_refreshes()?
                .into_iter()
                .map(|admission| admission.token)
                .collect()
        };
        Ok(RefreshBatch { store, tokens })
    }))
    .unwrap_or(Err(Error::Panic));
    callbacks.finish(batch);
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
        let batch = unsafe { Box::from_raw(batch) }.0?;
        complete_refresh(batch, cancelled)
    })
}

#[cfg(target_os = "macos")]
fn complete_refresh(batch: RefreshBatch, cancelled: bool) -> Result<Vec<u8>, Error> {
    use permissions_core::ResultChange;

    let changes = batch.complete(cancelled)?;
    let reply: Vec<_> = changes
        .iter()
        .map(|change| ResultChange {
            index: change.index,
            result: &change.result,
        })
        .collect();
    super::encode(reply)
}

#[cfg(not(target_os = "macos"))]
fn complete_refresh(batch: RefreshBatch, cancelled: bool) -> Result<Vec<u8>, Error> {
    use permissions_core::{OperationError, PermissionResult};

    let observations = (!cancelled).then(|| {
        vec![
            Some(PermissionResult::Failed {
                error: OperationError::ApiUnavailable,
            });
            batch.tokens.len()
        ]
    });
    batch.store.complete(&batch.tokens, Ok(observations))
}
