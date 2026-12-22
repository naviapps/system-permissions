//! macOS permission calls. The host controls scheduling and prompts.
#![cfg(target_os = "macos")]

mod settings;
mod usage_descriptions;
pub use settings::{open_settings, open_settings_app};
pub use usage_descriptions::{missing_main_bundle_usage_descriptions, missing_usage_descriptions};

use objc2_application_services::{
    AXIsProcessTrusted, AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{CFBoolean, CFDictionary};
use objc2_core_graphics::{
    CGPreflightListenEventAccess, CGPreflightPostEventAccess, CGPreflightScreenCaptureAccess,
    CGRequestListenEventAccess, CGRequestPostEventAccess, CGRequestScreenCaptureAccess,
};
use objc2_core_services::{
    AEDeterminePermissionToAutomateTarget, errAEEventNotPermitted as EVENT_NOT_PERMITTED,
    errAEEventWouldRequireUserConsent as EVENT_NEEDS_CONSENT, typeWildCard,
};
use objc2_foundation::{NSAppleEventDescriptor, NSString};
use permissions_core::{
    AccessAdmission, Descriptor, Error, OperationError, Options, PermissionResult, Platform,
    Status, admit_access,
};

mod asynchronous;
mod authorization;
mod store;
pub use asynchronous::access_async;
pub use store::{
    MacosStore, RefreshBatch, ScopedBatch, ScopedCompletion, StoreChange, access_live,
};

const API_UNAVAILABLE: PermissionResult = PermissionResult::Failed {
    error: OperationError::ApiUnavailable,
};
const PROCESS_NOT_FOUND: i32 = -600; // procNotFound in MacErrors.h.

/// Observe system permission status on the calling thread. Also supports explicit
/// requests for Accessibility, Automation, Input Monitoring, event posting and
/// Screen Recording. Other requests and notifications use asynchronous framework
/// callbacks. Keep Automation off the main thread.
/// Omitted options use the platform defaults.
/// Custom permissions report unsupported; the host owns their effects.
/// Before requesting event posting, the host checks whether a grant exists and
/// whether the request is still wanted.
pub fn access(
    permission: &Descriptor,
    options: Option<&Options>,
    request: bool,
) -> Result<PermissionResult, Error> {
    let options = match admit_access(permission, Platform::Macos, request, options)? {
        AccessAdmission::Complete { result } => return Ok(result),
        AccessAdmission::Proceed { options } => options,
    };
    access_admitted(permission, options, request)
}

fn access_admitted(
    permission: &Descriptor,
    options: Options,
    request: bool,
) -> Result<PermissionResult, Error> {
    if let Some(custom) = &permission.custom {
        return Ok(PermissionResult::Unsupported {
            capability: custom.capability.clone(),
        });
    }
    let granted = match (permission.id.as_str(), request) {
        ("accessibility", false) => {
            // SAFETY: This query takes no arguments and has no thread affinity.
            unsafe { AXIsProcessTrusted() }
        }
        ("accessibility", true) => request_accessibility(),
        ("input_monitoring", false) => CGPreflightListenEventAccess(),
        ("input_monitoring", true) => CGRequestListenEventAccess(),
        ("event_posting", request) => event_posting_granted(request),
        ("screen_recording", false) => CGPreflightScreenCaptureAccess(),
        ("screen_recording", true) => CGRequestScreenCaptureAccess(),
        ("automation", prompt) => {
            let target = permission
                .target_application
                .as_deref()
                .ok_or(Error::InvalidTargetApplication)?;
            return Ok(automation_access(target, prompt));
        }
        (permission, false) => return Ok(authorization::observe(permission, options)),
        _ => return Ok(API_UNAVAILABLE),
    };
    Ok(boolean_status(granted))
}

fn boolean_status(granted: bool) -> PermissionResult {
    PermissionResult::Supported {
        value: if granted {
            Status::Granted
        } else {
            Status::Denied
        },
    }
}

fn event_posting_granted(request: bool) -> bool {
    if request {
        CGRequestPostEventAccess()
    } else {
        CGPreflightPostEventAccess()
    }
}

fn request_accessibility() -> bool {
    // SAFETY: This is the system-provided CFString used as the prompt option key.
    let key = unsafe { kAXTrustedCheckOptionPrompt };
    let options = CFDictionary::from_slices(&[key], &[CFBoolean::new(true)]);
    // SAFETY: Application Services expects a CFString key and a CFBoolean value.
    unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) }
}

fn automation_access(target: &str, prompt: bool) -> PermissionResult {
    let target =
        NSAppleEventDescriptor::descriptorWithBundleIdentifier(&NSString::from_str(target));
    let address = target.aeDesc();
    if address.is_null() {
        return API_UNAVAILABLE;
    }
    // SAFETY: The live descriptor owns the non-null address for this call.
    let status = unsafe {
        AEDeterminePermissionToAutomateTarget(address, typeWildCard, typeWildCard, prompt)
    };
    automation_result(status, prompt)
}

fn automation_result(status: i32, prompt: bool) -> PermissionResult {
    let value = match status {
        0 => Status::Granted,
        EVENT_NOT_PERMITTED => Status::Denied,
        EVENT_NEEDS_CONSENT => Status::NotDetermined,
        PROCESS_NOT_FOUND if !prompt => Status::Unknown,
        _ => return API_UNAVAILABLE,
    };
    PermissionResult::Supported { value }
}

#[cfg(test)]
mod tests;
