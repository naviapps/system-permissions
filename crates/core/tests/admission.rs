mod support;

use serde_json::json;
use support::{custom, permission, update};
use system_permissions::*;

#[test]
fn latest_request_suppresses_refresh_until_finish_and_stale_finish_cannot_unblock_it() {
    let camera = permission("camera");
    let mut store = Store::new();
    store.track(std::slice::from_ref(&camera)).unwrap();
    let query = store.admit(&camera, WorkKind::Refresh).unwrap().unwrap();
    let first = store.admit(&camera, WorkKind::Request).unwrap().unwrap();
    let latest = store.admit(&camera, WorkKind::Request).unwrap().unwrap();
    assert!(query < first && first < latest);
    assert_eq!(store.admit(&camera, WorkKind::Refresh), Ok(None));
    assert_eq!(store.finish(first), Ok(false));
    assert_eq!(store.finish(query), Ok(false));
    assert_eq!(store.admit(&camera, WorkKind::Refresh), Ok(None));
    for stale in [query, first] {
        assert_eq!(
            store
                .apply(&[update(&camera, stale, Status::Denied)], false)
                .unwrap()
                .accepted,
            0
        );
    }
    for status in [Status::Granted, Status::Limited] {
        assert_eq!(
            store
                .apply(&[update(&camera, latest, status)], false)
                .unwrap()
                .accepted,
            1
        );
        assert_eq!(store.admit(&camera, WorkKind::Refresh), Ok(None));
    }
    assert_eq!(store.finish(latest), Ok(true));
    assert_eq!(store.finish(latest), Ok(false));
    assert_eq!(
        store.get(&camera).unwrap(),
        Some(PermissionResult::Supported {
            value: Status::Limited
        })
    );
    let next = store.admit(&camera, WorkKind::Refresh).unwrap().unwrap();
    assert_eq!(
        next,
        latest + 1,
        "Suppression must not consume reservation tokens"
    );
    assert_eq!(
        store
            .apply(&[update(&camera, latest, Status::Denied)], false)
            .unwrap()
            .accepted,
        0
    );
}

#[test]
fn cancelled_work_can_finish_without_resurrecting_old_tokens_or_changing_results() {
    let camera = permission("camera");
    let mut store = Store::new();
    store.track(std::slice::from_ref(&camera)).unwrap();
    let old = store.admit(&camera, WorkKind::Refresh).unwrap().unwrap();
    let request = store.admit(&camera, WorkKind::Request).unwrap().unwrap();
    let before = store.snapshot();
    assert_eq!(
        store
            .apply(&[update(&camera, request, Status::Granted)], true)
            .unwrap(),
        ApplyOutcome {
            changed: false,
            accepted: 0
        }
    );
    assert_eq!(store.admit(&camera, WorkKind::Refresh), Ok(None));
    assert_eq!(store.finish(request), Ok(true));
    for token in [old, request] {
        assert_eq!(
            store
                .apply(&[update(&camera, token, Status::Denied)], false)
                .unwrap()
                .accepted,
            0
        );
    }
    assert_eq!(store.snapshot(), before);
    let current = store.admit(&camera, WorkKind::Refresh).unwrap().unwrap();
    assert!(current > request);
    assert_eq!(store.finish(0), Err(Error::InvalidToken));
    assert_eq!(store.finish(u64::MAX), Ok(false));
    assert_eq!(
        store
            .apply(&[update(&camera, current, Status::Granted)], false)
            .unwrap()
            .accepted,
        1
    );
}

#[test]
fn manual_begin_overrides_typed_request_priority_and_tokens_remain_reusable() {
    let camera = permission("camera");
    let mut store = Store::new();
    store.track(std::slice::from_ref(&camera)).unwrap();
    let request = store.admit(&camera, WorkKind::Request).unwrap().unwrap();
    let manual = store.begin(&camera).unwrap().unwrap();
    assert!(manual > request);
    assert_eq!(store.finish(request), Ok(false));
    for status in [Status::Granted, Status::Denied] {
        assert_eq!(
            store
                .apply(&[update(&camera, manual, status)], false)
                .unwrap()
                .accepted,
            1
        );
    }
    let query = store.admit(&camera, WorkKind::Refresh).unwrap().unwrap();
    assert!(query > manual);
    assert_eq!(store.finish(manual), Ok(false));
    assert_eq!(store.finish(query), Ok(true));
    let manual = store.begin(&camera).unwrap().unwrap();
    assert_eq!(store.finish(manual), Ok(true));
    assert_eq!(
        store
            .apply(&[update(&camera, manual, Status::Granted)], false)
            .unwrap()
            .accepted,
        0
    );
}

#[test]
fn admission_validates_descriptors_and_tracked_metadata_before_suppression() {
    let permission = custom(true);
    let conflicting = custom(false);
    let invalid: Descriptor =
        serde_json::from_value(json!({"id":"automation","targetApplication":"invalid target"}))
            .unwrap();
    let mut store = Store::new();
    store.track(std::slice::from_ref(&permission)).unwrap();
    let token = store
        .admit(&permission, WorkKind::Request)
        .unwrap()
        .unwrap();
    for kind in [WorkKind::Refresh, WorkKind::Request] {
        assert_eq!(
            store.admit(&conflicting, kind),
            Err(Error::InconsistentMetadata)
        );
        assert_eq!(
            store.admit(&invalid, kind),
            Err(Error::InvalidTargetApplication)
        );
        assert_eq!(
            store.admit(&Descriptor::built_in("camera").unwrap(), kind),
            Ok(None)
        );
    }
    assert_eq!(store.admit(&permission, WorkKind::Refresh), Ok(None));
    assert_eq!(store.finish(token), Ok(true));
    assert_eq!(
        store.admit(&permission, WorkKind::Refresh),
        Ok(Some(token + 1))
    );
}

#[test]
fn requests_do_not_block_unrelated_permissions_or_automation_targets() {
    let camera = permission("camera");
    let microphone = permission("microphone");
    let first: Descriptor =
        serde_json::from_value(json!({"id":"automation","targetApplication":"com.example.First"}))
            .unwrap();
    let second: Descriptor =
        serde_json::from_value(json!({"id":"automation","targetApplication":"com.example.Second"}))
            .unwrap();
    let mut store = Store::new();
    store
        .track(&[
            camera.clone(),
            microphone.clone(),
            first.clone(),
            second.clone(),
        ])
        .unwrap();
    let camera_token = store.admit(&camera, WorkKind::Request).unwrap().unwrap();
    let first_token = store.admit(&first, WorkKind::Request).unwrap().unwrap();
    assert_eq!(store.admit(&camera, WorkKind::Refresh), Ok(None));
    assert_eq!(store.admit(&first, WorkKind::Refresh), Ok(None));
    let microphone_token = store
        .admit(&microphone, WorkKind::Refresh)
        .unwrap()
        .unwrap();
    let second_token = store.admit(&second, WorkKind::Refresh).unwrap().unwrap();
    assert_eq!(
        [camera_token, first_token, microphone_token, second_token],
        [1, 2, 3, 4]
    );
    assert_eq!(
        store
            .apply(
                &[
                    update(&microphone, microphone_token, Status::Granted),
                    update(&second, second_token, Status::Denied)
                ],
                false
            )
            .unwrap()
            .accepted,
        2
    );
    assert_eq!(
        store.get(&camera).unwrap(),
        Some(PermissionResult::unknown())
    );
    assert_eq!(
        store.get(&first).unwrap(),
        Some(PermissionResult::unknown())
    );
}

#[test]
fn tracking_preserves_retained_request_ownership_and_removal_cannot_revive_it() {
    let camera = permission("camera");
    let microphone = permission("microphone");
    let mut store = Store::new();
    store.track(&[camera.clone(), microphone.clone()]).unwrap();
    let old = store.admit(&camera, WorkKind::Request).unwrap().unwrap();
    store
        .track(&[microphone.clone(), camera.clone(), camera.clone()])
        .unwrap();
    assert_eq!(store.admit(&camera, WorkKind::Refresh), Ok(None));
    store.track(std::slice::from_ref(&microphone)).unwrap();
    assert_eq!(store.finish(old), Ok(false));
    store.track(&[camera.clone(), microphone]).unwrap();
    let current = store.admit(&camera, WorkKind::Request).unwrap().unwrap();
    assert!(current > old);
    assert_eq!(store.finish(old), Ok(false));
    assert_eq!(store.admit(&camera, WorkKind::Refresh), Ok(None));
    assert_eq!(
        store
            .apply(&[update(&camera, old, Status::Granted)], false)
            .unwrap()
            .accepted,
        0
    );
    assert_eq!(store.finish(current), Ok(true));
    assert!(store.admit(&camera, WorkKind::Refresh).unwrap().is_some());
}

#[test]
fn batch_admits_current_refresh_scopes_in_tracking_order_and_preserves_requests() {
    let camera = permission("camera");
    let microphone = permission("microphone");
    let location = permission("location");
    let mut store = Store::new();
    store
        .track(&[microphone.clone(), camera.clone(), location.clone()])
        .unwrap();
    let request = store.admit(&camera, WorkKind::Request).unwrap().unwrap();
    let old = store
        .admit(&microphone, WorkKind::Refresh)
        .unwrap()
        .unwrap();
    let admissions = store.admit_all_refreshes().unwrap();
    assert_eq!(
        admissions,
        [
            RefreshAdmission {
                index: 0,
                token: old + 1,
            },
            RefreshAdmission {
                index: 2,
                token: old + 2,
            },
        ]
    );
    assert_eq!(store.finish(old), Ok(false));
    assert_eq!(store.admit(&camera, WorkKind::Refresh), Ok(None));
    assert_eq!(store.finish(request), Ok(true));
    assert_eq!(store.admit_all_refreshes().unwrap().len(), 3);
}

#[test]
fn scoped_admission_does_not_reserve_isolated_invalid_or_cancelled_work() {
    let photos = permission("photos");
    let camera = permission("camera");
    let add_only = Options::Photos {
        photo_access_level: PhotoAccessLevel::AddOnly,
    };
    let mut store = Store::new();
    store.track(&[photos.clone(), camera.clone()]).unwrap();
    let token = store.admit(&photos, WorkKind::Request).unwrap().unwrap();

    for kind in [WorkKind::Refresh, WorkKind::Request] {
        for cancelled in [false, true] {
            assert_eq!(
                store.admit_scoped(&photos, Platform::Macos, Some(&add_only), kind, cancelled),
                Ok((
                    ScopedAdmission::Isolated,
                    Some(ScopedWork {
                        permission: &photos,
                        options: add_only.clone(),
                    }),
                ))
            );
        }
        assert_eq!(
            store.admit_scoped(&camera, Platform::Macos, Some(&add_only), kind, false),
            Ok((ScopedAdmission::InvalidOptions, None))
        );
        assert_eq!(
            store.admit_scoped(&photos, Platform::Macos, None, kind, true),
            Ok((ScopedAdmission::Suppressed, None))
        );
    }
    assert_eq!(
        store.admit_scoped(&photos, Platform::Macos, None, WorkKind::Refresh, false),
        Ok((ScopedAdmission::Suppressed, None))
    );
    assert_eq!(
        store.admit_scoped(
            &permission("contacts"),
            Platform::Macos,
            Some(&Options::None),
            WorkKind::Refresh,
            false
        ),
        Ok((ScopedAdmission::Untracked, None))
    );
    assert_eq!(store.finish(token), Ok(true));
    assert_eq!(
        store.admit_scoped(&photos, Platform::Macos, None, WorkKind::Refresh, false),
        Ok((
            ScopedAdmission::Stored { token: token + 1 },
            Some(ScopedWork {
                permission: &photos,
                options: Options::Photos {
                    photo_access_level: PhotoAccessLevel::ReadWrite
                },
            }),
        ))
    );
}

#[test]
fn scoped_admission_preserves_explicit_options_and_returns_canonical_work() {
    let notifications = permission("notifications");
    let mut custom = custom(true);
    let keys = &mut custom.custom.as_mut().unwrap().usage_description_keys;
    keys.extend([
        "NSFirstUsageDescription".into(),
        "NSFirstUsageDescription".into(),
    ]);
    let canonical = custom.validated().unwrap();
    let mut store = Store::new();
    store
        .track(&[notifications.clone(), custom.clone()])
        .unwrap();
    for (permission, options, expected_permission, expected_options) in [
        (
            &notifications,
            None,
            &notifications,
            Options::Notifications {
                notification_options: 7,
            },
        ),
        (
            &notifications,
            Some(&Options::None),
            &notifications,
            Options::None,
        ),
        (&custom, None, &canonical, Options::None),
    ] {
        let (admission, work) = store
            .admit_scoped(
                permission,
                Platform::Macos,
                options,
                WorkKind::Request,
                false,
            )
            .unwrap();
        assert!(matches!(admission, ScopedAdmission::Stored { .. }));
        assert_eq!(
            work,
            Some(ScopedWork {
                permission: expected_permission,
                options: expected_options
            })
        );
    }
}

#[test]
fn work_kind_serde_accepts_only_its_canonical_strings() {
    for (kind, spelling) in [
        (WorkKind::Refresh, "refresh"),
        (WorkKind::Request, "request"),
    ] {
        let value = json!(spelling);
        assert_eq!(serde_json::to_value(kind).unwrap(), value);
        assert_eq!(serde_json::from_value::<WorkKind>(value).unwrap(), kind);
    }
    for value in [
        json!("query"),
        json!(null),
        json!(0),
        json!({"refresh":null}),
    ] {
        assert!(serde_json::from_value::<WorkKind>(value).is_err());
    }
}
