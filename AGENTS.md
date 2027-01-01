# System Permissions

Follow the public contract in [README.md](README.md) and in the doc comments of
[src/lib.rs](src/lib.rs).

Keep the API to checking, requesting and opening the settings. Callers own the timing of prompts,
explanations, stored results and recovery UI.

Report only what the system says. `NotRequired` is for what the system does not restrict for desktop
applications. Never turn missing access, an unknown value or an error into a refusal. Never prompt
from a check.

Tests and local runs must not prompt, open the settings or change permissions. The check in
[tests/windows](tests/windows) changes system settings, so it runs only on a GitHub-hosted runner.

Use `mise run check`. It lints the code of every platform but tests only the current one. Report
which platforms you ran.

Create version tags and releases only when asked. For a release, update the version in `Cargo.toml`
and `Cargo.lock`, commit to `main` and push a matching tag such as `v0.2.0`. The Release workflow
publishes it.

Write maintained code, comments and documentation in English.
