//! Owns a host callback until a native asynchronous operation completes.
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};

use permissions_core::{Descriptor, Error, OperationError, Options, PermissionResult, decode};
use serde::Deserialize;

use super::{SystemPermissionsAccessResult, SystemPermissionsResult, contained, encode, input};

type Cancel = unsafe extern "C" fn(context: *mut c_void) -> bool;
pub type SystemPermissionsCancel = Option<unsafe extern "C" fn(context: *mut c_void) -> bool>;
pub type SystemPermissionsCompletion =
    Option<unsafe extern "C" fn(context: *mut c_void, result: *mut SystemPermissionsResult)>;
pub type SystemPermissionsAccessCompletion =
    Option<unsafe extern "C" fn(context: *mut c_void, result: *mut SystemPermissionsAccessResult)>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    permission: Descriptor,
    options: Option<Options>,
    request: bool,
}

struct Callbacks {
    context: *mut c_void,
    cancelled: Cancel,
    complete: Completion,
}

enum Completion {
    Json(unsafe extern "C" fn(*mut c_void, *mut SystemPermissionsResult)),
    Access(unsafe extern "C" fn(*mut c_void, *mut SystemPermissionsAccessResult)),
}

// SAFETY: The C caller guarantees both callbacks and their context can be used
// on the caller's thread or any native framework callback thread.
unsafe impl Send for Callbacks {}

struct Pending(Mutex<Option<Callbacks>>);

impl Pending {
    fn cancelled(&self) -> bool {
        self.0
            .lock()
            .expect("callback lock")
            .as_ref()
            .is_none_or(|callbacks| {
                // SAFETY: The context is owned by the caller until completion. The
                // lock prevents completion from racing this call.
                unsafe { (callbacks.cancelled)(callbacks.context) }
            })
    }

    fn finish(&self, result: Result<PermissionResult, Error>) {
        let callbacks = self.0.lock().expect("callback lock").take();
        if let Some(callbacks) = callbacks {
            // SAFETY: The caller supplies a live context and takes ownership of
            // the result. The mutex is released before entering the caller.
            unsafe {
                match callbacks.complete {
                    Completion::Json(complete) => {
                        complete(callbacks.context, contained(|| encode(result?)));
                    }
                    Completion::Access(complete) => {
                        let result = result.unwrap_or_else(|error| PermissionResult::Failed {
                            error: match error {
                                Error::InvalidOptions
                                | Error::InvalidDescriptor
                                | Error::InvalidTargetApplication
                                | Error::InputTooLarge => OperationError::InvalidOptions,
                                _ => OperationError::ApiUnavailable,
                            },
                        });
                        let owner = Box::into_raw(Box::new(SystemPermissionsAccessResult(result)));
                        complete(callbacks.context, owner);
                    }
                }
            }
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.finish(Ok(PermissionResult::Failed {
            error: OperationError::ApiUnavailable,
        }));
    }
}

/// Starts a macOS permission operation. Input is UTF-8 JSON
/// `{permission,options?,request:bool}`. Use `request: false` for passive checks.
/// Omitted options use platform defaults, as does an explicit None for notifications.
/// An admitted request may prompt. Keep Automation calls off the main thread.
///
/// True promises one completion with an owned result, possibly before this function
/// returns. False means a callback was missing and no callback or OS effect occurred.
/// Contact, calendar, reminder and event posting requests run on the macOS main queue.
/// Cancellation is observed before dispatch and around notification and event posting preflight.
/// It does not dismiss an already dispatched OS prompt.
///
/// # Safety
/// Input must be readable for len bytes until return. The callbacks and context
/// must be valid on any thread until entering completion. The cancellation query
/// must return promptly and must not wait for completion. Neither callback may
/// unwind into Rust. The completion receives ownership of the result.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn system_permissions_macos_access_async(
    data: *const u8,
    len: usize,
    context: *mut c_void,
    cancelled: SystemPermissionsCancel,
    complete: SystemPermissionsCompletion,
) -> bool {
    unsafe {
        start_access(
            data,
            len,
            context,
            cancelled,
            complete.map(Completion::Json),
        )
    }
}

/// Starts the same operation as `system_permissions_macos_access_async` and
/// delivers an owned access result for store completion or JSON projection.
/// The completion receives a failed access result if setup or admission fails.
/// Free the result with `system_permissions_access_result_free` after its last use.
///
/// # Safety
/// The input, callbacks and context have the same requirements as
/// `system_permissions_macos_access_async`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn system_permissions_macos_access_result_async(
    data: *const u8,
    len: usize,
    context: *mut c_void,
    cancelled: SystemPermissionsCancel,
    complete: SystemPermissionsAccessCompletion,
) -> bool {
    unsafe {
        start_access(
            data,
            len,
            context,
            cancelled,
            complete.map(Completion::Access),
        )
    }
}

unsafe fn start_access(
    data: *const u8,
    len: usize,
    context: *mut c_void,
    cancelled: SystemPermissionsCancel,
    complete: Option<Completion>,
) -> bool {
    let (Some(cancelled), Some(complete)) = (cancelled, complete) else {
        return false;
    };
    let pending = Arc::new(Pending(Mutex::new(Some(Callbacks {
        context,
        cancelled,
        complete,
    }))));
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The caller provides a readable UTF-8 JSON buffer, checked
        // against the length and null constraints of the shared input routine.
        let arguments = decode(unsafe { input(data, len)? })?;
        access(arguments, &pending)
    }))
    .unwrap_or(Err(Error::Panic));
    if let Err(error) = result {
        pending.finish(Err(error));
    }
    true
}

#[cfg(target_os = "macos")]
fn access(arguments: Arguments, pending: &Arc<Pending>) -> Result<(), Error> {
    let cancellation = Arc::clone(pending);
    let completion = Arc::clone(pending);
    system_permissions_macos::access_async(
        &arguments.permission,
        arguments.options.as_ref(),
        arguments.request,
        move || cancellation.cancelled(),
        move |result| completion.finish(Ok(result)),
    )
}

#[cfg(not(target_os = "macos"))]
fn access(arguments: Arguments, pending: &Arc<Pending>) -> Result<(), Error> {
    let Arguments {
        permission,
        options,
        request: _request,
    } = arguments;
    options.unwrap_or(Options::None).validate_for(&permission)?;
    let value = if pending.cancelled() {
        PermissionResult::Supported {
            value: permissions_core::Status::Unknown,
        }
    } else {
        PermissionResult::Failed {
            error: OperationError::ApiUnavailable,
        }
    };
    pending.finish(Ok(value));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_permissions_access_result_free;

    #[test]
    fn typed_pending_transfers_one_fallback_owner_when_last_reference_is_dropped() {
        unsafe extern "C" fn cancelled(_: *mut c_void) -> bool {
            false
        }

        unsafe extern "C" fn complete(
            context: *mut c_void,
            result: *mut SystemPermissionsAccessResult,
        ) {
            unsafe { (*context.cast::<Vec<*mut SystemPermissionsAccessResult>>()).push(result) };
        }

        let mut owners: Vec<*mut SystemPermissionsAccessResult> = Vec::new();
        let pending = Arc::new(Pending(Mutex::new(Some(Callbacks {
            context: std::ptr::from_mut(&mut owners).cast(),
            cancelled,
            complete: Completion::Access(complete),
        }))));
        let late = Arc::clone(&pending);
        drop(pending);
        assert!(owners.is_empty());
        drop(late);
        assert_eq!(owners.len(), 1);
        let result = owners[0];
        assert!(!result.is_null());
        unsafe {
            assert_eq!(
                (*result).0,
                PermissionResult::Failed {
                    error: OperationError::ApiUnavailable,
                }
            );
            system_permissions_access_result_free(result);
        }
    }
}
