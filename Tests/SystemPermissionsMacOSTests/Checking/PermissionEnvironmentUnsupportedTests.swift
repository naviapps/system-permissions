import SystemPermissions
import SystemPermissionsMacOS
import XCTest

final class PermissionEnvironmentUnsupportedTests: XCTestCase {
  func testLiveCheckerReturnsUnsupportedForPermissionsWithoutNativeEffects() async throws {
    let custom = try CustomPermission(
      identifier: "com.example.custom",
      capability: PermissionCapability(
        supportsStatusCheck: true,
        supportsRequest: true,
        systemSettingsURL: nil,
        requiresRelaunch: false
      )
    )
    let checker = PermissionChecker()
    let types: [PermissionType] = [.fullDiskAccess, .custom(custom)]

    for type in types {
      let status = await checker.status(for: type)
      XCTAssertEqual(
        status, .unsupported(type.capability), "Expected unsupported status for \(type)")
      let request = await checker.requestAccess(for: type)
      XCTAssertEqual(
        request, .unsupported(type.capability), "Expected unsupported request for \(type)")
    }
  }
}
