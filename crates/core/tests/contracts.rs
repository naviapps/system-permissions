use serde::Deserialize;
use serde_json::{Value, json};
use system_permissions::*;

fn descriptor(value: Value) -> Descriptor {
    serde_json::from_value(value).unwrap()
}

fn built_in(id: &str) -> Descriptor {
    if id == "automation" {
        Descriptor::automation("com.apple.TextEdit").unwrap()
    } else {
        Descriptor::built_in(id).unwrap()
    }
}

fn custom(id: &str) -> Descriptor {
    descriptor(json!({"id":id,"custom":{
        "capability":{"supportsStatusCheck":true,"supportsRequest":false,"requiresRelaunch":false},
        "usageDescriptionKeys":["NSCameraUsageDescription"]
    }}))
}

#[test]
fn built_ins_are_unique_and_automation_requires_a_target() {
    assert_eq!(BUILT_IN_IDS.len(), 25);
    assert_eq!(BUILT_IN_IDS.first(), Some(&"accessibility"));
    assert_eq!(BUILT_IN_IDS.last(), Some(&"event_posting"));
    let ids: std::collections::HashSet<_> = BUILT_IN_IDS.iter().collect();
    assert_eq!(ids.len(), BUILT_IN_IDS.len());
    for id in BUILT_IN_IDS {
        let permission = built_in(id);
        assert_eq!(permission.id, id);
        assert_eq!(permission.validated().unwrap(), permission);
    }
    assert_eq!(
        Descriptor::built_in("automation"),
        Err(Error::InvalidTargetApplication)
    );
}

#[test]
fn custom_identifier_reasons_and_precedence_match_the_original_contract() {
    use IdentifierValidationError::*;
    for (id, reason) in [
        ("", Empty),
        ("camera", Reserved),
        ("custom", MissingNamespace),
        ("custom.", EmptySegment),
        ("custom..permission", EmptySegment),
        ("custom.-permission", InvalidSegmentBoundary),
        ("custom.permission_", InvalidSegmentBoundary),
        ("custom.permission-", InvalidSegmentBoundary),
        ("Com.Example", InvalidCharacter),
        ("custom/permission", InvalidCharacter),
        ("com.é", InvalidCharacter),
        (" custom.id", InvalidCharacter),
    ] {
        assert_eq!(validate_identifier(id), Some(reason), "{id:?}");
    }
    for id in BUILT_IN_IDS {
        assert_eq!(validate_identifier(id), Some(Reserved));
    }
    for id in ["com.example.permission", "custom.permission_1-alpha", "1.2"] {
        assert_eq!(validate_identifier(id), None, "{id:?}");
    }
}

#[test]
fn descriptors_require_targeted_automation_and_reject_mixed_payloads() {
    let target = built_in("automation");
    assert_eq!(
        target,
        descriptor(json!({"id":"automation","targetApplication":"com.apple.TextEdit"}))
    );
    for bad in [
        "",
        "com..apple",
        "Safari",
        " com.apple.Safari",
        "com.apple.Safari ",
        "/Applications/Safari.app",
        "https://example.com",
        "com.apple.*",
        "com.apple.\nSafari",
        "com.example.\u{212a}eyboard",
    ] {
        assert_eq!(
            Descriptor::automation(bad),
            Err(Error::InvalidTargetApplication),
            "{bad:?}"
        );
        let mut target = target.clone();
        target.target_application = Some(bad.into());
        assert_eq!(
            target.validated(),
            Err(Error::InvalidTargetApplication),
            "{bad:?}"
        );
    }
    let host = custom("com.test.camera").custom.unwrap();
    for value in [
        json!({"id":"missing"}),
        json!({"id":"camera","targetApplication":"com.apple.Safari"}),
        json!({"id":"camera","custom":host}),
        json!({"id":"automation","targetApplication":"com.apple.Safari","custom":host}),
        json!({"id":"com.test.custom"}),
        json!({"id":"com.test.custom","targetApplication":"com.apple.Safari","custom":host}),
    ] {
        assert!(descriptor(value).validated().is_err());
    }
    assert_eq!(
        descriptor(json!({"id":"x".repeat(1025)})).validated(),
        Err(Error::LimitExceeded)
    );
}

#[test]
fn custom_metadata_is_host_owned_and_canonical_usage_keys_preserve_first_order() {
    let mut permission = custom("com.example.permission");
    permission.custom.as_mut().unwrap().usage_description_keys = [
        "NSCameraUsageDescription",
        "HostUsageKey",
        "NSCameraUsageDescription",
    ]
    .map(String::from)
    .into();
    let canonical = permission.validated().unwrap().custom.unwrap();
    assert_eq!(
        canonical.usage_description_keys,
        ["NSCameraUsageDescription", "HostUsageKey"]
    );
    for platform in [Platform::Macos, Platform::Windows] {
        let metadata = metadata(&permission, platform, None).unwrap();
        assert_eq!(metadata.capability, canonical.capability);
        assert_eq!(
            metadata.usage_description_keys,
            canonical.usage_description_keys
        );
    }
    for url in [
        "relative/path",
        "",
        "1scheme:settings",
        "x-test:",
        "x-test:bad settings",
    ] {
        permission
            .custom
            .as_mut()
            .unwrap()
            .capability
            .system_settings_url = Some(url.into());
        assert_eq!(permission.validated(), Err(Error::InvalidDescriptor));
    }
}

#[test]
fn usage_description_keys_preserve_exact_text_order_and_bounds() {
    let mut permission = custom("com.example.permission");
    for (keys, expected) in [
        (
            [
                "HostUsageKey",
                "Fixture\u{e9}",
                "Fixturee\u{301}",
                "HostUsageKey",
                "Fixture😀",
            ]
            .map(String::from)
            .into(),
            Ok([
                "HostUsageKey",
                "Fixture\u{e9}",
                "Fixturee\u{301}",
                "Fixture😀",
            ]
            .map(String::from)
            .into()),
        ),
        (vec![], Ok(vec![])),
        (
            vec!["HostUsageKey".into(); 64],
            Ok(vec!["HostUsageKey".into()]),
        ),
        (vec!["HostUsageKey".into(); 65], Err(Error::LimitExceeded)),
        (vec!["é".repeat(512)], Ok(vec!["é".repeat(512)])),
        (vec!["é".repeat(513)], Err(Error::InvalidDescriptor)),
        (vec!["".into()], Err(Error::InvalidDescriptor)),
        (vec![" HostUsageKey".into()], Err(Error::InvalidDescriptor)),
        (
            vec!["HostUsageKey\u{00a0}".into()],
            Err(Error::InvalidDescriptor),
        ),
        (vec!["Host\nUsageKey".into()], Err(Error::InvalidDescriptor)),
    ] {
        permission.custom.as_mut().unwrap().usage_description_keys = keys;
        assert_eq!(
            permission
                .validated()
                .map(|value| value.custom.unwrap().usage_description_keys),
            expected
        );
    }
}

#[test]
fn usage_description_key_json_rejects_unpaired_surrogates() {
    let parse = |keys: &str| {
        let input = format!(
            r#"{{"id":"com.example.permission","custom":{{"capability":{{"supportsStatusCheck":true,"supportsRequest":false,"requiresRelaunch":false}},"usageDescriptionKeys":{keys}}}}}"#
        );
        serde_json::from_str::<Descriptor>(&input)
    };
    for keys in [r#"["Host\uD800"]"#, r#"["Host\uDC00"]"#] {
        assert!(parse(keys).is_err());
    }
    let permission = parse(r#"["Host\uFFFD","Host\uD83D\uDE00"]"#)
        .unwrap()
        .validated()
        .unwrap();
    assert_eq!(
        permission.custom.unwrap().usage_description_keys,
        ["Host\u{fffd}", "Host😀"]
    );
}

#[test]
fn macos_metadata_keeps_settings_support_usage_and_relaunch_contracts() {
    let keys = [
        ("camera", "NSCameraUsageDescription"),
        ("microphone", "NSMicrophoneUsageDescription"),
        ("contacts", "NSContactsUsageDescription"),
        ("calendars", "NSCalendarsFullAccessUsageDescription"),
        ("reminders", "NSRemindersFullAccessUsageDescription"),
        ("photos", "NSPhotoLibraryUsageDescription"),
        ("speech_recognition", "NSSpeechRecognitionUsageDescription"),
        ("location", "NSLocationUsageDescription"),
        ("bluetooth", "NSBluetoothAlwaysUsageDescription"),
        ("local_network", "NSLocalNetworkUsageDescription"),
        ("media_library", "NSAppleMusicUsageDescription"),
        ("system_audio_capture", "NSAudioCaptureUsageDescription"),
        ("desktop_folder", "NSDesktopFolderUsageDescription"),
        ("documents_folder", "NSDocumentsFolderUsageDescription"),
        ("downloads_folder", "NSDownloadsFolderUsageDescription"),
        ("network_volumes", "NSNetworkVolumesUsageDescription"),
        ("removable_volumes", "NSRemovableVolumesUsageDescription"),
        (
            "file_provider_domain",
            "NSFileProviderDomainUsageDescription",
        ),
        ("automation", "NSAppleEventsUsageDescription"),
    ];
    let direct = [
        "input_monitoring",
        "event_posting",
        "automation",
        "accessibility",
        "screen_recording",
        "camera",
        "microphone",
        "contacts",
        "calendars",
        "reminders",
        "photos",
        "speech_recognition",
        "notifications",
    ];
    for id in BUILT_IN_IDS {
        let permission = built_in(id);
        let value = metadata(&permission, Platform::Macos, None).unwrap();
        assert!(
            value
                .capability
                .system_settings_url
                .as_ref()
                .unwrap()
                .starts_with("x-apple.systempreferences:")
        );
        assert_eq!(
            value.capability.supports_status_check,
            direct.contains(&id),
            "{id}"
        );
        assert_eq!(
            value.capability.supports_request,
            direct.contains(&id),
            "{id}"
        );
        assert_eq!(
            value.capability.requires_relaunch,
            ["input_monitoring", "screen_recording", "full_disk_access"].contains(&id)
        );
        let expected: Vec<String> = keys
            .iter()
            .filter(|(name, _)| *name == id)
            .map(|(_, key)| key.to_string())
            .collect();
        assert_eq!(value.usage_description_keys, expected, "{id}");
    }
    for (id, destination) in [
        (
            "accessibility",
            "com.apple.preference.security?Privacy_Accessibility",
        ),
        ("event_posting", "com.apple.systempreferences"),
        (
            "notifications",
            "com.apple.preference.notifications?Notifications",
        ),
        (
            "documents_folder",
            "com.apple.preference.security?Privacy_FilesAndFolders",
        ),
    ] {
        let actual = metadata(&Descriptor::built_in(id).unwrap(), Platform::Macos, None)
            .unwrap()
            .capability
            .system_settings_url;
        assert_eq!(
            actual,
            Some(format!("x-apple.systempreferences:{destination}"))
        );
    }
}

#[test]
fn windows_does_not_invent_macos_authorization_or_usage_descriptions() {
    for id in BUILT_IN_IDS {
        let permission = built_in(id);
        let value = metadata(&permission, Platform::Windows, None).unwrap();
        assert!(value.usage_description_keys.is_empty());
        assert!(!value.capability.requires_relaunch);
        let expected_url = match id {
            "camera" => Some("ms-settings:privacy-webcam"),
            "microphone" => Some("ms-settings:privacy-microphone"),
            "location" => Some("ms-settings:privacy-location"),
            _ => None,
        };
        assert_eq!(
            value.capability.system_settings_url.as_deref(),
            expected_url,
            "{id}"
        );
        assert_eq!(
            value.capability.supports_status_check,
            expected_url.is_some(),
            "{id}"
        );
        assert!(!value.capability.supports_request, "{id}");
        assert_eq!(
            admit_access(&permission, Platform::Windows, true, None),
            Ok(AccessAdmission::Complete {
                result: PermissionResult::Unsupported {
                    capability: value.capability
                },
            }),
            "{id}"
        );
    }
}

#[test]
fn direct_admission_agrees_with_platform_metadata() {
    let mut descriptors: Vec<_> = BUILT_IN_IDS.iter().map(|&id| built_in(id)).collect();
    for (status, request) in [(true, false), (false, true), (false, false), (true, true)] {
        let mut permission = custom("com.example.access");
        permission.custom.as_mut().unwrap().capability = Capability {
            supports_status_check: status,
            supports_request: request,
            system_settings_url: Some("app-settings:privacy".into()),
            requires_relaunch: true,
        };
        descriptors.push(permission);
    }
    let option_cases = [
        None,
        Some(Options::None),
        Some(Options::Notifications {
            notification_options: u64::MAX,
        }),
        Some(Options::Photos {
            photo_access_level: PhotoAccessLevel::AddOnly,
        }),
    ];
    for platform in [Platform::Macos, Platform::Windows] {
        for permission in &descriptors {
            for options in &option_cases {
                let metadata = metadata(permission, platform, options.as_ref());
                for request in [false, true] {
                    let expected = match &metadata {
                        Err(Error::InvalidOptions) => AccessAdmission::Complete {
                            result: PermissionResult::Failed {
                                error: OperationError::InvalidOptions,
                            },
                        },
                        Ok(data) => {
                            let supported = if request {
                                data.capability.supports_request
                            } else {
                                data.capability.supports_status_check
                            };
                            if supported {
                                AccessAdmission::Proceed {
                                    options: options
                                        .as_ref()
                                        .unwrap_or(&data.default_options)
                                        .clone(),
                                }
                            } else {
                                AccessAdmission::Complete {
                                    result: PermissionResult::Unsupported {
                                        capability: data.capability.clone(),
                                    },
                                }
                            }
                        }
                        Err(error) => panic!("unexpected metadata error: {error}"),
                    };
                    assert_eq!(
                        admit_access(permission, platform, request, options.as_ref()),
                        Ok(expected),
                        "{platform:?} {permission:?} {request} {options:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn direct_access_and_settings_preserve_descriptor_errors_before_option_errors() {
    let permission = descriptor(json!({"id":"automation"}));
    let options = Options::Photos {
        photo_access_level: PhotoAccessLevel::AddOnly,
    };
    assert_eq!(
        admit_access(&permission, Platform::Macos, false, Some(&options)),
        Err(Error::InvalidTargetApplication)
    );
    assert_eq!(
        admit_settings(&permission, Platform::Macos, Some(&options)),
        Err(Error::InvalidTargetApplication)
    );
}

#[test]
fn settings_admission_uses_platform_and_host_capabilities() {
    for platform in [Platform::Macos, Platform::Windows] {
        for id in BUILT_IN_IDS {
            let permission = built_in(id);
            let capability = metadata(&permission, platform, None).unwrap().capability;
            let expected = if capability.system_settings_url.is_some() {
                SettingsAdmission::Open { capability }
            } else {
                SettingsAdmission::Complete {
                    result: SettingsResult::Unsupported { capability },
                }
            };
            assert_eq!(
                admit_settings(&permission, platform, None),
                Ok(expected),
                "{platform:?} {id}"
            );
        }
    }
    let options = Options::Photos {
        photo_access_level: PhotoAccessLevel::AddOnly,
    };
    assert_eq!(
        admit_settings(
            &built_in("accessibility"),
            Platform::Windows,
            Some(&options)
        ),
        Ok(SettingsAdmission::Complete {
            result: SettingsResult::Failed {
                error: OperationError::InvalidOptions
            },
        })
    );
    let mut permission = custom("com.example.settings");
    let capability = &mut permission.custom.as_mut().unwrap().capability;
    capability.system_settings_url = Some("app-settings:privacy".into());
    let capability = capability.clone();
    assert_eq!(
        admit_settings(&permission, Platform::Windows, None),
        Ok(SettingsAdmission::Open { capability })
    );
}

#[test]
fn notification_options_preserve_all_shared_unsigned_wire_values() {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fixture {
        named_options: Vec<OptionValue>,
        combinations: Vec<OptionValue>,
        raw_masks: Vec<u64>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct OptionValue {
        raw_value: u64,
    }

    let fixture: Fixture = serde_json::from_str(include_str!("notification-options.json")).unwrap();
    let notifications = Descriptor::built_in("notifications").unwrap();
    assert_eq!(
        serde_json::to_value(
            metadata(&notifications, Platform::Macos, None)
                .unwrap()
                .default_options
        )
        .unwrap(),
        json!({"kind":"notifications","notificationOptions":7})
    );
    let masks = fixture
        .named_options
        .into_iter()
        .chain(fixture.combinations)
        .map(|value| value.raw_value)
        .chain(fixture.raw_masks);
    for mask in masks {
        let payload = json!({"kind":"notifications","notificationOptions":mask});
        let options: Options = serde_json::from_value(payload.clone()).unwrap();
        assert_eq!(
            options,
            Options::Notifications {
                notification_options: mask
            }
        );
        assert_eq!(options.validate_for(&notifications), Ok(()));
        assert_eq!(serde_json::to_value(&options).unwrap(), payload);
    }
}

#[test]
fn option_metadata_uses_photo_specific_keys() {
    let photos = built_in("photos");
    for (level, key) in [
        (
            PhotoAccessLevel::ReadWrite,
            "NSPhotoLibraryUsageDescription",
        ),
        (
            PhotoAccessLevel::AddOnly,
            "NSPhotoLibraryAddUsageDescription",
        ),
    ] {
        let options = Options::Photos {
            photo_access_level: level,
        };
        let value = metadata(&photos, Platform::Macos, Some(&options)).unwrap();
        assert_eq!(value.usage_description_keys, [key]);
        assert_eq!(
            value.default_options,
            Options::Photos {
                photo_access_level: PhotoAccessLevel::ReadWrite
            }
        );
    }
}

#[test]
fn option_payloads_only_apply_to_their_own_permission_domain() {
    for id in BUILT_IN_IDS {
        let permission = built_in(id);
        for (options, domain) in [
            (Options::None, None),
            (
                Options::Notifications {
                    notification_options: 0,
                },
                Some("notifications"),
            ),
            (
                Options::Photos {
                    photo_access_level: PhotoAccessLevel::AddOnly,
                },
                Some("photos"),
            ),
        ] {
            let expected = if domain.is_none_or(|domain| domain == id) {
                Ok(())
            } else {
                Err(Error::InvalidOptions)
            };
            assert_eq!(
                options.validate_for(&permission),
                expected,
                "{id}, {options:?}"
            );
        }
    }
}

#[test]
fn typed_inputs_reject_malformed_json_fields_and_values() {
    for input in [
        r#"{"id":"camera","id":"microphone"}"#,
        r#"{"id":"camera","targetApplication":null}"#,
        r#"{"id":"camera","custom":null}"#,
        r#"{"id":"camera","extra":1}"#,
    ] {
        assert!(
            serde_json::from_str::<Descriptor>(input).is_err(),
            "{input}"
        );
    }
    for input in [
        "null",
        r#"{"kind":"none","notificationOptions":7}"#,
        r#"{"kind":"notifications","notificationOptions":{"rawValue":7}}"#,
        r#"{"kind":"notifications","notificationOptions":-1}"#,
        r#"{"kind":"notifications","notificationOptions":1.0}"#,
        r#"{"kind":"photos","photoAccessLevel":"addOnly","notificationOptions":7}"#,
    ] {
        assert!(serde_json::from_str::<Options>(input).is_err(), "{input}");
    }
    assert!(serde_json::from_str::<Platform>(r#""linux""#).is_err());
}
