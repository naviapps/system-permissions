# SystemPermissions development

For API examples and platform requirements, see the [SDK guide](README.md).

## Local checks

From the repository root with mise and Xcode on macOS, review
[mise.toml](mise.toml) and install the pinned tools and Rust dependencies.

```sh
mise trust mise.toml
mise install --include-task-tools
mise exec -- cargo fetch --locked
mise run check
```

| Check                                     | Command                              |
| ----------------------------------------- | ------------------------------------ |
| Rust formatting, Clippy and offline tests | `mise run --skip-tools check-source` |
| Unused dependencies and workflow lint     | `mise run check-quality`             |

The [source-check workflow](.github/workflows/check.yml) runs `check-source` on
macOS 26 and 27 and the Rust workspace tests on Windows x64.

## Distribution and Git consumer checks

| Check                        | Command                                  |
| ---------------------------- | ---------------------------------------- |
| macOS SDK distribution plan  | `mise run check-distribution`            |
| Standalone Rust Git consumer | `mise run sdk-tooling -- rust-consumers` |

Run distribution and consumer checks from a clean, committed SDK checkout.
The [consumer fixture](fixtures/consumers/rust/src/main.rs) runs in an
independent Cargo project with verified Git pins and dependency graphs. Both
modes run the portable assertions. Portable mode selects only
`system-permissions` from the SDK. Native mode builds both adapter crates. On
macOS it checks that `NSPhotoLibraryAddUsageDescription` is reported as missing
from the fixture and passively observes Input Monitoring directly and through
the tracked store. On Windows it checks that invalid camera options are rejected
before querying the OS.

For a shallow checkout, add `--git-source` to the standalone Rust Git consumer
command and point it at a complete local mirror or bundle containing the exact
commit. To write a receipt, add `--evidence` with an unused path outside the
checkout.

### Windows native acceptance

On an owned Windows x64 or ARM64 worker, use host-native Rust and Visual
Studio x64 C++ tools.

```powershell
mise trust mise.toml
rustup target add x86_64-pc-windows-msvc
mise run --skip-tools sdk-tooling -- windows-rust
```

This runs the standalone consumer and
[package identity fixture](crates/windows/examples/package_identity/main.rs),
including nonprompting status for an unpackaged x64 executable. ARM64 uses
x64 emulation. The hosted Windows plan passes `--check-msix` to the same
admitted x64 executable. The fixture checks unpackaged status, then stages
and runs that executable as an MSIX package on a disposable GitHub-hosted
runner. It removes the fixture package and its signing materials afterward.

### Hosted distribution checks

Run this from the SDK checkout at the intended commit on `main` to dispatch
the macOS and Windows distribution plans.

```sh
gh workflow run check-sdk-distribution.yml -R naviapps/rust-sdk-tooling \
  -f sdk=system-permissions -f "revision=$(git rev-parse HEAD)"
```

[SDK Tooling configuration](sdk-tooling.toml) pins the producer and defines both
plans. The hosted macOS plan runs the Git consumer on macOS 27.
