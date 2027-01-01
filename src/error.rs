use std::fmt;

/// Why an operation has no result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Error {
    /// The platform does not offer the operation for this permission.
    Unsupported,
    /// The Apple Events target is not a bundle identifier such as `com.apple.TextEdit`.
    InvalidBundleId,
    /// The Apple Events target has to run before macOS can check or request access to it.
    TargetNotRunning,
    /// The main bundle's Info.plist needs a text for this key.
    MissingUsageDescription(&'static str),
    /// The operation has to run on the main thread.
    MainThreadRequired,
    /// The system could not open the settings page.
    SettingsNotOpened,
    /// The system gave no answer for this process.
    Unavailable,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unsupported => "the platform does not support this operation for the permission",
            Self::InvalidBundleId => "the Apple Events target is not a valid bundle identifier",
            Self::TargetNotRunning => "the Apple Events target is not running",
            Self::MissingUsageDescription(key) => {
                return write!(f, "Info.plist has no text for {key}");
            }
            Self::MainThreadRequired => "the operation has to run on the main thread",
            Self::SettingsNotOpened => "the system could not open the settings page",
            Self::Unavailable => "the system gave no answer for this process",
        })
    }
}

impl std::error::Error for Error {}
