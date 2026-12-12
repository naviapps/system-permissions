# SystemPermissions

System permission contracts and native integrations for Rust, Swift, C and
.NET. Hosts own product requirements, explanations, prompt timing and recovery UI.

Start with [Swift](#swift), [Rust and C](#rust-c-and-net), or the
[.NET installation and usage guide](bindings/dotnet/README.md).

## Layout

| Path                                             | Contents                                                |
| ------------------------------------------------ | ------------------------------------------------------- |
| `crates/`                                        | Rust implementation and C ABI definitions               |
| `crates/ffi/tests/c/`                            | C ABI tests                                             |
| `Sources/`, `Tests/`                             | Swift bindings and tests                                |
| `bindings/dotnet/src/<project>/`                 | Named .NET source projects                              |
| `bindings/dotnet/tests/SystemPermissions.Tests/` | .NET test project and fixtures                          |
| `Artifacts/`, `ThirdParty/`, `sdk-tooling.toml`  | Native packages, upstream notices and artifact settings |
| `fixtures/consumers/`                            | Independent package consumers                           |
| `distribution/`                                  | Package and native acceptance drivers                   |

## Responsibility

Hosts choose permissions, localized explanations, prompt timing, which onboarding
guidance to suppress, and how to recover after denial or cancellation.
Installing the SDK preserves existing preferences, Keychain contents and OS grants.

Rust owns descriptors, platform metadata, identifier/options/result validation,
access-state interpretation, direct status and request admission, stored work admission
and state generations.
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
starts, its committed outcome is retained. Swift awaits an uncooperative provider;
.NET can stop awaiting after cancellation while that provider finishes independently.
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

On macOS, `.accessibility` reports `AXIsProcessTrusted()`, and `.inputMonitoring`
reports `CGPreflightListenEventAccess()`. Check event-posting access separately
with `CGPreflightPostEventAccess()`. Treat these statuses as process-wide
observations and handle failures for each target operation.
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

Windows desktop applications can check camera, microphone and location privacy
status when the native API is available, and can open the corresponding Settings
pages. A direct consent request returns an unsupported result with the available
Settings destination. See the [.NET Windows contract](bindings/dotnet/README.md#windows-privacy).

## Notification option wire contract

`notificationOptions` is an unsigned 64-bit JSON integer shared by Swift, Rust/C
and .NET. Its named bits are SDK values, not native platform bit positions:

| Swift option                      | .NET option                       | Wire bit |
| --------------------------------- | --------------------------------- | -------- |
| `alert`                           | `Alert`                           | 1        |
| `badge`                           | `Badge`                           | 2        |
| `sound`                           | `Sound`                           | 4        |
| `criticalAlert`                   | `CriticalAlert`                   | 8        |
| `provisional`                     | `Provisional`                     | 16       |
| `providesAppNotificationSettings` | `ProvidesAppNotificationSettings` | 32       |

Combine named values with bitwise OR; alert plus sound is `5`. Raw values retain
all 64 bits, including unknown bits, through validation and serialization. Unknown
bits do not add native capabilities. The macOS adapter maps each supported named
option explicitly to `UNAuthorizationOptions`; it does not cast the raw mask.
Windows notification authorization remains unsupported.

Earlier .NET names used native Apple bit positions. Existing raw masks have no
version or origin information and remain unchanged; hosts migrating saved values
must translate only when their original meaning is known. There are no legacy
aliases or automatic reinterpretations. `CarPlay`, `Announcement` and
`TimeSensitive` are not named options in this portable contract.

## Swift

Use Swift 6.3 or later on macOS 26 or later. Add the repository at a completed full
commit revision and select `SystemPermissions`, `SystemPermissionsMacOS`, or both.
`Package.swift` ships the source-bound universal `CSystemPermissions.xcframework`;
consumers do not need Rust.

A normal host package can select both public products with the following manifest.
Replace `FULL_COMMIT_REVISION` with an accepted full 40-character commit revision;
it is a placeholder, not a published version or a usable pin.

```swift
// swift-tools-version: 6.3
import PackageDescription

let package = Package(
  name: "PermissionHost",
  platforms: [.macOS(.v26)],
  dependencies: [
    .package(
      url: "https://github.com/naviapps/system-permissions.git",
      revision: "FULL_COMMIT_REVISION"),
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
`status(for:options:)` without request or Settings methods; the protocol also supplies
`status(for:)` using Rust's default options for the checker's platform. Custom
status providers default to macOS and can specify a `platform`. Status checks
must never prompt or open Settings. `PermissionChecking` inherits this capability
and adds explicit request and Settings operations, so `PermissionChecker`
supports both observation and interactive workflows.

For an explicit Settings action, use `try await checker.openSystemSettings(for: .camera)`
for the platform defaults. Custom `PermissionChecking` conformers implement
`openSystemSettings(for:options:) async throws`, which callers can also use to
pass explicit options. `PermissionChecker` validates the request through Rust
before opening the selected destination. It returns
`.failed(.invalidOptions)` for incompatible options, `.unsupported` when the
platform has no destination, and `.supported(true)` when the effect opens it.
Contract failures and task cancellation throw. Cancellation observed before
dispatch prevents the effect. Cancellation after dispatch can discard the
acknowledgement. A launch acknowledgement conveys only whether Settings opened.

`UsageDescriptionKey(rawValue:)` accepts a host-defined Info.plist key when it
passes the shared Rust validation. Predefined constants such as `.camera` are
listed by `UsageDescriptionKey.allCases`. Keys encode as JSON strings and keep
their exact spelling. Custom permission metadata removes exact duplicates in
first-occurrence order. `PermissionType.metadata(on:options:)` returns the
platform's capabilities and usage-description requirements. A capability exposes
its Settings destination as `systemSettingsURL` and its exact string for encoding
and equality as `systemSettingsURLString`.
Use `PermissionType.decodeJSON(_:)` for external UTF-8 JSON to validate the original
object, including duplicate keys and nested object shapes. Its `Codable`
conformance supports embedding permission descriptors in host serialization.

The observation streams buffer the newest events up to the number of unique
permissions. For a current-status view, use `updates` or `throwingUpdates`.
Each poll repeats stable samples. For best-effort transitions, use `changes`
or `throwingChanges`. A slow consumer can miss events, and the previous
result describes the preceding poll.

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

Before polling, Rust validates the entire descriptor list and deduplicates it in
first-occurrence order. Rejected descriptors stop observation before either provider runs.
Rust validates each provider result, remembers the preceding sample per
permission, and identifies changes. The stream adapter schedules polling
and delivers events. An observer's sample history is independent of admitted
work and stored statuses.
A rejected result stops polling and the stream delivers any buffered valid events.
`throwingUpdates` and `throwingChanges` then report the `PermissionContractError`
to a `for try await` consumer. `updates` and `changes` finish normally after the
buffered delivery. Supported, unsupported, and failed OS observations remain
values in all four streams.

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

## Rust, C and .NET

The native contract uses ABI 4. Ship the bindings, native library and C header
from the same revision. C hosts that previously used `preparePermission` can
omit `platform` from `admitAccess` or `admitSettings` to receive the canonical
descriptor and both platform decisions in one response. Use
`system_permissions_result_view` to borrow the status, bytes and length together.

The `system-permissions` Rust crate has no OS side effects. The Windows crate
provides native Windows operations. The [Rust FFI](crates/ffi/src/lib.rs) defines
the operation and memory contracts published in `system_permissions.h`.
Results own their bytes; copy borrowed views before releasing the result. Store
calls serialize state access and do not call host code while holding a lock.
Read JSON object members by name. Freeing a store requires exclusive ownership
and no concurrent callers.

`system_permissions_store_apply_snapshot` accepts the same `apply` request and
returns the snapshot from the same store transaction. .NET uses the full snapshot
as the result of a batch refresh. Swift retains a fixed tracking order and uses
`applyChanges` to receive only the positions and results that changed.

For a private polling store, use `trackObservations` to obtain canonical
descriptors in tracking order. Submit each validated sample with its position
using `recordTransition`. Keep the tracked set fixed while polling. This call
returns the previous result only for a change. The descriptor-based
`recordObservation` supports polling a mutable tracked set.

Rust coordinates stored-scope refreshes and explicit requests through `admit` and
`finish`. `admitScoped` also validates options before reservation and identifies
isolated Photos add-only operations without reserving any stored work.
`completeScoped` lets a single scoped operation commit, retire its token and
read the stored result in one store call. Separate cleanup still applies when
the provider throws before completion or Rust rejects the update.
`admitAllRefreshes` reserves work for all tracked scopes in one call,
skipping scopes with pending requests. A pending request suppresses a passive
refresh without invoking its checker. A newer request supersedes earlier work.
Finish every admitted token, including after cancellation, provider failure or a
rejected commit. Swift and .NET retire each batch in one store scan through
`system_permissions_store_finish_many` (`Store::finish_many` in Rust).
Stale cleanup cannot retire a newer request. Cancellation does not revive
earlier tokens or reverse an OS effect. Adapters retain their native task and
thread scheduling.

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

On macOS 26 or later, a C application can install `CSystemPermissions.framework`
from the universal slice of `Artifacts/CSystemPermissions.xcframework` with its
retained notices. Include `<CSystemPermissions/system_permissions.h>` and link
with `-framework CSystemPermissions`, using `-F` and a runtime search path that
select the installed framework's parent directory. The installed C client needs
neither Rust nor an SDK source checkout.

.NET uses `NaviApps.SystemPermissions` for shared contracts/state and
`NaviApps.SystemPermissions.Windows` for Windows integration. See the
[.NET guide](bindings/dotnet/README.md) for installation and managed usage.

## Development and verification

Run the check for the part you are changing from the repository root.

| Check                        | Command                           | Requirements                                           |
| ---------------------------- | --------------------------------- | ------------------------------------------------------ |
| Rust contracts and C ABI     | `cargo test --workspace --locked` | Rust from [`rust-toolchain.toml`](rust-toolchain.toml) |
| Swift source tests           | `make test`                       | macOS 26+ and Xcode with Swift 6.3+                    |
| Full macOS contributor check | `mise exec -- make check`         | Xcode and the pinned tools below                       |

The Swift check uses the tracked XCFramework. The full check uses mise 2026.10.15
or later. Review [`mise.toml`](mise.toml) before trusting it. It selects the
developer tools, including the .NET version from [`global.json`](global.json).
[`sdk-tooling.toml`](sdk-tooling.toml) pins the shared SDK Tooling CLI and declares
the core NuGet package inputs.

```sh
mise trust mise.toml
mise install
mise exec -- cargo fetch --locked --target host-tuple
mise exec -- make check
```

The fetch prepares the host's Cargo cache. `make check` runs lint, offline Rust
tests and Clippy, Swift and .NET binding
tests with synthetic effects, and the external Swift consumer against the tracked
framework. Use `mise exec -- make lint` or `mise exec -- make format` for source
maintenance. Set `DOTNET_BIN` to select an explicit .NET executable.

Rebuild native artifacts after Rust, cbindgen, build settings or upstream notices change.
First install both targets with
`mise exec -- rustup target add aarch64-apple-darwin x86_64-apple-darwin`
and prepare all target dependencies with `mise exec -- cargo fetch --locked`.
The `[native]` settings in [`sdk-tooling.toml`](sdk-tooling.toml) drive
`mise exec -- make native`. The XCFramework bundles the ignored header from
`crates/ffi/include/`, the module map from `crates/ffi/`, and the original notices
in `Resources/ThirdPartyNotices.txt`.
The tracked `Artifacts/native-build.json` records its build inputs. NuGet retains
the original notice files, and Rust runtime provenance stays in `ThirdParty/`.
Use `mise exec -- make generate-header` to prepare local declarations or
`mise exec -- make check-header` to compare fresh declarations with the bundle.

### Distribution verification

Run `mise exec -- make check-distribution` from a clean, committed SDK checkout.
This verifies the tracked framework, exercises the C and managed bindings,
tests the distribution drivers, installs both NuGet packages from a fresh
temporary feed, and runs the independent Rust and C clients. The hosted macOS
job uses the same check. Use `make test-bindings` for the binding fixtures alone.
The source fixture stages the library using the
`SystemPermissionsNativeLibrary` MSBuild property.

Run the hosted macOS and Windows distribution checks from the SDK checkout at
the intended commit on `main`:

```sh
gh workflow run check-sdk-distribution.yml -R naviapps/sdk-tooling \
  -f sdk=system-permissions -f "revision=$(git rev-parse HEAD)"
```

To check the downloaded core and adapter together, use the SDK checkout at the
distribution revision and point the fixture to the local feed. The consumer
disables reflection-based JSON serialization.

```sh
mise run sdk-tooling -- python distribution/verify_bindings.py --feed "LOCAL_PACKAGE_DIRECTORY"
```

#### Windows package acceptance

Use an owned Windows x64 or ARM64 worker. Review [`mise.toml`](mise.toml) and
install the host-native Rust version from
[`rust-toolchain.toml`](rust-toolchain.toml), Visual Studio C++ tools for the
x64 target, and the x64 .NET SDK from [`global.json`](global.json).
On ARM64, follow the
[Windows on Arm setup](https://github.com/naviapps/sdk-tooling#windows-on-arm).

Run from the SDK root with your x64 .NET path. This example uses the usual
path on an x64 host.

```powershell
$env:DOTNET_BIN = 'C:\Program Files\dotnet\dotnet.exe'
mise trust mise.toml
mise install python uv "cargo:cbindgen"
rustup target add x86_64-pc-windows-msvc
mise run sdk-tooling -- python distribution/verify_windows.py
```

The driver runs the Rust, C and managed fixtures and verifies both packages
against one staged x64 DLL. On ARM64 it uses x64 emulation. Its receipt records
the DLL and tooling hashes, host and target, and execution mode. It writes the
Windows-only feed to `build/windows/win-x64/`, or to `win-x64` under
`VM_RUNNER_ARTIFACTS_DIR` when set. Keep this feed separate from the combined
package feed.

The hosted job publishes the adapter and its receipt and transfers the accepted
DLL for the combined core alongside both verified macOS slices. Its disposable
MSIX fixture checks package identity, nonprompting status, unsupported direct
consent and Settings admission, then removes the package and its certificate.
The hosted consumers exercise the same core bytes on macOS ARM64 and x64 and
Windows x64. Set `-f windows-on-arm=true` for x64 execution on Windows ARM64.

#### Standalone consumers

`make test-consumer` builds and runs `fixtures/consumers/swift/` against a disposable
SDK containing only `Package.swift`, `Sources`, `Artifacts` and `ThirdParty`.
It imports both public products, loads native metadata and descriptor validation,
round-trips a full-width notification mask and validates Settings navigation
with a fake effect. It reads a status update from the observer and projects
injected success and API-failure results through `SystemPermissionsStore`.
Invalid options and an invalid Automation target must fail before provider
dispatch. Every checker uses injected effects, so the fixture runs without live
permission queries, access requests or Settings operations.
The consumer check isolates SwiftPM configuration, caches and build output,
excludes Rust and developer tools, and uses the tracked framework without rebuilding
it. Run `mise run sdk-tooling -- swift-consumer --distribution` for the full dependency graph
check. `--git-config` and `--mirror-config` select explicit dependency settings
for that mode.

`mise exec -- make test-installed-consumers` runs the independent Rust Git and
installed C clients on macOS with the pinned toolchain available from the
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
Swift tests and standalone Swift consumer on macOS 26 and 27. The public Windows
x64 job runs Rust and managed binding tests. The SDK Tooling distribution jobs
cover packages and native consumers. Use owned isolated fixtures for requests,
system UI and Windows ARM64 emulation.

## License

This SDK is licensed under the [MIT License](LICENSE). Keep the
[third-party notices](ThirdParty/) with redistributed artifacts.
