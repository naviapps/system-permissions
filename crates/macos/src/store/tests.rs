use super::*;
use permissions_core::{Capability, Custom, PhotoAccessLevel, Status};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, Sender},
};
use std::time::Duration;

const GRANTED: PermissionResult = PermissionResult::Supported {
    value: Status::Granted,
};
const DENIED: PermissionResult = PermissionResult::Supported {
    value: Status::Denied,
};

#[derive(Clone)]
struct SimulatedAccess(Sender<Observation>);

struct Observation {
    work: AccessWork,
    cancelled: Box<dyn Fn() -> bool + Send>,
    observed: Box<dyn Fn(Result<PermissionResult, Error>) + Send>,
}

impl Observation {
    fn resolve(self, result: PermissionResult) {
        (self.observed)(Ok(result));
    }
}

impl Access for SimulatedAccess {
    fn perform(
        &self,
        work: AccessWork,
        cancelled: impl Fn() -> bool + Send + 'static,
        observed: impl Fn(Result<PermissionResult, Error>) + Send + Sync + 'static,
    ) {
        self.0
            .send(Observation {
                work,
                cancelled: Box::new(cancelled),
                observed: Box::new(observed),
            })
            .unwrap();
    }
}

fn permissions(ids: &[&str]) -> (MacosStore, Vec<Descriptor>) {
    let permissions: Vec<_> = ids
        .iter()
        .map(|id| Descriptor::built_in(id).unwrap())
        .collect();
    let store = MacosStore::new();
    store.track(&permissions).unwrap();
    (store, permissions)
}

fn scoped(
    store: &MacosStore,
    provider: &SimulatedAccess,
    permission: &Descriptor,
    options: Option<&Options>,
    kind: WorkKind,
) -> Receiver<Result<ScopedBatch, Error>> {
    let (send, receive) = mpsc::channel();
    store.access_scoped_with(
        provider.clone(),
        permission,
        options,
        kind,
        || false,
        move |batch| {
            send.send(batch).unwrap();
        },
    );
    receive
}

#[test]
fn refresh_waits_for_all_observations_then_uses_current_tracking_order() {
    let (store, permissions) = permissions(&["camera", "microphone", "photos"]);
    let (jobs, work) = mpsc::channel();
    let (send, receive) = mpsc::channel();
    store.refresh_all_with(
        SimulatedAccess(jobs),
        || false,
        move |batch| {
            send.send(batch).unwrap();
        },
    );

    let camera = work.try_recv().unwrap();
    let microphone = work.try_recv().unwrap();
    let photos = work.try_recv().unwrap();
    assert_eq!(camera.work.permission, permissions[0]);
    assert_eq!(microphone.work.permission, permissions[1]);
    assert_eq!(photos.work.permission, permissions[2]);
    assert_eq!(photos.work.kind, WorkKind::Refresh);
    assert_eq!(photos.work.options, None);

    photos.resolve(GRANTED);
    microphone.resolve(DENIED);
    assert!(receive.try_recv().is_err());
    camera.resolve(GRANTED);
    let batch = receive.try_recv().unwrap().unwrap();
    assert_eq!(
        store.get(&permissions[2]).unwrap(),
        Some(PermissionResult::unknown())
    );

    store
        .track(&[permissions[2].clone(), permissions[0].clone()])
        .unwrap();
    assert_eq!(
        batch.complete(false).unwrap(),
        [
            StoreChange {
                index: 0,
                result: GRANTED
            },
            StoreChange {
                index: 1,
                result: GRANTED
            },
        ],
    );
}

#[test]
fn native_batch_preserves_custom_observations_and_pending_host_refreshes() {
    let state = Arc::new(Mutex::new(Store::new()));
    let store = MacosStore::from_state(Arc::clone(&state));
    let custom = Descriptor {
        id: "com.example.permission".into(),
        target_application: None,
        custom: Some(Custom {
            capability: Capability {
                supports_status_check: true,
                supports_request: false,
                system_settings_url: None,
                requires_relaunch: false,
            },
            usage_description_keys: Vec::new(),
        }),
    };
    let camera = Descriptor::built_in("camera").unwrap();
    store.track(&[custom.clone(), camera.clone()]).unwrap();

    let host_refresh = {
        let mut state = state.lock().unwrap();
        let (admission, _) = state
            .admit_scoped(&custom, Platform::Macos, None, WorkKind::Refresh, false)
            .unwrap();
        state
            .complete_scoped(&custom, admission, Some(GRANTED), false)
            .unwrap();
        state
            .admit_scoped(&custom, Platform::Macos, None, WorkKind::Refresh, false)
            .unwrap()
            .0
    };

    let (jobs, work) = mpsc::channel();
    let (send, receive) = mpsc::channel();
    store.refresh_all_with(
        SimulatedAccess(jobs),
        || false,
        move |batch| send.send(batch).unwrap(),
    );
    let observed: Vec<_> = work
        .try_iter()
        .map(|observation| {
            let permission = observation.work.permission.clone();
            observation.resolve(GRANTED);
            permission
        })
        .collect();
    assert_eq!(observed, [camera]);
    assert_eq!(
        receive
            .try_recv()
            .unwrap()
            .unwrap()
            .complete(false)
            .unwrap(),
        [StoreChange {
            index: 1,
            result: GRANTED,
        }],
    );
    assert_eq!(store.get(&custom).unwrap(), Some(GRANTED));

    let completion = state
        .lock()
        .unwrap()
        .complete_scoped(&custom, host_refresh, Some(DENIED), false)
        .unwrap();
    assert_eq!(
        completion.changes,
        [StoreChange {
            index: 0,
            result: DENIED,
        }],
    );
    assert_eq!(store.get(&custom).unwrap(), Some(DENIED));
}

#[test]
fn native_scoped_access_preserves_custom_observations_and_pending_host_requests() {
    let state = Arc::new(Mutex::new(Store::new()));
    let store = MacosStore::from_state(Arc::clone(&state));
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
    store.track(std::slice::from_ref(&custom)).unwrap();
    let host_request = {
        let mut state = state.lock().unwrap();
        let (admission, _) = state
            .admit_scoped(&custom, Platform::Macos, None, WorkKind::Refresh, false)
            .unwrap();
        state
            .complete_scoped(&custom, admission, Some(GRANTED), false)
            .unwrap();
        state
            .admit_scoped(&custom, Platform::Macos, None, WorkKind::Request, false)
            .unwrap()
            .0
    };

    let (jobs, work) = mpsc::channel();
    let provider = SimulatedAccess(jobs);
    for kind in [WorkKind::Refresh, WorkKind::Request] {
        let completion = scoped(&store, &provider, &custom, None, kind)
            .try_recv()
            .unwrap()
            .unwrap()
            .complete(false)
            .unwrap();
        assert_eq!(completion.result, Some(GRANTED));
        assert!(completion.changes.is_empty());
    }

    let invalid = scoped(
        &store,
        &provider,
        &custom,
        Some(&Options::Notifications {
            notification_options: 1,
        }),
        WorkKind::Request,
    )
    .try_recv()
    .unwrap()
    .unwrap()
    .complete(false)
    .unwrap();
    assert_eq!(
        invalid.result,
        Some(PermissionResult::Failed {
            error: OperationError::InvalidOptions,
        })
    );
    assert!(invalid.changes.is_empty());

    let mut malformed = custom.clone();
    malformed.target_application = Some("com.example.app".into());
    assert!(matches!(
        scoped(&store, &provider, &malformed, None, WorkKind::Request)
            .try_recv()
            .unwrap(),
        Err(Error::InvalidDescriptor)
    ));
    let mut untracked = custom.clone();
    untracked.id = "com.example.untracked".into();
    let completion = scoped(&store, &provider, &untracked, None, WorkKind::Request)
        .try_recv()
        .unwrap()
        .unwrap()
        .complete(false)
        .unwrap();
    assert_eq!(completion.result, None);
    assert!(completion.changes.is_empty());
    assert!(work.try_recv().is_err());
    assert_eq!(store.get(&custom).unwrap(), Some(GRANTED));

    let completion = state
        .lock()
        .unwrap()
        .complete_scoped(&custom, host_request, Some(DENIED), false)
        .unwrap();
    assert_eq!(
        completion.changes,
        [StoreChange {
            index: 0,
            result: DENIED,
        }],
    );
    assert_eq!(store.get(&custom).unwrap(), Some(DENIED));
    let completion = scoped(&store, &provider, &custom, None, WorkKind::Refresh)
        .try_recv()
        .unwrap()
        .unwrap()
        .complete(false)
        .unwrap();
    assert_eq!(completion.result, Some(DENIED));
    assert!(completion.changes.is_empty());
    assert!(work.try_recv().is_err());
}

#[test]
fn requests_suppress_refresh_and_stale_batches_never_overwrite() {
    let (store, permissions) = permissions(&["camera", "microphone"]);
    let (camera, microphone) = (&permissions[0], &permissions[1]);
    let (jobs, work) = mpsc::channel();
    let provider = SimulatedAccess(jobs);
    let first = scoped(&store, &provider, camera, None, WorkKind::Request);
    let first_observation = work.try_recv().unwrap();
    assert_eq!(first_observation.work.kind, WorkKind::Request);

    let suppressed = scoped(&store, &provider, camera, None, WorkKind::Refresh);
    assert_eq!(
        suppressed
            .try_recv()
            .unwrap()
            .unwrap()
            .complete(false)
            .unwrap()
            .result,
        Some(PermissionResult::unknown()),
    );
    assert!(work.try_recv().is_err());

    let (send, receive) = mpsc::channel();
    store.refresh_all_with(
        provider.clone(),
        || false,
        move |batch| {
            send.send(batch).unwrap();
        },
    );
    let batch = work.try_recv().unwrap();
    assert_eq!(&batch.work.permission, microphone);
    assert!(work.try_recv().is_err());

    let newer = scoped(&store, &provider, camera, None, WorkKind::Request);
    work.try_recv().unwrap().resolve(GRANTED);
    assert_eq!(
        newer
            .try_recv()
            .unwrap()
            .unwrap()
            .complete(false)
            .unwrap()
            .changes,
        [StoreChange {
            index: 0,
            result: GRANTED
        }],
    );
    first_observation.resolve(DENIED);
    let stale = first.try_recv().unwrap().unwrap().complete(false).unwrap();
    assert_eq!(stale.result, Some(GRANTED));
    assert!(stale.changes.is_empty());

    let newer = scoped(&store, &provider, microphone, None, WorkKind::Request);
    work.try_recv().unwrap().resolve(GRANTED);
    newer.try_recv().unwrap().unwrap().complete(false).unwrap();
    batch.resolve(DENIED);
    assert!(
        receive
            .try_recv()
            .unwrap()
            .unwrap()
            .complete(false)
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.get(microphone).unwrap(), Some(GRANTED));
}

#[test]
fn dropped_and_cancelled_reservations_leave_state_unchanged_and_unblock_refresh() {
    let (store, permissions) = permissions(&["camera"]);
    let camera = &permissions[0];
    let (jobs, work) = mpsc::channel();
    let provider = SimulatedAccess(jobs);
    let first = scoped(&store, &provider, camera, None, WorkKind::Request);
    drop(work.try_recv().unwrap());
    drop(first.try_recv().unwrap().unwrap());

    let cancelled = Arc::new(AtomicBool::new(false));
    let cancellation = Arc::clone(&cancelled);
    let (send, receive) = mpsc::channel();
    store.access_scoped_with(
        provider.clone(),
        camera,
        None,
        WorkKind::Request,
        move || cancellation.load(Ordering::SeqCst),
        move |batch| send.send(batch).unwrap(),
    );
    let request = work.try_recv().unwrap();
    cancelled.store(true, Ordering::SeqCst);
    assert!((request.cancelled)());
    request.resolve(GRANTED);
    let cancelled = receive.try_recv().unwrap().unwrap().complete(true).unwrap();
    assert!(cancelled.changes.is_empty());
    assert_eq!(cancelled.result, Some(PermissionResult::unknown()));

    let refresh = scoped(&store, &provider, camera, None, WorkKind::Refresh);
    work.try_recv().unwrap().resolve(GRANTED);
    assert_eq!(
        refresh
            .try_recv()
            .unwrap()
            .unwrap()
            .complete(false)
            .unwrap()
            .result,
        Some(GRANTED),
    );
}

#[test]
fn pre_cancelled_refresh_reserves_no_work_and_skips_the_provider() {
    let (store, permissions) = permissions(&["camera"]);
    let (jobs, work) = mpsc::channel();
    let (send, receive) = mpsc::channel();
    store.refresh_all_with(
        SimulatedAccess(jobs),
        || true,
        move |batch| send.send(batch).unwrap(),
    );

    assert!(work.try_recv().is_err());
    assert!(
        receive
            .try_recv()
            .unwrap()
            .unwrap()
            .complete(true)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store
            .lock()
            .unwrap()
            .admit_scoped(
                &permissions[0],
                Platform::Macos,
                None,
                WorkKind::Request,
                false
            )
            .unwrap()
            .0,
        ScopedAdmission::Stored { token: 1 }
    );
}

#[test]
fn isolated_and_invalid_options_do_not_supersede_the_default_scope() {
    let (store, permissions) = permissions(&["photos"]);
    let photos = &permissions[0];
    let (jobs, work) = mpsc::channel();
    let provider = SimulatedAccess(jobs);
    let default_request = scoped(&store, &provider, photos, None, WorkKind::Request);
    let default_work = work.try_recv().unwrap();
    assert_eq!(
        default_work.work.options,
        Some(Options::Photos {
            photo_access_level: PhotoAccessLevel::ReadWrite
        }),
    );

    let invalid = scoped(
        &store,
        &provider,
        photos,
        Some(&Options::Notifications {
            notification_options: 7,
        }),
        WorkKind::Request,
    );
    assert_eq!(
        invalid
            .try_recv()
            .unwrap()
            .unwrap()
            .complete(false)
            .unwrap()
            .result,
        Some(PermissionResult::Failed {
            error: OperationError::InvalidOptions
        }),
    );
    assert!(work.try_recv().is_err());

    let isolated = scoped(
        &store,
        &provider,
        photos,
        Some(&Options::Photos {
            photo_access_level: PhotoAccessLevel::AddOnly,
        }),
        WorkKind::Request,
    );
    work.try_recv().unwrap().resolve(DENIED);
    let isolated = isolated
        .try_recv()
        .unwrap()
        .unwrap()
        .complete(false)
        .unwrap();
    assert_eq!(isolated.result, Some(DENIED));
    assert!(isolated.changes.is_empty());
    assert_eq!(
        store.get(photos).unwrap(),
        Some(PermissionResult::unknown())
    );

    default_work.resolve(GRANTED);
    assert_eq!(
        default_request
            .try_recv()
            .unwrap()
            .unwrap()
            .complete(false)
            .unwrap()
            .result,
        Some(GRANTED),
    );
}

#[test]
fn direct_passive_access_completes_in_the_cli_fixture() {
    for id in [
        "accessibility",
        "event_posting",
        "screen_recording",
        "camera",
        "microphone",
        "speech_recognition",
        "notifications",
    ] {
        let descriptor = Descriptor::built_in(id).unwrap();
        let (send, receive) = mpsc::channel();
        access_live(
            &descriptor,
            None,
            WorkKind::Refresh,
            || false,
            move |result| send.send(result).unwrap(),
        );
        let result = receive
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        if id == "event_posting" {
            assert!(matches!(result, GRANTED | DENIED), "{id}: {result:?}");
            continue;
        }
        assert!(
            matches!(
                result,
                PermissionResult::Supported { .. }
                    | PermissionResult::Failed {
                        error: OperationError::ApiUnavailable,
                    },
            ),
            "{id}: {result:?}",
        );
    }
}
