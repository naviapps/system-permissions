use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio, AVMediaTypeVideo,
};
use objc2_contacts::{CNAuthorizationStatus, CNContactStore, CNEntityType};
use objc2_event_kit::{EKAuthorizationStatus, EKEntityType, EKEventStore};
use objc2_photos::{PHAccessLevel, PHAuthorizationStatus, PHPhotoLibrary};
use objc2_speech::{SFSpeechRecognizer, SFSpeechRecognizerAuthorizationStatus};
use objc2_user_notifications::UNAuthorizationStatus;
use permissions_core::{Error, Options, PermissionResult, PhotoAccessLevel, Status};

use super::API_UNAVAILABLE;

macro_rules! authorization_status {
    ($name:ident, $native:ident, $($from:ident => $to:ident),+ $(,)?) => {
        pub(super) fn $name(status: $native) -> Status {
            match status {
                $($native::$from => Status::$to,)+
                _ => Status::Unknown,
            }
        }
    };
}

authorization_status!(av_status, AVAuthorizationStatus,
    Authorized => Granted, Denied => Denied, Restricted => Restricted,
    NotDetermined => NotDetermined,
);
authorization_status!(contacts_status, CNAuthorizationStatus,
    Authorized => Granted, Denied => Denied, Restricted => Restricted,
    NotDetermined => NotDetermined,
);
authorization_status!(events_status, EKAuthorizationStatus,
    FullAccess => Granted, WriteOnly => Limited, Denied => Denied,
    Restricted => Restricted, NotDetermined => NotDetermined,
);
authorization_status!(photos_status, PHAuthorizationStatus,
    Authorized => Granted, Limited => Limited, Denied => Denied,
    Restricted => Restricted, NotDetermined => NotDetermined,
);
authorization_status!(speech_status, SFSpeechRecognizerAuthorizationStatus,
    Authorized => Granted, Denied => Denied, Restricted => Restricted,
    NotDetermined => NotDetermined,
);
authorization_status!(notification_status, UNAuthorizationStatus,
    Authorized => Granted, Provisional => Provisional, Ephemeral => Ephemeral,
    Denied => Denied, NotDetermined => NotDetermined,
);

pub(super) fn observe(permission: &str, options: Options) -> PermissionResult {
    // SAFETY: These nonprompting class methods accept the system's own declared
    // media and entity types or no arguments, and impose no thread requirements.
    let value = unsafe {
        match permission {
            "camera" | "microphone" => {
                let media_type = if permission == "camera" {
                    AVMediaTypeVideo
                } else {
                    AVMediaTypeAudio
                };
                let Some(media_type) = media_type else {
                    return API_UNAVAILABLE;
                };
                av_status(AVCaptureDevice::authorizationStatusForMediaType(media_type))
            }
            "contacts" => contacts_status(CNContactStore::authorizationStatusForEntityType(
                CNEntityType::Contacts,
            )),
            "calendars" => events_status(EKEventStore::authorizationStatusForEntityType(
                EKEntityType::Event,
            )),
            "reminders" => events_status(EKEventStore::authorizationStatusForEntityType(
                EKEntityType::Reminder,
            )),
            "photos" => {
                let level = match options {
                    Options::Photos {
                        photo_access_level: PhotoAccessLevel::AddOnly,
                    } => PHAccessLevel::AddOnly,
                    _ => PHAccessLevel::ReadWrite,
                };
                photos_status(PHPhotoLibrary::authorizationStatusForAccessLevel(level))
            }
            "speech_recognition" => speech_status(SFSpeechRecognizer::authorizationStatus()),
            _ => return API_UNAVAILABLE,
        }
    };
    PermissionResult::Supported { value }
}

/// Interpret an authorization enum observed by an asynchronous macOS provider.
/// The raw values belong to the named framework and never authorize an OS call.
pub fn callback_status(permission: &str, raw_status: isize) -> Result<PermissionResult, Error> {
    let value = match permission {
        "photos" => photos_status(PHAuthorizationStatus(raw_status)),
        "speech_recognition" => speech_status(SFSpeechRecognizerAuthorizationStatus(raw_status)),
        "notifications" => notification_status(UNAuthorizationStatus(raw_status)),
        _ => return Err(Error::InvalidOptions),
    };
    Ok(PermissionResult::Supported { value })
}
