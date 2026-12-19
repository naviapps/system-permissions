mod support;

use serde_json::json;
use support::{admit, custom, permission, reserve, result};
use system_permissions::*;

#[test]
fn latest_request_suppresses_refresh_until_completion_and_stale_completion_cannot_unblock_it() {
    let camera = permission("camera");
    let mut store = Store::new();
    store.track(std::slice::from_ref(&camera)).unwrap();
    let query = reserve(&mut store, &camera, WorkKind::Refresh);
    let first = reserve(&mut store, &camera, WorkKind::Request);
    let latest = reserve(&mut store, &camera, WorkKind::Request);
    assert!(query < first && first < latest);
    for stale in [query, first] {
        assert!(
            store
                .complete_reservations(&[stale], None)
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .complete_reservations(&[stale], Some(vec![Some(result(Status::Denied))]))
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            admit(&mut store, &camera, WorkKind::Refresh),
            Ok(ScopedAdmission::Suppressed)
        );
    }
    assert_eq!(
        store
            .complete_reservations(&[latest], Some(vec![Some(result(Status::Limited))]))
            .unwrap(),
        [ResultChange {
            index: 0,
            result: result(Status::Limited)
        }]
    );
    assert!(
        store
            .complete_reservations(&[latest], Some(vec![Some(result(Status::Denied))]))
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.get(&camera).unwrap(), Some(result(Status::Limited)));
    let next = reserve(&mut store, &camera, WorkKind::Refresh);
    assert_eq!(
        next,
        latest + 1,
        "Suppression must not consume reservation tokens"
    );
}

#[test]
fn cancelled_work_retires_without_resurrecting_old_tokens_or_changing_results() {
    let camera = permission("camera");
    let mut store = Store::new();
    store.track(std::slice::from_ref(&camera)).unwrap();
    let old = reserve(&mut store, &camera, WorkKind::Refresh);
    let request = reserve(&mut store, &camera, WorkKind::Request);
    let before = store.snapshot();
    assert_eq!(
        store
            .complete_scoped(
                &camera,
                ScopedAdmission::Stored { token: request },
                Some(result(Status::Granted)),
                true
            )
            .unwrap(),
        ScopedCompletion {
            result: Some(PermissionResult::unknown()),
            changes: vec![]
        }
    );
    for token in [old, request] {
        assert!(
            store
                .complete_reservations(&[token], Some(vec![Some(result(Status::Denied))]))
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(store.snapshot(), before);
    let current = reserve(&mut store, &camera, WorkKind::Refresh);
    assert!(current > request);
    assert_eq!(
        store.complete_reservations(&[0], None),
        Err(Error::InvalidToken)
    );
    assert!(
        store
            .complete_reservations(&[u64::MAX], None)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store
            .complete_reservations(&[current], Some(vec![Some(result(Status::Granted))]))
            .unwrap()
            .len(),
        1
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
    let token = reserve(&mut store, &permission, WorkKind::Request);
    for kind in [WorkKind::Refresh, WorkKind::Request] {
        assert_eq!(
            admit(&mut store, &conflicting, kind),
            Err(Error::InconsistentMetadata)
        );
        assert_eq!(
            admit(&mut store, &invalid, kind),
            Err(Error::InvalidTargetApplication)
        );
        assert_eq!(
            admit(&mut store, &Descriptor::built_in("camera").unwrap(), kind),
            Ok(ScopedAdmission::Untracked)
        );
    }
    assert_eq!(
        admit(&mut store, &permission, WorkKind::Refresh),
        Ok(ScopedAdmission::Suppressed)
    );
    assert!(
        store
            .complete_reservations(&[token], None)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        reserve(&mut store, &permission, WorkKind::Refresh),
        token + 1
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
    let camera_token = reserve(&mut store, &camera, WorkKind::Request);
    let first_token = reserve(&mut store, &first, WorkKind::Request);
    assert_eq!(
        admit(&mut store, &camera, WorkKind::Refresh),
        Ok(ScopedAdmission::Suppressed)
    );
    assert_eq!(
        admit(&mut store, &first, WorkKind::Refresh),
        Ok(ScopedAdmission::Suppressed)
    );
    let microphone_token = reserve(&mut store, &microphone, WorkKind::Refresh);
    let second_token = reserve(&mut store, &second, WorkKind::Refresh);
    assert_eq!(
        [camera_token, first_token, microphone_token, second_token],
        [1, 2, 3, 4]
    );
    assert_eq!(
        store
            .complete_reservations(
                &[microphone_token, second_token],
                Some(vec![
                    Some(result(Status::Granted)),
                    Some(result(Status::Denied))
                ])
            )
            .unwrap(),
        [
            ResultChange {
                index: 1,
                result: result(Status::Granted)
            },
            ResultChange {
                index: 3,
                result: result(Status::Denied)
            }
        ]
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
    let old = reserve(&mut store, &camera, WorkKind::Request);
    store
        .track(&[microphone.clone(), camera.clone(), camera.clone()])
        .unwrap();
    assert_eq!(
        admit(&mut store, &camera, WorkKind::Refresh),
        Ok(ScopedAdmission::Suppressed)
    );
    store.track(std::slice::from_ref(&microphone)).unwrap();
    assert!(
        store
            .complete_reservations(&[old], None)
            .unwrap()
            .is_empty()
    );
    store.track(&[camera.clone(), microphone]).unwrap();
    let current = reserve(&mut store, &camera, WorkKind::Request);
    assert!(current > old);
    assert!(
        store
            .complete_reservations(&[old], None)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        admit(&mut store, &camera, WorkKind::Refresh),
        Ok(ScopedAdmission::Suppressed)
    );
    assert!(
        store
            .complete_reservations(&[old], Some(vec![Some(result(Status::Granted))]))
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .complete_reservations(&[current], None)
            .unwrap()
            .is_empty()
    );
    assert!(reserve(&mut store, &camera, WorkKind::Refresh) > current);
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
    let request = reserve(&mut store, &camera, WorkKind::Request);
    let old = reserve(&mut store, &microphone, WorkKind::Refresh);
    assert_eq!(
        store.admit_all_refreshes().unwrap(),
        [(old + 1, microphone), (old + 2, location)]
    );
    assert!(
        store
            .complete_reservations(&[old], None)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        admit(&mut store, &camera, WorkKind::Refresh),
        Ok(ScopedAdmission::Suppressed)
    );
    assert!(
        store
            .complete_reservations(&[request], None)
            .unwrap()
            .is_empty()
    );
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
    let token = reserve(&mut store, &photos, WorkKind::Request);

    for kind in [WorkKind::Refresh, WorkKind::Request] {
        for cancelled in [false, true] {
            assert_eq!(
                store.admit_scoped(&photos, Platform::Macos, Some(&add_only), kind, cancelled),
                Ok((
                    ScopedAdmission::Isolated,
                    (!cancelled).then_some(ScopedWork {
                        permission: &photos,
                        options: add_only.clone(),
                    }),
                ))
            );
            let expected = if cancelled {
                PermissionResult::unknown()
            } else {
                result(Status::Granted)
            };
            assert_eq!(
                store
                    .complete_scoped(
                        &photos,
                        ScopedAdmission::Isolated,
                        Some(result(Status::Granted)),
                        cancelled
                    )
                    .unwrap(),
                ScopedCompletion {
                    result: Some(expected),
                    changes: vec![]
                }
            );
        }
        assert_eq!(
            store.admit_scoped(&camera, Platform::Macos, Some(&add_only), kind, false),
            Ok((ScopedAdmission::InvalidOptions, None))
        );
        assert_eq!(
            store
                .complete_scoped(&camera, ScopedAdmission::InvalidOptions, None, false)
                .unwrap(),
            ScopedCompletion {
                result: Some(PermissionResult::Failed {
                    error: OperationError::InvalidOptions
                }),
                changes: vec![]
            }
        );
        assert_eq!(
            store
                .complete_scoped(&camera, ScopedAdmission::InvalidOptions, None, true)
                .unwrap(),
            ScopedCompletion {
                result: Some(PermissionResult::unknown()),
                changes: vec![]
            }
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
    assert!(
        store
            .complete_reservations(&[token], None)
            .unwrap()
            .is_empty()
    );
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
