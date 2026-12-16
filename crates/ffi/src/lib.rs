//! C ownership and synchronization boundary; native effects never run under this mutex.
use permissions_core::{
    Descriptor, Error, MAX_INPUT_BYTES, MAX_PERMISSIONS, OperationError, PermissionResult, Request,
    Store, decode, parse_store,
};
use serde::{Serialize, Serializer};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};

mod asynchronous;
mod platform;
mod refresh;
pub use asynchronous::{
    SystemPermissionsAccessCompletion, SystemPermissionsCancel, SystemPermissionsCompletion,
    system_permissions_macos_access_async, system_permissions_macos_access_result_async,
};
pub use refresh::{
    SystemPermissionsRefreshBatch, SystemPermissionsRefreshCompletion,
    system_permissions_macos_store_refresh_all_async, system_permissions_store_complete_refresh,
};

/// Native C ABI version.
pub const SYSTEM_PERMISSIONS_ABI_VERSION: u32 = 16u32;

fn dispatch<S: Serializer>(input: &[u8], serializer: S) -> Result<S::Ok, Error> {
    match decode::<Request>(input) {
        Ok(request) => request.write_reply(serializer),
        Err(Error::InvalidJson) => decode::<platform::NativeCommand>(input)?.dispatch(serializer),
        Err(error) => Err(error),
    }
}

pub struct SystemPermissionsResult {
    status: u32,
    data: Vec<u8>,
}

pub struct SystemPermissionsAccessResult(PermissionResult);

impl SystemPermissionsAccessResult {
    unsafe fn borrow<'a>(result: *const Self) -> Result<&'a Self, Error> {
        if result.is_null() || !result.is_aligned() {
            return Err(Error::InvalidBuffer);
        }
        Ok(unsafe { &*result })
    }
}

#[repr(C)]
pub struct SystemPermissionsResultView {
    pub status: u32,
    pub data: *const u8,
    pub length: usize,
}

#[derive(Clone)]
pub struct SystemPermissionsStore {
    state: Arc<Mutex<Store>>,
}

impl SystemPermissionsStore {
    unsafe fn borrow<'a>(store: *mut Self) -> Result<&'a Self, Error> {
        if store.is_null() || !store.is_aligned() {
            return Err(Error::InvalidBuffer);
        }
        Ok(unsafe { &*store })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Store>, Error> {
        self.state.lock().map_err(|_| Error::StorePoisoned)
    }

    fn complete(
        &self,
        tokens: &[u64],
        results: Result<Option<Vec<Option<PermissionResult>>>, Error>,
    ) -> Result<Vec<u8>, Error> {
        let mut store = self.lock()?;
        match results {
            Ok(results) => encode(store.complete_reservations(tokens, results)?),
            Err(error) => {
                store.complete_reservations(tokens, None)?;
                Err(error)
            }
        }
    }
}

#[cfg(test)]
#[path = "../tests/ownership.rs"]
mod ownership;

fn contained(f: impl FnOnce() -> Result<Vec<u8>, Error>) -> *mut SystemPermissionsResult {
    let result = catch_unwind(AssertUnwindSafe(f)).unwrap_or(Err(Error::Panic));
    let (status, data) = match result {
        Ok(data) => (0, data),
        Err(error) => (
            1,
            serde_json::to_vec(&error).unwrap_or_else(|_| br#"{"error":"panic"}"#.to_vec()),
        ),
    };
    Box::into_raw(Box::new(SystemPermissionsResult { status, data }))
}

fn encode(value: impl Serialize) -> Result<Vec<u8>, Error> {
    serde_json::to_vec(&value).map_err(|_| Error::Panic)
}

fn write_bytes(
    write: impl FnOnce(&mut serde_json::Serializer<&mut Vec<u8>>) -> Result<(), Error>,
) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    write(&mut serde_json::Serializer::new(&mut bytes))?;
    Ok(bytes)
}

#[unsafe(no_mangle)]
pub extern "C" fn system_permissions_abi_version() -> u32 {
    SYSTEM_PERMISSIONS_ABI_VERSION
}

unsafe fn input<'a>(data: *const u8, len: usize) -> Result<&'a [u8], Error> {
    if len > MAX_INPUT_BYTES {
        return Err(Error::InputTooLarge);
    }
    if data.is_null() {
        return Err(Error::InvalidBuffer);
    }
    // SAFETY: The foreign caller guarantees a readable allocation; u8 has alignment one.
    Ok(unsafe { std::slice::from_raw_parts(data, len) })
}

/// Dispatches a stateless request encoded as UTF-8 JSON, up to 1 MiB.
///
/// The result is owned. Status 0 holds success JSON. Status 1 holds
/// `{"error":"typedCode",...}`. A valid `validateIdentifier` operation returns
/// success even for an invalid identifier. Its value is
/// `{"error":"validationReason"}` for an invalid identifier and `{}` otherwise.
///
/// Every request object includes an `op` containing the operation name.
/// Permission descriptors, capabilities and update entries are JSON objects.
/// Supported stateless operations and request fields follow.
///
/// - `metadata {platform,permission,options?}`
/// - `defaultOptions {platform,permission}` returns the validated descriptor's default options.
/// - `validateDescriptor {permission}`
/// - `validateDescriptors {permissions}` returns canonical descriptors in first-occurrence
///   order, rejecting inconsistent duplicates in the same request.
/// - `validateOptions {permission,options}`
/// - `allowsAccess {status}`
/// - `resultAllowsAccess {result}` validates a status result before checking access.
/// - `validateIdentifier {identifier}`
/// - `builtIns`
/// - `validateResult {result}`
/// - `admitAccess {platform,permission,request:bool,options?}` returns `{options}` when
///   admitted or `{result:status result}` for an unsupported or mismatched request.
///   Omitted options use the platform default. No host provider is called.
/// - `admitSettings {platform,permission,options?}` returns `{capability}` when
///   a destination exists or `{result:boolean Settings result}` for an unsupported
///   operation or options for a different permission. Admission returns a
///   destination or result without opening Settings.
/// - Omit `platform` in `admitAccess` or `admitSettings` to validate the input once
///   and return `{permission,macos,windows}`. The permission is canonical, and each
///   platform field has the corresponding single-platform response. Invalid options
///   fail the call before the host selects a platform.
/// - `validateSettingsResult {result}` checks a Settings result with a boolean supported value.
/// - `storeBatchLimit` returns the advisory entry limit for track and apply arrays.
///
/// Core operations have no OS effects or implicit prompting. Explicit native
/// operations run on the calling thread outside any store lock and are unavailable
/// on other platforms. The operations are listed below.
///
/// - `macosAccess {permission,options?,request}` admits the operation, selects
///   defaults for omitted options and returns the macOS status.
///   Use `request: false` for passive checks. The caller schedules explicit prompts.
/// - `macosOpenSettings {permission,options?}` admits and opens the Settings
///   destination. `macosOpenSettingsApp` opens System Settings without choosing
///   a pane. Both require the main thread and return a boolean Settings result.
/// - `windowsStatus {permission,options}` returns a status result.
/// - `windowsRequest {permission,options}` returns `{result:status result}`.
///   Desktop Windows reports direct requests as unsupported without calling the OS.
/// - `windowsOpenSettings {permission,options}` returns a boolean Settings result.
///   Calling it explicitly opens the Settings destination for a supported capability.
///
/// Panic unwinding is contained. Allocation exhaustion is subject to the process
/// allocator and is not recoverable.
///
/// # Safety
/// A nonnull input must remain readable for len bytes until this call returns.
/// The returned result owns its bytes and must be freed once, after copying its view.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn system_permissions_call(
    data: *const u8,
    len: usize,
) -> *mut SystemPermissionsResult {
    contained(|| write_bytes(|serializer| dispatch(unsafe { input(data, len)? }, serializer)))
}

/// Decodes a standalone UTF-8 JSON permission descriptor. The input budget is
/// the same as for a descriptor wrapped in the validateDescriptor command.
///
/// # Safety
/// Input is readable for len bytes. A null pointer is allowed for empty input.
/// The caller owns the result and frees it after using its borrowed bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn system_permissions_decode_descriptor(
    data: *const u8,
    len: usize,
) -> *mut SystemPermissionsResult {
    const ENVELOPE_BYTES: usize = br#"{"op":"validateDescriptor","permission":}"#.len();
    contained(|| {
        if len > MAX_INPUT_BYTES - ENVELOPE_BYTES {
            return Err(Error::InputTooLarge);
        }
        if len == 0 {
            return Err(Error::InvalidJson);
        }
        let descriptor: Descriptor = decode(unsafe { input(data, len)? })?;
        encode(descriptor.validated()?)
    })
}

/// Borrows the result status and length-delimited bytes. A null result returns
/// status 1 with an empty, null view. No NUL terminator is supplied.
///
/// # Safety
/// Result is null or a live result allocated by this library. Copy any bytes
/// that need to outlive the result before calling result_free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn system_permissions_result_view(
    result: *const SystemPermissionsResult,
) -> SystemPermissionsResultView {
    if result.is_null() || !result.is_aligned() {
        return SystemPermissionsResultView {
            status: 1,
            data: std::ptr::null(),
            length: 0,
        };
    }
    let result = unsafe { &*result };
    SystemPermissionsResultView {
        status: result.status,
        data: result.data.as_ptr(),
        length: result.data.len(),
    }
}

/// # Safety
/// Result is null or exclusively owned, live, allocated by this library and freed exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn system_permissions_result_free(result: *mut SystemPermissionsResult) {
    if !result.is_null() && result.is_aligned() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(result) })));
    }
}

/// Serializes an access result into an independently owned JSON result.
///
/// # Safety
/// A nonnull access result must be live and allocated by this library throughout
/// the call. Free the returned JSON result with `system_permissions_result_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn system_permissions_access_result_json(
    result: *const SystemPermissionsAccessResult,
) -> *mut SystemPermissionsResult {
    contained(|| {
        let result = unsafe { SystemPermissionsAccessResult::borrow(result)? };
        encode(&result.0)
    })
}

/// # Safety
/// Result is null or exclusively owned, live, allocated by this library and freed exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn system_permissions_access_result_free(
    result: *mut SystemPermissionsAccessResult,
) {
    if !result.is_null() && result.is_aligned() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(result) })));
    }
}

/// Creates an empty store.
#[unsafe(no_mangle)]
pub extern "C" fn system_permissions_store_new() -> *mut SystemPermissionsStore {
    catch_unwind(|| {
        Box::into_raw(Box::new(SystemPermissionsStore {
            state: Arc::new(Mutex::new(Store::new())),
        }))
    })
    .unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// Store is null or exclusively owned/live, with no concurrent calls or outstanding users.
/// Other store operations may be concurrent; freeing the store must be externally synchronized.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn system_permissions_store_free(store: *mut SystemPermissionsStore) {
    if !store.is_null() && store.is_aligned() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(store) })));
    }
}

/// Dispatches a store request using the same JSON and owned result contract as
/// `system_permissions_call`. Calls serialize access. No callbacks or OS effects
/// run under lock.
///
/// Supported store operations and request fields follow.
///
/// - `track {permissions}` returns `{values:[{permission,result}]}`. It replaces
///   the set, preserves retained entries and deduplicates in order.
/// - `get {permission}` returns a result or null.
/// - `begin {permission}` returns `{token:uint64 or null}`.
/// - `admit {permission,kind:"refresh"|"request"}` returns `{token:uint64 or null}`.
/// - `admitScoped {permission,options,kind:"refresh"|"request",cancelled:bool}`
///   returns `{kind:"untracked"|"invalidOptions"|"isolated"|"suppressed"}` or
///   `{kind:"stored",token:uint64}`.
/// - `admitScopedDefault {permission,platform,kind,cancelled}` admits the same work
///   using the platform's defaults and includes the resolved `options` when the
///   provider may run.
/// - `admitScopedPermission` takes the same inputs and adds the canonical tracked
///   `permission` for `isolated` and `stored` admissions.
/// - `admitAllRefreshes` returns `[{index,token:uint64}]` in tracking order.
/// - `finish {token:uint64}` returns `{finished:bool}`.
/// - `apply {updates:[{permission,token,result}],cancelled:bool}` returns
///   `{changed,accepted}`.
/// - `applyChanges` takes an `apply` batch and returns changed results as
///   `[{index,result}]`, using zero-based positions in the tracking order.
///   Cancelled or unchanged batches return an empty array.
/// - `completeScoped {update:{permission,token,result},cancelled:bool}` commits
///   and retires current scoped work, and returns the stored result. Stale work
///   can only read that result. Cancelled or untracked work returns null.
/// - `snapshot` returns `{values:[{permission,result}]}`.
///
/// Inconsistent metadata or duplicate update identities fail atomically.
/// `begin` is explicit manual ordering. It supersedes prior work and clears
/// typed request priority, even when its eventual apply is cancelled. Typed
/// admission validates the descriptor and metadata before suppressing a refresh
/// while the latest typed request is active. A typed request always supersedes
/// prior work. A null admission token denotes suppression or an untracked
/// permission. Use `get` to distinguish them. All reservations share one
/// store-global token sequence.
///
/// `admitScoped` validates options before reserving. Add-only Photos operations
/// identify an isolated scope with no token. Cancellation suppresses stored work.
/// Adapters skip provider calls for cancelled operations. `admitAllRefreshes`
/// skips pending requests and admits the remaining scopes together. Token
/// exhaustion leaves all existing work unchanged.
///
/// `finish` retires only matching current work and preserves its result. It never
/// revives earlier tokens. A stale or missing nonzero token returns false and
/// zero fails. `apply` keeps tokens reusable until superseded or finished, even
/// after a cancelled apply. Adapters finish on every terminal path. `accepted`
/// counts matching tokens, including unchanged values. Untracked or stale
/// results are filtered after full validation. Tokens are scoped to their store.
///
/// # Safety
/// Store is live for the entire call. Input is readable for len bytes. The result
/// is owned and independent of both inputs and outlives the store.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn system_permissions_store_call(
    store: *mut SystemPermissionsStore,
    data: *const u8,
    len: usize,
) -> *mut SystemPermissionsResult {
    contained(|| {
        // Only the mutex grants access to mutable state.
        let store = unsafe { SystemPermissionsStore::borrow(store)? };
        let request = parse_store(unsafe { input(data, len)? })?;
        write_bytes(|serializer| store.lock()?.write_reply(request, serializer))
    })
}

/// Retires current reservations in one transaction and returns a JSON count.
/// Stale and repeated tokens never retire more work. Zero tokens or batches
/// larger than the store's entry limit leave all reservations unchanged.
///
/// # Safety
/// Store is live throughout the call. Tokens point to count readable, aligned
/// uint64_t values unless count is zero, when a null pointer is allowed.
/// The returned result is owned and must be freed by the caller.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn system_permissions_store_finish_many(
    store: *mut SystemPermissionsStore,
    tokens: *const u64,
    count: usize,
) -> *mut SystemPermissionsResult {
    contained(|| {
        let store = unsafe { SystemPermissionsStore::borrow(store)? };
        let tokens = unsafe { token_input(tokens, count)? };
        encode(store.lock()?.finish_many(tokens)?)
    })
}

/// Retires the caller's reservations and returns the changed results in tracking order.
/// `data` is a JSON array of results or nulls in the same order as `tokens`. A null
/// item retires its reservation without publishing. Zero-length data abandons all
/// listed reservations without publishing, including after task cancellation.
/// Invalid result bytes or counts retire the listed reservations without publishing.
/// An invalid token list leaves the store unchanged. Stale tokens do nothing.
///
/// # Safety
/// Store is live throughout the call. Tokens belong to this store and point to count
/// readable, aligned uint64_t values unless count is zero. For a nonzero len, data
/// points to len readable bytes. The returned result is owned by the caller.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn system_permissions_store_complete(
    store: *mut SystemPermissionsStore,
    tokens: *const u64,
    count: usize,
    data: *const u8,
    len: usize,
) -> *mut SystemPermissionsResult {
    contained(|| {
        let store = unsafe { SystemPermissionsStore::borrow(store)? };
        let tokens = unsafe { token_input(tokens, count)? };
        let results = if len == 0 {
            Ok(None)
        } else {
            unsafe { input(data, len) }.and_then(decode).map(Some)
        };
        store.complete(tokens, results)
    })
}

/// Retires the caller's reservations and returns the changed results in tracking order.
/// Results are borrowed in the same order as tokens. A null results array abandons
/// the entire batch without publishing, including after task cancellation. A null
/// item publishes an API-unavailable result for its current reservation. Stale
/// tokens do nothing. An invalid token list leaves the store unchanged.
///
/// # Safety
/// Store is live throughout the call. Tokens belong to this store and point to count
/// readable, aligned uint64_t values unless count is zero. A nonnull results array
/// points to count readable, aligned pointers. Nonnull items are live access results
/// allocated by this library. The returned JSON result is owned by the caller.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn system_permissions_store_complete_access(
    store: *mut SystemPermissionsStore,
    tokens: *const u64,
    count: usize,
    results: *const *const SystemPermissionsAccessResult,
) -> *mut SystemPermissionsResult {
    contained(|| {
        let store = unsafe { SystemPermissionsStore::borrow(store)? };
        let tokens = unsafe { token_input(tokens, count)? };
        let results = unsafe { access_results_input(results, count) };
        store.complete(tokens, results)
    })
}

unsafe fn access_results_input(
    results: *const *const SystemPermissionsAccessResult,
    count: usize,
) -> Result<Option<Vec<Option<PermissionResult>>>, Error> {
    if results.is_null() || count == 0 {
        return Ok(None);
    }
    if !results.is_aligned() {
        return Err(Error::InvalidBuffer);
    }
    let results = unsafe { std::slice::from_raw_parts(results, count) };
    results
        .iter()
        .map(|&result| {
            let result = if result.is_null() {
                PermissionResult::Failed {
                    error: OperationError::ApiUnavailable,
                }
            } else {
                unsafe { SystemPermissionsAccessResult::borrow(result)? }
                    .0
                    .clone()
            };
            Ok(Some(result))
        })
        .collect::<Result<_, Error>>()
        .map(Some)
}

unsafe fn token_input<'a>(tokens: *const u64, count: usize) -> Result<&'a [u64], Error> {
    if count > MAX_PERMISSIONS {
        return Err(Error::LimitExceeded);
    }
    if count == 0 {
        return Ok(&[]);
    }
    if tokens.is_null() || !tokens.is_aligned() {
        return Err(Error::InvalidBuffer);
    }
    Ok(unsafe { std::slice::from_raw_parts(tokens, count) })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unwinding_is_a_typed_error_and_poison_does_not_resume_mutation() {
        unsafe {
            let result = contained(|| panic!("owned test panic"));
            let view = system_permissions_result_view(result);
            assert_eq!(view.status, 1);
            let bytes = std::slice::from_raw_parts(view.data, view.length);
            assert_eq!(bytes, br#"{"error":"panic"}"#);
            system_permissions_result_free(result);
            let store = system_permissions_store_new();
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let _guard = (*store).state.lock().unwrap();
                panic!("owned poison test");
            }));
            let request = br#"{"op":"snapshot"}"#;
            let result = system_permissions_store_call(store, request.as_ptr(), request.len());
            assert_eq!((*result).data, br#"{"error":"storePoisoned"}"#);
            system_permissions_result_free(result);
            system_permissions_store_free(store);
        }
    }
}
