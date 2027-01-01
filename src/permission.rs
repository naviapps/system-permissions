use crate::Error;

/// A permission that the user controls.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Permission {
    /// Control other applications through the accessibility API.
    Accessibility,
    /// Update and delete other applications.
    AppManagement,
    /// Send Apple Events to one application. See [`Permission::automation`].
    #[non_exhaustive]
    Automation {
        /// The exact bundle identifier of the target, such as `com.apple.TextEdit`.
        bundle_id: String,
    },
    /// Use Bluetooth devices.
    Bluetooth,
    /// Read and change calendar events.
    Calendars,
    /// Add calendar events without reading any.
    CalendarsAddOnly,
    /// Capture video.
    Camera,
    /// Read what other applications copied to the clipboard.
    Clipboard,
    /// Read and change contacts.
    Contacts,
    /// Send synthetic keyboard and pointer events.
    EventPosting,
    /// Files in the Desktop, Documents and Downloads folders, on removable and network
    /// volumes, and of file providers.
    FilesAndFolders,
    /// Files of every application and user.
    FullDiskAccess,
    /// Receive keyboard and pointer input meant for other applications.
    InputMonitoring,
    /// Find and connect to devices on the local network.
    LocalNetwork,
    /// Read the location of the device.
    Location,
    /// Use Apple Music and the media library.
    MediaLibrary,
    /// Capture audio from an input device.
    Microphone,
    /// Show alerts and badges and play sounds.
    Notifications,
    /// Read and change the photo library.
    Photos,
    /// Add items to the photo library without reading it.
    PhotosAddOnly,
    /// Read and change reminders.
    Reminders,
    /// Record the contents of the screen.
    ScreenRecording,
    /// Recognize speech.
    SpeechRecognition,
    /// Record the audio of other applications.
    SystemAudioRecording,
}

impl Permission {
    /// The permission to send Apple Events to the application with this bundle identifier.
    pub fn automation(bundle_id: impl Into<String>) -> Self {
        Self::Automation {
            bundle_id: bundle_id.into(),
        }
    }

    /// The Info.plist key for the text that macOS shows with the request, if it needs one.
    ///
    /// [`FilesAndFolders`](Self::FilesAndFolders) has none here, because macOS has an optional
    /// key for each location, such as `NSDesktopFolderUsageDescription`.
    ///
    /// This does not depend on the current platform, so build scripts can use it.
    pub const fn usage_description_key(&self) -> Option<&'static str> {
        Some(match self {
            Self::Automation { .. } => "NSAppleEventsUsageDescription",
            Self::Bluetooth => "NSBluetoothAlwaysUsageDescription",
            Self::Calendars => "NSCalendarsFullAccessUsageDescription",
            Self::CalendarsAddOnly => "NSCalendarsWriteOnlyAccessUsageDescription",
            Self::Camera => "NSCameraUsageDescription",
            Self::Contacts => "NSContactsUsageDescription",
            Self::LocalNetwork => "NSLocalNetworkUsageDescription",
            Self::Location => "NSLocationUsageDescription",
            Self::MediaLibrary => "NSAppleMusicUsageDescription",
            Self::Microphone => "NSMicrophoneUsageDescription",
            Self::Photos => "NSPhotoLibraryUsageDescription",
            Self::PhotosAddOnly => "NSPhotoLibraryAddUsageDescription",
            Self::Reminders => "NSRemindersFullAccessUsageDescription",
            Self::SpeechRecognition => "NSSpeechRecognitionUsageDescription",
            Self::SystemAudioRecording => "NSAudioCaptureUsageDescription",
            Self::Accessibility
            | Self::AppManagement
            | Self::Clipboard
            | Self::EventPosting
            | Self::FilesAndFolders
            | Self::FullDiskAccess
            | Self::InputMonitoring
            | Self::Notifications
            | Self::ScreenRecording => return None,
        })
    }

    pub(crate) fn validate(&self) -> Result<(), Error> {
        match self {
            Self::Automation { bundle_id } if !is_bundle_id(bundle_id) => {
                Err(Error::InvalidBundleId)
            }
            _ => Ok(()),
        }
    }
}

fn is_bundle_id(id: &str) -> bool {
    id.len() <= 255
        && id.contains('.')
        && id.split('.').all(|part| {
            !part.is_empty()
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
}

/// The operations that a platform offers for a permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Support {
    /// [`status`](crate::status) can report the permission.
    pub status: bool,
    /// [`request`](crate::request) can ask the user for it.
    pub request: bool,
    /// [`open_settings`](crate::open_settings) can show it to the user.
    pub open_settings: bool,
}
