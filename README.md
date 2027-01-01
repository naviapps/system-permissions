# System Permissions

Check and request privacy permissions on macOS and Windows, and open the right settings page.

- **The same code for both systems.** Where Windows has no restriction, such as for controlling
  other applications, the status is `NotRequired`. On other platforms, the crate compiles and
  returns errors.
- **No invented refusals.** If macOS only says that access is missing, the status is `NotGranted`,
  not `Denied`.
- **No surprises.** Checks never prompt. macOS can end a process that requests access without
  explaining why. The crate returns an error instead.

## Usage

```sh
cargo add system-permissions
```

Check a permission, and ask for it when the user turns on the feature:

```rust,no_run
use system_permissions::{Error, Permission, Status, open_settings, request, status, support};

fn turn_on_microphone() -> Result<(), Error> {
    let microphone = Permission::Microphone;
    match status(&microphone)? {
        current if current.allows_access() => println!("Ready"),
        Status::NotDetermined if support(&microphone).request => {
            // The result can arrive on any thread.
            request(&microphone, |result| println!("{result:?}"))?;
        }
        // Windows has no request. Some versions ask when the application first uses it.
        Status::NotDetermined => println!("Ready"),
        Status::Restricted => println!("A policy prevents access"),
        _ => open_settings(&microphone)?,
    }
    Ok(())
}
```

Check again when the user comes back to your application, since the status can change at any time.

Call `request` for the location and Bluetooth on the main thread, and `open_settings` too on macOS.
Checks of notifications and Apple Events on macOS, and most checks on Windows, wait for another
process. Prefer a background thread for those.

The [API documentation](https://docs.rs/system-permissions) describes each permission. To see the
status of each for your terminal, clone the repository and run `cargo run --example status`.

## What each status means

| Status                                               | What to do                                                             |
| ---------------------------------------------------- | ---------------------------------------------------------------------- |
| `Granted`, `Limited`, `Provisional` or `NotRequired` | Use the feature. `allows_access()` is true.                            |
| `NotDetermined`                                      | Request access, or use the feature if there is no request.             |
| `NotGranted`                                         | Request access if you can. If it stays missing, offer the settings.    |
| `Denied`                                             | Offer the settings. A request does not prompt.                         |
| `Restricted`                                         | Explain that a policy prevents access.                                 |
| `Unknown`                                            | Offer the settings. This version of the crate does not know the state. |

## macOS

Needs macOS 11 or later.

| Permissions                                                                             | Check | Request | Settings |
| --------------------------------------------------------------------------------------- | ----- | ------- | -------- |
| Accessibility, event posting, input monitoring, screen recording                        | Yes   | Yes     | Yes      |
| Camera, microphone, location, Bluetooth                                                 | Yes   | Yes     | Yes      |
| Contacts, photos, speech recognition                                                    | Yes   | Yes     | Yes      |
| Calendars, adding calendar events, reminders (macOS 14 or later)                        | Yes   | Yes     | Yes      |
| Automation (Apple Events to one application), notifications                             | Yes   | Yes     | Yes      |
| Clipboard, full disk access                                                             | Yes   | No      | Yes      |
| App management, files and folders, local network, media library, system audio recording | No    | No      | Yes      |

- Most requests show a text that you write in the Info.plist of your application, under a key such
  as `NSMicrophoneUsageDescription`. `Permission::usage_description_key` names the key. Without the
  text, as in a plain `cargo run`, the request returns `Error::MissingUsageDescription`.
- A sandboxed or hardened application also needs the matching entitlements.
- For Apple Events, use `Permission::automation("com.apple.TextEdit")`. The target has to be
  running.
- Notifications need an application bundle.
- Since macOS 27.3, the user can limit accessibility to chosen applications. That is `Limited`. The
  settings page is called System & App Protection Override there.
- `Calendars` is `NotGranted` if the user allowed only adding events. Use `CalendarsAddOnly` if that
  is enough.
- The clipboard is `NotDetermined` if macOS can ask each time your application reads it. macOS never
  asks when the user pastes.
- macOS cannot report full disk access, so the check tries to list a protected folder.
- For full disk access and the local network, the settings open at Privacy & Security, since macOS
  has no link to their own pages.

## Windows

Needs Windows 10 version 1903 or later.

| Permissions                                               | Check         | Request | Settings |
| --------------------------------------------------------- | ------------- | ------- | -------- |
| Location                                                  | Yes           | Yes     | Yes      |
| Camera, microphone, notifications                         | Yes           | No      | Yes      |
| Screen recording                                          | No            | No      | Yes      |
| Accessibility, clipboard, event posting, input monitoring | `NotRequired` | No      | No       |

Every other permission returns `Error::Unsupported`.

- Windows has no request for the camera and microphone. Some versions ask when an application first
  uses them.
- Without an MSIX package, notifications need an
  [AppUserModelID](https://learn.microsoft.com/windows/win32/shell/appids), and Windows gives no
  answer before the application has shown its first one.
- An MSIX package has to declare the `webcam`, `microphone` or `location` capability. Without it,
  the status is `Restricted`.
- The screen recording setting covers only some capture APIs, so there is no status for it.

## Development

Run `mise run check` with [mise](https://mise.jdx.dev/). The tests never prompt or open the
settings.

## License

[MIT](https://github.com/naviapps/system-permissions/blob/main/LICENSE)
