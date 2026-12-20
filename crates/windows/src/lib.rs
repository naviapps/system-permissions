//! Windows effects for the current process. Construction and metadata never prompt.
//!
//! AppCapability is available from Windows 10 1903. This adapter conservatively requires
//! package identity; it does not infer grants for unpackaged desktop processes. Packaged
//! callers must declare webcam, microphone or location as appropriate. NotDeclaredByApp
//! maps to Restricted, independently of the user's privacy choice. Accessibility, input
//! injection and screen capture have no universal privacy toggle represented here.
//!
//! Desktop Windows hosts may open the privacy Settings page. Direct consent requests
//! are unsupported because the WinRT consent UI requires a UWP CoreWindow.
#[cfg(any(windows, test))]
use permissions_core::Status;
use permissions_core::{
    Descriptor, Error, OperationError, Options, PermissionResult, SettingsResult, WindowsPrivacy,
    windows_privacy,
};

fn failed<T>(error: OperationError) -> PermissionResult<T> {
    PermissionResult::Failed { error }
}

// The numerical values are the published AppCapabilityAccessStatus contract. Unknown
// future values stay unknown; an absent declaration never means the user granted access.
#[cfg(any(windows, test))]
fn access_status(value: i32) -> Status {
    match value {
        0 | 1 => Status::Restricted,
        2 => Status::Denied,
        3 => Status::NotDetermined,
        4 => Status::Granted,
        _ => Status::Unknown,
    }
}

/// Nonprompting privacy status for the current process only.
pub fn status(permission: &Descriptor, options: &Options) -> PermissionResult {
    with_privacy(permission, options, ValidatedPrivacy::status)
}

/// Reports that this desktop adapter cannot request consent, without invoking the OS.
pub fn request(permission: &Descriptor, options: &Options) -> PermissionResult {
    with_privacy(permission, options, ValidatedPrivacy::request)
}

/// Opens only the built-in permission's shared Rust settings URL, on explicit host call.
/// A successful launch returns true and is never stored as permission status.
pub fn open_settings(permission: &Descriptor, options: &Options) -> SettingsResult {
    with_privacy(permission, options, ValidatedPrivacy::open_settings)
}

fn with_privacy<'a, T>(
    permission: &'a Descriptor,
    options: &Options,
    effect: impl FnOnce(ValidatedPrivacy<'a>) -> PermissionResult<T>,
) -> PermissionResult<T> {
    ValidatedPrivacy::new(permission, options)
        .map_or_else(|_| failed(OperationError::InvalidOptions), effect)
}

/// An admitted Windows effect or fallback. Bindings can preserve the Rust contract
/// error from admission and use the same resolved capability without validating twice.
pub struct ValidatedPrivacy<'a>(WindowsPrivacy<'a>);

impl<'a> ValidatedPrivacy<'a> {
    pub fn new(permission: &'a Descriptor, options: &Options) -> Result<Self, Error> {
        windows_privacy(permission, options).map(Self)
    }

    pub fn status(self) -> PermissionResult {
        self.run(|name, _| native::status(name))
    }

    pub fn request(self) -> PermissionResult {
        let mut capability = self.0.capability();
        capability.supports_request = false;
        PermissionResult::Unsupported { capability }
    }

    pub fn open_settings(self) -> SettingsResult {
        self.run(|_, url| native::open_settings(url))
    }

    fn run<T>(self, effect: impl FnOnce(&str, &str) -> PermissionResult<T>) -> PermissionResult<T> {
        match self.0 {
            WindowsPrivacy::AppCapability { name, settings_url } => effect(name, settings_url),
            privacy => PermissionResult::Unsupported {
                capability: privacy.capability(),
            },
        }
    }
}

#[cfg(windows)]
mod native;
#[cfg(not(windows))]
mod native {
    use super::*;
    pub(super) use unavailable as open_settings;
    pub(super) use unavailable as status;

    pub(super) fn unavailable<T>(_: &str) -> PermissionResult<T> {
        failed(OperationError::ApiUnavailable)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_all_access_states_without_inventing_grants() {
        assert_eq!(access_status(0), Status::Restricted);
        assert_eq!(access_status(1), Status::Restricted);
        assert_eq!(access_status(2), Status::Denied);
        assert_eq!(access_status(3), Status::NotDetermined);
        assert_eq!(access_status(4), Status::Granted);
        assert_eq!(access_status(5), Status::Unknown);
        assert_eq!(access_status(-1), Status::Unknown);
    }

    #[test]
    fn unsupported_desktop_privileges_do_not_report_status() {
        for id in [
            "accessibility",
            "input_monitoring",
            "event_posting",
            "screen_recording",
            "full_disk_access",
        ] {
            let permission = Descriptor::built_in(id).unwrap();
            assert!(matches!(
                status(&permission, &Options::None),
                PermissionResult::Unsupported { .. }
            ));
        }
        let automation = Descriptor {
            id: "automation".into(),
            target_application: Some("com.example.fixture".into()),
            custom: None,
        };
        assert!(matches!(
            status(&automation, &Options::None),
            PermissionResult::Unsupported { .. }
        ));
    }

    #[test]
    fn desktop_requests_never_prompt_and_preserve_settings() {
        for (id, page) in [
            ("camera", "ms-settings:privacy-webcam"),
            ("microphone", "ms-settings:privacy-microphone"),
            ("location", "ms-settings:privacy-location"),
        ] {
            let permission = Descriptor::built_in(id).unwrap();
            let PermissionResult::Unsupported { capability } = request(&permission, &Options::None)
            else {
                panic!("Windows desktop must report that direct requests are unsupported");
            };
            assert!(!capability.supports_request);
            assert!(capability.supports_status_check);
            assert_eq!(capability.system_settings_url.as_deref(), Some(page));
        }
    }

    #[test]
    fn invalid_options_stop_before_any_effect() {
        let permission = Descriptor::built_in("camera").unwrap();
        let options = Options::Notifications {
            notification_options: 1,
        };
        assert_eq!(
            status(&permission, &options),
            failed(OperationError::InvalidOptions)
        );
        assert_eq!(
            open_settings(&permission, &options),
            SettingsResult::Failed {
                error: OperationError::InvalidOptions
            }
        );
        assert_eq!(
            request(&permission, &options),
            failed(OperationError::InvalidOptions)
        );
    }

    #[test]
    fn windows_privacy_uses_exact_manifest_names_and_settings_destinations() {
        for (id, name, settings_url) in [
            ("camera", "webcam", "ms-settings:privacy-webcam"),
            ("microphone", "microphone", "ms-settings:privacy-microphone"),
            ("location", "location", "ms-settings:privacy-location"),
        ] {
            let permission = Descriptor::built_in(id).unwrap();
            assert_eq!(
                windows_privacy(&permission, &Options::None),
                Ok(WindowsPrivacy::AppCapability { name, settings_url }),
            );
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn custom_capability_metadata_never_selects_a_windows_effect() {
        use permissions_core::{Capability, Custom};

        let capability = Capability {
            supports_status_check: true,
            supports_request: true,
            system_settings_url: Some("ms-settings:privacy-webcam".into()),
            requires_relaunch: true,
        };
        let permission = Descriptor {
            id: "example.camera".into(),
            target_application: None,
            custom: Some(Custom {
                capability: capability.clone(),
                usage_description_keys: Vec::new(),
            }),
        };
        assert_eq!(
            status(&permission, &Options::None),
            PermissionResult::Unsupported {
                capability: capability.clone(),
            },
        );
        assert_eq!(
            open_settings(&permission, &Options::None),
            SettingsResult::Unsupported { capability },
        );
    }
}
