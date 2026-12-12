//! Explicit Windows calls execute on the calling thread, outside the Store mutex.
use permissions_core::{Descriptor, Error, Options};
#[cfg(not(windows))]
use permissions_core::{OperationError, PermissionResult};
use serde::Deserialize;
use serde_json::{Value, json};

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

impl NativeCommand {
    pub(super) fn dispatch(self) -> Result<Value, Error> {
        let arguments = match &self {
            Self::Status(arguments) | Self::Request(arguments) | Self::OpenSettings(arguments) => {
                arguments
            }
        };
        self.invoke(arguments)
    }

    #[cfg(windows)]
    fn invoke(&self, arguments: &Arguments) -> Result<Value, Error> {
        let privacy = system_permissions_windows::ValidatedPrivacy::new(
            &arguments.permission,
            &arguments.options,
        )?;
        Ok(match self {
            Self::Status(_) => json!(privacy.status()),
            Self::Request(_) => json!({"result": privacy.request()}),
            Self::OpenSettings(_) => json!(privacy.open_settings()),
        })
    }

    #[cfg(not(windows))]
    fn invoke(&self, arguments: &Arguments) -> Result<Value, Error> {
        arguments.options.validate_for(&arguments.permission)?;
        let result: PermissionResult = PermissionResult::Failed {
            error: OperationError::ApiUnavailable,
        };
        Ok(match self {
            Self::Request(_) => json!({"result": result}),
            Self::Status(_) | Self::OpenSettings(_) => json!(result),
        })
    }
}
