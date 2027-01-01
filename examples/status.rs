//! Prints permissions of this process, without prompting. Pass bundle identifiers to also
//! print Apple Events permissions.
use system_permissions::{Permission, status};

fn main() {
    let targets = std::env::args().skip(1).map(Permission::automation);
    for permission in [
        Permission::Accessibility,
        Permission::Bluetooth,
        Permission::Calendars,
        Permission::CalendarsAddOnly,
        Permission::Camera,
        Permission::Clipboard,
        Permission::Contacts,
        Permission::EventPosting,
        Permission::FullDiskAccess,
        Permission::InputMonitoring,
        Permission::Location,
        Permission::Microphone,
        Permission::Notifications,
        Permission::Photos,
        Permission::PhotosAddOnly,
        Permission::Reminders,
        Permission::ScreenRecording,
        Permission::SpeechRecognition,
    ]
    .into_iter()
    .chain(targets)
    {
        match status(&permission) {
            Ok(status) => println!("{permission:?}: {status:?}"),
            Err(error) => println!("{permission:?}: {error}"),
        }
    }
}
