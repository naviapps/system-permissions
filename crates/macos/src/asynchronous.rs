//! Completion-handler authorization. Only an explicitly admitted request can prompt.
use std::ptr::NonNull;
use std::sync::Mutex;

use block2::RcBlock;
use dispatch2::{DispatchQueue, MainThreadBound};
use objc2::MainThreadMarker;
use objc2::runtime::Bool;
use objc2_av_foundation::{AVCaptureDevice, AVMediaTypeAudio, AVMediaTypeVideo};
use objc2_contacts::{CNContactStore, CNEntityType};
use objc2_event_kit::EKEventStore;
use objc2_foundation::{NSBundle, NSCharacterSet, NSError, NSString};
use objc2_photos::PHPhotoLibrary;
use objc2_speech::SFSpeechRecognizer;
use objc2_user_notifications::{
    UNAuthorizationOptions, UNNotificationSettings, UNUserNotificationCenter,
};
use permissions_core::{
    AccessAdmission, Descriptor, Error, Options, PermissionResult, Platform, Status, admit_access,
};

use super::API_UNAVAILABLE;
use super::authorization::{notification_status, photo_level, photos_status, speech_status};

const CANCELLED: PermissionResult = PermissionResult::Supported {
    value: Status::Unknown,
};

/// Admit and start an asynchronous framework operation on the caller's thread.
/// Contact and event store requests stay on the main queue while awaiting permission.
/// Completion can run on the caller's thread, main queue or a framework callback thread.
/// Observe cancellation before dispatch and before requesting access after a
/// notification preflight. An already dispatched framework request cannot be undone.
pub fn access_async(
    permission: &Descriptor,
    options: Option<&Options>,
    request: bool,
    cancelled: impl Fn() -> bool + Send + 'static,
    complete: impl FnOnce(PermissionResult) + Send + 'static,
) -> Result<(), Error> {
    if cancelled() {
        complete(CANCELLED);
        return Ok(());
    }
    let options = options.filter(|option| **option != Options::None);
    let options = match admit_access(permission, Platform::Macos, request, options)? {
        AccessAdmission::Complete { result } => {
            complete(result);
            return Ok(());
        }
        AccessAdmission::Proceed { options } => options,
    };
    if permission.id == "notifications" {
        if can_use_notification_center() {
            let Options::Notifications {
                notification_options,
            } = options
            else {
                return Err(Error::InvalidOptions);
            };
            notification_access(
                SystemNotificationCenter,
                request,
                notification_mask(notification_options),
                cancelled,
                complete,
            );
        } else {
            complete(API_UNAVAILABLE);
        }
        return Ok(());
    }
    if !request {
        complete(API_UNAVAILABLE);
        return Ok(());
    }
    if cancelled() {
        complete(CANCELLED);
        return Ok(());
    }
    if let Some(store) = match permission.id.as_str() {
        "contacts" => Some(StoreAccess::Contacts),
        "calendars" => Some(StoreAccess::Calendars),
        "reminders" => Some(StoreAccess::Reminders),
        _ => None,
    } {
        request_store(store, cancelled, complete);
        return Ok(());
    }
    let complete = move |result| complete(if cancelled() { CANCELLED } else { result });
    // SAFETY: The frameworks accept their own declared types and heap blocks.
    // Blocks convert synchronous input to Rust values and complete at most once.
    unsafe {
        match permission.id.as_str() {
            "camera" | "microphone" => {
                let media = if permission.id == "camera" {
                    AVMediaTypeVideo
                } else {
                    AVMediaTypeAudio
                };
                if let Some(media) = media {
                    let once = once(move |granted: Bool| complete(boolean_status(granted)));
                    let callback = RcBlock::new(once);
                    AVCaptureDevice::requestAccessForMediaType_completionHandler(media, &callback);
                } else {
                    complete(API_UNAVAILABLE);
                }
            }
            "photos" => {
                let once = once(move |status| complete(supported(photos_status(status))));
                let callback = RcBlock::new(once);
                PHPhotoLibrary::requestAuthorizationForAccessLevel_handler(
                    photo_level(options),
                    &callback,
                );
            }
            "speech_recognition" => {
                let once = once(move |status| complete(supported(speech_status(status))));
                let callback = RcBlock::new(once);
                SFSpeechRecognizer::requestAuthorization(&callback);
            }
            _ => complete(API_UNAVAILABLE),
        }
    }
    Ok(())
}

enum StoreAccess {
    Contacts,
    Calendars,
    Reminders,
}

fn request_store(
    operation: StoreAccess,
    cancelled: impl Fn() -> bool + Send + 'static,
    complete: impl FnOnce(PermissionResult) + Send + 'static,
) {
    DispatchQueue::main().exec_async(move || {
        if cancelled() {
            complete(CANCELLED);
            return;
        }
        let main = MainThreadMarker::new().expect("Authorization stores run on the main queue");
        let complete = move |result| complete(if cancelled() { CANCELLED } else { result });
        // SAFETY: Each live store receives the heap block with its declared callback types.
        unsafe {
            match operation {
                StoreAccess::Contacts => {
                    let store = CNContactStore::new();
                    let handler = access_handler_retaining(
                        MainThreadBound::new(store.clone(), main),
                        complete,
                    );
                    store.requestAccessForEntityType_completionHandler(
                        CNEntityType::Contacts,
                        &handler,
                    );
                }
                StoreAccess::Calendars | StoreAccess::Reminders => {
                    let store = EKEventStore::new();
                    let handler = access_handler_retaining(
                        MainThreadBound::new(store.clone(), main),
                        complete,
                    );
                    let block = RcBlock::as_ptr(&handler);
                    if matches!(operation, StoreAccess::Calendars) {
                        store.requestFullAccessToEventsWithCompletion(block);
                    } else {
                        store.requestFullAccessToRemindersWithCompletion(block);
                    }
                }
            }
        }
    });
}

fn access_handler_retaining<T: 'static>(
    retained: MainThreadBound<T>,
    complete: impl FnOnce(PermissionResult) + Send + 'static,
) -> RcBlock<dyn Fn(Bool, *mut NSError)> {
    access_handler(move |result| {
        complete(result);
        DispatchQueue::main().exec_async(move || drop(retained));
    })
}

fn supported(value: Status) -> PermissionResult {
    PermissionResult::Supported { value }
}

fn boolean_status(granted: Bool) -> PermissionResult {
    supported(if granted.as_bool() {
        Status::Granted
    } else {
        Status::Denied
    })
}

fn once<T>(callback: impl FnOnce(T) + Send) -> impl Fn(T) + Send + Sync {
    let callback = Mutex::new(Some(callback));
    move |input| {
        let callback = callback
            .lock()
            .expect("callback lock is never held during a call")
            .take();
        if let Some(callback) = callback {
            callback(input);
        }
    }
}

fn access_handler(
    complete: impl FnOnce(PermissionResult) + Send + 'static,
) -> RcBlock<dyn Fn(Bool, *mut NSError)> {
    let once = once(complete);
    RcBlock::new(move |granted: Bool, error: *mut NSError| {
        once(if error.is_null() {
            boolean_status(granted)
        } else {
            API_UNAVAILABLE
        });
    })
}

fn can_use_notification_center() -> bool {
    let bundle = NSBundle::mainBundle();
    let Some(identifier) = bundle.bundleIdentifier() else {
        return false;
    };
    identifier
        .stringByTrimmingCharactersInSet(&NSCharacterSet::whitespaceAndNewlineCharacterSet())
        .length()
        != 0
        && bundle.bundleURL().pathExtension().as_deref() == Some(&NSString::from_str("app"))
}

fn notification_mask(raw: u64) -> UNAuthorizationOptions {
    [
        UNAuthorizationOptions::Alert,
        UNAuthorizationOptions::Badge,
        UNAuthorizationOptions::Sound,
        UNAuthorizationOptions::CriticalAlert,
        UNAuthorizationOptions::Provisional,
        UNAuthorizationOptions::ProvidesAppNotificationSettings,
    ]
    .into_iter()
    .enumerate()
    .filter(|(index, _)| raw & (1 << index) != 0)
    .map(|(_, option)| option)
    .collect()
}

trait NotificationCenter: Clone + Send + 'static {
    fn read(&self, complete: impl FnOnce(Status) + Send + 'static);
    fn request(
        &self,
        options: UNAuthorizationOptions,
        complete: impl FnOnce(bool) + Send + 'static,
    );
}

#[derive(Clone)]
struct SystemNotificationCenter;

impl NotificationCenter for SystemNotificationCenter {
    fn read(&self, complete: impl FnOnce(Status) + Send + 'static) {
        let once = once(complete);
        let callback = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
            // SAFETY: The notification settings are live for the duration of the call.
            once(notification_status(
                unsafe { settings.as_ref() }.authorizationStatus(),
            ));
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .getNotificationSettingsWithCompletionHandler(&callback);
    }

    fn request(
        &self,
        options: UNAuthorizationOptions,
        complete: impl FnOnce(bool) + Send + 'static,
    ) {
        let once = once(complete);
        let callback = RcBlock::new(move |_: Bool, error: *mut NSError| once(error.is_null()));
        UNUserNotificationCenter::currentNotificationCenter()
            .requestAuthorizationWithOptions_completionHandler(options, &callback);
    }
}

fn notification_access(
    center: impl NotificationCenter,
    request: bool,
    options: UNAuthorizationOptions,
    cancelled: impl Fn() -> bool + Send + 'static,
    complete: impl FnOnce(PermissionResult) + Send + 'static,
) {
    if cancelled() {
        return complete(CANCELLED);
    }
    let source = center.clone();
    center.read(move |status| {
        if cancelled() {
            return complete(CANCELLED);
        }
        if !request {
            return complete(supported(status));
        }
        if status == Status::Unknown {
            return complete(API_UNAVAILABLE);
        }
        if status != Status::NotDetermined {
            return complete(supported(status));
        }
        let center = source.clone();
        source.request(options, move |succeeded| {
            if cancelled() {
                return complete(CANCELLED);
            }
            if !succeeded {
                return complete(API_UNAVAILABLE);
            }
            center.read(move |status| {
                complete(if cancelled() {
                    CANCELLED
                } else {
                    supported(status)
                });
            });
        });
    });
}

#[cfg(test)]
mod tests;
