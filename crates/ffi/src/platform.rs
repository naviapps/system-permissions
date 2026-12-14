//! Explicit OS calls execute on the calling thread, outside the Store mutex.
use permissions_core::PermissionResult;
use permissions_core::{Descriptor, Error, Options};
use serde::{Deserialize, Serialize, Serializer};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum NativeCommand {
    MacosAccess {
        permission: Descriptor,
        options: Option<Options>,
        request: bool,
    },
    MacosCallbackStatus {
        permission: String,
        status: isize,
    },
    WindowsStatus(Arguments),
    WindowsRequest(Arguments),
    WindowsOpenSettings(Arguments),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Arguments {
    permission: Descriptor,
    options: Options,
}

#[derive(Serialize)]
struct RequestReply {
    result: PermissionResult,
}

impl NativeCommand {
    pub(super) fn dispatch<S: Serializer>(self, serializer: S) -> Result<S::Ok, Error> {
        match self {
            Self::MacosAccess {
                permission,
                options,
                request,
            } => macos_access(&permission, options.as_ref(), request)?
                .serialize(serializer)
                .map_err(|_| Error::Panic),
            Self::MacosCallbackStatus { permission, status } => {
                macos_callback_status(&permission, status)?
                    .serialize(serializer)
                    .map_err(|_| Error::Panic)
            }
            Self::WindowsStatus(arguments) => {
                WindowsOperation::Status.invoke(arguments, serializer)
            }
            Self::WindowsRequest(arguments) => {
                WindowsOperation::Request.invoke(arguments, serializer)
            }
            Self::WindowsOpenSettings(arguments) => {
                WindowsOperation::OpenSettings.invoke(arguments, serializer)
            }
        }
    }
}

#[cfg(target_os = "macos")]
use system_permissions_macos::{access as macos_access, callback_status as macos_callback_status};

#[cfg(not(target_os = "macos"))]
fn macos_access(
    permission: &Descriptor,
    options: Option<&Options>,
    _request: bool,
) -> Result<PermissionResult, Error> {
    options.unwrap_or(&Options::None).validate_for(permission)?;
    Ok(PermissionResult::Failed {
        error: permissions_core::OperationError::ApiUnavailable,
    })
}

#[cfg(not(target_os = "macos"))]
fn macos_callback_status(_permission: &str, _status: isize) -> Result<PermissionResult, Error> {
    Ok(PermissionResult::Failed {
        error: permissions_core::OperationError::ApiUnavailable,
    })
}

enum WindowsOperation {
    Status,
    Request,
    OpenSettings,
}

impl WindowsOperation {
    #[cfg(windows)]
    fn invoke<S: Serializer>(self, arguments: Arguments, serializer: S) -> Result<S::Ok, Error> {
        let privacy = system_permissions_windows::ValidatedPrivacy::new(
            &arguments.permission,
            &arguments.options,
        )?;
        match self {
            Self::Status => privacy.status().serialize(serializer),
            Self::Request => RequestReply {
                result: privacy.request(),
            }
            .serialize(serializer),
            Self::OpenSettings => privacy.open_settings().serialize(serializer),
        }
        .map_err(|_| Error::Panic)
    }

    #[cfg(not(windows))]
    fn invoke<S: Serializer>(self, arguments: Arguments, serializer: S) -> Result<S::Ok, Error> {
        arguments.options.validate_for(&arguments.permission)?;
        let result: PermissionResult = PermissionResult::Failed {
            error: permissions_core::OperationError::ApiUnavailable,
        };
        match self {
            Self::Request => RequestReply { result }.serialize(serializer),
            Self::Status | Self::OpenSettings => result.serialize(serializer),
        }
        .map_err(|_| Error::Panic)
    }
}
