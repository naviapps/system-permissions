use crate::*;
use permissions_core::{MAX_INPUT_BYTES, MAX_PERMISSIONS};
use serde_json::{Value, json};

unsafe fn copied_bytes(result: *mut SystemPermissionsResult) -> (u32, Vec<u8>) {
    assert!(!result.is_null());
    unsafe {
        let view = system_permissions_result_view(result);
        let bytes = std::slice::from_raw_parts(view.data, view.length).to_vec();
        system_permissions_result_free(result);
        (view.status, bytes)
    }
}

unsafe fn copied(result: *mut SystemPermissionsResult) -> (u32, Value) {
    let (status, bytes) = unsafe { copied_bytes(result) };
    (status, serde_json::from_slice(&bytes).unwrap())
}
fn expect_wire(input: &str, status: u32, response: &str) {
    let (actual_status, actual_response) =
        unsafe { copied(system_permissions_call(input.as_ptr(), input.len())) };
    assert_eq!(actual_status, status, "{input}");
    assert_eq!(
        actual_response,
        serde_json::from_str::<Value>(response).unwrap(),
        "{input}"
    );
}

unsafe fn store_query(store: *mut SystemPermissionsStore, value: Value) -> (u32, Value) {
    let data = serde_json::to_vec(&value).unwrap();
    unsafe {
        copied(system_permissions_store_call(
            store,
            data.as_ptr(),
            data.len(),
        ))
    }
}

unsafe fn store_complete(
    store: *mut SystemPermissionsStore,
    tokens: &[u64],
    payload: &[u8],
) -> (u32, Value) {
    unsafe {
        copied(system_permissions_store_complete(
            store,
            tokens.as_ptr(),
            tokens.len(),
            payload.as_ptr(),
            payload.len(),
        ))
    }
}

unsafe fn observe_store(store: *mut SystemPermissionsStore) -> *mut SystemPermissionsRefreshBatch {
    use std::{ffi::c_void, sync::mpsc, time::Duration};

    unsafe extern "C" fn cancelled(_: *mut c_void) -> bool {
        false
    }

    unsafe extern "C" fn complete(context: *mut c_void, batch: *mut SystemPermissionsRefreshBatch) {
        let sender = unsafe { Box::from_raw(context.cast::<mpsc::Sender<usize>>()) };
        if sender.send(batch.expose_provenance()).is_err() {
            let result = unsafe { system_permissions_store_complete_refresh(batch, true) };
            unsafe { system_permissions_result_free(result) };
        }
    }

    let (sender, receiver) = mpsc::channel::<usize>();
    let context = Box::into_raw(Box::new(sender)).cast();
    assert!(unsafe {
        system_permissions_macos_store_refresh_all_async(
            store,
            context,
            Some(cancelled),
            Some(complete),
        )
    });
    let address = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
    std::ptr::with_exposed_provenance_mut(address)
}

#[test]
fn native_refresh_keeps_results_private_until_commit_and_preserves_newer_requests() {
    let capability = json!({
        "supportsStatusCheck": false, "supportsRequest": false, "requiresRelaunch": false,
    });
    let custom =
        |id: &str| json!({"id":id,"custom":{"capability":capability,"usageDescriptionKeys":[]}});
    let pending = custom("test.pending");
    let superseded = custom("test.superseded");
    let observed = custom("test.observed");
    let unknown = json!({"kind":"supported","value":"unknown"});
    let observation = if cfg!(target_os = "macos") {
        json!({"kind":"unsupported","capability":capability})
    } else {
        json!({"kind":"failed","error":"apiUnavailable"})
    };
    unsafe {
        let store = system_permissions_store_new();
        store_query(
            store,
            json!({"op":"track","permissions":[pending,superseded,observed]}),
        );
        assert_eq!(
            store_query(
                store,
                json!({"op":"admit","permission":pending,"kind":"request"})
            ),
            (0, json!({"token":1})),
        );
        let batch = observe_store(store);
        assert_eq!(
            store_query(store, json!({"op":"get","permission":observed})),
            (0, unknown.clone()),
        );
        assert_eq!(
            store_query(
                store,
                json!({"op":"admit","permission":superseded,"kind":"request"})
            ),
            (0, json!({"token":4})),
        );
        assert_eq!(
            copied(system_permissions_store_complete_refresh(batch, false)),
            (0, json!([{"index":2,"result":observation}])),
        );
        for permission in [pending, superseded] {
            assert_eq!(
                store_query(store, json!({"op":"get","permission":permission})),
                (0, unknown.clone()),
            );
        }
        for token in [1, 4] {
            assert_eq!(
                store_query(store, json!({"op":"finish","token":token})),
                (0, json!({"finished":true})),
            );
        }
        system_permissions_store_free(store);
    }
}

#[test]
fn cancelling_completed_native_refresh_retires_the_batch_without_publishing() {
    let permission = json!({"id":"full_disk_access"});
    unsafe {
        let store = system_permissions_store_new();
        store_query(store, json!({"op":"track","permissions":[permission]}));
        let batch = observe_store(store);
        assert_eq!(
            copied(system_permissions_store_complete_refresh(batch, true)),
            (0, json!([])),
        );
        assert_eq!(
            store_query(store, json!({"op":"finish","token":1})),
            (0, json!({"finished":false})),
        );
        assert_eq!(
            store_query(store, json!({"op":"get","permission":permission})),
            (0, json!({"kind":"supported","value":"unknown"})),
        );
        system_permissions_store_free(store);
    }
}

#[test]
fn rejected_completion_retires_owned_claims_without_publishing_or_touching_other_work() {
    let oversized = vec![b'x'; MAX_INPUT_BYTES + 1];
    let malformed_payloads = [
        (
            &br#"[{"kind":"supported","value":"granted"},{}]"#[..],
            "invalidJson",
        ),
        (
            &br#"[{"kind":"supported","value":"granted"}]"#[..],
            "invalidResult",
        ),
        (&[0xff][..], "invalidUtf8"),
        (oversized.as_slice(), "inputTooLarge"),
    ];
    unsafe {
        for (payload, code) in malformed_payloads {
            let store = system_permissions_store_new();
            store_query(
                store,
                json!({"op":"track","permissions":[
                    {"id":"camera"},{"id":"microphone"},{"id":"photos"}
                ]}),
            );
            for (index, id) in ["camera", "microphone", "photos"].into_iter().enumerate() {
                assert_eq!(
                    store_query(
                        store,
                        json!({"op":"admit","permission":{"id":id},"kind":"request"})
                    ),
                    (0, json!({"token":index + 1}))
                );
            }

            assert_eq!(
                store_complete(store, &[1, 2], payload),
                (1, json!({"error":code}))
            );
            for id in ["camera", "microphone", "photos"] {
                assert_eq!(
                    store_query(store, json!({"op":"get","permission":{"id":id}})),
                    (0, json!({"kind":"supported","value":"unknown"}))
                );
            }
            assert_eq!(
                store_query(store, json!({"op":"admitAllRefreshes"})),
                (0, json!([{"index":0,"token":4},{"index":1,"token":5}]))
            );
            assert_eq!(
                store_query(store, json!({"op":"finish","token":3})),
                (0, json!({"finished":true}))
            );
            system_permissions_store_free(store);
        }
    }
}

#[test]
fn completion_projects_current_changed_indices_and_abandons_without_publishing() {
    unsafe {
        let store = system_permissions_store_new();
        store_query(
            store,
            json!({"op":"track","permissions":[
                {"id":"microphone"},{"id":"camera"},{"id":"microphone"},{"id":"photos"}
            ]}),
        );
        assert_eq!(
            store_query(store, json!({"op":"admitAllRefreshes"})),
            (
                0,
                json!([{"index":0,"token":1},{"index":1,"token":2},{"index":2,"token":3}])
            )
        );
        let request = json!({"op":"admit","permission":{"id":"camera"},"kind":"request"});
        assert_eq!(store_query(store, request), (0, json!({"token":4})));
        let observations = br#"[{"kind":"supported","value":"denied"},
            {"kind":"supported","value":"granted"},
            {"kind":"unsupported","capability":{"supportsStatusCheck":false,
            "supportsRequest":false,"requiresRelaunch":false,"systemSettingsUrl":"relative/path"}}]"#;
        assert_eq!(
            store_complete(store, &[4, 2, 1], observations),
            (
                0,
                json!([
                    {"index":0,"result":{"kind":"failed","error":"apiUnavailable"}},
                    {"index":1,"result":{"kind":"supported","value":"denied"}}
                ])
            )
        );
        assert_eq!(
            store_complete(store, &[3, 3], b""),
            (1, json!({"error":"invalidToken"}))
        );
        assert_eq!(
            store_complete(store, &[3, 0], b""),
            (1, json!({"error":"invalidToken"}))
        );
        assert_eq!(store_complete(store, &[3], b""), (0, json!([])));
        assert_eq!(
            store_query(store, json!({"op":"get","permission":{"id":"photos"}})),
            (0, json!({"kind":"supported","value":"unknown"}))
        );
        assert_eq!(
            store_query(store, json!({"op":"finish","token":3})),
            (0, json!({"finished":false}))
        );
        system_permissions_store_free(store);
    }
}

#[test]
fn typed_completion_borrows_results_and_preserves_reservation_order() {
    use permissions_core::Status;

    unsafe {
        let store = system_permissions_store_new();
        store_query(
            store,
            json!({"op":"track","permissions":[
                {"id":"microphone"},{"id":"camera"},{"id":"photos"}
            ]}),
        );
        assert_eq!(
            store_query(store, json!({"op":"admitAllRefreshes"})),
            (
                0,
                json!([{"index":0,"token":1},{"index":1,"token":2},{"index":2,"token":3}])
            )
        );
        let request = json!({"op":"admit","permission":{"id":"camera"},"kind":"request"});
        assert_eq!(store_query(store, request), (0, json!({"token":4})));

        let granted = Box::into_raw(Box::new(SystemPermissionsAccessResult(
            PermissionResult::Supported {
                value: Status::Granted,
            },
        )));
        let denied = Box::into_raw(Box::new(SystemPermissionsAccessResult(
            PermissionResult::Supported {
                value: Status::Denied,
            },
        )));
        let complete = |tokens: &[u64], results| {
            copied(system_permissions_store_complete_access(
                store,
                tokens.as_ptr(),
                tokens.len(),
                results,
            ))
        };
        let observations = [granted.cast_const(), denied.cast_const(), std::ptr::null()];
        assert_eq!(
            complete(&[4, 2, 1], observations.as_ptr()),
            (
                0,
                json!([
                    {"index":0,"result":{"kind":"failed","error":"apiUnavailable"}},
                    {"index":1,"result":{"kind":"supported","value":"granted"}}
                ])
            )
        );
        assert_eq!(complete(&[3], std::ptr::null()), (0, json!([])));
        assert_eq!(complete(&[3], observations.as_ptr()), (0, json!([])));
        assert_eq!(
            store_query(store, json!({"op":"get","permission":{"id":"photos"}})),
            (0, json!({"kind":"supported","value":"unknown"}))
        );
        system_permissions_store_free(store);

        let projected = system_permissions_access_result_json(granted);
        system_permissions_access_result_free(granted);
        assert_eq!(
            copied(projected),
            (0, json!({"kind":"supported","value":"granted"}))
        );
        assert_eq!(
            copied(system_permissions_access_result_json(denied)),
            (0, json!({"kind":"supported","value":"denied"}))
        );
        system_permissions_access_result_free(denied);
    }
}

#[test]
fn result_owns_a_copy_of_input_and_multiple_results_are_independent() {
    unsafe {
        let first = {
            let input = br#"{"op":"validateDescriptor","permission":{"id":"camera"}}"#.to_vec();
            system_permissions_call(input.as_ptr(), input.len())
        };
        let access_queries = [
            (r#"{"op":"allowsAccess","status":"limited"}"#, "true"),
            (r#"{"op":"allowsAccess","status":"unknown"}"#, "false"),
        ];
        for (input, response) in access_queries.into_iter().cycle().take(1_000) {
            expect_wire(input, 0, response);
        }
        assert_eq!(copied(first), (0, json!({"id":"camera"})));
    }
}

#[test]
fn status_and_settings_results_have_distinct_supported_payloads() {
    for (status, access) in [
        ("granted", "true"),
        ("limited", "true"),
        ("provisional", "true"),
        ("ephemeral", "true"),
        ("denied", "false"),
        ("restricted", "false"),
        ("notDetermined", "false"),
        ("unknown", "false"),
    ] {
        let result = format!(r#"{{"kind":"supported","value":"{status}"}}"#);
        expect_wire(
            &format!(r#"{{"op":"allowsAccess","status":"{status}"}}"#),
            0,
            access,
        );
        expect_wire(
            &format!(r#"{{"op":"validateResult","result":{result}}}"#),
            0,
            &result,
        );
        expect_wire(
            &format!(r#"{{"op":"resultAllowsAccess","result":{result}}}"#),
            0,
            access,
        );
        expect_wire(
            &format!(r#"{{"op":"validateSettingsResult","result":{result}}}"#),
            1,
            r#"{"error":"invalidJson"}"#,
        );
    }
    for value in ["true", "false"] {
        let result = format!(r#"{{"kind":"supported","value":{value}}}"#);
        expect_wire(
            &format!(r#"{{"op":"validateSettingsResult","result":{result}}}"#),
            0,
            &result,
        );
        for op in ["validateResult", "resultAllowsAccess"] {
            expect_wire(
                &format!(r#"{{"op":"{op}","result":{result}}}"#),
                1,
                r#"{"error":"invalidJson"}"#,
            );
        }
    }
}

#[test]
fn unsupported_and_failed_results_keep_their_payload_without_granting_access() {
    for result in [
        r#"{"error":"invalidOptions","kind":"failed"}"#,
        r#"{"error":"openFailed","kind":"failed"}"#,
        r#"{"error":"apiUnavailable","kind":"failed"}"#,
        r#"{"capability":{"requiresRelaunch":true,"supportsRequest":false,"supportsStatusCheck":true},"kind":"unsupported"}"#,
        r#"{"capability":{"requiresRelaunch":false,"supportsRequest":false,"supportsStatusCheck":true,"systemSettingsUrl":"example:é"},"kind":"unsupported"}"#,
    ] {
        for op in ["validateResult", "validateSettingsResult"] {
            expect_wire(&format!(r#"{{"op":"{op}","result":{result}}}"#), 0, result);
        }
        expect_wire(
            &format!(r#"{{"op":"resultAllowsAccess","result":{result}}}"#),
            0,
            "false",
        );
    }
}

#[test]
fn malformed_result_envelopes_and_invalid_capabilities_are_distinct_wire_errors() {
    let capability = r#"{"kind":"unsupported","capability":{"requiresRelaunch":false,"supportsRequest":false,"supportsStatusCheck":false,"systemSettingsUrl":"relative/path"}}"#;
    for op in [
        "validateResult",
        "validateSettingsResult",
        "resultAllowsAccess",
    ] {
        expect_wire(
            &format!(r#"{{"op":"{op}","result":{capability}}}"#),
            1,
            r#"{"error":"invalidResult"}"#,
        );
        for result in [
            r#"{"kind":"supported"}"#,
            r#"{"kind":"supported","value":1}"#,
            r#"{"kind":"supported","value":null}"#,
            r#"{"kind":"supported","value":"granted","error":"apiUnavailable"}"#,
            r#"{"kind":"supported","value":true,"error":"openFailed"}"#,
            r#"{"kind":"deferred"}"#,
            r#"{"kind":"unsupported","capability":{"supportsStatusCheck":false,"supportsRequest":false,"requiresRelaunch":false,"extra":true}}"#,
            r#"{"kind":"failed","error":"other"}"#,
            r#"{"kind":"failed","error":"openFailed","value":true}"#,
            r#"{"kind":"failed","error":"openFailed","error":"apiUnavailable"}"#,
        ] {
            expect_wire(
                &format!(r#"{{"op":"{op}","result":{result}}}"#),
                1,
                r#"{"error":"invalidJson"}"#,
            );
        }
    }
    expect_wire(
        r#"{"op":"allowsAccess","status":"GRANTED"}"#,
        1,
        r#"{"error":"invalidJson"}"#,
    );
}

#[test]
fn extended_dispatch_preserves_strict_core_and_native_payload_validation() {
    for input in [
        r#"{"op":"builtIns","extra":1}"#,
        r#"{"op":"builtIns","op":"windowsStatus","permission":{"id":"camera"},"options":{"kind":"none"}}"#,
        r#"{"op":{"windowsStatus":null},"permission":{"id":"camera"},"options":{"kind":"none"}}"#,
        r#"{"op":"validateOptions","permission":{"id":"camera"},"options":{"kind":"none","extra":1}}"#,
        r#"{"op":"windowsStatus","permission":{"id":"camera","id":"microphone"},"options":{"kind":"none"}}"#,
        r#"{"op":"windowsStatus","permission":["camera"],"options":{"kind":"none"}}"#,
        r#"{"op":"windowsRequest","permission":{"id":"camera"},"options":{"kind":"none"},"extra":1}"#,
        r#"{"op":"windowsPollRequest","token":1}"#,
        r#"{"op":"windowsCancelRequest","token":1}"#,
    ] {
        let (status, _) = unsafe { copied(system_permissions_call(input.as_ptr(), input.len())) };
        assert_eq!(status, 1, "Accepted malformed extended command: {input}");
    }
    for op in ["windowsStatus", "windowsRequest", "windowsOpenSettings"] {
        let input = serde_json::to_vec(
            &json!({"op":op,"permission":{"id":"automation"},"options":{"kind":"none"}}),
        )
        .unwrap();
        assert_eq!(
            unsafe { copied(system_permissions_call(input.as_ptr(), input.len())) }.0,
            1
        );
    }
}

#[test]
fn portable_descriptors_require_objects_at_each_native_boundary() {
    for descriptor in [
        r#"["camera"]"#,
        r#"{"id":"camera","id":"microphone"}"#,
        r#"{"id":"camera"},"permission":{"id":"microphone"}"#,
        r#"{"id":"camera","extra":true}"#,
        r#"{"id":"com.example.custom","custom":[[true,false,"example:settings",false],[]]}"#,
        r#"{"id":"com.example.custom","custom":{"capability":[true,false,"example:settings",false],"usageDescriptionKeys":[]}}"#,
    ] {
        let input = format!(r#"{{"op":"validateDescriptor","permission":{descriptor}}}"#);
        let command = unsafe { copied_bytes(system_permissions_call(input.as_ptr(), input.len())) };
        assert_eq!(command, (1, br#"{"error":"invalidJson"}"#.to_vec()));
        assert_eq!(
            unsafe {
                copied_bytes(system_permissions_decode_descriptor(
                    descriptor.as_ptr(),
                    descriptor.len(),
                ))
            },
            command,
            "{descriptor}"
        );
    }

    let mut input = br#"{"op":"validateDescriptor","permission":{"id":"camera"}}"#.to_vec();
    input.resize(MAX_INPUT_BYTES, b' ');
    assert_eq!(
        unsafe { copied(system_permissions_call(input.as_ptr(), input.len())) },
        (0, json!({"id":"camera"}))
    );
    input.push(b' ');
    assert_eq!(
        unsafe { copied(system_permissions_call(input.as_ptr(), input.len())) },
        (1, json!({"error":"inputTooLarge"}))
    );

    let mut descriptor = br#"{"id":"camera"}"#.to_vec();
    descriptor.resize(
        MAX_INPUT_BYTES - br#"{"op":"validateDescriptor","permission":}"#.len(),
        b' ',
    );
    for expected in [
        (0, json!({"id":"camera"})),
        (1, json!({"error":"inputTooLarge"})),
    ] {
        assert_eq!(
            unsafe {
                copied(system_permissions_decode_descriptor(
                    descriptor.as_ptr(),
                    descriptor.len(),
                ))
            },
            expected
        );
        descriptor.push(b' ');
    }
}

#[test]
fn custom_metadata_preserves_exact_settings_text_and_rejects_tracking_conflicts() {
    let keys = [
        "NSCameraUsageDescription",
        "HostUsageKey",
        "Fixtureé",
        "Fixturee\u{301}",
    ];
    let raw_keys = [keys[0], keys[1], keys[2], keys[1], keys[3]];
    let descriptors = ["example:é", "example:%C3%A9", "example:e\u{301}"].map(|destination| {
        json!({
            "id": "com.example.privacy",
            "custom": {
                "capability": {
                    "supportsStatusCheck": true,
                    "supportsRequest": false,
                    "systemSettingsUrl": destination,
                    "requiresRelaunch": false
                },
                "usageDescriptionKeys": raw_keys
            }
        })
    });
    for (index, descriptor) in descriptors.iter().enumerate() {
        let capability = &descriptor["custom"]["capability"];
        for platform in ["macos", "windows"] {
            let query = json!({"op":"metadata","permission":descriptor,"platform":platform});
            let bytes = serde_json::to_vec(&query).unwrap();
            assert_eq!(
                unsafe { copied(system_permissions_call(bytes.as_ptr(), bytes.len())) },
                (
                    0,
                    json!({
                        "capability":capability,
                        "defaultOptions":{"kind":"none"},
                        "usageDescriptionKeys":keys
                    })
                ),
                "{platform}, {capability}"
            );
        }
        let mut canonical = descriptor.clone();
        canonical["custom"]["usageDescriptionKeys"] = json!(keys);
        expect_wire(
            &json!({
                "op":"validateDescriptors",
                "permissions":[descriptor, {"id":"camera"}, canonical]
            })
            .to_string(),
            0,
            &json!([canonical, {"id":"camera"}]).to_string(),
        );
        let snapshot = json!({"values":[{
            "permission":canonical,
            "result":{"kind":"supported","value":"unknown"}
        }]});
        unsafe {
            let store = system_permissions_store_new();
            assert!(!store.is_null());
            assert_eq!(
                store_query(
                    store,
                    json!({"op":"track","permissions":[descriptor,canonical]})
                ),
                (0, snapshot.clone())
            );
            for (other_index, other) in descriptors.iter().enumerate() {
                if index == other_index {
                    continue;
                }
                expect_wire(
                    &json!({"op":"validateDescriptors","permissions":[descriptor,other]})
                        .to_string(),
                    1,
                    r#"{"error":"inconsistentMetadata"}"#,
                );
                assert_eq!(
                    store_query(
                        store,
                        json!({"op":"track","permissions":[descriptor,other]})
                    ),
                    (1, json!({"error":"inconsistentMetadata"})),
                    "{capability}, {}",
                    other["custom"]["capability"]
                );
                assert_eq!(
                    store_query(store, json!({"op":"snapshot"})),
                    (0, snapshot.clone())
                );
            }
            system_permissions_store_free(store);
        }
    }
}

#[test]
fn scoped_permission_reuses_tracked_metadata_without_changing_legacy_admission() {
    let permission = json!({
        "id":"example.feature",
        "custom":{
            "capability":{
                "supportsStatusCheck":true,"supportsRequest":true,"requiresRelaunch":false,
                "systemSettingsUrl":"example:e\u{301}"
            },
            "usageDescriptionKeys":["camera","custom","camera"]
        }
    });
    let mut canonical = permission.clone();
    canonical["custom"]["usageDescriptionKeys"] = json!(["camera", "custom"]);
    let admission = |op, kind| json!({"op":op,"kind":kind,"permission":permission,"options":{"kind":"none"},"cancelled":false});
    unsafe {
        let store = system_permissions_store_new();
        assert_eq!(
            store_query(store, admission("admitScopedPermission", "refresh")),
            (0, json!({"kind":"untracked"}))
        );
        assert_eq!(
            store_query(store, json!({"op":"track","permissions":[permission]})).0,
            0
        );
        assert_eq!(
            store_query(store, admission("admitScoped", "refresh")),
            (0, json!({"kind":"stored","token":1}))
        );
        assert_eq!(
            store_query(store, admission("admitScopedPermission", "request")),
            (0, json!({"kind":"stored","token":2,"permission":canonical}))
        );
        assert_eq!(
            store_query(store, admission("admitScopedPermission", "refresh")),
            (0, json!({"kind":"suppressed"}))
        );
        system_permissions_store_free(store);
    }
}

#[test]
fn scoped_defaults_return_options_only_for_work_the_provider_may_run() {
    let permission = json!({"id":"notifications"});
    let admission = |kind, cancelled| {
        json!({
            "op":"admitScopedDefault","permission":permission,"platform":"macos",
            "kind":kind,"cancelled":cancelled
        })
    };
    unsafe {
        let store = system_permissions_store_new();
        assert_eq!(
            store_query(store, admission("refresh", false)),
            (0, json!({"kind":"untracked"}))
        );
        assert_eq!(
            store_query(store, json!({"op":"track","permissions":[permission]})).0,
            0
        );
        assert_eq!(
            store_query(store, admission("request", true)),
            (0, json!({"kind":"suppressed"}))
        );
        assert_eq!(
            store_query(store, admission("request", false)),
            (
                0,
                json!({
                    "kind":"stored","token":1,"options":{"kind":"notifications","notificationOptions":7}
                })
            )
        );
        assert_eq!(
            store_query(store, admission("refresh", false)),
            (0, json!({"kind":"suppressed"}))
        );
        system_permissions_store_free(store);
    }
}

#[test]
fn macos_settings_rejects_unadmitted_operations_without_opening_anything() {
    expect_wire(
        r#"{"op":"macosOpenSettings","permission":{"id":"camera"},"options":{"kind":"photos","photoAccessLevel":"addOnly"}}"#,
        0,
        r#"{"kind":"failed","error":"invalidOptions"}"#,
    );
    expect_wire(
        r#"{"op":"macosOpenSettings","permission":{"id":"automation","targetApplication":"invalid target"}}"#,
        1,
        r#"{"error":"invalidTargetApplication"}"#,
    );
    expect_wire(
        r#"{"op":"macosOpenSettings","permission":{"id":"camera"},"options":null}"#,
        1,
        r#"{"error":"invalidJson"}"#,
    );
    expect_wire(
        r#"{"op":"macosOpenSettingsApp","destination":"https://example.com"}"#,
        1,
        r#"{"error":"invalidJson"}"#,
    );
}

#[cfg(not(windows))]
#[test]
fn explicit_windows_operations_never_infer_native_access_on_other_platforms() {
    for op in ["windowsStatus", "windowsOpenSettings"] {
        let input = serde_json::to_vec(
            &json!({"op":op,"permission":{"id":"camera"},"options":{"kind":"none"}}),
        )
        .unwrap();
        assert_eq!(
            unsafe { copied(system_permissions_call(input.as_ptr(), input.len())) },
            (0, json!({"kind":"failed","error":"apiUnavailable"}))
        );
    }
    let input =
        br#"{"op":"windowsRequest","permission":{"id":"camera"},"options":{"kind":"none"}}"#;
    assert_eq!(
        unsafe { copied(system_permissions_call(input.as_ptr(), input.len())) },
        (
            0,
            json!({"result":{"kind":"failed","error":"apiUnavailable"}})
        )
    );
}

#[cfg(windows)]
#[test]
fn windows_desktop_request_reports_unsupported_even_without_a_ui_thread() {
    let input =
        br#"{"op":"windowsRequest","permission":{"id":"camera"},"options":{"kind":"none"}}"#;
    let expected = json!({"result":{
        "kind":"unsupported",
        "capability":{
            "supportsStatusCheck":true,
            "supportsRequest":false,
            "systemSettingsUrl":"ms-settings:privacy-webcam",
            "requiresRelaunch":false
        }
    }});
    assert_eq!(
        unsafe { copied(system_permissions_call(input.as_ptr(), input.len())) },
        (0, expected)
    );
}

#[test]
fn null_empty_oversize_invalid_utf8_and_malformed_inputs_have_owned_typed_errors() {
    unsafe {
        assert_eq!(
            copied(system_permissions_call(std::ptr::null(), 0)),
            (1, json!({"error":"invalidBuffer"}))
        );
        assert_eq!(
            copied(system_permissions_call(std::ptr::null(), 1)),
            (1, json!({"error":"invalidBuffer"}))
        );
        // Pointer is never dereferenced for an oversized length.
        assert_eq!(
            copied(system_permissions_call(
                std::ptr::dangling(),
                MAX_INPUT_BYTES + 1
            )),
            (1, json!({"error":"inputTooLarge"}))
        );
        for (input, error) in [
            (&b""[..], "invalidJson"),
            (&[0xff][..], "invalidUtf8"),
            (&b"{"[..], "invalidJson"),
        ] {
            assert_eq!(
                copied(system_permissions_call(input.as_ptr(), input.len())),
                (1, json!({"error":error}))
            );
        }
        let view = system_permissions_result_view(std::ptr::null());
        assert_eq!(view.status, 1);
        assert!(view.data.is_null());
        assert_eq!(view.length, 0);
        system_permissions_result_free(std::ptr::null_mut());
        system_permissions_store_free(std::ptr::null_mut());
        let input = br#"{"op":"snapshot"}"#;
        assert_eq!(
            copied(system_permissions_store_call(
                std::ptr::null_mut(),
                input.as_ptr(),
                input.len()
            )),
            (1, json!({"error":"invalidBuffer"}))
        );
    }
}

#[test]
fn owned_snapshot_outlives_its_store_and_does_not_change_with_later_mutation() {
    unsafe {
        let store = system_permissions_store_new();
        assert!(!store.is_null());
        assert_eq!(
            store_query(store, json!({"op":"track","permissions":[{"id":"camera"}]})).0,
            0
        );
        let input = br#"{"op":"snapshot"}"#;
        let snapshot = system_permissions_store_call(store, input.as_ptr(), input.len());
        let (_, token) = store_query(store, json!({"op":"begin","permission":{"id":"camera"}}));
        let token = token["token"].as_u64().unwrap();
        assert_eq!(
            store_query(
                store,
                json!({"op":"apply","updates":[{"permission":{"id":"camera"},"token":token,"result":{"kind":"supported","value":"granted"}}],"cancelled":false})
            ),
            (0, json!({"changed":true,"accepted":1}))
        );
        system_permissions_store_free(store);
        assert_eq!(
            copied(snapshot),
            (
                0,
                json!({"values":[{"permission":{"id":"camera"},"result":{"kind":"supported","value":"unknown"}}]})
            )
        );
    }
}

#[test]
fn admission_returns_exact_tokens_and_errors() {
    let store = system_permissions_store_new();
    assert!(!store.is_null());
    for (input, status, expected) in [
        (
            r#"{"op":"track","permissions":[{"id":"camera"}]}"#,
            0,
            r#"{"values":[{"permission":{"id":"camera"},"result":{"kind":"supported","value":"unknown"}}]}"#,
        ),
        (
            r#"{"op":"admit","permission":{"id":"camera"},"kind":"request"}"#,
            0,
            r#"{"token":1}"#,
        ),
        (
            r#"{"op":"get","permission":{"id":"camera"}}"#,
            0,
            r#"{"kind":"supported","value":"unknown"}"#,
        ),
        (
            r#"{"op":"admit","permission":{"id":"camera"},"kind":"refresh"}"#,
            0,
            r#"{"token":null}"#,
        ),
        (r#"{"op":"finish","token":999}"#, 0, r#"{"finished":false}"#),
        (
            r#"{"op":"begin","permission":{"id":"camera"}}"#,
            0,
            r#"{"token":2}"#,
        ),
        (r#"{"op":"finish","token":1}"#, 0, r#"{"finished":false}"#),
        (
            r#"{"op":"admit","permission":{"id":"camera"},"kind":"refresh"}"#,
            0,
            r#"{"token":3}"#,
        ),
        (r#"{"op":"finish","token":3}"#, 0, r#"{"finished":true}"#),
        (r#"{"op":"finish","token":3}"#, 0, r#"{"finished":false}"#),
        (
            r#"{"op":"finish","token":0}"#,
            1,
            r#"{"error":"invalidToken"}"#,
        ),
        (
            r#"{"op":"admit","permission":{"id":"camera"},"kind":"query"}"#,
            1,
            r#"{"error":"invalidJson"}"#,
        ),
        (
            r#"{"op":"admit","permission":{"id":"camera"},"kind":"request"}"#,
            0,
            r#"{"token":4}"#,
        ),
        (
            r#"{"op":"completeScoped","update":{"permission":{"id":"camera"},"token":3,"result":{"kind":"supported","value":"denied"}},"cancelled":false}"#,
            0,
            r#"{"kind":"supported","value":"unknown"}"#,
        ),
        (
            r#"{"op":"completeScoped","update":{"permission":{"id":"camera"},"token":4,"result":{"kind":"unsupported","capability":{"supportsStatusCheck":false,"supportsRequest":false,"requiresRelaunch":false,"systemSettingsUrl":"relative/path"}}},"cancelled":true}"#,
            1,
            r#"{"error":"invalidResult"}"#,
        ),
        (
            r#"{"op":"admit","permission":{"id":"camera"},"kind":"refresh"}"#,
            0,
            r#"{"token":null}"#,
        ),
        (
            r#"{"op":"completeScoped","update":{"permission":{"id":"camera"},"token":4,"result":{"kind":"supported","value":"granted"}},"cancelled":false}"#,
            0,
            r#"{"kind":"supported","value":"granted"}"#,
        ),
        (r#"{"op":"finish","token":4}"#, 0, r#"{"finished":false}"#),
        (
            r#"{"op":"admit","permission":{"id":"camera"},"kind":"request"}"#,
            0,
            r#"{"token":5}"#,
        ),
        (
            r#"{"op":"completeScoped","update":{"permission":{"id":"camera"},"token":5,"result":{"kind":"supported","value":"denied"}},"cancelled":true}"#,
            0,
            r#"null"#,
        ),
        (
            r#"{"op":"get","permission":{"id":"camera"}}"#,
            0,
            r#"{"kind":"supported","value":"granted"}"#,
        ),
        (
            r#"{"op":"admit","permission":{"id":"camera"},"kind":"refresh"}"#,
            0,
            r#"{"token":6}"#,
        ),
    ] {
        let (actual_status, actual) = unsafe {
            copied(system_permissions_store_call(
                store,
                input.as_ptr(),
                input.len(),
            ))
        };
        assert_eq!(actual_status, status, "{input}");
        assert_eq!(
            actual,
            serde_json::from_str::<Value>(expected).unwrap(),
            "{input}"
        );
    }
    unsafe { system_permissions_store_free(store) };
}

#[test]
fn store_batch_budgets_reject_excess_without_consuming_admitted_work() {
    expect_wire(
        r#"{"op":"storeBatchLimit"}"#,
        0,
        &MAX_PERMISSIONS.to_string(),
    );

    let store = system_permissions_store_new();
    assert!(!store.is_null());
    let query = |value| unsafe { store_query(store, value) };
    let camera = json!({"id":"camera"});
    let original = json!({"values":[{
        "permission":camera,
        "result":{"kind":"supported","value":"unknown"}
    }]});
    assert_eq!(
        query(json!({"op":"track","permissions":vec![camera.clone(); MAX_PERMISSIONS]})),
        (0, original.clone())
    );
    assert_eq!(
        query(json!({"op":"begin","permission":camera})),
        (0, json!({"token":1}))
    );

    let mut excess_permissions = vec![json!({"id":"microphone"}); MAX_PERMISSIONS + 1];
    assert_eq!(
        query(json!({"op":"track","permissions":excess_permissions})),
        (1, json!({"error":"limitExceeded"}))
    );
    assert_eq!(query(json!({"op":"snapshot"})), (0, original.clone()));
    excess_permissions[0] = Value::Null;
    assert_eq!(
        query(json!({"op":"track","permissions":excess_permissions})),
        (1, json!({"error":"invalidJson"}))
    );
    assert_eq!(query(json!({"op":"snapshot"})), (0, original.clone()));

    let granted = json!({"kind":"supported","value":"granted"});
    let untracked_updates = (1..=MAX_PERMISSIONS).map(|index| {
        json!({
            "permission":{"id":"automation","targetApplication":format!("com.example.Target{index}")},
            "token":1,"result":granted
        })
    });
    let mut updates: Vec<_> = std::iter::once(json!({
        "permission":camera,"token":1,"result":granted
    }))
    .chain(untracked_updates)
    .collect();
    assert_eq!(
        query(json!({"op":"apply","updates":updates,"cancelled":false})),
        (1, json!({"error":"limitExceeded"}))
    );
    assert_eq!(query(json!({"op":"snapshot"})), (0, original.clone()));

    updates.pop().unwrap();
    let mut input =
        serde_json::to_vec(&json!({"op":"apply","updates":updates,"cancelled":false})).unwrap();
    assert!(input.len() < MAX_INPUT_BYTES);
    input.resize(MAX_INPUT_BYTES + 1, b' ');
    let submit = |bytes: &[u8]| unsafe {
        copied_bytes(system_permissions_store_call(
            store,
            bytes.as_ptr(),
            bytes.len(),
        ))
    };
    assert_eq!(
        submit(&input),
        (1, br#"{"error":"inputTooLarge"}"#.to_vec())
    );
    assert_eq!(query(json!({"op":"snapshot"})), (0, original));
    assert_eq!(
        submit(&input[..MAX_INPUT_BYTES]),
        (0, br#"{"changed":true,"accepted":1}"#.to_vec())
    );
    assert_eq!(
        query(json!({"op":"snapshot"})),
        (
            0,
            json!({"values":[{"permission":camera,"result":granted}]})
        )
    );
    unsafe { system_permissions_store_free(store) };
}

#[test]
fn malformed_batch_leaves_the_stores_existing_token_and_state_intact() {
    unsafe {
        let store = system_permissions_store_new();
        store_query(store, json!({"op":"track","permissions":[{"id":"camera"}]}));
        let (_, token) = store_query(store, json!({"op":"begin","permission":{"id":"camera"}}));
        let token = token["token"].as_u64().unwrap();
        let valid = json!({"permission":{"id":"camera"},"token":token,"result":{"kind":"supported","value":"granted"}});
        let invalid = json!({"permission":{"id":"microphone"},"token":token,"result":{"kind":"supported","value":"invalid-status"}});
        assert_eq!(
            store_query(
                store,
                json!({"op":"apply","updates":[valid,invalid],"cancelled":false})
            )
            .0,
            1
        );
        assert_eq!(
            store_query(store, json!({"op":"get","permission":{"id":"camera"}})),
            (0, json!({"kind":"supported","value":"unknown"}))
        );
        assert_eq!(
            store_query(
                store,
                json!({"op":"apply","updates":[valid],"cancelled":false})
            ),
            (0, json!({"changed":true,"accepted":1}))
        );
        system_permissions_store_free(store);
    }
}

#[test]
fn malformed_positional_state_objects_are_rejected_without_losing_admitted_work() {
    unsafe {
        let store = system_permissions_store_new();
        let (status, snapshot) =
            store_query(store, json!({"op":"track","permissions":[{"id":"camera"}]}));
        assert_eq!(status, 0);
        assert_eq!(
            store_query(store, json!({"op":"begin","permission":{"id":"camera"}})),
            (0, json!({"token":1}))
        );
        for input in [
            json!({"op":"track","permissions":[["microphone"]]}),
            json!({"op":"apply","updates":[[{"id":"camera"},1,{"kind":"supported","value":"denied"}]],"cancelled":false}),
            json!({"op":"apply","updates":[{"permission":["camera"],"token":1,"result":{"kind":"supported","value":"denied"}}],"cancelled":false}),
            json!({"op":"apply","updates":[{"permission":{"id":"camera"},"token":1,"result":{"kind":"unsupported","capability":[false,false,"example:settings",false]}}],"cancelled":false}),
        ] {
            assert_eq!(
                store_query(store, input),
                (1, json!({"error":"invalidJson"}))
            );
            assert_eq!(
                store_query(store, json!({"op":"snapshot"})),
                (0, snapshot.clone())
            );
        }
        assert_eq!(
            store_query(
                store,
                json!({"op":"apply","updates":[{"permission":{"id":"camera"},"token":1,"result":{"kind":"supported","value":"granted"}}],"cancelled":false})
            ),
            (0, json!({"changed":true,"accepted":1}))
        );
        system_permissions_store_free(store);
    }
}

#[test]
fn concurrent_begin_calls_have_unique_tokens_and_cannot_alias_mutable_state() {
    unsafe {
        let store = system_permissions_store_new();
        store_query(store, json!({"op":"track","permissions":[{"id":"camera"}]}));
        let address = store as usize;
        let workers: Vec<_> = (0..8)
            .map(|_| {
                std::thread::spawn(move || {
                    let store = address as *mut SystemPermissionsStore;
                    (0..32)
                        .map(|_| {
                            let (status, result) = store_query(
                                store,
                                json!({"op":"begin","permission":{"id":"camera"}}),
                            );
                            assert_eq!(status, 0);
                            result["token"].as_u64().unwrap()
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let mut tokens: Vec<_> = workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap())
            .collect();
        tokens.sort_unstable();
        assert_eq!(tokens, (1..=256).collect::<Vec<_>>());
        let stale = json!({"permission":{"id":"camera"},"token":255,"result":{"kind":"supported","value":"granted"}});
        assert_eq!(
            store_query(
                store,
                json!({"op":"apply","updates":[stale],"cancelled":false})
            ),
            (0, json!({"changed":false,"accepted":0}))
        );
        system_permissions_store_free(store);
    }
}
