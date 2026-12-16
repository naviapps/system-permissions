# SystemPermissions

System permission contracts and native integrations for Rust, Swift and C.
Hosts own product requirements, explanations, prompt timing and recovery UI.

Start with [Swift](#swift), [Rust and C](#rust-and-c) or
[Windows privacy](#windows-privacy).

## Layout

| Path                                            | Contents                                                 |
| ----------------------------------------------- | -------------------------------------------------------- |
| `crates/`                                       | Rust implementation and C ABI definitions                |
| `crates/ffi/tests/c/`                           | C ABI tests                                              |
| `Sources/`, `Tests/`                            | Swift bindings and tests                                 |
| `Artifacts/`, `ThirdParty/`, `sdk-tooling.toml` | Generated framework, upstream notices and build settings |
| `fixtures/consumers/`                           | Independent package consumers                            |
| `distribution/`                                 | Native acceptance drivers                                |

## Responsibility

Hosts choose permissions, localized explanations, prompt timing, which onboarding
guidance to suppress, and how to recover after denial or cancellation.
Installing the SDK preserves existing preferences, Keychain contents and OS grants.

Rust owns descriptors, platform metadata, identifier/options/result validation,
access-state interpretation, direct and stored work admission, and state generations.
Direct admission selects the operation capability and fills omitted options before any host
provider runs. Explicit options retain their values. The same store rejects stale
results in every binding. macOS and Windows adapters own their OS calls and native
scheduling. A permission status is an observation, not a guarantee that a subsequent
operation succeeds. DesktopActions retains its actual execution results.

Unknown, denied, unsupported and failed are distinct. No check implicitly requests
access, opens Settings, changes security policy, elevates the process or installs
helpers. Cancellation cannot dismiss an OS dialog or reverse a permission change.
Started work still supersedes older tokens even when later cancelled. Cancellation
observed before state application publishes no result; once synchronous application
starts, its committed outcome is retained. Swift awaits an uncooperative provider.
Direct Swift `PermissionChecker` status and request calls return
`.supported(.unknown)` when cancellation is observed before or after the provider
call. This discards the provider's observation without implying denial or
reversing an OS permission change.

Apple Events permission is scoped to a target application identifier. There is no
global granted Automation state. `PermissionType.builtIn` lists the domains that do
not require a target; construct `.automation(targetApplication:)` explicitly.
On macOS, a passive Automation check returns `.supported(.unknown)` when the
target is not running. It does not launch the target or prompt. An explicit
request for a stopped target still returns `.failed(.apiUnavailable)`.

The `system-permissions-macos` crate owns synchronous status checks for
Accessibility, Automation, Input Monitoring, event posting, Screen Recording,
camera, microphone, contacts, calendars, reminders, photos and speech recognition.
The live Swift adapter awaits Rust's permission operations and passes through
task cancellation. Rust admits operations and selects defaults. Notification
requests read the existing authorization and reobserve after successful completion.
Event posting requests check the existing grant and cancellation on the main
queue before prompting. An observation uses `request: false`. Schedule
Automation calls off the main thread. The macOS Rust adapter opens Settings on
the main thread. Event posting opens the app without selecting a pane, and
`PermissionChecker.openSystemSettingsApp()` offers that destination to hosts
independently. Event-posting permission is unsupported on Windows.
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

Rust exposes `status`, `request` and `open_settings`. C hosts send `windowsStatus`,
`windowsRequest` or `windowsOpenSettings` through `system_permissions_call`. Each
accepts `permission` and `options`. For example, a passive camera check is:

```json
{ "op": "windowsStatus", "permission": { "id": "camera" }, "options": { "kind": "none" } }
```

A direct desktop consent request reports `unsupported` with the available Settings
destination and completes without contacting the OS.
Use `admitSettings` to resolve a destination without opening it. Open the page
only through an explicit host action. A successful launch reports navigation
only. Query status again after the user returns. The adapter runs on the caller's
thread outside the store lock.

## Notification option wire contract

`notificationOptions` is an unsigned 64-bit JSON integer shared by Swift, Rust
and C. Each name represents an SDK-defined wire bit.

| Swift option                      | Wire bit |
| --------------------------------- | -------- |
| `alert`                           | 1        |
| `badge`                           | 2        |
| `sound`                           | 4        |
| `criticalAlert`                   | 8        |
| `provisional`                     | 16       |
| `providesAppNotificationSettings` | 32       |

Combine named values with bitwise OR; alert plus sound is `5`. Raw values retain
all 64 bits, including unknown bits, through validation and serialization. Unknown
bits do not add native capabilities. The macOS adapter maps each supported named
option explicitly to `UNAuthorizationOptions`; it does not cast the raw mask.
Windows notification authorization remains unsupported.

Raw masks carry neither version nor origin. Hosts migrating a saved native mask
must translate it only when its original meaning is known. `CarPlay`,
`Announcement` and `TimeSensitive` have no named wire bits.

## Swift

On macOS 26 or later, use Xcode with Swift 6.3 or later and mise 2026.10.15 or
later. Check out the published SDK revision in a `system-permissions` directory.
Review `mise.toml` and prepare the universal `CSystemPermissions.xcframework`
from that checkout:

```sh
mise trust mise.toml
mise install
mise exec -- rustup target add aarch64-apple-darwin x86_64-apple-darwin
mise exec -- cargo fetch --locked
mise run prepare-native
```

In a sibling `PermissionHost` directory, create `Package.swift` and select
`SystemPermissions`, `SystemPermissionsMacOS` or both:

```swift
// swift-tools-version: 6.3
import PackageDescription

let package = Package(
  name: "PermissionHost",
  platforms: [.macOS(.v26)],
  dependencies: [
    .package(path: "../system-permissions"),
  ],
  targets: [
    .executableTarget(
      name: "PermissionHost",
      dependencies: [
        .product(name: "SystemPermissions", package: "system-permissions"),
        .product(name: "SystemPermissionsMacOS", package: "system-permissions"),
      ]),
  ]
)
```

```swift
import SystemPermissions
import SystemPermissionsMacOS

let checker = PermissionChecker()
let status = await checker.status(for: .screenRecording)
let target = PermissionType.automation(targetApplication: "com.example.editor")
let automationStatus = await checker.status(for: target)

// Invoke only after the host decides that a user-initiated request is appropriate.
let requested = await checker.requestAccess(for: target)
```

A `PermissionEnvironment` injects status, request and Settings effects for tests or
host-specific providers. The closure initializer uses macOS metadata by default.
An explicit `platform: .windows` selects Rust's Windows capability, default
options and Settings destinations for a host-supplied backend. The distributed
Swift package includes live effects for macOS. Validate capability and result
information instead of assuming that every domain has a reliable public status
API. Native notification operations require an app-bundle process. Command-line
processes return an API unavailable result. Usage descriptions remain the host's
Info.plist responsibility.
After a macOS notification request completes, the result reflects the app's current
authorization settings, including `provisional` authorization.

`PermissionStatusObserver` requires only `PermissionStatusChecking`.
A custom status provider implements
`status(for:options:)` without request or Settings methods. The protocol provides
`status(for:)` using Rust's default options for the checker's platform. When no
options are supplied, polling calls `status(for:)` and `PermissionChecker` selects
the defaults in the same Rust admission used for direct access. Explicit options
reach the provider as supplied. Custom status providers default to macOS and can
specify a `platform`. Status checks must never prompt or open Settings. `PermissionChecking` inherits this capability
and adds explicit request and Settings operations, so `PermissionChecker`
supports both observation and interactive workflows.

For an explicit Settings action, use `try await checker.openSystemSettings(for: .camera)`
for the platform defaults. Custom `PermissionChecking` conformers implement
`openSystemSettings(for:options:) async throws`, which callers can also use to
pass explicit options. `PermissionChecker` resolves and validates the destination
in one Rust admission before opening it. It returns
`.failed(.invalidOptions)` for incompatible options, `.unsupported` when the
platform has no destination, and `.supported(true)` when the effect opens it.
Contract failures and task cancellation throw. Cancellation observed before
dispatch prevents the effect. Cancellation after dispatch can discard the
acknowledgement. A launch acknowledgement conveys only whether Settings opened.

`PermissionType.metadata(on:options:)` returns the platform's capabilities and
required Info.plist usage-description keys. `UsageDescriptionKey(rawValue:)`
validates host-defined keys through Rust. Keys encode as JSON strings with their
exact spelling. Custom permission metadata removes exact duplicates in
first-occurrence order. A capability exposes
its Settings destination as `systemSettingsURL` and its exact string for encoding
and equality as `systemSettingsURLString`.
Use `PermissionType.decodeJSON(_:)` for external UTF-8 JSON to validate the original
object, including duplicate keys and nested object shapes. Its `Codable`
conformance supports embedding permission descriptors in host serialization.

`updates` and `throwingUpdates` emit initial and repeated status samples. The
buffer retains the newest samples up to the number of unique permissions. A
slow consumer can miss samples. Hosts can compare delivered samples by permission
when they need to react to a change.

```swift
func statusUpdates(
  using checker: any PermissionStatusChecking
) -> AsyncThrowingStream<PermissionStatusObserver.Update, any Error> {
  PermissionStatusObserver.throwingUpdates(for: [.accessibility], using: checker)
}
```

Observation cancellation stops subsequent checks and discards an outstanding
check's result. An uncooperative status provider may finish that check before the
producer releases it.

Rust validates the descriptor list and deduplicates it in first-occurrence
order. Supported statuses and failures use typed values. Rust validates
capabilities in unsupported samples. The stream publishes observations
independently of the permission store. A rejected result stops polling after
buffered valid samples are delivered. `throwingUpdates` then reports the
`PermissionContractError`, while `updates` finishes normally. Supported,
unsupported and failed OS observations are sample values in both streams.

```swift
@MainActor
func makeStore() throws -> SystemPermissionsStore {
  try SystemPermissionsStore(trackedTypes: [.accessibility, .screenRecording])
}
```

The observable dictionary is a projection of Rust state. A cancelled batch commits
none of its updates. Refreshes skip permissions with a pending explicit request for
their stored scope and return the last stored values for those entries. A batch still
refreshes other permissions. Among operations that start for the same permission,
the newer operation supersedes the older one. Refresh and request methods throw
`PermissionContractError` for native contract failures, including an oversized
atomic batch. Such failures preserve all previous states and are distinct from an
unchanged update or an OS denial. Handle the error explicitly; a subsequent
single-permission refresh can still succeed. Invalid descriptors and conflicting
metadata fail construction before any OS operation. Explicitly select tracked types
and call `refreshAll()` before using current status; initial results are supported/unknown.

The store reports Photos read/write status through `status(for:)` and
`allowsAccess(_:)`. Pass `.photos(.addOnly)` to `refresh(_:options:)` or
`requestAccess(for:options:)` for a separate result that leaves read/write
status and pending work intact. A cancelled add-only operation returns unknown.
Use `refresh(.photos)` for a read/write observation. Options that do not apply to
the permission return `.failed(.invalidOptions)` before invoking the checker or
changing tracked results or ordering.

## Rust and C

The objc2 notice manifest records the registry archive checksums and the upstream
revision for each archive. The distributed crates use the terms in
[the upstream MIT license](https://github.com/madsmtm/objc2/blob/ee9a7ada2131f5944b8750428e265c15632f2a19/LICENSE-MIT.txt).

The native contract uses ABI 16. Ship the bindings, native library and C header
from the same revision. C hosts that previously used `preparePermission` can
omit `platform` from `admitAccess` or `admitSettings` to receive the canonical
descriptor and both platform decisions in one response. Use
`system_permissions_result_view` to borrow the status, bytes and length together.

The `system-permissions` Rust crate has no OS side effects. The macOS and Windows
crates provide native operations for their platforms. The [Rust FFI](crates/ffi/src/lib.rs) defines
the operation and memory contracts published in `system_permissions.h`.
Results own their bytes; copy borrowed views before releasing the result. Store
calls serialize state access and do not call host code while holding a lock.
Read JSON object members by name. Freeing a store requires exclusive ownership
and no concurrent callers.

Use `system_permissions_macos::missing_usage_descriptions` in place of the
former Swift `missingUsageDescriptions(in:options:)` helper. Pass the bundle,
permission descriptor and optional permission options. The audit reports absent,
non-string, empty and whitespace-only values from the raw Info.plist in metadata
order. Invalid descriptors or options return a contract error.

```rust
let photos = system_permissions::Descriptor::built_in("photos")?;
let bundle = objc2_foundation::NSBundle::mainBundle();
let missing = system_permissions_macos::missing_usage_descriptions(&photos, None, &bundle)?;
```

Call `system_permissions_macos_access_async` with a JSON object containing
`permission`, optional `options` and a boolean `request`. Pass `request: false`
for passive observations. C hosts can also call `macosAccess` through
`system_permissions_call` for synchronous observations and requests.
Both cancellation and completion callbacks are
required. A missing callback returns `false` without starting the operation.
A return value of `true` means the library invokes completion exactly once.
Callbacks can run before the call returns or later on a framework thread. Keep
the callback context live until completion and free the owned result passed to
that callback. The library checks cancellation before starting work and before
advancing an event posting or notification request to the authorization prompt.

For typed native observations, call `system_permissions_macos_access_result_async`
with the same input and callback lifetime rules. Its completion owns a Rust
access result. Free it with `system_permissions_access_result_free`. Use
`system_permissions_access_result_json` to obtain a JSON projection when needed.

On macOS, send `macosOpenSettings` with `permission` and optional `options` to
open the admitted destination, or send `macosOpenSettingsApp` directly. Call
these explicit operations on the main thread. The boolean result reports
whether opening succeeded.

For a fixed tracking order, send `applyChanges` to `system_permissions_store_call`
to apply a batch and receive only the positions and results that changed in the
same transaction. The `snapshot` operation reads the full current state separately.

For polling, use the stateless `validateDescriptors` request to obtain canonical
descriptors in first-occurrence order. Validate provider results with
`validateResult`. Hosts that need change notifications can compare their samples
by permission.

Rust coordinates stored-scope refreshes and explicit requests through `admit` and
`finish`. `admitScoped` also validates options before reservation and identifies
isolated Photos add-only operations without reserving any stored work.
`completeScoped` lets a single scoped operation commit, retire its token and
read the stored result in one store call. Separate cleanup still applies when
the provider throws before completion or Rust rejects the update.
`admitAllRefreshes` reserves work for all tracked scopes in one call and returns
their tracking indices and tokens. It skips scopes with pending requests. A
newer request supersedes earlier work. The live Swift store batches native
status checks through `system_permissions_macos_store_refresh_all_async`, which
reserves scopes and collects observations in Rust. Pass its owned batch to
`system_permissions_store_complete_refresh` exactly once on the publication
queue. It retires reservations and returns the changed results in one transaction.
Pass `true` for cancellation to retire the batch without publishing.

For individual native observations, `system_permissions_store_complete_access`
borrows Rust results in token order. A null observation array abandons the batch
and a null item reports API unavailable. The caller retains ownership of every
observation.

Injected Swift providers and C hosts with JSON observations use
`system_permissions_store_complete`. A malformed capability becomes an
API-unavailable observation for that scope. Malformed payloads and batches over
the 1 MiB wire limit fail without changing stored results and still retire their
reservations. A zero-length payload retires the tokens without publishing after
cancellation or an abandoned provider call. Hosts can also finish batches via
`system_permissions_store_finish_many`. Stale cleanup cannot retire a newer request.
Cancellation does not revive earlier tokens or reverse an OS effect. Adapters
retain native task and thread scheduling.

The lower-level `begin` and `apply` operations provide explicit manual ordering.
Manual begin supersedes existing work, including pending request protection.
An applied token remains reusable until superseded, removed or explicitly finished.
Use one store's tokens only with that same store. Independent checkers and status
observers do not participate in a store's admission lifecycle.

For a separate Rust application, replace `<FULL_PUBLISHED_COMMIT_SHA>` with the
complete published SDK revision:

```toml
[dependencies]
system-permissions = { git = "https://github.com/naviapps/system-permissions.git", rev = "<FULL_PUBLISHED_COMMIT_SHA>" }
```

On macOS 26 or later, [prepare the framework](#swift) at the selected revision.
Install `CSystemPermissions.framework` from the universal slice of
`Artifacts/CSystemPermissions.xcframework` with its retained notices. Include
`<CSystemPermissions/system_permissions.h>` and link with
`-framework CSystemPermissions`, using `-F` and a runtime search path that select
the installed framework's parent directory. The installed C client needs only
the installed native artifact and system tools.

## Development and verification

Run the check for the part you are changing from the repository root.

| Check                        | Command                              | Requirements                                                      |
| ---------------------------- | ------------------------------------ | ----------------------------------------------------------------- |
| Rust source checks           | `mise run --skip-tools check-source` | Pinned [Rust](rust-toolchain.toml) and fetched Cargo dependencies |
| Lint and native C ABI        | `mise run check-bindings`            | macOS 26+ and pinned [developer tools](#swift)                    |
| Swift source tests           | `mise run test`                      | macOS 26+ and pinned [developer tools](#swift)                    |
| Full macOS contributor check | `mise run check`                     | macOS 26+ and pinned [developer tools](#swift)                    |

The [macOS setup](#swift) installs the pinned tools and fetches locked dependencies.
For Rust changes, run `cargo fetch --locked` followed by
`mise run --skip-tools check-source` for rustfmt, Clippy and workspace tests.
`mise run check` runs the Rust source checks and prepares the framework for lint,
Swift tests with synthetic effects, the standalone Swift consumer and the native
C fixture. Run `mise run sdk-tooling -- quality check` or
`mise run sdk-tooling -- quality format` for source maintenance.

`mise run prepare-native` generates or reuses the
verified framework and receipt under `Artifacts/`. [`sdk-tooling.toml`](sdk-tooling.toml)
pins SDK Tooling and declares its artifact and distribution inputs. The
XCFramework bundles the generated header from `crates/ffi/include/`, the module
map from `crates/ffi/` and original notices in `Resources/ThirdPartyNotices.txt`.
SDK Tooling extracts registry dependency notices from verified Cargo archives
and reads the standard library copyright HTML from the pinned compiler.
The pinned SDK Tooling package supplies the remaining Rust notices and their
provenance. The original PermissionsKit notice and registry overrides stay in
the source `ThirdParty/` directory.
Use `mise run sdk-tooling -- c-headers generate` to prepare local declarations,
`mise run sdk-tooling -- c-headers check` to compare them with the bundle or
`mise run sdk-tooling -- xcframework --verify` to verify the framework and receipt.

### Distribution verification

Run `mise run check-distribution` from a clean, committed SDK checkout.
This prepares and verifies the framework, runs the C ABI fixture and distribution
driver tests, and runs the independent installed Rust and C clients. The hosted
macOS job uses the same check. After `mise run prepare-native`, run
`mise run sdk-tooling -- check-binding c` for the native C fixture alone.

Run the hosted macOS and Windows distribution checks from the SDK checkout at
the intended commit on `main`:

```sh
gh workflow run check-sdk-distribution.yml -R naviapps/sdk-tooling \
  -f sdk=system-permissions -f "revision=$(git rev-parse HEAD)"
```

#### Windows native acceptance

Use an owned Windows x64 or ARM64 worker. Review [`mise.toml`](mise.toml) and
install the host-native Rust version from
[`rust-toolchain.toml`](rust-toolchain.toml), Visual Studio C++ tools for the
x64 target and the pinned generation tools. Run from the SDK root:

```powershell
mise trust mise.toml
mise install python uv "cargo:cbindgen"
rustup target add x86_64-pc-windows-msvc
mise run sdk-tooling -- python distribution/verify_windows.py
```

The driver runs Rust and C checks against the verified x64 build. On ARM64, the
x64 executable runs under emulation. The DLL, import library and native receipt
are in `.native-build/windows/win-x64/`. C callers use the generated
`crates/ffi/include/system_permissions.h`, the matching import library and the DLL
beside their executable. Keep the native build's `ThirdParty/` directory with
distributed binaries.

The hosted x64 job adds `--packaged-desktop` on a disposable GitHub-hosted runner.
Its MSIX fixture checks package identity, nonprompting status, unsupported direct
consent and Settings admission, then removes the package and its test certificate.
The fixture performs only passive checks and admission. It leaves permission
grants and Settings unchanged.

#### Standalone consumers

`mise run test-consumer` builds and runs `fixtures/consumers/swift/` against a disposable
SDK containing only `Package.swift`, `Sources`, `Artifacts` and `ThirdParty`.
It imports both public products, loads native metadata and descriptor validation,
round-trips a full-width notification mask and validates Settings navigation
with a fake effect. It reads a status update from the observer and projects
injected success and API-failure results through `SystemPermissionsStore`.
Invalid options and an invalid Automation target must fail before provider
dispatch. Every checker uses injected effects, so the fixture runs without live
permission queries, access requests or Settings operations.
The consumer check isolates SwiftPM configuration, caches and build output. Its
disposable SDK uses the prepared framework. Run
`mise run sdk-tooling -- swift-consumer --distribution` for the full dependency graph
check. `--git-config` and `--mirror-config` select explicit dependency settings
for that mode.

After `mise run prepare-native`, run `mise run sdk-tooling -- rust-c-consumers`
for the independent Rust Git and installed C clients on macOS with the pinned toolchain available from the
temporary consumer directory. Both exercise notification options and rejection
of mismatched input without permission requests or OS settings access. The Rust
client resolves a fresh Cargo lock and may fetch public registry crates into an
empty cache before it builds and runs offline. The gate checks each Git dependency
against the declared sources and uses a copied framework. SDK Tooling runs it
in the macOS distribution job.

From a shallow checkout, pass a complete local mirror or bundle that contains the
exact SDK commit. The optional evidence path must be unused and outside the SDK
checkout:

```sh
mise run sdk-tooling -- rust-c-consumers \
  --git-source /path/to/system-permissions.bundle \
  --evidence /path/to/new/installed-consumers.json
```

Default Swift tests use injected providers for requests and Settings opening. Live
smoke tests only query nonprompting status. GitHub Actions runs the same strict
Swift tests and standalone Swift consumer on macOS 26 and 27 after preparing the
framework from source. The public Windows x64 source job runs Rust tests. The
SDK Tooling distribution jobs verify native
artifacts and independent consumers. Use injected effects for requests and
Settings navigation. Run live status checks and Windows ARM64 emulation in an
owned isolated worker.

## License

This SDK is licensed under the [MIT License](LICENSE). Keep the original notices
included with each redistributed native artifact.
