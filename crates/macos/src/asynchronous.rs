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

use super::authorization::{notification_status, photo_level, photos_status, speech_status};
use super::{API_UNAVAILABLE, access_admitted, boolean_status, event_posting_granted};

const CANCELLED: PermissionResult = PermissionResult::Supported {
    value: Status::Unknown,
};

/// Admit and start a macOS permission operation on the caller's thread.
/// Contact and event store requests stay on the main queue while awaiting permission.
/// Event posting requests check the existing grant on the main queue before prompting.
/// Keep Automation calls off the main thread.
/// Handle a returned `Err` immediately. Only calls returning `Ok(())` use the
/// completion callback, which can run inline, on the main queue or on a
/// framework callback thread.
/// Observe cancellation before dispatch and around preflight checks.
/// An already dispatched framework request cannot be undone.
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
    // Live notifications treat explicit None as the framework's default mask.
    let options =
        options.filter(|option| permission.id != "notifications" || **option != Options::None);
    let options = match admit_access(permission, Platform::Macos, request, options)? {
        AccessAdmission::Complete { result } => {
            complete(result);
            return Ok(());
        }
        AccessAdmission::Proceed { options } => options,
    };
    if cancelled() {
        complete(CANCELLED);
        return Ok(());
    }
    if let Some(custom) = &permission.custom {
        complete(PermissionResult::Unsupported {
            capability: custom.capability.clone(),
        });
        return Ok(());
    }
    match (permission.id.as_str(), request) {
        ("notifications", _) if can_use_notification_center() => {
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
        }
        ("notifications", _) => complete(API_UNAVAILABLE),
        ("event_posting", true) => DispatchQueue::main().exec_async(move || {
            complete(request_event_posting(
                || event_posting_granted(false),
                || event_posting_granted(true),
                cancelled,
            ));
        }),
        ("contacts", true) => request_store(StoreAccess::Contacts, cancelled, complete),
        ("calendars", true) => request_store(StoreAccess::Calendars, cancelled, complete),
        ("reminders", true) => request_store(StoreAccess::Reminders, cancelled, complete),
        (permission @ ("camera" | "microphone" | "photos" | "speech_recognition"), true) => {
            request_authorization(permission, options, move |result| {
                complete(if cancelled() { CANCELLED } else { result });
            });
        }
        _ => {
            let result = access_admitted(permission, options, request)?;
            complete(if cancelled() { CANCELLED } else { result });
        }
    }
    Ok(())
}

fn request_event_posting(
    preflight: impl FnOnce() -> bool,
    request: impl FnOnce() -> bool,
    cancelled: impl Fn() -> bool,
) -> PermissionResult {
    if cancelled() {
        return CANCELLED;
    }
    let already_granted = preflight();
    if cancelled() {
        return CANCELLED;
    }
    let granted = already_granted || request();
    if cancelled() {
        CANCELLED
    } else {
        boolean_status(granted)
    }
}

fn request_authorization(
    permission: &str,
    options: Options,
    complete: impl FnOnce(PermissionResult) + Send + 'static,
) {
    // SAFETY: The frameworks accept their own declared types and heap blocks.
    // Blocks convert synchronous input to Rust values and complete at most once.
    unsafe {
        match permission {
            "camera" | "microphone" => {
                let media = if permission == "camera" {
                    AVMediaTypeVideo
                } else {
                    AVMediaTypeAudio
                };
                if let Some(media) = media {
                    let once =
                        once(move |granted: Bool| complete(boolean_status(granted.as_bool())));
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
            _ => unreachable!("only framework authorization requests are dispatched here"),
        }
    }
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
            boolean_status(granted.as_bool())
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
