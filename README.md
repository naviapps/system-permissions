# SystemPermissions

SystemPermissions lets Rust desktop apps discover permission capabilities,
observe authorization, request it where supported and direct users to Settings.
The host chooses which permissions it needs, supplies localized explanations,
and decides when to request access and how to recover.

- [Install and choose a permission](#rust)
- [Use the macOS adapter](#macos-permissions)
- [Use the Windows adapter](#windows-privacy)
- [Track permissions with your own provider](#custom-providers)
- [Develop and verify the SDK](DEVELOPMENT.md)

## Rust

Use Rust 1.99 or later and pin dependencies to the same full
[published SDK commit](https://github.com/naviapps/system-permissions/commits/main/).
Include the adapter for each platform your app supports. The
[portable crate](crates/core/Cargo.toml) works without native dependencies or
a desktop session.

```toml
[dependencies]
system-permissions = { git = "https://github.com/naviapps/system-permissions.git", rev = "<FULL_PUBLISHED_COMMIT_SHA>" }

[target.'cfg(target_os = "macos")'.dependencies]
system-permissions-macos = { git = "https://github.com/naviapps/system-permissions.git", rev = "<FULL_PUBLISHED_COMMIT_SHA>" }

[target.'cfg(target_os = "windows")'.dependencies]
system-permissions-windows = { git = "https://github.com/naviapps/system-permissions.git", rev = "<FULL_PUBLISHED_COMMIT_SHA>" }
```

Use `BUILT_IN_IDS` to discover built-ins. Construct a permission with
`Descriptor::built_in`, or use `Descriptor::automation` with the exact target
bundle identifier for Automation.

To try the metadata example, create a directory outside the SDK checkout and
any existing Cargo workspace.

```sh
mkdir permissions-example
cd permissions-example
```

With rustup, save a `rust-toolchain.toml` with the Rust release [pinned by the
SDK revision](rust-toolchain.toml) before initializing the project.

```toml
[toolchain]
channel = "1.100.1"
profile = "minimal"
```

Put rustup's Cargo bin directory first on `PATH` for the current shell.
On macOS or Linux, run the following commands.

```sh
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
cargo init --edition 2024
```

On Windows, use the Rust MSVC toolchain and install its
[C++ build tools and Windows SDK prerequisites](https://rust-lang.github.io/rustup/installation/windows-msvc.html).
In PowerShell, run these commands from the example directory.

```powershell
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$env:Path = "$(Join-Path $cargoHome 'bin');$env:Path"
cargo init --edition 2024
```

Add the portable `system-permissions` dependency above, save the example as
`src/main.rs` and run `cargo run` from the project directory.

```rust
use system_permissions::{Descriptor, Error, Platform, metadata};

fn main() -> Result<(), Error> {
    let permission = Descriptor::automation("com.apple.TextEdit")?;
    let info = metadata(&permission, Platform::Macos, None)?;
    println!("{info:?}");
    Ok(())
}
```

`metadata` returns the status and request capabilities, Settings destination,
relaunch guidance, default options and usage-description keys for the selected
platform. For operations that take `Option<&Options>`, pass `None` to select
the platform defaults. Pass explicit `Options` to choose a scope or payload.
`Options::validate_for` checks whether the options match a descriptor.

Use the full `PermissionResult` to drive UI. `Supported` carries an
observation such as `NotDetermined`, `Denied`, `Restricted` or `Unknown`.
`Unsupported` carries capabilities for fallback guidance, and `Failed`
carries an operation error. APIs returning `Result<_, Error>` can also report
contract errors, such as an invalid target identifier. `allows_access` includes
limited, provisional and ephemeral access. Keep those scopes in mind when
performing the actual operation, which can fail after a successful observation.

## macOS permissions

| Native support                                | Permission IDs                                                                                                                                                                                                                  |
| --------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Synchronous observation and request           | `accessibility`, `automation`, `input_monitoring`, `event_posting`, `screen_recording`                                                                                                                                          |
| Synchronous observation, asynchronous request | `camera`, `microphone`, `contacts`, `calendars`, `reminders`, `photos`, `speech_recognition`                                                                                                                                    |
| Asynchronous observation and request          | `notifications`                                                                                                                                                                                                                 |
| Settings and metadata                         | `location`, `bluetooth`, `local_network`, `media_library`, `system_audio_capture`, `desktop_folder`, `documents_folder`, `downloads_folder`, `network_volumes`, `removable_volumes`, `file_provider_domain`, `full_disk_access` |

### Observe, request and open Settings

A standalone process can start with a passive observation.

```rust
use system_permissions::{Descriptor, Error};

fn main() -> Result<(), Error> {
    let permission = Descriptor::built_in("input_monitoring")?;
    let result = system_permissions_macos::access(&permission, None, false)?;
    println!("{result:?}");
    Ok(())
}
```

- Use `access` for operations that the table marks synchronous. Its last
  argument is `false` for a passive observation and `true` for an explicit
  request. Keep Automation calls off the main thread. Prefer `access_live`
  or `access_async` for an event posting request so the adapter checks the
  existing grant and cancellation on the main queue before prompting.
- Use `access_live` for one operation with SDK scheduling. Pass
  `WorkKind::Refresh` to observe or `WorkKind::Request` from an explicit
  host action, along with a cancellation predicate and a callback that receives
  `Result<PermissionResult, Error>`.
- Use `access_async` to start on the caller's thread with a boolean request
  flag. Handle a returned `Err` immediately. Only calls returning `Ok(())`
  use the callback, which can run inline or on a native queue. Keep the app's
  event loop running, return promptly and forward UI updates to the host's
  UI queue.
- From an explicit action on the main thread, call
  `open_settings(&permission, None)` for its destination or
  `open_settings_app()` for the app itself. Event posting opens the app
  without selecting a pane. Successful navigation only acknowledges the
  launch. Offer a manual **Privacy & Security** path if a pane fails to
  open, and observe again after the user returns.

The macOS adapter runs built-in permission effects. Valid direct access and Settings
operations for a custom permission return `Unsupported` with its capability.
The host supplies the effects for [custom providers](#custom-providers).

Automation status is scoped to the target bundle identifier. When the target
is stopped, observation returns `Status::Unknown` without launching it.
An explicit request for a stopped target reports `OperationError::ApiUnavailable`.
Treat Accessibility, Input Monitoring and event-posting results as
process-wide observations. For app-scoped grants, verify event delivery and
posting separately in the target operation. A running app can retain an
observation after Settings changes. Use the relaunch guidance from `metadata`.

### Set up the host bundle

Use the selected descriptor and options with `metadata` to find the usage
descriptions to include in the host's Info.plist.
`missing_main_bundle_usage_descriptions` reports keys with missing, non-string,
empty or whitespace-only values in the running host's raw Info.plist.

```rust
use system_permissions::{Descriptor, Error, Options, PhotoAccessLevel};

fn main() -> Result<(), Error> {
    let photos = Descriptor::built_in("photos")?;
    let add_only = Options::Photos {
        photo_access_level: PhotoAccessLevel::AddOnly,
    };
    let missing = system_permissions_macos::missing_main_bundle_usage_descriptions(
        &photos,
        Some(&add_only),
    )?;
    println!("{missing:?}");
    Ok(())
}
```

To inspect a separate built bundle, pass its `NSBundle` to
`missing_usage_descriptions`. Use the [adapter's compatible version of
`objc2-foundation`](crates/macos/Cargo.toml) to create the bundle object.

Photos defaults to read/write with `NSPhotoLibraryUsageDescription`.
For add-only access, pass `PhotoAccessLevel::AddOnly` and provide
`NSPhotoLibraryAddUsageDescription`. Calendar and reminder requests use
EventKit's full-access APIs, which require macOS 14 or later.
Notifications require a running `.app` bundle with a bundle
identifier. The adapter reads current notification authorization before
requesting and reobserves after a successful request, preserving states such
as `Status::Provisional`.

#### Notification option wire contract

Use `Options::Notifications { notification_options: 5 }` for alert and sound,
or omit options for the default alert, badge and sound combination (`7`).
The asynchronous macOS operations also use that default for explicit
`Options::None`.

`notificationOptions` is an unsigned 64-bit integer in JSON. Combine SDK bits
with bitwise OR.

| Option                             | Wire bit |
| ---------------------------------- | -------: |
| Alert                              |        1 |
| Badge                              |        2 |
| Sound                              |        4 |
| Critical alert                     |        8 |
| Provisional                        |       16 |
| Provides app notification settings |       32 |

Validation and serialization preserve all 64 bits. The macOS adapter maps
only the named bits to native options. Saved native masks require translation
from their known original meaning. `CarPlay`, `Announcement` and
`TimeSensitive` have no assigned wire bits.

### Track state across observations

Use `MacosStore` when the UI needs ordered permission state across requests
and refreshes. Call `track` with the selected descriptors, then read the
initial snapshot and use `get` for individual results. Tracking deduplicates
in first-occurrence order and retains results for unchanged scopes. New
scopes start at `Status::Unknown`.

This standalone example observes only Input Monitoring. An app should post
the returned batch to its publication queue and let its UI loop continue.

```rust
use std::{error::Error, sync::mpsc};
use system_permissions::Descriptor;
use system_permissions_macos::MacosStore;

fn main() -> Result<(), Box<dyn Error>> {
    let store = MacosStore::new();
    let permission = Descriptor::built_in("input_monitoring")?;
    let initial = store.track(&[permission])?;
    let (send, ready) = mpsc::channel();
    store.refresh_all(
        || false,
        move |batch| {
            let _ = send.send(batch);
        },
    );
    let changes = ready.recv()??.complete(false)?;
    println!("{initial:?}\n{changes:?}");
    Ok(())
}
```

`refresh_all` observes tracked built-in permissions at their default options.
It skips pending requests and leaves custom observations and reservations to
the host. Use `access_scoped` with `WorkKind::Refresh` or
`WorkKind::Request` for one tracked built-in permission. Add-only Photos
returns a separate result and keeps the read/write scope and its pending work.
For a tracked custom permission, `access_scoped` with valid options returns the
current host-managed result without reserving work or modifying the store.
Use `MacosStore::from_state` with an existing `Arc<Mutex<Store>>` when
native and host providers need to share state. Use the portable `Store` to
admit and complete [custom provider](#custom-providers) work in that state.

Call `complete(cancelled)` on the batch on the same publication queue
used for tracking, using the latest cancellation state. The refresh batch
returns changes in tracking order. The scoped batch returns the scoped result
and any changes. A newer operation supersedes earlier work in the same scope.
Cancellation or dropping a batch retires its work without publishing, while
synchronous publication already under way retains its outcome. Cancellation
of a direct asynchronous operation can yield `Status::Unknown`. An OS dialog
or permission change can outlive cancellation.

## Windows privacy

The Windows adapter observes camera, microphone and location for the current
process through `AppCapability` on Windows 10 version 1903 or later.
For status, run with package identity and declare `webcam`, `microphone`
or `location` in the package manifest. A missing declaration maps to
`Status::Restricted`. An unpackaged process or an unavailable API returns
`OperationError::ApiUnavailable`. See the
[fixture package manifest](crates/windows/examples/package_identity/AppxManifest.xml)
for an example. The
[package identity fixture](crates/windows/examples/package_identity/main.rs) shows
how to check status and Settings admission from packaged and unpackaged apps.

With the Windows adapter in `Cargo.toml`, save this example as `src/main.rs`
and run `cargo run`. The unpackaged example reports `ApiUnavailable`.

```rust
use system_permissions::{Descriptor, Error, Options};

fn main() -> Result<(), Error> {
    let camera = Descriptor::built_in("camera")?;
    let result = system_permissions_windows::status(&camera, &Options::None);
    println!("{result:?}");
    Ok(())
}
```

- `request(&permission, &Options::None)` reports unsupported desktop consent
  without contacting the OS. For camera, microphone and location the result
  includes a Settings destination. Other built-ins, including notification
  authorization and event posting, have no Windows effect in this adapter.
- Call `admit_settings` with `Platform::Windows` to resolve a destination
  during UI preparation. From an explicit host action, call
  `open_settings(&permission, &Options::None)` on the caller's thread to
  open the built-in page. Observe status when the user returns. For tracked
  state, run native work outside the store lock.
- The convenience functions report invalid input as
  `OperationError::InvalidOptions`. Use `ValidatedPrivacy::new` when a
  binding needs the original contract error or wants to execute with its
  admitted capability.

## Custom providers

Use a validated namespaced ID such as `com.example.permission` and set the
descriptor's `custom` field to `Some(Custom { .. })`. Supply the host's
capabilities and usage-description keys and implement its native observation
and request effects. `Descriptor::identity` identifies a descriptor by its ID
and exact Automation target. The portable crate supplies validation,
admission and deterministic state. The host owns synchronization and
scheduling.

Use `admit_access` to check platform support for both direct and tracked
operations. Execute the provider only for `AccessAdmission::Proceed`, using
its resolved options. Use the result from `AccessAdmission::Complete` as
the direct return value or the tracked observation.

- For a tracked operation, call `Store::track` and `Store::admit_scoped`.
  If work is present, call `admit_access` with its canonical descriptor,
  resolved options and the request flag (`true` for `WorkKind::Request`).
  Clone the descriptor if it needs to outlive the store lock. Finish with
  `Store::complete_scoped` using the original descriptor, the store
  admission, the optional observation and current cancellation state.
- For a passive batch in a shared store, use `Store::admit_refreshes_matching`
  to select the provider's scopes. For example, pass
  `|permission| permission.custom.is_some()` when the host owns all custom
  permissions. Use `Store::admit_all_refreshes` when one provider handles every
  scope. Both methods return tokens and canonical descriptors in tracking
  order, skipping pending requests.
  Call `admit_access` for each descriptor with `request` set to `false`
  and `None` for options to use platform defaults. Match observations to
  tokens by position and pass them to `Store::complete_reservations`. Use
  `None` for an individual missing observation or to abandon the full
  batch. Completion retires current reservations even when their results
  are unchanged or discarded. Stale completions leave tracked state intact.
  Use `Store::snapshot` to read the full ordered state.
- For Settings navigation, `admit_settings` resolves the destination without
  opening it. Open trusted destinations only on an explicit host action.

The [standalone Rust consumer](fixtures/consumers/rust/src/main.rs) shows
validation, custom provider admission and stale completion with a fixture
result in a store that also tracks a built-in permission.
See the [Git consumer checks](DEVELOPMENT.md#distribution-and-git-consumer-checks)
to run it. Test requests and Settings navigation with injected effects, and use
a dedicated fixture app for live observations.

## License

Include the SDK's [MIT License](LICENSE) and the dependency notices in
[ThirdParty](ThirdParty/) with redistributed binaries. The
[objc2 notice manifest](ThirdParty/registry-upstream-notices.json) records the
verified archives and upstream revision.
