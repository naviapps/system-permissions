use std::sync::Once;
use std::thread;

use windows::Devices::Geolocation::Geolocator;
use windows::Security::Authorization::AppCapabilityAccess::{
    AppCapability, AppCapabilityAccessStatus,
};
use windows::UI::Notifications::{NotificationSetting, ToastNotificationManager};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{GetCurrentProcessExplicitAppUserModelID, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, Result as WindowsResult, init_mta, w};

use crate::{Error, Permission, Status, Support, settled};

pub(crate) fn support(permission: &Permission) -> Support {
    Support {
        status: matches!(
            permission,
            Permission::Accessibility
                | Permission::Camera
                | Permission::Clipboard
                | Permission::EventPosting
                | Permission::InputMonitoring
                | Permission::Location
                | Permission::Microphone
                | Permission::Notifications
        ),
        request: *permission == Permission::Location,
        open_settings: settings_page(permission).is_some(),
    }
}

fn settings_page(permission: &Permission) -> Option<PCWSTR> {
    Some(match permission {
        Permission::Camera => w!("ms-settings:privacy-webcam"),
        Permission::Location => w!("ms-settings:privacy-location"),
        Permission::Microphone => w!("ms-settings:privacy-microphone"),
        Permission::Notifications => w!("ms-settings:notifications"),
        Permission::ScreenRecording => w!("ms-settings:privacy-graphicscaptureprogrammatic"),
        _ => return None,
    })
}

pub(crate) fn status(permission: &Permission) -> Result<Status, Error> {
    match permission {
        Permission::Accessibility
        | Permission::Clipboard
        | Permission::EventPosting
        | Permission::InputMonitoring => Ok(Status::NotRequired),
        Permission::Camera => capability_status("webcam"),
        Permission::Location => capability_status("location"),
        Permission::Microphone => capability_status("microphone"),
        Permission::Notifications => in_mta(notification_setting).map(notifications_from),
        _ => Err(Error::Unsupported),
    }
}

/// Needs Windows 10 version 1903.
fn capability_status(name: &str) -> Result<Status, Error> {
    in_mta(|| AppCapability::Create(&HSTRING::from(name))?.CheckAccess()).map(capability_from)
}

/// Calls WinRT on a thread of its own. On the UI thread, these calls would dispatch window
/// messages while they wait, which re-enters the application.
fn in_mta<T: Send>(call: impl FnOnce() -> WindowsResult<T> + Send) -> Result<T, Error> {
    keep_winrt();
    thread::scope(|scope| {
        thread::Builder::new()
            .name("system-permissions".into())
            .spawn_scoped(scope, call)
            .ok()?
            .join()
            .ok()?
            .ok()
    })
    .ok_or(Error::Unavailable)
}

/// The `windows` crate keeps its factories, so WinRT must never stop once it has started.
fn keep_winrt() {
    static MTA: Once = Once::new();
    MTA.call_once(|| {
        let _ = init_mta();
    });
}

/// Without package identity, Windows knows the application by the identifier that the process
/// has set, and only once it has shown a notification.
fn notification_setting() -> WindowsResult<NotificationSetting> {
    ToastNotificationManager::CreateToastNotifier()
        .or_else(|_| ToastNotificationManager::CreateToastNotifierWithId(&app_user_model_id()?))?
        .Setting()
}

fn app_user_model_id() -> WindowsResult<HSTRING> {
    // SAFETY: The function returns a NUL-terminated string that the caller frees once.
    unsafe {
        let id = GetCurrentProcessExplicitAppUserModelID()?;
        let copy = id.to_hstring();
        CoTaskMemFree(Some(id.as_ptr().cast()));
        Ok(copy)
    }
}

pub(crate) fn request(
    permission: &Permission,
    complete: impl FnOnce(Result<Status, Error>) + Send + 'static,
) -> Result<(), Error> {
    if *permission != Permission::Location {
        return Err(Error::Unsupported);
    }
    keep_winrt();
    Geolocator::RequestAccessAsync()
        .and_then(|answer| {
            answer.when(move |answer| {
                complete(match answer {
                    Ok(_) => settled(capability_status("location")),
                    Err(_) => Err(Error::Unavailable),
                });
            })
        })
        .map_err(|_| Error::Unavailable)
}

pub(crate) fn open_settings(permission: &Permission) -> Result<(), Error> {
    let page = settings_page(permission).ok_or(Error::Unsupported)?;
    // SAFETY: Both strings are static and NUL-terminated.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            page,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW reports errors as values up to 32.
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err(Error::SettingsNotOpened)
    }
}

fn capability_from(status: AppCapabilityAccessStatus) -> Status {
    match status {
        AppCapabilityAccessStatus::DeniedBySystem | AppCapabilityAccessStatus::NotDeclaredByApp => {
            Status::Restricted
        }
        AppCapabilityAccessStatus::DeniedByUser => Status::Denied,
        AppCapabilityAccessStatus::UserPromptRequired => Status::NotDetermined,
        AppCapabilityAccessStatus::Allowed => Status::Granted,
        _ => Status::Unknown,
    }
}

fn notifications_from(setting: NotificationSetting) -> Status {
    match setting {
        NotificationSetting::Enabled => Status::Granted,
        NotificationSetting::DisabledForApplication | NotificationSetting::DisabledForUser => {
            Status::Denied
        }
        NotificationSetting::DisabledByGroupPolicy | NotificationSetting::DisabledByManifest => {
            Status::Restricted
        }
        _ => Status::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_every_access_status() {
        for (raw, expected) in [
            (0, Status::Restricted),
            (1, Status::Restricted),
            (2, Status::Denied),
            (3, Status::NotDetermined),
            (4, Status::Granted),
            (5, Status::Unknown),
        ] {
            assert_eq!(capability_from(AppCapabilityAccessStatus(raw)), expected);
        }
    }

    #[test]
    fn maps_every_notification_setting() {
        for (raw, expected) in [
            (0, Status::Granted),
            (1, Status::Denied),
            (2, Status::Denied),
            (3, Status::Restricted),
            (4, Status::Restricted),
            (5, Status::Unknown),
        ] {
            assert_eq!(notifications_from(NotificationSetting(raw)), expected);
        }
    }

    #[test]
    fn capabilities_can_be_checked_again() {
        for permission in [
            Permission::Camera,
            Permission::Location,
            Permission::Microphone,
        ] {
            let first = status(&permission);
            assert!(first.is_ok(), "{permission:?}: {first:?}");
            assert_eq!(status(&permission), first);
        }
    }

    #[test]
    fn notifications_need_an_application_id() {
        assert_eq!(status(&Permission::Notifications), Err(Error::Unavailable));
    }
}
