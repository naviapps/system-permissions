use system_permissions::{Error, Permission, open_settings, request, status, support};

fn all() -> Vec<Permission> {
    vec![
        Permission::Accessibility,
        Permission::AppManagement,
        Permission::automation("com.example.not-running"),
        Permission::Bluetooth,
        Permission::Calendars,
        Permission::CalendarsAddOnly,
        Permission::Camera,
        Permission::Clipboard,
        Permission::Contacts,
        Permission::EventPosting,
        Permission::FilesAndFolders,
        Permission::FullDiskAccess,
        Permission::InputMonitoring,
        Permission::LocalNetwork,
        Permission::Location,
        Permission::MediaLibrary,
        Permission::Microphone,
        Permission::Notifications,
        Permission::Photos,
        Permission::PhotosAddOnly,
        Permission::Reminders,
        Permission::ScreenRecording,
        Permission::SpeechRecognition,
        Permission::SystemAudioRecording,
    ]
}

fn assert_not_started(permission: &Permission, expected: Error) {
    assert_eq!(
        request(permission, |_| panic!("the callback ran")),
        Err(expected),
        "{permission:?}"
    );
}

#[test]
fn support_matches_the_operations() {
    for permission in all() {
        let support = support(&permission);
        assert_eq!(
            status(&permission) != Err(Error::Unsupported),
            support.status,
            "{permission:?}"
        );
        if !support.request {
            assert_not_started(&permission, Error::Unsupported);
        }
        if !support.open_settings {
            assert_eq!(open_settings(&permission), Err(Error::Unsupported));
        }
    }
}

#[test]
fn malformed_bundle_ids_stop_before_the_system() {
    for id in [
        "",
        "TextEdit",
        "com..apple",
        ".com.apple",
        "com.-apple",
        " com.apple.TextEdit",
        "/Applications/TextEdit.app",
        "com.apple.*",
        "com.example.\u{212a}ey",
        &format!("com.{}", "x".repeat(255)),
    ] {
        let permission = Permission::automation(id);
        assert_eq!(status(&permission), Err(Error::InvalidBundleId), "{id:?}");
        assert_eq!(open_settings(&permission), Err(Error::InvalidBundleId));
        assert_not_started(&permission, Error::InvalidBundleId);
    }
}

#[test]
fn bundle_ids_can_have_underscores() {
    let permission = Permission::automation("com.apple.Image_Capture");
    assert_ne!(status(&permission), Err(Error::InvalidBundleId));
}

#[cfg(target_os = "macos")]
mod macos {
    use system_permissions::Status;

    use super::*;

    // Test binaries have no Info.plist, so none of these requests can prompt.
    #[test]
    fn requests_without_a_usage_description_never_reach_the_system() {
        for permission in all() {
            match permission.usage_description_key() {
                Some(key) if support(&permission).request => {
                    assert_not_started(&permission, Error::MissingUsageDescription(key));
                }
                _ => {}
            }
        }
    }

    #[test]
    fn notifications_need_an_application_bundle() {
        assert_eq!(status(&Permission::Notifications), Err(Error::Unavailable));
        assert_not_started(&Permission::Notifications, Error::Unavailable);
    }

    #[test]
    fn settings_open_from_the_main_thread_only() {
        // With one test thread, tests run on the main thread.
        let result = std::thread::spawn(|| open_settings(&Permission::Camera)).join();
        assert_eq!(result.unwrap(), Err(Error::MainThreadRequired));
    }

    #[test]
    fn full_disk_access_is_granted_or_missing() {
        assert!(matches!(
            status(&Permission::FullDiskAccess),
            Ok(Status::Granted | Status::NotGranted)
        ));
    }
}

#[cfg(windows)]
#[test]
fn windows_does_not_restrict_control_of_other_applications() {
    use system_permissions::Status;

    for permission in [
        Permission::Accessibility,
        Permission::Clipboard,
        Permission::EventPosting,
        Permission::InputMonitoring,
    ] {
        assert_eq!(status(&permission), Ok(Status::NotRequired));
    }
    assert!(Status::NotRequired.allows_access());
}
