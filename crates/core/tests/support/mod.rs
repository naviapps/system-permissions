use serde_json::json;
use system_permissions::{
    Descriptor, Error, PermissionResult, Platform, ScopedAdmission, Status, Store, WorkKind,
};

pub(super) fn permission(id: &str) -> Descriptor {
    Descriptor::built_in(id).unwrap()
}

pub(super) fn result(status: Status) -> PermissionResult {
    PermissionResult::Supported { value: status }
}

pub(super) fn admit(
    store: &mut Store,
    permission: &Descriptor,
    kind: WorkKind,
) -> Result<ScopedAdmission, Error> {
    store
        .admit_scoped(permission, Platform::Macos, None, kind, false)
        .map(|(admission, _)| admission)
}

pub(super) fn reserve(store: &mut Store, permission: &Descriptor, kind: WorkKind) -> u64 {
    let ScopedAdmission::Stored { token } = admit(store, permission, kind).unwrap() else {
        panic!("missing reservation")
    };
    token
}

pub(super) fn custom(requests: bool) -> Descriptor {
    serde_json::from_value(json!({"id":"com.host.custom","custom":{
        "capability":{"supportsStatusCheck":true,"supportsRequest":requests,"requiresRelaunch":false},
        "usageDescriptionKeys":[]
    }})).unwrap()
}
