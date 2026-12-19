# SystemPermissions

System permission contracts and native integrations for Rust.
Hosts own product requirements, explanations, prompt timing and recovery UI.

Start with [Rust](#rust), [macOS permissions](#macos-permissions) or
[Windows privacy](#windows-privacy).

## Layout

| Path               | Contents                                 |
| ------------------ | ---------------------------------------- |
| `crates/`          | Portable Rust contracts and OS adapters  |
| `ThirdParty/`      | Original and registry dependency notices |
| `sdk-tooling.toml` | Pinned tooling and verification plans    |
| `fixtures/`        | Rust Git consumer and Windows MSIX setup |
| `distribution/`    | Native acceptance driver and its tests   |

## Responsibility

Hosts choose permissions, localized explanations, prompt timing, which onboarding
guidance to suppress, and how to recover after denial or cancellation.
Installing the SDK preserves existing preferences, Keychain contents and OS grants.

Rust owns descriptors, platform metadata, identifier/options/result validation,
access-state interpretation, direct and stored work admission, and state generations.
Direct admission selects the operation capability and fills omitted options before any host
provider runs. Explicit options retain their values. The store rejects stale results. macOS and Windows adapters own their OS calls and native
scheduling. A permission status is an observation, not a guarantee that a subsequent
operation succeeds. DesktopActions retains its actual execution results.

Unknown, denied, unsupported and failed are distinct. No check implicitly requests
access, opens Settings, changes security policy, elevates the process or installs
helpers. Cancellation cannot dismiss an OS dialog or reverse a permission change.
Started work still supersedes older tokens even when later cancelled. Cancellation
observed before state application publishes no result; once synchronous application
starts, its committed outcome is retained. Cancellation of direct asynchronous
access discards the observation and reports `Status::Unknown` when observed
before or after the native call.

## macOS permissions

Apple Events permission is scoped to a target application identifier. There is no
global granted Automation state. Set `target_application` on the `automation`
descriptor. A passive Automation check of a stopped target returns
`Status::Unknown` without launching the target or prompting. An explicit request
for a stopped target returns `OperationError::ApiUnavailable`.

The `system-permissions-macos` crate owns synchronous status checks for
Accessibility, Automation, Input Monitoring, event posting, Screen Recording,
camera, microphone, contacts, calendars, reminders, photos and speech recognition.
Pass `false` as the request argument for passive observations. Make Automation
calls off the main thread. Native notification operations require an app-bundle
process. A command-line process receives `OperationError::ApiUnavailable`. Notification
requests read the existing authorization and reobserve after successful completion,
including `Status::Provisional` when applicable. Event posting requests check for
an existing grant and cancellation on the main queue before prompting.
Usage descriptions remain the host's Info.plist responsibility.

Explicitly call `open_settings` or `open_settings_app` on the main thread.
Opening Settings for event posting launches the app without selecting a pane.
Event-posting permission is unsupported on Windows.
Treat these statuses as process-wide observations and handle failures for each
target operation.
The macOS 27.3 beta can list app-control utilities under
**System & App Protection Override** with access scoped to individual apps.
In a macOS 27.3 beta 3 test with access scoped to one app, a `.defaultTap`
event tap could register its full requested mask while
`CGPreflightPostEventAccess()` returned `false`. A Calculator-only trial
received no right-button callbacks in Calculator or TextEdit. The same signed
probe and input sequence received callbacks in both apps under full access.
Verify event delivery and posting separately against the target app.
In a separate full-grant test on the same beta, the running app still reported
the grant after removal in System Settings. Relaunching reflected the removal.
Provide a manual **Privacy & Security** path in onboarding, since the
Accessibility Settings deep link is undocumented.
[Apple's privacy guidance](https://support.apple.com/en-us/149699)
[Apple Developer Technical Support](https://developer.apple.com/forums/thread/857997)

## Windows privacy

The `system-permissions-windows` crate checks camera, microphone and location
privacy status for the current process without prompting. The native
`AppCapability` API requires Windows 10 version 1903 or later. The SDK requires
package identity for status and reports `apiUnavailable` if it cannot query the
API. Declare `webcam`, `microphone` or `location` in the package manifest as
appropriate. A missing capability declaration reports `restricted`.

Rust exposes `status`, `request` and `open_settings`. A direct desktop consent
request reports `PermissionResult::Unsupported` with the available Settings
destination and completes without contacting the OS. Use `admit_settings` with
`Platform::Windows` to resolve a destination without opening it. Open the page
only through an explicit host action. A successful launch reports navigation
only. Query status again after the user returns. The adapter runs on the caller's
thread outside the store lock.

## Notification option wire contract

`notificationOptions` is an unsigned 64-bit JSON integer.
Each name represents an SDK-defined wire bit.

| Option                             | Wire bit |
| ---------------------------------- | -------- |
| Alert                              | 1        |
| Badge                              | 2        |
| Sound                              | 4        |
| Critical alert                     | 8        |
| Provisional                        | 16       |
| Provides app notification settings | 32       |

Combine named values with bitwise OR; alert plus sound is `5`. Raw values retain
all 64 bits, including unknown bits, through validation and serialization. Unknown
bits do not add native capabilities. The macOS adapter maps each supported named
option explicitly to `UNAuthorizationOptions`; it does not cast the raw mask.
Windows notification authorization remains unsupported.

Raw masks carry neither version nor origin. Hosts migrating a saved native mask
must translate it only when its original meaning is known. `CarPlay`,
`Announcement` and `TimeSensitive` have no named wire bits.

## Rust

The `system-permissions` crate has no OS side effects. The macOS and Windows
crates provide native operations for their platforms. Use the complete published
SDK revision for each dependency and include the native crates you need.

```toml
[dependencies]
system-permissions = { git = "https://github.com/naviapps/system-permissions.git", rev = "<FULL_PUBLISHED_COMMIT_SHA>" }

[target.'cfg(target_os = "macos")'.dependencies]
system-permissions-macos = { git = "https://github.com/naviapps/system-permissions.git", rev = "<FULL_PUBLISHED_COMMIT_SHA>" }

[target.'cfg(target_os = "windows")'.dependencies]
system-permissions-windows = { git = "https://github.com/naviapps/system-permissions.git", rev = "<FULL_PUBLISHED_COMMIT_SHA>" }
```

```rust
let permission = system_permissions::Descriptor::built_in("screen_recording")?;
let status = system_permissions_macos::access(&permission, None, false)?;
```

Use `system_permissions_macos::access_live` for a direct operation with
cancellation and completion callbacks. For tracked state, use
`system_permissions_macos::MacosStore`. `track` validates and deduplicates the
permissions in first-occurrence order and preserves retained results. New scopes
start at `Status::Unknown`. Read the current result with `get`.

`refresh_all` reserves passive observations and skips scopes with a pending
request. `access_scoped` reserves one refresh or request. Pass `None` for platform
defaults. `Options::Photos` with `PhotoAccessLevel::AddOnly` addresses an isolated
scope and leaves stored Photos read/write state and pending work intact. A newer
operation supersedes earlier work in the same stored scope.

A host with its own native adapter can use `Store::admit_scoped` with the
platform and optional options to obtain both the reservation outcome and the
canonical descriptor and resolved options for the provider. Run the provider
only when the returned work is present. Copy the descriptor if the provider
runs outside the store lock. Call `Store::complete_scoped` with the original
descriptor, admission, optional observation and current cancellation state. The
completion returns the current result and changes. Stored reservations are
retired on completion, including cancellation and unchanged observations.
A stale completion cannot modify the tracked result.

For batch refreshes, `Store::admit_all_refreshes` returns tokens and canonical
descriptors in tracking order. Pass the tokens and corresponding observations
to `Store::complete_reservations`; pass `None` to abandon the batch. A missing
observation retires its reservation without publishing. Only changed results
are returned, in current tracking order. A scope's reservation and its result
are committed together.

Callbacks can run inline or on a native queue. Move the returned batch to the
queue that owns publication and call `complete(cancelled)` to commit current
observations and obtain the changes in tracking order. Cancellation or dropping
the batch retires its reservations without publishing. Callbacks must return
promptly. Use the current cancellation state immediately before committing.

Use `system_permissions_macos::missing_usage_descriptions` to audit the raw
Info.plist. Pass the permission descriptor, optional options and bundle. The
audit reports absent, non-string, empty and whitespace-only values in metadata
order. Invalid descriptors or options return a contract error.

```rust
let photos = system_permissions::Descriptor::built_in("photos")?;
let bundle = objc2_foundation::NSBundle::mainBundle();
let missing = system_permissions_macos::missing_usage_descriptions(&photos, None, &bundle)?;
```

## Development and verification

Run the check for the part you are changing from the repository root.

| Check                        | Command                              | Requirements                                      |
| ---------------------------- | ------------------------------------ | ------------------------------------------------- |
| Rust source checks           | `mise run --skip-tools check-source` | Pinned Rust and fetched Cargo dependencies        |
| Source and workflow lint     | `mise run check-quality`             | Pinned developer tools                            |
| Full macOS contributor check | `mise run check`                     | macOS 26 or later and Xcode with the pinned tools |

### macOS setup

With Xcode and mise 2026.10.15 or later, review [mise.toml](mise.toml) and run:

```sh
mise trust mise.toml
mise install
mise exec -- cargo fetch --locked
mise run check
```

Run `mise run sdk-tooling -- quality format` to apply source formatting.

### Distribution verification

Run `mise run check-distribution` from a clean, committed SDK checkout. The
macOS plan runs the independent Rust Git client.

Run the hosted macOS and Windows distribution checks from the SDK checkout at
the intended commit on `main`:

```sh
gh workflow run check-sdk-distribution.yml -R naviapps/sdk-tooling \
  -f sdk=system-permissions -f "revision=$(git rev-parse HEAD)"
```

#### Windows native acceptance

Use an owned Windows x64 or ARM64 worker with host-native Rust. Install
Visual Studio C++ tools for x64. Review [mise.toml](mise.toml) and run from a clean,
committed SDK checkout:

```powershell
mise trust mise.toml
rustup target add x86_64-pc-windows-msvc
mise run --skip-tools sdk-tooling -- windows-rust
```

SDK Tooling runs the Rust checks and builds a standalone x64 Rust executable
that verifies the unpackaged identity and the camera status result. On ARM64,
the executable runs under x64 emulation. The acceptance receipt records the
tested source, executable digest and whether the installed MSIX check ran.

The hosted x64 job adds `--packaged-desktop` on a disposable GitHub-hosted runner.
The Rust fixture stages, packs, signs and installs its MSIX. The installed
executable checks package identity, nonprompting status, unsupported direct
consent and Settings admission. The fixture removes the package, its test
certificate and its private key. Permission grants and Settings remain unchanged.

#### Standalone consumers

Run the independent Rust Git client on macOS with the pinned Rust toolchain and
SDK Tooling revision in `sdk-tooling.toml`.

```sh
mise run sdk-tooling -- rust-consumers
```

The client exercises notification options, validation, work admission and a
passive native status check. It resolves a fresh Cargo lock and may fetch public
registry crates into an empty cache before it builds and runs offline. The gate
verifies each Git dependency against the declared sources.

From a shallow checkout, pass a complete local mirror or bundle that contains the
exact SDK commit. The optional evidence path must be unused and outside the SDK
checkout:

```sh
mise run sdk-tooling -- rust-consumers \
  --git-source /path/to/system-permissions.bundle \
  --evidence /path/to/new/installed-consumers.json
```

GitHub Actions runs Rust source checks on macOS 26 and 27 and Windows x64. Use injected
effects for requests and Settings navigation. Run live observations and Windows
ARM64 emulation in owned isolated fixtures.

## License

This SDK is licensed under the [MIT License](LICENSE). Keep the original notices
in [ThirdParty](ThirdParty/) with redistributed binaries. The objc2 notice
manifest records the verified archive checksums and their upstream revision.
