use super::*;

#[test]
fn automation_preserves_the_native_decision_for_each_target() {
    for prompt in [false, true] {
        for (code, status) in [
            (0, Status::Granted),
            (EVENT_NOT_PERMITTED, Status::Denied),
            (EVENT_NEEDS_CONSENT, Status::NotDetermined),
        ] {
            assert_eq!(
                automation_result(code, prompt),
                PermissionResult::Supported { value: status }
            );
        }
        assert_eq!(automation_result(-123456, prompt), API_UNAVAILABLE);
    }
    assert_eq!(
        automation_result(PROCESS_NOT_FOUND, false),
        PermissionResult::unknown()
    );
    assert_eq!(automation_result(PROCESS_NOT_FOUND, true), API_UNAVAILABLE);
}

#[test]
fn invalid_options_are_rejected_before_native_requests() {
    let permission = Descriptor::built_in("input_monitoring").unwrap();
    let options = Options::Notifications {
        notification_options: 1,
    };
    assert_eq!(
        access(&permission, Some(&options), true).unwrap(),
        PermissionResult::Failed {
            error: OperationError::InvalidOptions
        }
    );
}

#[test]
fn native_access_leaves_custom_effects_to_the_host() {
    use permissions_core::{Capability, Custom};
    use std::sync::mpsc;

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
    let unsupported = PermissionResult::Unsupported { capability };
    let invalid = Options::Notifications {
        notification_options: 1,
    };

    for request in [false, true] {
        for (options, expected) in [
            (None, unsupported.clone()),
            (
                Some(&invalid),
                PermissionResult::Failed {
                    error: OperationError::InvalidOptions,
                },
            ),
        ] {
            assert_eq!(access(&permission, options, request), Ok(expected.clone()));
            let (send, receive) = mpsc::channel();
            access_async(
                &permission,
                options,
                request,
                || false,
                move |result| {
                    send.send(result).unwrap();
                },
            )
            .unwrap();
            assert_eq!(receive.try_recv().unwrap(), expected);
        }
    }
}

#[test]
fn usage_description_audit_checks_raw_bundle_values_in_metadata_order() {
    use objc2_foundation::NSBundle;
    use permissions_core::{Capability, Custom, PhotoAccessLevel};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "system-permissions-{}-{unique}.bundle",
        std::process::id()
    ));
    fs::create_dir(&path).unwrap();
    let fixture = Fixture(path);
    let contents = fixture.0.join("Contents");
    fs::create_dir(&contents).unwrap();
    fs::write(
        contents.join("Info.plist"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
    <key>NSCameraUsageDescription</key><string> Uses the camera </string>
    <key>NSMicrophoneUsageDescription</key><true/>
    <key>NSPhotoLibraryUsageDescription</key><string>Reads photos</string>
    <key>HostCafe&#x301;UsageDescription</key><string>Custom usage</string>
    <key>HostBlankUsageDescription</key><string>&#xA0;&#x2028;&#x3000;</string>
    <key>HostEmptyUsageDescription</key><string></string>
</dict></plist>"#,
    )
    .unwrap();
    let bundle =
        NSBundle::bundleWithPath(&NSString::from_str(fixture.0.to_str().unwrap())).unwrap();

    let custom = Descriptor {
        id: "host.custom".into(),
        target_application: None,
        custom: Some(Custom {
            capability: Capability {
                supports_status_check: false,
                supports_request: false,
                system_settings_url: None,
                requires_relaunch: false,
            },
            usage_description_keys: [
                "HostBlankUsageDescription",
                "NSCameraUsageDescription",
                "HostCaféUsageDescription",
                "NSMicrophoneUsageDescription",
                "HostEmptyUsageDescription",
                "HostAbsentUsageDescription",
                "HostBlankUsageDescription",
            ]
            .map(str::to_owned)
            .into(),
        }),
    };
    assert_eq!(
        missing_usage_descriptions(&custom, None, &bundle).unwrap(),
        [
            "HostBlankUsageDescription",
            "NSMicrophoneUsageDescription",
            "HostEmptyUsageDescription",
            "HostAbsentUsageDescription",
        ]
    );

    let photos = Descriptor::built_in("photos").unwrap();
    assert!(
        missing_usage_descriptions(&photos, None, &bundle)
            .unwrap()
            .is_empty()
    );
    let add_only = Options::Photos {
        photo_access_level: PhotoAccessLevel::AddOnly,
    };
    assert_eq!(
        missing_usage_descriptions(&photos, Some(&add_only), &bundle).unwrap(),
        ["NSPhotoLibraryAddUsageDescription"]
    );

    let accessibility = Descriptor::built_in("accessibility").unwrap();
    assert!(
        missing_usage_descriptions(&accessibility, None, &bundle)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        missing_usage_descriptions(&accessibility, Some(&add_only), &bundle),
        Err(Error::InvalidOptions)
    );
}

#[test]
fn authorization_adapters_keep_framework_specific_states_and_future_values() {
    use crate::authorization::{
        av_status, contacts_status, events_status, notification_status, photos_status,
        speech_status,
    };
    use objc2_av_foundation::AVAuthorizationStatus;
    use objc2_contacts::CNAuthorizationStatus;
    use objc2_event_kit::EKAuthorizationStatus;
    use objc2_photos::PHAuthorizationStatus;
    use objc2_speech::SFSpeechRecognizerAuthorizationStatus;
    use objc2_user_notifications::UNAuthorizationStatus;

    for (raw, status) in [
        (0, Status::NotDetermined),
        (1, Status::Restricted),
        (2, Status::Denied),
        (3, Status::Granted),
        (isize::MAX, Status::Unknown),
    ] {
        assert_eq!(av_status(AVAuthorizationStatus(raw)), status);
        assert_eq!(contacts_status(CNAuthorizationStatus(raw)), status);
    }
    assert_eq!(
        contacts_status(CNAuthorizationStatus::Limited),
        Status::Unknown
    );
    assert_eq!(
        events_status(EKAuthorizationStatus::FullAccess),
        Status::Granted
    );
    assert_eq!(
        events_status(EKAuthorizationStatus::WriteOnly),
        Status::Limited
    );
    assert_eq!(
        photos_status(PHAuthorizationStatus::Limited),
        Status::Limited
    );
    assert_eq!(
        speech_status(SFSpeechRecognizerAuthorizationStatus::Denied),
        Status::Denied,
    );
    assert_eq!(
        speech_status(SFSpeechRecognizerAuthorizationStatus::Restricted),
        Status::Restricted,
    );
    for (raw, expected) in [
        (2, Status::Granted),
        (3, Status::Provisional),
        (4, Status::Ephemeral),
        (isize::MAX, Status::Unknown),
    ] {
        assert_eq!(notification_status(UNAuthorizationStatus(raw)), expected);
    }
}
