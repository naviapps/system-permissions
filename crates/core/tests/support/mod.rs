use serde_json::json;
use system_permissions::{Descriptor, PermissionResult, Status, Update};

pub(super) fn permission(id: &str) -> Descriptor {
    Descriptor::built_in(id).unwrap()
}

pub(super) fn result(status: Status) -> PermissionResult {
    PermissionResult::Supported { value: status }
}

pub(super) fn update(permission: &Descriptor, token: u64, status: Status) -> Update {
    Update {
        permission: permission.clone(),
        token,
        result: result(status),
    }
}

pub(super) fn custom(requests: bool) -> Descriptor {
    serde_json::from_value(json!({"id":"com.host.custom","custom":{
        "capability":{"supportsStatusCheck":true,"supportsRequest":requests,"requiresRelaunch":false},
        "usageDescriptionKeys":[]
    }})).unwrap()
}
