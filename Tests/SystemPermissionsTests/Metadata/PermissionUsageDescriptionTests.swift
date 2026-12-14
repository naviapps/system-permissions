import SystemPermissions
import XCTest

final class PermissionUsageDescriptionTests: XCTestCase {
  func testMissingUsageDescriptionsReturnsOnlyMissingKeys() throws {
    let bundle = try makeBundle(info: [cameraKey: "Uses camera"])
    let custom = try makeCustomPermission(usageDescriptionKeys: [
      XCTUnwrap(UsageDescriptionKey(rawValue: cameraKey)),
      XCTUnwrap(UsageDescriptionKey(rawValue: microphoneKey)),
    ])

    XCTAssertEqual(
      PermissionType.microphone.missingUsageDescriptions(in: bundle).map(\.rawValue),
      [microphoneKey])
    XCTAssertTrue(PermissionType.camera.missingUsageDescriptions(in: bundle).isEmpty)
    XCTAssertEqual(custom.missingUsageDescriptions(in: bundle).map(\.rawValue), [microphoneKey])
  }

  func testMissingUsageDescriptionsRejectsEmptyOrNonStringValues() throws {
    let bundle = try makeBundle(info: [
      cameraKey: "  \n",
      microphoneKey: true,
    ])

    XCTAssertEqual(
      PermissionType.camera.missingUsageDescriptions(in: bundle).map(\.rawValue), [cameraKey])
    XCTAssertEqual(
      PermissionType.microphone.missingUsageDescriptions(in: bundle).map(\.rawValue),
      [microphoneKey])
  }

  func testMissingUsageDescriptionsUsesPermissionOptions() throws {
    let readWriteBundle = try makeBundle(info: [
      "NSPhotoLibraryUsageDescription": "Reads photos"
    ])
    let addOnlyBundle = try makeBundle(info: [
      "NSPhotoLibraryAddUsageDescription": "Adds photos"
    ])

    XCTAssertEqual(
      PermissionType.photos.missingUsageDescriptions(
        in: readWriteBundle,
        options: .photos(.addOnly)
      ).map(\.rawValue),
      ["NSPhotoLibraryAddUsageDescription"]
    )
    XCTAssertEqual(
      PermissionType.photos.missingUsageDescriptions(
        in: addOnlyBundle,
        options: .photos(.addOnly)
      ),
      []
    )
    XCTAssertEqual(
      PermissionType.photos.missingUsageDescriptions(
        in: addOnlyBundle,
        options: .photos(.readWrite)
      ).map(\.rawValue),
      ["NSPhotoLibraryUsageDescription"]
    )
  }

  func testMissingUsageDescriptionsReturnsEmptyForTypesWithoutUsageKeys() throws {
    let bundle = try makeBundle(info: [:])

    XCTAssertEqual(PermissionType.accessibility.missingUsageDescriptions(in: bundle), [])
    XCTAssertEqual(PermissionType.notifications.missingUsageDescriptions(in: bundle), [])
  }

  private func makeCustomPermission(usageDescriptionKeys: [UsageDescriptionKey]) throws
    -> PermissionType
  {
    PermissionType.custom(
      try CustomPermission(
        identifier: "custom.permission",
        capability: .init(
          supportsStatusCheck: true,
          supportsRequest: true,
          systemSettingsURL: nil,
          requiresRelaunch: false
        ),
        usageDescriptionKeys: usageDescriptionKeys
      )
    )
  }

  private func makeBundle(info: [String: Any]) throws -> Bundle {
    let temporaryBundleDirectory = FileManager.default.temporaryDirectory
      .appendingPathComponent(UUID().uuidString, isDirectory: true)
    addTeardownBlock {
      try? FileManager.default.removeItem(at: temporaryBundleDirectory)
    }
    let contents = temporaryBundleDirectory.appendingPathComponent("Contents", isDirectory: true)
    let resources = contents.appendingPathComponent("Resources", isDirectory: true)
    try FileManager.default.createDirectory(at: resources, withIntermediateDirectories: true)

    let plist = contents.appendingPathComponent("Info.plist")
    let data = try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
    try data.write(to: plist)

    return try XCTUnwrap(Bundle(path: temporaryBundleDirectory.path))
  }
}

private let cameraKey = "NSCameraUsageDescription"
private let microphoneKey = "NSMicrophoneUsageDescription"
