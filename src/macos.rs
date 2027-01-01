use std::cell::Cell;
use std::ffi::{CStr, c_char, c_void};
use std::io::ErrorKind;
use std::sync::{Mutex, mpsc};
use std::time::Duration;
use std::{fs, thread};

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, available, define_class,
    msg_send,
};
use objc2_app_kit::{NSPasteboard, NSPasteboardAccessBehavior, NSWorkspace};
use objc2_application_services::{
    AXIsProcessTrusted, AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt,
};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureDevice, AVMediaType, AVMediaTypeAudio, AVMediaTypeVideo,
};
use objc2_contacts::{CNAuthorizationStatus, CNContactStore, CNEntityType};
use objc2_core_bluetooth::{
    CBCentralManager, CBCentralManagerDelegate, CBManager, CBManagerAuthorization, CBManagerState,
};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFString, CFType};
use objc2_core_graphics::{
    CGPreflightPostEventAccess, CGPreflightScreenCaptureAccess, CGRequestListenEventAccess,
    CGRequestPostEventAccess, CGRequestScreenCaptureAccess,
};
use objc2_core_location::{CLAuthorizationStatus, CLLocationManager, CLLocationManagerDelegate};
use objc2_core_services::{
    AEDeterminePermissionToAutomateTarget, errAEEventNotPermitted,
    errAEEventWouldRequireUserConsent, typeWildCard,
};
use objc2_event_kit::{EKAuthorizationStatus, EKEntityType, EKEventStore};
use objc2_foundation::{NSAppleEventDescriptor, NSBundle, NSError, NSString, NSURL};
use objc2_photos::{PHAccessLevel, PHAuthorizationStatus, PHPhotoLibrary};
use objc2_speech::{SFSpeechRecognizer, SFSpeechRecognizerAuthorizationStatus};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNNotificationSettings, UNUserNotificationCenter,
};

use crate::{Error, Permission, Status, Support, settled};

pub(crate) fn support(permission: &Permission) -> Support {
    let native = match permission {
        Permission::Accessibility
        | Permission::Automation { .. }
        | Permission::Bluetooth
        | Permission::Camera
        | Permission::Contacts
        | Permission::EventPosting
        | Permission::InputMonitoring
        | Permission::Location
        | Permission::Microphone
        | Permission::Notifications
        | Permission::Photos
        | Permission::PhotosAddOnly
        | Permission::ScreenRecording
        | Permission::SpeechRecognition => true,
        Permission::Calendars | Permission::CalendarsAddOnly | Permission::Reminders => {
            available!(macos = 14.0)
        }
        _ => false,
    };
    Support {
        status: native
            || matches!(
                permission,
                Permission::Clipboard | Permission::FullDiskAccess
            ),
        request: native,
        open_settings: true,
    }
}

pub(crate) fn status(permission: &Permission) -> Result<Status, Error> {
    if !support(permission).status {
        return Err(Error::Unsupported);
    }
    match permission {
        Permission::Accessibility => Ok(accessibility_status()),
        Permission::Automation { bundle_id } => automation(bundle_id, false),
        Permission::Bluetooth => Ok(bluetooth_status()),
        Permission::Calendars => Ok(event_kit_status(EKEntityType::Event, Status::NotGranted)),
        Permission::CalendarsAddOnly => Ok(event_kit_status(EKEntityType::Event, Status::Granted)),
        Permission::Camera => Ok(media_status(media_type(permission)?)),
        Permission::Clipboard => Ok(clipboard_status()),
        // SAFETY: The class method has no preconditions.
        Permission::Contacts => Ok(contacts_from(unsafe {
            CNContactStore::authorizationStatusForEntityType(CNEntityType::Contacts)
        })),
        Permission::EventPosting => Ok(granted_or_missing(CGPreflightPostEventAccess())),
        Permission::FullDiskAccess => {
            full_disk_access_from(fs::read_dir(PROTECTED_DIRECTORY).map(drop))
        }
        // SAFETY: The function takes a value of its enumeration.
        Permission::InputMonitoring => Ok(input_monitoring_from(unsafe {
            IOHIDCheckAccess(REQUEST_LISTEN_EVENT)
        })),
        Permission::Location => Ok(location_status()),
        Permission::Microphone => Ok(media_status(media_type(permission)?)),
        Permission::Notifications => {
            let (sender, receiver) = mpsc::channel();
            read_notification_status(&*notification_center()?, move |status| {
                let _ = sender.send(status);
            });
            receiver
                .recv_timeout(NOTIFICATION_TIMEOUT)
                .map_err(|_| Error::Unavailable)?
        }
        Permission::Photos => Ok(photos_status(PHAccessLevel::ReadWrite)),
        Permission::PhotosAddOnly => Ok(photos_status(PHAccessLevel::AddOnly)),
        Permission::Reminders => Ok(event_kit_status(EKEntityType::Reminder, Status::NotGranted)),
        Permission::ScreenRecording => Ok(granted_or_missing(CGPreflightScreenCaptureAccess())),
        // SAFETY: The class method has no preconditions.
        Permission::SpeechRecognition => Ok(speech_from(unsafe {
            SFSpeechRecognizer::authorizationStatus()
        })),
        _ => Err(Error::Unsupported),
    }
}

pub(crate) fn request(
    permission: &Permission,
    complete: impl FnOnce(Result<Status, Error>) + Send + 'static,
) -> Result<(), Error> {
    if !support(permission).request {
        return Err(Error::Unsupported);
    }
    match permission.usage_description_key() {
        Some(key) if !has_usage_description(key) => {
            return Err(Error::MissingUsageDescription(key));
        }
        _ => {}
    }
    match permission {
        Permission::Accessibility => in_background(complete, || {
            prompt_accessibility();
            Ok(accessibility_status())
        }),
        Permission::Automation { bundle_id } => {
            let bundle_id = bundle_id.clone();
            in_background(complete, move || automation(&bundle_id, true))
        }
        Permission::Bluetooth | Permission::Location => request_with_delegate(permission, complete),
        Permission::EventPosting => request_access(permission, CGRequestPostEventAccess, complete),
        Permission::InputMonitoring => {
            request_access(permission, CGRequestListenEventAccess, complete)
        }
        Permission::ScreenRecording => {
            request_access(permission, CGRequestScreenCaptureAccess, complete)
        }
        Permission::Notifications => request_notifications(notification_center()?, complete),
        _ => request_with_block(permission, complete),
    }
}

pub(crate) fn open_settings(permission: &Permission) -> Result<(), Error> {
    if MainThreadMarker::new().is_none() {
        return Err(Error::MainThreadRequired);
    }
    let opened = autoreleasepool(|_| {
        NSURL::URLWithString(&NSString::from_str(settings_page(permission)))
            .is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url))
    });
    if opened {
        Ok(())
    } else {
        Err(Error::SettingsNotOpened)
    }
}

fn settings_page(permission: &Permission) -> &'static str {
    macro_rules! privacy {
        ($page:literal) => {
            concat!(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_",
                $page
            )
        };
    }
    match permission {
        Permission::Accessibility | Permission::EventPosting => privacy!("Accessibility"),
        Permission::AppManagement => privacy!("AppBundles"),
        Permission::Automation { .. } => privacy!("Automation"),
        Permission::Bluetooth => privacy!("Bluetooth"),
        Permission::Calendars | Permission::CalendarsAddOnly => privacy!("Calendars"),
        Permission::Camera => privacy!("Camera"),
        Permission::Clipboard => privacy!("Pasteboard"),
        Permission::Contacts => privacy!("Contacts"),
        Permission::FilesAndFolders => privacy!("FilesAndFolders"),
        Permission::FullDiskAccess => privacy!("AllFiles"),
        Permission::InputMonitoring => privacy!("ListenEvent"),
        Permission::LocalNetwork => privacy!("LocalNetwork"),
        Permission::Location => privacy!("LocationServices"),
        Permission::MediaLibrary => privacy!("Media"),
        Permission::Microphone => privacy!("Microphone"),
        Permission::Notifications => {
            "x-apple.systempreferences:com.apple.preference.notifications?Notifications"
        }
        Permission::Photos | Permission::PhotosAddOnly => privacy!("Photos"),
        Permission::Reminders => privacy!("Reminders"),
        Permission::ScreenRecording => privacy!("ScreenCapture"),
        Permission::SpeechRecognition => privacy!("SpeechRecognition"),
        Permission::SystemAudioRecording => privacy!("AudioCapture"),
    }
}

fn has_usage_description(key: &str) -> bool {
    autoreleasepool(|_| {
        NSBundle::mainBundle()
            .infoDictionary()
            .and_then(|info| info.objectForKey(&NSString::from_str(key)))
            .and_then(|value| value.downcast::<NSString>().ok())
            .is_some_and(|text| !text.to_string().trim().is_empty())
    })
}

fn granted_or_missing(granted: bool) -> Status {
    if granted {
        Status::Granted
    } else {
        Status::NotGranted
    }
}

/// Runs a request that can block until the user answers.
fn in_background(
    complete: impl FnOnce(Result<Status, Error>) + Send + 'static,
    request: impl FnOnce() -> Result<Status, Error> + Send + 'static,
) -> Result<(), Error> {
    thread::Builder::new()
        .name("system-permissions".into())
        .spawn(move || complete(autoreleasepool(|_| request())))
        .map(drop)
        .map_err(|_| Error::Unavailable)
}

/// Trusts a positive answer over the status, which can stay the same until the application
/// restarts.
fn request_access(
    permission: &Permission,
    request: extern "C-unwind" fn() -> bool,
    complete: impl FnOnce(Result<Status, Error>) + Send + 'static,
) -> Result<(), Error> {
    let permission = permission.clone();
    in_background(complete, move || {
        if request() {
            Ok(Status::Granted)
        } else {
            status(&permission)
        }
    })
}

/// Turns a callback that runs once into a block, which could run again.
fn once<T>(callback: impl FnOnce(T) + Send) -> impl Fn(T) {
    let callback = Mutex::new(Some(callback));
    move |value| {
        let callback = callback
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take();
        if let Some(callback) = callback {
            callback(value);
        }
    }
}

/// Requests a permission whose framework reports the answer of the user.
fn request_with_block(
    permission: &Permission,
    complete: impl FnOnce(Result<Status, Error>) + Send + 'static,
) -> Result<(), Error> {
    let answered = {
        let permission = permission.clone();
        move || complete(settled(status(&permission)))
    };
    // SAFETY: The frameworks copy each block, whose arguments match its declaration. The
    // blocks only own values that can move to the thread of the callback.
    unsafe {
        match permission {
            Permission::Camera | Permission::Microphone => {
                let block = RcBlock::new(once(move |_: Bool| answered()));
                AVCaptureDevice::requestAccessForMediaType_completionHandler(
                    media_type(permission)?,
                    &block,
                );
            }
            Permission::Photos | Permission::PhotosAddOnly => {
                let level = match permission {
                    Permission::PhotosAddOnly => PHAccessLevel::AddOnly,
                    _ => PHAccessLevel::ReadWrite,
                };
                let block = RcBlock::new(once(move |_: PHAuthorizationStatus| answered()));
                PHPhotoLibrary::requestAuthorizationForAccessLevel_handler(level, &block);
            }
            Permission::SpeechRecognition => {
                let block = RcBlock::new(once(move |_: SFSpeechRecognizerAuthorizationStatus| {
                    answered()
                }));
                SFSpeechRecognizer::requestAuthorization(&block);
            }
            Permission::Contacts => {
                let store = CNContactStore::new();
                let answered = once(move |()| answered());
                let retained = store.clone();
                let block = RcBlock::new(move |_: Bool, _: *mut NSError| {
                    let _store = &retained;
                    answered(());
                });
                store.requestAccessForEntityType_completionHandler(CNEntityType::Contacts, &block);
            }
            Permission::Calendars | Permission::CalendarsAddOnly | Permission::Reminders => {
                let store = EKEventStore::new();
                let answered = once(move |()| answered());
                let retained = store.clone();
                let block = RcBlock::new(move |_: Bool, _: *mut NSError| {
                    let _store = &retained;
                    answered(());
                });
                let block = RcBlock::as_ptr(&block);
                match permission {
                    Permission::Calendars => store.requestFullAccessToEventsWithCompletion(block),
                    Permission::CalendarsAddOnly => {
                        store.requestWriteOnlyAccessToEventsWithCompletion(block)
                    }
                    _ => store.requestFullAccessToRemindersWithCompletion(block),
                }
            }
            _ => return Err(Error::Unsupported),
        }
    }
    Ok(())
}

/// A request to a framework that tells the delegate of its manager about the answer.
struct ManagerRequest {
    _manager: Retained<NSObject>,
    _delegate: Retained<ManagerDelegate>,
    complete: Box<dyn FnOnce(Result<Status, Error>)>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<Option<ManagerRequest>>]
    struct ManagerDelegate;

    // SAFETY: NSObjectProtocol has no safety requirements.
    unsafe impl NSObjectProtocol for ManagerDelegate {}

    // SAFETY: The method matches its declaration.
    unsafe impl CLLocationManagerDelegate for ManagerDelegate {
        #[unsafe(method(locationManagerDidChangeAuthorization:))]
        fn location_changed(&self, _: &CLLocationManager) {
            self.decided(location_status());
        }
    }

    // SAFETY: The method matches its declaration.
    unsafe impl CBCentralManagerDelegate for ManagerDelegate {
        #[unsafe(method(centralManagerDidUpdateState:))]
        fn bluetooth_changed(&self, manager: &CBCentralManager) {
            // SAFETY: The property has no preconditions.
            if unsafe { manager.state() } == CBManagerState::Unsupported {
                self.answer(settled(Ok(bluetooth_status())));
            } else {
                self.decided(bluetooth_status());
            }
        }
    }
);

impl ManagerDelegate {
    /// Both frameworks also report the state from before the decision.
    fn decided(&self, status: Status) {
        if status != Status::NotDetermined {
            self.answer(Ok(status));
        }
    }

    fn answer(&self, result: Result<Status, Error>) {
        if let Some(request) = self.ivars().take() {
            (request.complete)(result);
        }
    }
}

fn request_with_delegate(
    permission: &Permission,
    complete: impl FnOnce(Result<Status, Error>) + Send + 'static,
) -> Result<(), Error> {
    let main_thread = MainThreadMarker::new().ok_or(Error::MainThreadRequired)?;
    let delegate = ManagerDelegate::alloc(main_thread).set_ivars(Cell::new(None));
    // SAFETY: The signature of NSObject's initializer is correct.
    let delegate: Retained<ManagerDelegate> = unsafe { msg_send![super(delegate), init] };
    // SAFETY: Both managers refer to the delegate without retaining it. The request keeps the
    // two alive until the answer.
    let manager = unsafe {
        match permission {
            Permission::Location => {
                let manager = CLLocationManager::new();
                manager.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                manager.requestWhenInUseAuthorization();
                Retained::into_super(manager)
            }
            _ => Retained::into_super(Retained::into_super(
                CBCentralManager::initWithDelegate_queue(
                    CBCentralManager::alloc(),
                    Some(ProtocolObject::from_ref(&*delegate)),
                    None,
                ),
            )),
        }
    };
    delegate.ivars().set(Some(ManagerRequest {
        _manager: manager,
        _delegate: delegate.clone(),
        complete: Box::new(complete),
    }));
    Ok(())
}

fn location_status() -> Status {
    // The instance property can lag behind in a manager that is new.
    // SAFETY: The class method has no preconditions.
    #[allow(deprecated)]
    location_from(unsafe { CLLocationManager::authorizationStatus_class() })
}

fn location_from(status: CLAuthorizationStatus) -> Status {
    match status {
        CLAuthorizationStatus::AuthorizedAlways => Status::Granted,
        CLAuthorizationStatus::Denied => Status::Denied,
        CLAuthorizationStatus::Restricted => Status::Restricted,
        CLAuthorizationStatus::NotDetermined => Status::NotDetermined,
        _ => Status::Unknown,
    }
}

fn bluetooth_status() -> Status {
    // SAFETY: The class property has no preconditions.
    bluetooth_from(unsafe { CBManager::authorization_class() })
}

fn bluetooth_from(authorization: CBManagerAuthorization) -> Status {
    match authorization {
        CBManagerAuthorization::AllowedAlways => Status::Granted,
        CBManagerAuthorization::Denied => Status::Denied,
        CBManagerAuthorization::Restricted => Status::Restricted,
        CBManagerAuthorization::NotDetermined => Status::NotDetermined,
        _ => Status::Unknown,
    }
}

/// Before macOS 15.4, every application can read the clipboard.
fn clipboard_status() -> Status {
    if available!(macos = 15.4) {
        clipboard_from(NSPasteboard::generalPasteboard().accessBehavior())
    } else {
        Status::NotRequired
    }
}

fn clipboard_from(behavior: NSPasteboardAccessBehavior) -> Status {
    match behavior {
        NSPasteboardAccessBehavior::AlwaysAllow => Status::Granted,
        NSPasteboardAccessBehavior::AlwaysDeny => Status::Denied,
        NSPasteboardAccessBehavior::Ask | NSPasteboardAccessBehavior::Default => {
            Status::NotDetermined
        }
        _ => Status::Unknown,
    }
}

/// macOS has no query for full disk access. Only processes that have it can list this directory.
const PROTECTED_DIRECTORY: &str = "/Library/Application Support/com.apple.TCC";

fn full_disk_access_from(listed: std::io::Result<()>) -> Result<Status, Error> {
    match listed {
        Ok(()) => Ok(Status::Granted),
        Err(error) if error.kind() == ErrorKind::PermissionDenied => Ok(Status::NotGranted),
        Err(_) => Err(Error::Unavailable),
    }
}

const AX_TARGET: &CStr = c"kAXTrustedCheckOptionTargetBundleIdentifier";
const AX_ALL_APPLICATIONS: &CStr = c"kAXTrustedCheckTargetAllApplications";

fn accessibility_status() -> Status {
    // SAFETY: The query has no preconditions.
    let any = unsafe { AXIsProcessTrusted() };
    let all = system_string(AX_TARGET)
        .zip(system_string(AX_ALL_APPLICATIONS))
        .map(|(target, all)| {
            let options = CFDictionary::<CFString, CFType>::from_slices(&[target], &[all.as_ref()]);
            // SAFETY: The option takes this constant.
            unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) }
        });
    accessibility_from(any, all)
}

/// Since macOS 27.3, the user can limit access to chosen applications.
fn accessibility_from(any: bool, all: Option<bool>) -> Status {
    match (any, all) {
        (_, Some(true)) | (true, None) => Status::Granted,
        (true, Some(false)) => Status::Limited,
        (false, _) => Status::NotGranted,
    }
}

fn prompt_accessibility() {
    // SAFETY: The framework defines the key.
    let prompt = unsafe { kAXTrustedCheckOptionPrompt };
    let yes: &CFType = CFBoolean::new(true).as_ref();
    let options = match system_string(AX_TARGET).zip(system_string(AX_ALL_APPLICATIONS)) {
        Some((target, all)) => {
            CFDictionary::<CFString, CFType>::from_slices(&[prompt, target], &[yes, all.as_ref()])
        }
        None => CFDictionary::from_slices(&[prompt], &[yes]),
    };
    // SAFETY: Each option has a value of its documented type.
    unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) };
}

/// Looks up a string constant that older systems do not have.
fn system_string(name: &CStr) -> Option<&'static CFString> {
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }
    const RTLD_DEFAULT: *mut c_void = -2_isize as *mut c_void;
    // SAFETY: The callers name constants of type CFStringRef, which live as long as the process.
    unsafe {
        let constant = dlsym(RTLD_DEFAULT, name.as_ptr()).cast::<*const CFString>();
        constant.as_ref().and_then(|string| string.as_ref())
    }
}

const REQUEST_LISTEN_EVENT: u32 = 1;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOHIDCheckAccess(request: u32) -> u32;
}

fn input_monitoring_from(access: u32) -> Status {
    match access {
        0 => Status::Granted,
        1 => Status::Denied,
        2 => Status::NotDetermined,
        _ => Status::Unknown,
    }
}

fn automation(bundle_id: &str, prompt: bool) -> Result<Status, Error> {
    let target =
        NSAppleEventDescriptor::descriptorWithBundleIdentifier(&NSString::from_str(bundle_id));
    let address = target.aeDesc();
    if address.is_null() {
        return Err(Error::Unavailable);
    }
    // SAFETY: The descriptor outlives the call and owns the non-null address.
    automation_from(unsafe {
        AEDeterminePermissionToAutomateTarget(address, typeWildCard, typeWildCard, prompt)
    })
}

fn automation_from(code: i32) -> Result<Status, Error> {
    const PROCESS_NOT_FOUND: i32 = -600;
    match code {
        0 => Ok(Status::Granted),
        _ if code == errAEEventNotPermitted => Ok(Status::Denied),
        _ if code == errAEEventWouldRequireUserConsent => Ok(Status::NotDetermined),
        PROCESS_NOT_FOUND => Err(Error::TargetNotRunning),
        _ => Err(Error::Unavailable),
    }
}

const NOTIFICATION_TIMEOUT: Duration = Duration::from_secs(5);

/// The framework raises an exception in processes without an application bundle.
fn notification_center() -> Result<Retained<UNUserNotificationCenter>, Error> {
    let bundle = NSBundle::mainBundle();
    let is_application = bundle
        .bundleIdentifier()
        .is_some_and(|id| !id.to_string().trim().is_empty())
        && bundle
            .bundleURL()
            .pathExtension()
            .is_some_and(|extension| extension.to_string() == "app");
    if is_application {
        Ok(UNUserNotificationCenter::currentNotificationCenter())
    } else {
        Err(Error::Unavailable)
    }
}

fn read_notification_status(
    center: &UNUserNotificationCenter,
    complete: impl FnOnce(Result<Status, Error>) + Send + 'static,
) {
    let complete = once(complete);
    let block = RcBlock::new(move |settings: *mut UNNotificationSettings| {
        // SAFETY: Settings that are not nil live for the duration of the callback.
        let settings = unsafe { settings.as_ref() };
        complete(
            settings
                .map(|settings| notifications_from(settings.authorizationStatus()))
                .ok_or(Error::Unavailable),
        );
    });
    // The settings are nil if the notification service cannot be reached, contrary to the
    // declaration in objc2-user-notifications.
    // SAFETY: The block takes one object and returns nothing, as the method declares.
    unsafe {
        let _: () = msg_send![center, getNotificationSettingsWithCompletionHandler: &*block];
    }
}

fn request_notifications(
    center: Retained<UNUserNotificationCenter>,
    complete: impl FnOnce(Result<Status, Error>) + Send + 'static,
) -> Result<(), Error> {
    let answered = once(move |()| {
        read_notification_status(
            &UNUserNotificationCenter::currentNotificationCenter(),
            move |status| complete(settled(status)),
        );
    });
    let block = RcBlock::new(move |_: Bool, _: *mut NSError| answered(()));
    center.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert
            | UNAuthorizationOptions::Badge
            | UNAuthorizationOptions::Sound,
        &block,
    );
    Ok(())
}

fn media_type(permission: &Permission) -> Result<&'static AVMediaType, Error> {
    // SAFETY: The framework defines both constants.
    unsafe {
        match permission {
            Permission::Camera => AVMediaTypeVideo,
            _ => AVMediaTypeAudio,
        }
    }
    .ok_or(Error::Unavailable)
}

fn media_status(media: &AVMediaType) -> Status {
    // SAFETY: The class method accepts both media types of this module.
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(media) } {
        AVAuthorizationStatus::Authorized => Status::Granted,
        AVAuthorizationStatus::Denied => Status::Denied,
        AVAuthorizationStatus::Restricted => Status::Restricted,
        AVAuthorizationStatus::NotDetermined => Status::NotDetermined,
        _ => Status::Unknown,
    }
}

fn contacts_from(status: CNAuthorizationStatus) -> Status {
    match status {
        CNAuthorizationStatus::Authorized => Status::Granted,
        CNAuthorizationStatus::Limited => Status::Limited,
        CNAuthorizationStatus::Denied => Status::Denied,
        CNAuthorizationStatus::Restricted => Status::Restricted,
        CNAuthorizationStatus::NotDetermined => Status::NotDetermined,
        _ => Status::Unknown,
    }
}

fn event_kit_status(entity: EKEntityType, write_only: Status) -> Status {
    // SAFETY: The class method accepts every entity type.
    event_kit_from(
        unsafe { EKEventStore::authorizationStatusForEntityType(entity) },
        write_only,
    )
}

fn event_kit_from(status: EKAuthorizationStatus, write_only: Status) -> Status {
    match status {
        EKAuthorizationStatus::FullAccess => Status::Granted,
        EKAuthorizationStatus::WriteOnly => write_only,
        EKAuthorizationStatus::Denied => Status::Denied,
        EKAuthorizationStatus::Restricted => Status::Restricted,
        EKAuthorizationStatus::NotDetermined => Status::NotDetermined,
        _ => Status::Unknown,
    }
}

fn photos_status(level: PHAccessLevel) -> Status {
    // SAFETY: The class method accepts every access level.
    match unsafe { PHPhotoLibrary::authorizationStatusForAccessLevel(level) } {
        PHAuthorizationStatus::Authorized => Status::Granted,
        PHAuthorizationStatus::Limited => Status::Limited,
        PHAuthorizationStatus::Denied => Status::Denied,
        PHAuthorizationStatus::Restricted => Status::Restricted,
        PHAuthorizationStatus::NotDetermined => Status::NotDetermined,
        _ => Status::Unknown,
    }
}

fn speech_from(status: SFSpeechRecognizerAuthorizationStatus) -> Status {
    match status {
        SFSpeechRecognizerAuthorizationStatus::Authorized => Status::Granted,
        SFSpeechRecognizerAuthorizationStatus::Denied => Status::Denied,
        SFSpeechRecognizerAuthorizationStatus::Restricted => Status::Restricted,
        SFSpeechRecognizerAuthorizationStatus::NotDetermined => Status::NotDetermined,
        _ => Status::Unknown,
    }
}

fn notifications_from(status: UNAuthorizationStatus) -> Status {
    match status {
        UNAuthorizationStatus::Authorized => Status::Granted,
        UNAuthorizationStatus::Provisional => Status::Provisional,
        UNAuthorizationStatus::Denied => Status::Denied,
        UNAuthorizationStatus::NotDetermined => Status::NotDetermined,
        _ => Status::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accessibility_is_limited_when_only_some_applications_are_allowed() {
        for (any, all, expected) in [
            (true, None, Status::Granted),
            (true, Some(true), Status::Granted),
            (true, Some(false), Status::Limited),
            (false, None, Status::NotGranted),
            (false, Some(false), Status::NotGranted),
        ] {
            assert_eq!(accessibility_from(any, all), expected);
        }
    }

    #[test]
    fn accessibility_constants_exist_since_macos_27_3() {
        let expected = available!(macos = 27.3);
        assert_eq!(system_string(AX_TARGET).is_some(), expected);
        assert_eq!(system_string(AX_ALL_APPLICATIONS).is_some(), expected);
        assert!(system_string(c"kSystemPermissionsMissing").is_none());
    }

    #[test]
    fn input_monitoring_tells_a_refusal_from_no_decision() {
        for (raw, expected) in [
            (0, Status::Granted),
            (1, Status::Denied),
            (2, Status::NotDetermined),
            (3, Status::Unknown),
        ] {
            assert_eq!(input_monitoring_from(raw), expected);
        }
    }

    #[test]
    fn automation_keeps_the_decision_and_reports_a_stopped_target() {
        for (code, expected) in [
            (0, Ok(Status::Granted)),
            (-1743, Ok(Status::Denied)),
            (-1744, Ok(Status::NotDetermined)),
            (-600, Err(Error::TargetNotRunning)),
            (-1, Err(Error::Unavailable)),
        ] {
            assert_eq!(automation_from(code), expected);
        }
    }

    #[test]
    fn full_disk_access_is_missing_only_when_the_system_refuses() {
        for (listed, expected) in [
            (Ok(()), Ok(Status::Granted)),
            (
                Err(ErrorKind::PermissionDenied.into()),
                Ok(Status::NotGranted),
            ),
            (Err(ErrorKind::NotFound.into()), Err(Error::Unavailable)),
        ] {
            assert_eq!(full_disk_access_from(listed), expected);
        }
    }

    #[test]
    fn framework_statuses_keep_unknown_values_apart() {
        for (raw, expected) in [
            (0, Status::NotDetermined),
            (1, Status::Restricted),
            (2, Status::Denied),
            (3, Status::Granted),
            (99, Status::Unknown),
        ] {
            assert_eq!(bluetooth_from(CBManagerAuthorization(raw)), expected);
            let raw = raw.try_into().unwrap();
            assert_eq!(location_from(CLAuthorizationStatus(raw)), expected);
        }
        for (raw, expected) in [
            (0, Status::NotDetermined),
            (1, Status::Restricted),
            (2, Status::Denied),
            (3, Status::Granted),
            (99, Status::Unknown),
        ] {
            assert_eq!(contacts_from(CNAuthorizationStatus(raw)), expected);
        }
        for (raw, expected) in [
            (0, Status::NotDetermined),
            (1, Status::Denied),
            (2, Status::Restricted),
            (3, Status::Granted),
            (99, Status::Unknown),
        ] {
            assert_eq!(
                speech_from(SFSpeechRecognizerAuthorizationStatus(raw)),
                expected
            );
        }
        for (raw, expected) in [
            (0, Status::NotDetermined),
            (1, Status::Denied),
            (2, Status::Granted),
            (3, Status::Provisional),
            (99, Status::Unknown),
        ] {
            assert_eq!(notifications_from(UNAuthorizationStatus(raw)), expected);
        }
    }

    #[test]
    fn adding_events_is_enough_only_to_add_events() {
        for (raw, calendars, add_only) in [
            (0, Status::NotDetermined, Status::NotDetermined),
            (2, Status::Denied, Status::Denied),
            (3, Status::Granted, Status::Granted),
            (4, Status::NotGranted, Status::Granted),
        ] {
            let status = EKAuthorizationStatus(raw);
            assert_eq!(event_kit_from(status, Status::NotGranted), calendars);
            assert_eq!(event_kit_from(status, Status::Granted), add_only);
        }
    }

    #[test]
    fn the_clipboard_is_undetermined_while_macos_asks_each_time() {
        for (raw, expected) in [
            (0, Status::NotDetermined),
            (1, Status::NotDetermined),
            (2, Status::Granted),
            (3, Status::Denied),
            (4, Status::Unknown),
        ] {
            assert_eq!(clipboard_from(NSPasteboardAccessBehavior(raw)), expected);
        }
    }

    #[test]
    fn a_framework_answer_without_a_decision_is_an_error() {
        assert_eq!(settled(Ok(Status::NotDetermined)), Err(Error::Unavailable));
        for result in [
            Ok(Status::Granted),
            Ok(Status::Denied),
            Err(Error::Unsupported),
        ] {
            assert_eq!(settled(result), result);
        }
    }

    #[test]
    fn block_callbacks_run_once() {
        let (sender, receiver) = mpsc::channel();
        let callback = once(move |value| sender.send(value).unwrap());
        callback(1);
        callback(2);
        assert_eq!(receiver.iter().collect::<Vec<_>>(), [1]);
    }
}
