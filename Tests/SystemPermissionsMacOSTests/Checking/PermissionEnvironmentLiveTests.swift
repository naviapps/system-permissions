import Foundation
import SystemPermissions
import XCTest

@testable import SystemPermissionsMacOS

final class PermissionEnvironmentLiveTests: XCTestCase {
  func testLiveStatusClosureReturnsResultsForCLISafeTypes() async throws {
    let checker = PermissionChecker()
    let results = await [
      checker.status(for: .accessibility),
      checker.status(for: .eventPosting),
      checker.status(for: .screenRecording),
      checker.status(for: .camera),
      checker.status(for: .microphone),
      checker.status(for: .speechRecognition),
      checker.status(for: .notifications),
    ]

    XCTAssertEqual(results.count, 7)
    for result in results {
      switch result {
      case .supported(let status):
        switch status {
        case .granted, .limited, .provisional, .ephemeral, .denied, .restricted, .notDetermined,
          .unknown:
          break
        }
      case .failed(.apiUnavailable):
        break
      case .failed, .unsupported:
        XCTFail("Unexpected live status result: \(result)")
      }
    }
  }

  func testNativeAccessRejectsInvalidInputBeforeRequestingPermissions() async throws {
    let checker = PermissionChecker()
    let wrongOptions = await checker.requestAccess(
      for: .eventPosting, options: .photos(.addOnly))
    let wrongAsyncOptions = await checker.requestAccess(
      for: .notifications, options: .photos(.addOnly))
    let invalidTarget = await checker.requestAccess(
      for: .automation(targetApplication: "invalid target"))
    let invalidCapability = PermissionCapability(
      supportsStatusCheck: true, supportsRequest: true,
      systemSettingsURL: try XCTUnwrap(URL(string: "relative")), requiresRelaunch: false)
    let invalidType = PermissionType.custom(
      try CustomPermission(identifier: "test.invalid.permission", capability: invalidCapability))
    let invalidCustom = await checker.requestAccess(for: invalidType)

    XCTAssertEqual(wrongOptions, .failed(.invalidOptions))
    XCTAssertEqual(wrongAsyncOptions, .failed(.invalidOptions))
    XCTAssertEqual(invalidTarget, .failed(.invalidOptions))
    XCTAssertEqual(invalidCustom, .failed(.invalidOptions))
  }

  func testNativeAccessRetainsCustomCapabilityWithoutDispatchingAnEffect() async throws {
    let capability = PermissionCapability(
      supportsStatusCheck: true, supportsRequest: true, systemSettingsURL: nil,
      requiresRelaunch: true)
    let permission = PermissionType.custom(
      try CustomPermission(identifier: "test.host.permission", capability: capability))
    let checker = PermissionChecker()
    let status = await checker.status(for: permission)
    let request = await checker.requestAccess(for: permission)

    XCTAssertEqual(status, .unsupported(capability))
    XCTAssertEqual(request, .unsupported(capability))
  }
}
