use system_permissions::{
    AccessAdmission, Capability, Custom, Descriptor, Error, Options, PermissionResult, Platform,
    ScopedAdmission, Status, Store, WorkKind, admit_access, metadata,
};
// The native fixture builds both adapters on every platform.
#[cfg(all(feature = "native", not(target_os = "macos")))]
use system_permissions_macos as _;
#[cfg(all(feature = "native", not(windows)))]
use system_permissions_windows as _;

fn main() {
    let automation = Descriptor::automation("com.apple.TextEdit").unwrap();
    assert_eq!(
        metadata(&automation, Platform::Macos, None)
            .unwrap()
            .usage_description_keys,
        ["NSAppleEventsUsageDescription"]
    );

    let notifications = Descriptor::built_in("notifications").unwrap();
    let camera = Descriptor::built_in("camera").unwrap();
    let all_bits = Options::Notifications {
        notification_options: u64::MAX,
    };
    assert_eq!(all_bits.validate_for(&notifications), Ok(()));
    assert_eq!(all_bits.validate_for(&camera), Err(Error::InvalidOptions));
    assert_eq!(
        metadata(&notifications, Platform::Macos, Some(&all_bits))
            .unwrap()
            .default_options,
        Options::Notifications {
            notification_options: 7,
        }
    );

    assert_eq!(
        admit_access(&notifications, Platform::Macos, false, Some(&all_bits)),
        Ok(AccessAdmission::Proceed { options: all_bits })
    );

    let custom = Descriptor {
        id: "com.example.permission".into(),
        target_application: None,
        custom: Some(Custom {
            capability: Capability {
                supports_status_check: true,
                supports_request: true,
                system_settings_url: None,
                requires_relaunch: false,
            },
            usage_description_keys: Vec::new(),
        }),
    };
    let mut store = Store::new();
    store.track(&[camera.clone(), custom.clone()]).unwrap();
    let (admission, work) = store
        .admit_scoped(&custom, Platform::Macos, None, WorkKind::Request, false)
        .unwrap();
    let work = work.unwrap();
    assert_eq!(work.permission, &custom);
    assert_eq!(
        admit_access(work.permission, Platform::Macos, true, Some(&work.options)),
        Ok(AccessAdmission::Proceed {
            options: Options::None,
        })
    );
    assert_eq!(
        store
            .admit_scoped(&custom, Platform::Macos, None, WorkKind::Refresh, false)
            .unwrap()
            .0,
        ScopedAdmission::Suppressed
    );
    let grant = PermissionResult::Supported {
        value: Status::Granted,
    };
    let completion = store
        .complete_scoped(&custom, admission, Some(grant.clone()), false)
        .unwrap();
    assert_eq!(completion.changes.len(), 1);
    assert_eq!(completion.changes[0].index, 1);
    assert_eq!(completion.result, Some(grant.clone()));
    let stale = store
        .complete_scoped(&custom, admission, Some(PermissionResult::unknown()), false)
        .unwrap();
    assert!(stale.changes.is_empty());
    assert_eq!(stale.result, Some(grant));
    assert_eq!(
        store.get(&camera).unwrap(),
        Some(PermissionResult::unknown())
    );
    assert!(matches!(
        store
            .admit_scoped(&custom, Platform::Macos, None, WorkKind::Refresh, false)
            .unwrap()
            .0,
        ScopedAdmission::Stored { .. }
    ));

    #[cfg(all(feature = "native", target_os = "macos"))]
    {
        use std::{sync::mpsc, time::Duration};
        use system_permissions_macos::MacosStore;

        let photos = Descriptor::built_in("photos").unwrap();
        let add_only = Options::Photos {
            photo_access_level: system_permissions::PhotoAccessLevel::AddOnly,
        };
        assert_eq!(
            system_permissions_macos::missing_main_bundle_usage_descriptions(
                &photos,
                Some(&add_only),
            )
            .unwrap(),
            ["NSPhotoLibraryAddUsageDescription"]
        );

        let permission = Descriptor::built_in("input_monitoring").unwrap();
        let status = system_permissions_macos::access(&permission, None, false).unwrap();
        assert!(matches!(
            status,
            PermissionResult::Supported {
                value: Status::Granted | Status::Denied
            }
        ));

        let store = MacosStore::new();
        store.track(std::slice::from_ref(&permission)).unwrap();
        let (send, ready) = mpsc::channel();
        store.refresh_all(|| false, move |batch| send.send(batch).unwrap());
        let changes = ready
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap()
            .complete(false)
            .unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].index, 0);
        assert!(matches!(
            changes[0].result,
            PermissionResult::Supported {
                value: Status::Granted | Status::Denied
            }
        ));
        assert_eq!(
            store.get(&permission).unwrap(),
            Some(changes[0].result.clone())
        );
    }
    #[cfg(all(feature = "native", windows))]
    {
        assert_eq!(
            system_permissions_windows::status(
                &camera,
                &Options::Notifications {
                    notification_options: 1,
                },
            ),
            PermissionResult::Failed {
                error: system_permissions::OperationError::InvalidOptions,
            }
        );
        println!("Native Rust Windows status rejected incompatible camera options.");
    }
    #[cfg(feature = "native")]
    println!("Native Rust Git SystemPermissions consumer passed.");
    #[cfg(not(feature = "native"))]
    println!("Portable Rust Git SystemPermissions consumer passed.");
}
