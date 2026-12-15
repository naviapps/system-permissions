use crate::model::DescriptorKind;
use crate::{
    Capability, Descriptor, Error, OperationError, Options, PermissionResult, PhotoAccessLevel,
    Platform, SettingsResult,
};
use serde::Serialize;

/// The generic macOS destination for Settings without a specific pane.
pub const MACOS_SETTINGS_APP_URL: &str = "x-apple.systempreferences:com.apple.systempreferences";

pub(crate) struct BuiltIn {
    direct: bool,
    macos_settings: &'static str,
    usage_key: Option<&'static str>,
    requires_relaunch: bool,
    windows_privacy: WindowsPrivacy<'static>,
    default_options: Options,
}

impl BuiltIn {
    const fn privacy(
        direct: bool,
        macos_settings: &'static str,
        usage_key: Option<&'static str>,
    ) -> Self {
        Self {
            direct,
            macos_settings,
            usage_key,
            requires_relaunch: false,
            windows_privacy: WindowsPrivacy::Unavailable,
            default_options: Options::None,
        }
    }
}

macro_rules! privacy {
    ($direct:literal, $pane:literal, $usage_key:expr, $windows:literal) => {
        BuiltIn {
            windows_privacy: WindowsPrivacy::AppCapability {
                name: $windows,
                settings_url: concat!("ms-settings:privacy-", $windows),
            },
            ..privacy!($direct, $pane, $usage_key)
        }
    };
    ($direct:literal, $pane:literal, $usage_key:expr) => {
        BuiltIn::privacy(
            $direct,
            concat!(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_",
                $pane
            ),
            $usage_key,
        )
    };
}

macro_rules! built_in_permissions {
    ($($id:literal => $metadata:expr),+ $(,)?) => {
        /// Stable built-in identifiers, including target-dependent Apple Events.
        pub const BUILT_IN_IDS: [&str; 25] = [$($id),+];

        pub(crate) fn built_in_metadata(id: &str) -> Option<BuiltIn> {
            Some(match id {
                $($id => $metadata,)+
                _ => return None,
            })
        }
    };
}

built_in_permissions! {
    "accessibility" => privacy!(true, "Accessibility", None),
    "input_monitoring" => BuiltIn {
        requires_relaunch: true,
        ..privacy!(true, "ListenEvent", None)
    },
    "screen_recording" => BuiltIn {
        requires_relaunch: true,
        ..privacy!(true, "ScreenCapture", None)
    },
    "camera" => privacy!(true, "Camera", Some("NSCameraUsageDescription"), "webcam"),
    "microphone" => privacy!(true, "Microphone", Some("NSMicrophoneUsageDescription"), "microphone"),
    "contacts" => privacy!(true, "Contacts", Some("NSContactsUsageDescription")),
    "calendars" => privacy!(true, "Calendars", Some("NSCalendarsFullAccessUsageDescription")),
    "reminders" => privacy!(true, "Reminders", Some("NSRemindersFullAccessUsageDescription")),
    "photos" => BuiltIn {
        default_options: Options::Photos { photo_access_level: PhotoAccessLevel::ReadWrite },
        ..privacy!(true, "Photos", Some("NSPhotoLibraryUsageDescription"))
    },
    "speech_recognition" => privacy!(true, "SpeechRecognition", Some("NSSpeechRecognitionUsageDescription")),
    "notifications" => BuiltIn {
        direct: true,
        macos_settings: "x-apple.systempreferences:com.apple.preference.notifications?Notifications",
        usage_key: None,
        requires_relaunch: false,
        windows_privacy: WindowsPrivacy::Unavailable,
        default_options: Options::Notifications { notification_options: 7 },
    },
    "location" => privacy!(false, "LocationServices", Some("NSLocationUsageDescription"), "location"),
    "bluetooth" => privacy!(false, "Bluetooth", Some("NSBluetoothAlwaysUsageDescription")),
    "local_network" => privacy!(false, "LocalNetwork", Some("NSLocalNetworkUsageDescription")),
    "media_library" => privacy!(false, "Media", Some("NSAppleMusicUsageDescription")),
    "system_audio_capture" => privacy!(false, "SystemAudioRecording", Some("NSAudioCaptureUsageDescription")),
    "desktop_folder" => privacy!(false, "FilesAndFolders", Some("NSDesktopFolderUsageDescription")),
    "documents_folder" => privacy!(false, "FilesAndFolders", Some("NSDocumentsFolderUsageDescription")),
    "downloads_folder" => privacy!(false, "FilesAndFolders", Some("NSDownloadsFolderUsageDescription")),
    "network_volumes" => privacy!(false, "FilesAndFolders", Some("NSNetworkVolumesUsageDescription")),
    "removable_volumes" => privacy!(false, "FilesAndFolders", Some("NSRemovableVolumesUsageDescription")),
    "file_provider_domain" => privacy!(false, "FilesAndFolders", Some("NSFileProviderDomainUsageDescription")),
    "full_disk_access" => BuiltIn {
        requires_relaunch: true,
        ..privacy!(false, "AllFiles", None)
    },
    "automation" => privacy!(true, "Automation", Some("NSAppleEventsUsageDescription")),
    "event_posting" => BuiltIn::privacy(true, MACOS_SETTINGS_APP_URL, None),
}

/// The built-in effects available to the Windows adapter after validation.
/// Custom capability metadata belongs to the host and never selects a native effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowsPrivacy<'a> {
    AppCapability {
        name: &'static str,
        settings_url: &'static str,
    },
    Unavailable,
    Custom(&'a Capability),
}

impl<'a> WindowsPrivacy<'a> {
    pub fn capability(self) -> Capability {
        self.projection().owned()
    }

    fn projection(self) -> CapabilityProjection<'a> {
        let settings_url = match self {
            Self::AppCapability { settings_url, .. } => Some(settings_url),
            Self::Unavailable => None,
            Self::Custom(capability) => return capability.into(),
        };
        CapabilityProjection {
            supports_status_check: settings_url.is_some(),
            supports_request: false,
            system_settings_url: settings_url,
            requires_relaunch: false,
        }
    }
}

/// Validates the input before resolving the Windows adapter's effect or fallback metadata.
pub fn windows_privacy<'a>(
    permission: &'a Descriptor,
    options: &Options,
) -> Result<WindowsPrivacy<'a>, Error> {
    Ok(match options.validate_descriptor(permission)? {
        DescriptorKind::BuiltIn(built_in) => built_in.windows_privacy,
        DescriptorKind::Custom(custom) => WindowsPrivacy::Custom(&custom.capability),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    pub default_options: Options,
    pub usage_description_keys: Vec<String>,
    pub capability: Capability,
}

/// Decision for a direct status check or request without running its provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum AccessAdmission {
    Proceed { options: Options },
    Complete { result: PermissionResult },
}

/// Resolves admission and the options to pass to a host provider.
/// Omitted options use the metadata default; explicit None remains explicit.
pub fn admit_access(
    permission: &Descriptor,
    platform: Platform,
    request: bool,
    options: Option<&Options>,
) -> Result<AccessAdmission, Error> {
    let metadata = match project_metadata(permission, platform, options.unwrap_or(&Options::None)) {
        Ok(metadata) => metadata,
        Err(Error::InvalidOptions) => {
            return Ok(AccessAdmission::Complete {
                result: PermissionResult::Failed {
                    error: OperationError::InvalidOptions,
                },
            });
        }
        Err(error) => return Err(error),
    };
    Ok(access_decision(metadata, request, options))
}

fn access_decision(
    metadata: MetadataProjection<'_>,
    request: bool,
    options: Option<&Options>,
) -> AccessAdmission {
    let capability = metadata.capability;
    let supported = if request {
        capability.supports_request
    } else {
        capability.supports_status_check
    };
    if supported {
        AccessAdmission::Proceed {
            options: options.cloned().unwrap_or(metadata.default_options),
        }
    } else {
        AccessAdmission::Complete {
            result: PermissionResult::Unsupported {
                capability: capability.owned(),
            },
        }
    }
}

/// Outcome of resolving an explicit Settings request without opening a destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum SettingsAdmission {
    Open { capability: Capability },
    Complete { result: SettingsResult },
}

/// Validate and canonicalize Settings input before an adapter starts any effects.
pub fn admit_settings(
    permission: &Descriptor,
    platform: Platform,
    options: Option<&Options>,
) -> Result<SettingsAdmission, Error> {
    let options = options.unwrap_or(&Options::None);
    let capability = match project_metadata(permission, platform, options) {
        Ok(metadata) => metadata.capability,
        Err(Error::InvalidOptions) => {
            return Ok(SettingsAdmission::Complete {
                result: SettingsResult::Failed {
                    error: OperationError::InvalidOptions,
                },
            });
        }
        Err(error) => return Err(error),
    };
    Ok(settings_decision(capability))
}

fn settings_decision(capability: CapabilityProjection<'_>) -> SettingsAdmission {
    let capability = capability.owned();
    if capability.system_settings_url.is_none() {
        return SettingsAdmission::Complete {
            result: SettingsResult::Unsupported { capability },
        };
    }
    SettingsAdmission::Open { capability }
}

/// The host can select a platform after the request passes validation.
#[derive(Serialize)]
pub(crate) struct PlatformAdmissions<T> {
    permission: Descriptor,
    macos: T,
    windows: T,
}

fn admit_platforms<T>(
    permission: &Descriptor,
    options: Option<&Options>,
    decide: impl Fn(MetadataProjection<'_>) -> T,
) -> Result<PlatformAdmissions<T>, Error> {
    let specified = options.unwrap_or(&Options::None);
    let kind = specified.validate_descriptor(permission)?;
    Ok(PlatformAdmissions {
        permission: permission.canonicalized(),
        macos: decide(project_validated_metadata(
            &kind,
            Platform::Macos,
            specified,
        )),
        windows: decide(project_validated_metadata(
            &kind,
            Platform::Windows,
            specified,
        )),
    })
}

pub(crate) fn admit_access_on_platforms(
    permission: &Descriptor,
    request: bool,
    options: Option<&Options>,
) -> Result<PlatformAdmissions<AccessAdmission>, Error> {
    admit_platforms(permission, options, |metadata| {
        access_decision(metadata, request, options)
    })
}

pub(crate) fn admit_settings_on_platforms(
    permission: &Descriptor,
    options: Option<&Options>,
) -> Result<PlatformAdmissions<SettingsAdmission>, Error> {
    admit_platforms(permission, options, |metadata| {
        settings_decision(metadata.capability)
    })
}

/// Platform-specific capability, never an observed authorization state.
/// Custom metadata belongs to the host and is not remapped between platforms.
pub fn metadata(
    permission: &Descriptor,
    platform: Platform,
    options: Option<&Options>,
) -> Result<Metadata, Error> {
    let projection = project_metadata(permission, platform, options.unwrap_or(&Options::None))?;
    let usage_description_keys = match projection.usage_keys {
        UsageKeys::BuiltIn(key) => key.map(str::to_owned).into_iter().collect(),
        UsageKeys::Custom(keys) => crate::model::unique_usage_keys(keys).cloned().collect(),
    };
    Ok(Metadata {
        default_options: projection.default_options,
        usage_description_keys,
        capability: projection.capability.owned(),
    })
}

pub(crate) fn default_options(
    permission: &Descriptor,
    platform: Platform,
) -> Result<Options, Error> {
    Ok(default_options_for(&permission.validate()?, platform))
}

pub(crate) fn default_options_for(kind: &DescriptorKind<'_>, platform: Platform) -> Options {
    project_validated_metadata(kind, platform, &Options::None).default_options
}

enum UsageKeys<'a> {
    BuiltIn(Option<&'static str>),
    Custom(&'a [String]),
}

struct MetadataProjection<'a> {
    default_options: Options,
    usage_keys: UsageKeys<'a>,
    capability: CapabilityProjection<'a>,
}

struct CapabilityProjection<'a> {
    supports_status_check: bool,
    supports_request: bool,
    system_settings_url: Option<&'a str>,
    requires_relaunch: bool,
}

impl<'a> From<&'a Capability> for CapabilityProjection<'a> {
    fn from(capability: &'a Capability) -> Self {
        Self {
            supports_status_check: capability.supports_status_check,
            supports_request: capability.supports_request,
            system_settings_url: capability.system_settings_url.as_deref(),
            requires_relaunch: capability.requires_relaunch,
        }
    }
}

impl CapabilityProjection<'_> {
    fn owned(self) -> Capability {
        Capability {
            supports_status_check: self.supports_status_check,
            supports_request: self.supports_request,
            system_settings_url: self.system_settings_url.map(str::to_owned),
            requires_relaunch: self.requires_relaunch,
        }
    }
}

fn project_metadata<'a>(
    permission: &'a Descriptor,
    platform: Platform,
    options: &Options,
) -> Result<MetadataProjection<'a>, Error> {
    let kind = options.validate_descriptor(permission)?;
    Ok(project_validated_metadata(&kind, platform, options))
}

fn project_validated_metadata<'a>(
    kind: &DescriptorKind<'a>,
    platform: Platform,
    options: &Options,
) -> MetadataProjection<'a> {
    let built_in = match kind {
        DescriptorKind::BuiltIn(built_in) => built_in,
        DescriptorKind::Custom(custom) => {
            return MetadataProjection {
                default_options: Options::None,
                usage_keys: UsageKeys::Custom(&custom.usage_description_keys),
                capability: (&custom.capability).into(),
            };
        }
    };
    if platform == Platform::Windows {
        // Desktop Windows exposes observation and Settings, with no direct
        // consent UI or invented counterparts for other macOS domains.
        return MetadataProjection {
            default_options: built_in.default_options.clone(),
            usage_keys: UsageKeys::BuiltIn(None),
            capability: built_in.windows_privacy.projection(),
        };
    }
    let usage_key = if matches!(
        options,
        Options::Photos {
            photo_access_level: PhotoAccessLevel::AddOnly
        }
    ) {
        Some("NSPhotoLibraryAddUsageDescription")
    } else {
        built_in.usage_key
    };
    MetadataProjection {
        default_options: built_in.default_options.clone(),
        usage_keys: UsageKeys::BuiltIn(usage_key),
        capability: CapabilityProjection {
            supports_status_check: built_in.direct,
            supports_request: built_in.direct,
            system_settings_url: Some(built_in.macos_settings),
            requires_relaunch: built_in.requires_relaunch,
        },
    }
}
