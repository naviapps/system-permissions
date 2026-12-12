//! Explicit Windows calls execute on the calling thread, outside the Store mutex.
#[cfg(not(windows))]
use permissions_core::OperationError;
use permissions_core::PermissionResult;
use permissions_core::{Descriptor, Error, Options};
use serde::{Deserialize, Serialize, Serializer};

#[derive(Deserialize)]
#[serde(tag = "op", deny_unknown_fields)]
pub(super) enum NativeCommand {
    #[serde(rename = "windowsStatus")]
    Status(Arguments),
    #[serde(rename = "windowsRequest")]
    Request(Arguments),
    #[serde(rename = "windowsOpenSettings")]
    OpenSettings(Arguments),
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
        let arguments = match &self {
            Self::Status(arguments) | Self::Request(arguments) | Self::OpenSettings(arguments) => {
                arguments
            }
        };
        self.invoke(arguments, serializer)
    }

    #[cfg(windows)]
    fn invoke<S: Serializer>(&self, arguments: &Arguments, serializer: S) -> Result<S::Ok, Error> {
        let privacy = system_permissions_windows::ValidatedPrivacy::new(
            &arguments.permission,
            &arguments.options,
        )?;
        match self {
            Self::Status(_) => privacy.status().serialize(serializer),
            Self::Request(_) => RequestReply {
                result: privacy.request(),
            }
            .serialize(serializer),
            Self::OpenSettings(_) => privacy.open_settings().serialize(serializer),
        }
        .map_err(|_| Error::Panic)
    }

    #[cfg(not(windows))]
    fn invoke<S: Serializer>(&self, arguments: &Arguments, serializer: S) -> Result<S::Ok, Error> {
        arguments.options.validate_for(&arguments.permission)?;
        let result: PermissionResult = PermissionResult::Failed {
            error: OperationError::ApiUnavailable,
        };
        match self {
            Self::Request(_) => RequestReply { result }.serialize(serializer),
            Self::Status(_) | Self::OpenSettings(_) => result.serialize(serializer),
        }
        .map_err(|_| Error::Panic)
    }
}
