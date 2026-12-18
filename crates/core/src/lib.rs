//! Portable permission contracts. No native calls, locks, callbacks or prompt policy.
mod metadata;
mod model;
mod store;

pub use metadata::{
    AccessAdmission, BUILT_IN_IDS, MACOS_SETTINGS_APP_URL, Metadata, SettingsAdmission,
    WindowsPrivacy, admit_access, admit_settings, metadata, windows_privacy,
};
pub use model::{
    Capability, Custom, Descriptor, Error, IdentifierValidationError, Identity, OperationError,
    Options, PermissionResult, PhotoAccessLevel, Platform, SettingsResult, Status,
    validate_application_identifier, validate_identifier,
};
pub use store::{
    ApplyOutcome, MAX_PERMISSIONS, RefreshAdmission, ResultChange, ScopedAdmission, ScopedWork,
    Snapshot, Store, Update, ValueEntry, WorkKind,
};
