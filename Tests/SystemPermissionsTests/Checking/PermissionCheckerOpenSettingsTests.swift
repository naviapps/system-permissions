import SystemPermissions
import XCTest

final class PermissionCheckerOpenSettingsTests: XCTestCase {
  func testOpenSystemSettingsReturnsUnsupportedWhenURLMissing() async throws {
    let capability = PermissionCapability(
      supportsStatusCheck: false,
      supportsRequest: false,
      systemSettingsURL: nil,
      requiresRelaunch: false
    )
    let type = PermissionType.custom(
      try CustomPermission(identifier: "custom.permission", capability: capability)
    )
    let checker = PermissionChecker(
      environment: makeEnvironment { _ in
        XCTFail("A missing Settings destination must not invoke the environment")
        return false
      })

    let result = try await checker.openSystemSettings(for: type)
    XCTAssertEqual(result, .unsupported(capability))
  }

  func testExplicitOptionsRejectInvalidAndUnavailableRequestsWithoutEffects() async throws {
    let checker = PermissionChecker(
      environment: makeEnvironment(platform: .windows) { _ in
        XCTFail("Rejected Settings requests must not invoke the environment")
        return false
      })

    let invalid = try await checker.openSystemSettings(for: .camera, options: .photos(.addOnly))
    XCTAssertEqual(invalid, .failed(.invalidOptions))
    let unavailable = try await checker.openSystemSettings(for: .accessibility, options: .none)
    XCTAssertEqual(
      unavailable, .unsupported(try PermissionType.accessibility.metadata(on: .windows).capability))
    do {
      _ = try await checker.openSystemSettings(
        for: .automation(targetApplication: "unscoped"), options: .none)
      XCTFail("Invalid descriptors must throw a contract error")
    } catch let error as PermissionContractError {
      XCTAssertEqual(error.code, "invalidTargetApplication")
    }
  }

  func testExplicitOptionsDispatchTheSelectedPlatformDestination() async throws {
    let checker: any PermissionChecking = PermissionChecker(
      environment: makeEnvironment(platform: .windows) { destination in
        XCTAssertEqual(destination.absoluteString, "ms-settings:privacy-webcam")
        return false
      })
    let result = try await checker.openSystemSettings(for: .camera, options: .none)
    XCTAssertEqual(result, .failed(.openFailed))
  }

  func testEventPostingOpensTheGeneralSettingsDestination() async throws {
    let checker = PermissionChecker(
      environment: makeEnvironment { destination in
        MainActor.preconditionIsolated()
        XCTAssertEqual(
          destination.absoluteString, "x-apple.systempreferences:com.apple.systempreferences")
        return true
      })
    let result = try await checker.openSystemSettings(for: .eventPosting)
    XCTAssertEqual(result, .supported(true))
  }

  func testThrowsWhenCancelledBeforeOrDuringTheEffect() async throws {
    for alreadyCancelled in [false, true] {
      let checker = PermissionChecker(
        environment: makeEnvironment { _ in
          XCTAssertFalse(alreadyCancelled, "An already-cancelled call must not open Settings")
          withUnsafeCurrentTask { $0?.cancel() }
          return true
        })
      let task = Task {
        if alreadyCancelled {
          withUnsafeCurrentTask { $0?.cancel() }
          return try await checker.openSystemSettings(for: .camera)
        }
        return try await checker.openSystemSettings(for: .camera, options: .none)
      }
      do {
        _ = try await task.value
        XCTFail("A cancelled call must throw")
      } catch is CancellationError {
        continue
      }
    }
  }
}

private func makeEnvironment(
  platform: PermissionPlatform = .macOS,
  openURL: @escaping @MainActor @Sendable (URL) -> Bool
) -> PermissionEnvironment {
  PermissionEnvironment(
    platform: platform,
    status: { _, _ in .supported(.unknown) },
    requestAccess: { _, _ in .failed(.apiUnavailable) },
    openURL: openURL
  )
}
