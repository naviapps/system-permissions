mod support;

use serde_json::json;
use support::{admit, custom, permission, reserve, result};
use system_permissions::*;

#[test]
fn tracking_deduplicates_in_first_order_and_preserves_retained_results() {
    let (a, b, c) = (
        permission("camera"),
        permission("microphone"),
        permission("photos"),
    );
    let mut store = Store::new();
    assert!(store.snapshot().values.is_empty());
    assert_eq!(store.get(&a).unwrap(), None);
    assert_eq!(
        admit(&mut store, &a, WorkKind::Request),
        Ok(ScopedAdmission::Untracked)
    );
    let snapshot = store.track(&[a.clone(), b.clone(), a.clone()]).unwrap();
    assert_eq!(
        snapshot
            .values
            .iter()
            .map(|e| &e.permission)
            .collect::<Vec<_>>(),
        vec![&a, &b]
    );
    assert!(
        snapshot
            .values
            .iter()
            .all(|e| e.result == PermissionResult::unknown())
    );
    let token = reserve(&mut store, &b, WorkKind::Refresh);
    store.track(&[b.clone(), c, a.clone()]).unwrap();
    assert_eq!(
        store
            .complete_reservations(&[token], Some(vec![Some(result(Status::Granted))]))
            .unwrap(),
        [ResultChange {
            index: 0,
            result: result(Status::Granted)
        }]
    );
    assert_eq!(store.get(&b).unwrap(), Some(result(Status::Granted)));
    let fresh = reserve(&mut store, &b, WorkKind::Refresh);
    assert!(
        store
            .complete_reservations(&[fresh], Some(vec![Some(result(Status::Granted))]))
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .complete_reservations(&[fresh], Some(vec![Some(result(Status::Denied))]))
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.get(&b).unwrap(), Some(result(Status::Granted)));
}

#[test]
fn removal_readdition_never_reuses_tokens_and_untracked_results_are_filtered() {
    let a = permission("camera");
    let b = permission("microphone");
    let mut store = Store::new();
    store.track(std::slice::from_ref(&a)).unwrap();
    let old = admit(&mut store, &a, WorkKind::Request).unwrap();
    store.track(&[]).unwrap();
    assert_eq!(
        store
            .complete_scoped(&a, old, Some(result(Status::Denied)), false)
            .unwrap(),
        ScopedCompletion {
            result: None,
            changes: vec![]
        }
    );
    store.track(&[a.clone(), b.clone()]).unwrap();
    assert_eq!(
        store
            .complete_scoped(&a, old, Some(result(Status::Granted)), false)
            .unwrap(),
        ScopedCompletion {
            result: Some(PermissionResult::unknown()),
            changes: vec![]
        }
    );
    let new = admit(&mut store, &a, WorkKind::Request).unwrap();
    assert_ne!(old, new);
    assert_eq!(
        store
            .complete_scoped(&b, new, Some(result(Status::Granted)), false)
            .unwrap(),
        ScopedCompletion {
            result: Some(PermissionResult::unknown()),
            changes: vec![]
        }
    );
    assert_eq!(
        admit(&mut store, &a, WorkKind::Refresh),
        Ok(ScopedAdmission::Suppressed)
    );
    assert_eq!(
        store
            .complete_scoped(&a, new, Some(result(Status::Granted)), false)
            .unwrap(),
        ScopedCompletion {
            result: Some(result(Status::Granted)),
            changes: vec![ResultChange {
                index: 0,
                result: result(Status::Granted)
            }]
        }
    );
}

#[test]
fn automation_targets_and_custom_ids_have_independent_state_and_tokens() {
    let safari: Descriptor =
        serde_json::from_value(json!({"id":"automation","targetApplication":"com.apple.safari"}))
            .unwrap();
    let editor: Descriptor =
        serde_json::from_value(json!({"id":"automation","targetApplication":"com.apple.TextEdit"}))
            .unwrap();
    let mut custom_with_duplicates = Descriptor {
        id: "com.apple.safari".into(),
        ..custom(false)
    };
    custom_with_duplicates
        .custom
        .as_mut()
        .unwrap()
        .usage_description_keys = vec!["NSHostUsageDescription".into(); 2];
    let canonical_custom = custom_with_duplicates.validated().unwrap();
    let mut store = Store::new();
    store
        .track(&[safari.clone(), editor.clone(), canonical_custom.clone()])
        .unwrap();
    let safari_token = reserve(&mut store, &safari, WorkKind::Refresh);
    let editor_token = reserve(&mut store, &editor, WorkKind::Refresh);
    let custom_token = reserve(&mut store, &custom_with_duplicates, WorkKind::Refresh);
    assert_eq!(
        store
            .complete_reservations(
                &[custom_token, editor_token, safari_token],
                Some(vec![
                    Some(result(Status::Limited)),
                    Some(result(Status::Denied)),
                    Some(result(Status::Granted))
                ])
            )
            .unwrap(),
        [
            ResultChange {
                index: 0,
                result: result(Status::Granted)
            },
            ResultChange {
                index: 1,
                result: result(Status::Denied)
            },
            ResultChange {
                index: 2,
                result: result(Status::Limited)
            }
        ]
    );
    assert_eq!(store.get(&safari).unwrap(), Some(result(Status::Granted)));
    assert_eq!(store.get(&editor).unwrap(), Some(result(Status::Denied)));
    assert_eq!(
        store.get(&canonical_custom).unwrap(),
        Some(result(Status::Limited))
    );
    assert_eq!(store.snapshot().values[1].permission, editor);
}

#[test]
fn metadata_conflicts_and_invalid_token_batches_are_atomic() {
    let a = permission("camera");
    let c = custom(false);
    let other = custom(true);
    let mut store = Store::new();
    store.track(&[a.clone(), c.clone()]).unwrap();
    let token = reserve(&mut store, &a, WorkKind::Refresh);
    let before = store.snapshot();
    assert_eq!(
        store.track(&[a.clone(), c.clone(), other.clone()]),
        Err(Error::InconsistentMetadata)
    );
    assert_eq!(
        store.track(std::slice::from_ref(&other)),
        Err(Error::InconsistentMetadata)
    );
    assert_eq!(
        admit(&mut store, &other, WorkKind::Request),
        Err(Error::InconsistentMetadata)
    );
    assert_eq!(store.get(&other), Err(Error::InconsistentMetadata));
    for tokens in [vec![token, token], vec![token, 0]] {
        assert_eq!(
            store.complete_reservations(
                &tokens,
                Some(vec![
                    Some(result(Status::Granted)),
                    Some(result(Status::Denied))
                ])
            ),
            Err(Error::InvalidToken)
        );
        assert_eq!(store.snapshot(), before);
    }
    assert_eq!(
        store
            .complete_reservations(&[token], Some(vec![Some(result(Status::Granted))]))
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn malformed_provider_result_is_failed_and_wrong_batch_count_retires_work() {
    let camera = permission("camera");
    let microphone = permission("microphone");
    let mut store = Store::new();
    store.track(&[camera.clone(), microphone.clone()]).unwrap();
    let first = reserve(&mut store, &camera, WorkKind::Request);
    let second = reserve(&mut store, &microphone, WorkKind::Request);
    let before = store.snapshot();
    assert_eq!(
        store.complete_reservations(&[first, second], Some(vec![Some(result(Status::Granted))])),
        Err(Error::InvalidResult)
    );
    assert_eq!(store.snapshot(), before);
    assert!(
        store
            .complete_reservations(
                &[first, second],
                Some(vec![
                    Some(result(Status::Granted)),
                    Some(result(Status::Granted))
                ])
            )
            .unwrap()
            .is_empty()
    );
    let admission = admit(&mut store, &camera, WorkKind::Refresh).unwrap();
    let invalid = PermissionResult::Unsupported {
        capability: Capability {
            supports_status_check: false,
            supports_request: false,
            system_settings_url: Some("bad url".into()),
            requires_relaunch: false,
        },
    };
    let failed = PermissionResult::Failed {
        error: OperationError::ApiUnavailable,
    };
    assert_eq!(
        store
            .complete_scoped(&camera, admission, Some(invalid.clone()), false)
            .unwrap(),
        ScopedCompletion {
            result: Some(failed.clone()),
            changes: vec![ResultChange {
                index: 0,
                result: failed.clone()
            }]
        }
    );
    let token = reserve(&mut store, &microphone, WorkKind::Refresh);
    assert_eq!(
        store
            .complete_reservations(&[token], Some(vec![Some(invalid)]))
            .unwrap(),
        [ResultChange {
            index: 1,
            result: failed
        }]
    );
}

#[test]
fn snapshots_preserve_descriptors_and_store_batch_limits_are_atomic() {
    let mut store = Store::new();
    let camera = permission("camera");
    let before = store.track(std::slice::from_ref(&camera)).unwrap();
    assert_eq!(
        serde_json::to_value(&before).unwrap(),
        json!({"values":[{"permission":{"id":"camera"},"result":{"kind":"supported","value":"unknown"}}]})
    );
    assert_eq!(
        store.track(&vec![camera; MAX_PERMISSIONS + 1]),
        Err(Error::LimitExceeded)
    );
    assert_eq!(
        store.complete_reservations(&vec![1; MAX_PERMISSIONS + 1], None),
        Err(Error::LimitExceeded)
    );
    assert_eq!(store.snapshot(), before);
}
