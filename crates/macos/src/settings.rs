use objc2::{MainThreadMarker, rc::autoreleasepool};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSString, NSURL};
use permissions_core::{
    Descriptor, Error, MACOS_SETTINGS_APP_URL, OperationError, Options, PermissionResult, Platform,
    SettingsAdmission, SettingsResult, admit_settings,
};

const SETTINGS_APP_ID: &str = "com.apple.systempreferences";

#[derive(Debug, PartialEq, Eq)]
enum Destination<'a> {
    App,
    Pane(&'a str),
}

impl<'a> From<&'a str> for Destination<'a> {
    fn from(url: &'a str) -> Self {
        match url {
            MACOS_SETTINGS_APP_URL => Self::App,
            url => Self::Pane(url),
        }
    }
}

/// Opens the admitted Settings destination for a built-in permission. Call on the main thread.
/// The host owns custom Settings destinations.
pub fn open_settings(
    permission: &Descriptor,
    options: Option<&Options>,
) -> Result<SettingsResult, Error> {
    open_admitted(permission, options, open)
}

/// Opens the System Settings app on the main thread without selecting a pane.
pub fn open_settings_app() -> SettingsResult {
    open(Destination::App)
}

fn open_admitted(
    permission: &Descriptor,
    options: Option<&Options>,
    open: impl FnOnce(Destination<'_>) -> SettingsResult,
) -> Result<SettingsResult, Error> {
    match admit_settings(permission, Platform::Macos, options)? {
        SettingsAdmission::Complete { result } => Ok(result),
        SettingsAdmission::Open { capability } if permission.custom.is_some() => {
            Ok(SettingsResult::Unsupported { capability })
        }
        SettingsAdmission::Open { capability } => capability
            .system_settings_url
            .as_deref()
            .map(|url| open(url.into()))
            .ok_or(Error::Panic),
    }
}

fn open(destination: Destination<'_>) -> SettingsResult {
    if MainThreadMarker::new().is_none() {
        return PermissionResult::Failed {
            error: OperationError::ApiUnavailable,
        };
    }

    let opened = autoreleasepool(|_| {
        let workspace = NSWorkspace::sharedWorkspace();
        let url = match destination {
            Destination::App => workspace
                .URLForApplicationWithBundleIdentifier(&NSString::from_str(SETTINGS_APP_ID)),
            Destination::Pane(url) => NSURL::URLWithString(&NSString::from_str(url)),
        };
        url.is_some_and(|url| workspace.openURL(&url))
    });
    if opened {
        PermissionResult::Supported { value: true }
    } else {
        PermissionResult::Failed {
            error: OperationError::OpenFailed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_the_same_route_for_the_settings_app_and_permission_panes() {
        for (id, expected) in [
            ("event_posting", Destination::App),
            (
                "camera",
                Destination::Pane(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_Camera",
                ),
            ),
        ] {
            let permission = Descriptor {
                id: id.into(),
                target_application: None,
                custom: None,
            };
            assert_eq!(
                open_admitted(&permission, None, |destination| {
                    assert_eq!(destination, expected);
                    PermissionResult::Supported { value: true }
                }),
                Ok(PermissionResult::Supported { value: true })
            );
        }
    }

    #[test]
    fn custom_settings_destinations_are_owned_by_the_host() {
        use permissions_core::{Capability, Custom};

        let capability = Capability {
            supports_status_check: true,
            supports_request: true,
            system_settings_url: Some("example:settings".into()),
            requires_relaunch: false,
        };
        let permission = Descriptor {
            id: "host.custom".into(),
            target_application: None,
            custom: Some(Custom {
                capability: capability.clone(),
                usage_description_keys: Vec::new(),
            }),
        };
        assert_eq!(
            open_admitted(&permission, None, |_| panic!("custom Settings effect")),
            Ok(SettingsResult::Unsupported { capability })
        );
        assert_eq!(
            open_admitted(
                &permission,
                Some(&Options::Photos {
                    photo_access_level: permissions_core::PhotoAccessLevel::AddOnly,
                }),
                |_| panic!("invalid Options effect"),
            ),
            Ok(SettingsResult::Failed {
                error: OperationError::InvalidOptions,
            })
        );
    }
}
