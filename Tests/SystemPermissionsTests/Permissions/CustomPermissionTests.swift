import Foundation
import SystemPermissions
import XCTest

final class CustomPermissionTests: XCTestCase {
  func testConstructionUsesCapabilityAndDeduplicatesUsageDescriptionKeys() throws {
    let first = try XCTUnwrap(UsageDescriptionKey(rawValue: "HostFirstUsageKey"))
    let second = try XCTUnwrap(UsageDescriptionKey(rawValue: "HostSecondUsageKey"))
    let capability = PermissionCapability(
      supportsStatusCheck: true,
      supportsRequest: true,
      systemSettingsURL: URL(
        string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Automation"),
      requiresRelaunch: true
    )
    let descriptor = try CustomPermission(
      identifier: "custom.permission",
      capability: capability,
      usageDescriptionKeys: [first, second, first]
    )
    let type = PermissionType.custom(descriptor)

    XCTAssertEqual(descriptor.usageDescriptionKeys, [first, second])
    XCTAssertEqual(type.capability, capability)
    XCTAssertEqual(type.usageDescriptionKeys(for: .none), [first, second])
  }

  func testHostKeyMetadataPreservesExactSpellingAndFirstOccurrence() throws {
    let host = try XCTUnwrap(UsageDescriptionKey(rawValue: "HostUsageKey"))
    let composed = try XCTUnwrap(UsageDescriptionKey(rawValue: "Fixture\u{e9}"))
    let decomposed = try XCTUnwrap(UsageDescriptionKey(rawValue: "Fixturee\u{301}"))
    XCTAssertNotEqual(composed, decomposed)
    XCTAssertEqual(Set([composed, decomposed]).count, 2)
    let type = PermissionType.custom(
      try CustomPermission(
        identifier: "com.example.privacy", capability: testCapability,
        usageDescriptionKeys: [host, composed, host, decomposed]))
    let data = try JSONEncoder().encode(type)
    let decoded = try JSONDecoder().decode(PermissionType.self, from: data)
    XCTAssertEqual(
      try decoded.metadata(on: .macOS).usageDescriptionKeys,
      [host, composed, decomposed])
  }

  func testOversizedKeyListIsRejectedBeforeDeduplication() throws {
    let key = try XCTUnwrap(UsageDescriptionKey(rawValue: "HostUsageKey"))
    XCTAssertThrowsError(
      try CustomPermission(
        identifier: "com.example.privacy", capability: testCapability,
        usageDescriptionKeys: Array(repeating: key, count: 65))
    ) { error in
      XCTAssertEqual((error as? PermissionContractError)?.code, "limitExceeded")
    }
  }

  func testEqualityAndHashUseStableIdentifierIdentity() throws {
    let firstKey = try XCTUnwrap(UsageDescriptionKey(rawValue: "HostFirstUsageKey"))
    let secondKey = try XCTUnwrap(UsageDescriptionKey(rawValue: "HostSecondUsageKey"))
    let capability = PermissionCapability(
      supportsStatusCheck: false,
      supportsRequest: false,
      systemSettingsURL: nil,
      requiresRelaunch: true
    )
    let first = try CustomPermission(
      identifier: "custom.permission",
      capability: capability,
      usageDescriptionKeys: [firstKey, secondKey]
    )
    let second = try CustomPermission(
      identifier: "custom.permission",
      capability: capability,
      usageDescriptionKeys: [firstKey, secondKey]
    )
    let sameIdentityWithDifferentMetadata = try CustomPermission(
      identifier: "custom.permission",
      capability: .init(
        supportsStatusCheck: true,
        supportsRequest: true,
        systemSettingsURL: URL(string: "x-test:settings"),
        requiresRelaunch: false
      ),
      usageDescriptionKeys: [firstKey]
    )
    let differentIdentity = try CustomPermission(
      identifier: "custom.other-permission",
      capability: capability,
      usageDescriptionKeys: [firstKey, secondKey]
    )

    XCTAssertEqual(first, second)
    XCTAssertEqual(first.hashValue, second.hashValue)
    XCTAssertEqual(first, sameIdentityWithDifferentMetadata)
    XCTAssertEqual(first.hashValue, sameIdentityWithDifferentMetadata.hashValue)
    XCTAssertNotEqual(first, differentIdentity)
  }

  func testValidationBridgesRustReason() {
    XCTAssertNil(CustomPermission.validationError(for: "com.example.permission"))
    XCTAssertEqual(CustomPermission.validationError(for: "custom..permission"), .emptySegment)
  }

  func testInitializerThrowsConcreteValidationError() {
    XCTAssertThrowsError(
      try CustomPermission(identifier: "custom permission", capability: testCapability)
    ) { error in
      XCTAssertEqual(error as? CustomPermission.IdentifierValidationError, .invalidCharacter)
    }

    XCTAssertThrowsError(
      try CustomPermission(identifier: PermissionType.camera.id, capability: testCapability)
    ) { error in
      XCTAssertEqual(error as? CustomPermission.IdentifierValidationError, .reserved)
    }
  }
}

private let testCapability = PermissionCapability(
  supportsStatusCheck: false,
  supportsRequest: false,
  systemSettingsURL: nil,
  requiresRelaunch: false
)
