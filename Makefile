SDK_TOOLING ?= mise run sdk-tooling --
MANAGED_TEST_DIR := bindings/dotnet/tests/SystemPermissions.Tests
MANAGED_BUILD_DIRS := bindings/dotnet/src/NaviApps.SystemPermissions \
  bindings/dotnet/src/NaviApps.SystemPermissions.Windows $(MANAGED_TEST_DIR)

.DEFAULT_GOAL := check
.PHONY: check check-source test-managed check-distribution lint format native native-verify check-header generate-header test test-consumer test-installed-consumers test-rust test-bindings test-distribution-tools clean
check: check-source test test-consumer

check-source: lint check-header test-rust test-managed
check-distribution: test-bindings test-installed-consumers

clean:
	$(SDK_TOOLING) clean .build target .native-build build/bindings build/windows \
	  bindings/dotnet/runtimes \
	  $(foreach dir,$(MANAGED_BUILD_DIRS),$(dir)/bin $(dir)/obj)
lint:
	$(SDK_TOOLING) quality check --dotnet
format:
	$(SDK_TOOLING) quality format --dotnet
native:
	$(SDK_TOOLING) xcframework
generate-header:
	$(SDK_TOOLING) c-headers generate
test:
	swift test -Xswiftc -warnings-as-errors
test-consumer:
	$(SDK_TOOLING) swift-consumer
# Keep header preparation ordered when other checks share this invocation.
test-installed-consumers: | $(if $(filter-out test-installed-consumers,$(MAKECMDGOALS)),check-header)
	$(SDK_TOOLING) rust-c-consumers
test-rust:
	cargo clippy --workspace --all-targets --locked --offline -- -D warnings
	cargo test --workspace --locked --offline
ifneq ($(filter check-distribution,$(MAKECMDGOALS)),)
# Distribution verifies the framework and runs the build-driver tests.
check-header: test-bindings
test-bindings: test-distribution-tools
else ifneq ($(filter native-verify,$(MAKECMDGOALS)),)
check-header: native-verify
else
check-header:
	$(SDK_TOOLING) c-headers check
endif

ifneq ($(filter check-distribution test-bindings,$(MAKECMDGOALS)),)
# Bindings can verify the framework and already run the full managed suite.
native-verify test-managed: test-bindings
else
native-verify:
	$(SDK_TOOLING) xcframework --verify
test-managed:
	$(SDK_TOOLING) python distribution/verify_bindings.py --managed-only
endif

test-bindings:
	$(SDK_TOOLING) python distribution/verify_bindings.py $(if $(filter check-distribution native-verify,$(MAKECMDGOALS)),--verify-native)

test-distribution-tools:
	$(SDK_TOOLING) python -m unittest discover -s distribution/tests -v
