SDK_TOOLING ?= mise run sdk-tooling --

.DEFAULT_GOAL := check
.PHONY: check check-source check-distribution lint format native native-verify check-header generate-header test test-consumer test-c test-installed-consumers test-rust test-distribution-tools clean

check: check-source test test-consumer
check-source: lint test-rust test-c
check-distribution: test-distribution-tools test-c test-installed-consumers

clean:
	$(SDK_TOOLING) clean .build target .native-build build/bindings build/windows
lint:
	$(SDK_TOOLING) quality check
format:
	$(SDK_TOOLING) quality format
native:
	$(SDK_TOOLING) xcframework
native-verify:
	$(SDK_TOOLING) xcframework --verify
check-header:
	$(SDK_TOOLING) c-headers check
generate-header:
	$(SDK_TOOLING) c-headers generate
test:
	swift test -Xswiftc -warnings-as-errors
test-consumer:
	$(SDK_TOOLING) swift-consumer
test-c: native-verify
	$(SDK_TOOLING) check-binding c
test-installed-consumers: native-verify
	$(SDK_TOOLING) rust-c-consumers
test-rust:
	cargo clippy --workspace --all-targets --locked --offline -- -D warnings
	cargo test --workspace --locked --offline
test-distribution-tools:
	$(SDK_TOOLING) python -m unittest discover -s distribution/tests -v
