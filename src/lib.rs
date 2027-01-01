//! Check and request privacy permissions on macOS and Windows, and open the right settings page.
//!
//! [`status`] reads a permission without prompting, [`request`] asks the user for it, and
//! [`open_settings`] opens its page in the system settings.
//!
//! ```no_run
//! use system_permissions::{Error, Permission, Status, open_settings, request, status, support};
//!
//! fn turn_on_microphone() -> Result<(), Error> {
//!     let microphone = Permission::Microphone;
//!     match status(&microphone)? {
//!         current if current.allows_access() => println!("Ready"),
//!         Status::NotDetermined if support(&microphone).request => {
//!             // The result can arrive on any thread.
//!             request(&microphone, |result| println!("{result:?}"))?;
//!         }
//!         // Windows has no request. Some versions ask when the application first uses it.
//!         Status::NotDetermined => println!("Ready"),
//!         Status::Restricted => println!("A policy prevents access"),
//!         _ => open_settings(&microphone)?,
//!     }
//!     Ok(())
//! }
//! ```
//!
//! For some permissions, macOS only says that access is missing, not whether the user
//! refused it. [`Status::NotGranted`] keeps that apart from [`Status::Denied`].
//!
//! [`support`] tells which operations the current platform offers for a permission. On
//! platforms other than macOS and Windows, every operation returns [`Error::Unsupported`].
#![warn(missing_docs)]

mod error;
mod permission;
mod status;

#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(not(any(target_os = "macos", windows)), path = "unsupported.rs")]
mod platform;

pub use error::Error;
pub use permission::{Permission, Support};
pub use status::Status;

/// Returns the operations that the current platform offers for a permission.
pub fn support(permission: &Permission) -> Support {
    platform::support(permission)
}

/// Checks a permission without prompting.
///
/// The status belongs to the current process and can change at any time. Check again when
/// the user returns to the application.
///
/// Notifications and Apple Events on macOS, and the camera, location, microphone and
/// notifications on Windows, wait for another process. Prefer a background thread for those.
///
/// # Errors
///
/// - [`Error::Unsupported`] if the platform cannot report the permission.
/// - [`Error::InvalidBundleId`] or [`Error::TargetNotRunning`] for Apple Events.
/// - [`Error::Unavailable`] if the system gives this process no answer, such as for
///   notifications outside an application bundle on macOS, or before the first notification
///   of an application without package identity on Windows.
pub fn status(permission: &Permission) -> Result<Status, Error> {
    permission.validate()?;
    platform::status(permission)
}

/// Asks the user for a permission. Call it only after an explicit user action.
///
/// `complete` runs at most once, on any thread, and never if this returns `Err`. It can run
/// before this returns, so do not hold a lock that it needs. Do not block on it either, since
/// the user can leave the prompt open, and macOS can skip the prompt for an application that
/// is not in use. The system does not prompt if the status is already
/// [`Granted`](Status::Granted), [`Denied`](Status::Denied) or
/// [`Restricted`](Status::Restricted), so `complete` then gets that status. It can prompt
/// again for [`NotGranted`](Status::NotGranted).
///
/// For [`Accessibility`](Permission::Accessibility),
/// [`InputMonitoring`](Permission::InputMonitoring),
/// [`EventPosting`](Permission::EventPosting) and
/// [`ScreenRecording`](Permission::ScreenRecording), macOS answers before the user does.
/// Check the [`status`] again when the user returns to the application.
///
/// Request [`Location`](Permission::Location) and [`Bluetooth`](Permission::Bluetooth) on the
/// main thread. macOS answers through its run loop, and Windows shows the prompt over the
/// application in the foreground.
///
/// # Errors
///
/// - [`Error::Unsupported`] if the platform has no prompt for the permission. Windows has one
///   for the location only.
/// - [`Error::MissingUsageDescription`] if the main bundle's Info.plist lacks the text
///   that macOS shows. macOS can end a process that asks without it.
/// - [`Error::InvalidBundleId`] for Apple Events.
/// - [`Error::MainThreadRequired`] for the location and Bluetooth on another thread than the
///   main one on macOS.
/// - [`Error::Unavailable`] if the request cannot start.
///
/// `complete` receives errors that occur later, such as [`Error::TargetNotRunning`].
pub fn request(
    permission: &Permission,
    complete: impl FnOnce(Result<Status, Error>) + Send + 'static,
) -> Result<(), Error> {
    permission.validate()?;
    platform::request(permission, complete)
}

/// Opens the system settings page for a permission. Call it only after an explicit user
/// action.
///
/// `Ok` means that the settings opened. It says nothing about the permission.
///
/// # Errors
///
/// - [`Error::Unsupported`] if the platform has no page for the permission.
/// - [`Error::InvalidBundleId`] for Apple Events.
/// - [`Error::MainThreadRequired`] on another thread than the main one on macOS.
/// - [`Error::SettingsNotOpened`] if the system could not open the page.
pub fn open_settings(permission: &Permission) -> Result<(), Error> {
    permission.validate()?;
    platform::open_settings(permission)
}

/// A system that answers without a decision could not ask the user.
#[cfg(any(target_os = "macos", windows))]
fn settled(status: Result<Status, Error>) -> Result<Status, Error> {
    match status {
        Ok(Status::NotDetermined) => Err(Error::Unavailable),
        status => status,
    }
}

#[cfg(all(doctest, target_os = "macos"))]
#[doc = include_str!("../README.md")]
struct Readme;
