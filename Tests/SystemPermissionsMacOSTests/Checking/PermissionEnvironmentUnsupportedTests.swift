import SystemPermissions
import SystemPermissionsMacOS
import XCTest

final class PermissionEnvironmentUnsupportedTests: XCTestCase {
  @MainActor
  func testDefaultStorePublishesUnsupportedScopedAndBatchObservations() async throws {
    let requested = PermissionType.custom(
      try CustomPermission(
        identifier: "test.host.requested",
        capability: .init(
          supportsStatusCheck: false, supportsRequest: false, systemSettingsURL: nil,
          requiresRelaunch: false)))
    let refreshed = PermissionType.custom(
      try CustomPermission(
        identifier: "test.host.refreshed",
        capability: .init(
          supportsStatusCheck: true, supportsRequest: true, systemSettingsURL: nil,
          requiresRelaunch: true)))
    let store = try SystemPermissionsStore(trackedTypes: [requested, refreshed])

    let scoped = try await store.requestAccess(for: requested)
    XCTAssertEqual(scoped, .unsupported(requested.capability))
    XCTAssertEqual(store.status(for: refreshed), .supported(.unknown))

    let batch = try await store.refreshAll()
    XCTAssertEqual(batch[requested], .unsupported(requested.capability))
    XCTAssertEqual(batch[refreshed], .unsupported(refreshed.capability))
  }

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

  func testLiveSettingsRejectsInvalidAndUnsupportedRequests() async throws {
    let capability = PermissionCapability(
      supportsStatusCheck: false, supportsRequest: false, systemSettingsURL: nil,
      requiresRelaunch: true)
    let permission = PermissionType.custom(
      try CustomPermission(identifier: "test.host.settings", capability: capability))
    let checker = PermissionChecker()

    let unsupported = try await checker.openSystemSettings(for: permission)
    XCTAssertEqual(unsupported, .unsupported(capability))
    let invalidOptions = try await checker.openSystemSettings(
      for: .camera, options: .photos(.addOnly))
    XCTAssertEqual(invalidOptions, .failed(.invalidOptions))
    do {
      _ = try await checker.openSystemSettings(
        for: .automation(targetApplication: "invalid target"))
      XCTFail("Invalid descriptors must throw a contract error")
    } catch let error as PermissionContractError {
      XCTAssertEqual(error.code, "invalidTargetApplication")
    }
  }
}
