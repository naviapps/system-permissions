SDK_TOOLING ?= mise run sdk-tooling --

.DEFAULT_GOAL := check
.PHONY: check check-source check-bindings check-distribution lint format native prepare-native native-verify check-header generate-header test test-consumer test-c test-installed-consumers test-rust test-distribution-tools clean

check: check-source check-bindings test test-consumer
check-source: test-rust
	cargo fmt --all -- --check
check-bindings: lint test-c
check-distribution: test-distribution-tools test-c test-installed-consumers

clean:
	$(SDK_TOOLING) clean .build target .native-build build/bindings build/windows Artifacts
lint:
	$(SDK_TOOLING) quality check
format:
	$(SDK_TOOLING) quality format
native: prepare-native
prepare-native:
	$(SDK_TOOLING) xcframework --ensure
native-verify:
	$(SDK_TOOLING) xcframework --verify
check-header:
	$(SDK_TOOLING) c-headers check
generate-header:
	$(SDK_TOOLING) c-headers generate
test: prepare-native
	SDK_TOOLING_LOCAL_FRAMEWORKS=1 swift test -Xswiftc -warnings-as-errors
test-consumer: prepare-native
	$(SDK_TOOLING) swift-consumer
test-c: prepare-native
	$(SDK_TOOLING) check-binding c
test-installed-consumers: prepare-native
	$(SDK_TOOLING) rust-c-consumers
test-rust:
	cargo clippy --workspace --all-targets --locked --offline -- -D warnings
	cargo test --workspace --locked --offline
test-distribution-tools:
	$(SDK_TOOLING) python -m unittest discover -s distribution/tests -v
