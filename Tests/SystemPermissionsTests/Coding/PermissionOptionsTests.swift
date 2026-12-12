import Foundation
import SystemPermissions
import XCTest

final class PermissionOptionsTests: XCTestCase {
  func testNotificationOptionsMatchSharedPortableFixture() throws {
    let url = try XCTUnwrap(
      Bundle.module.url(forResource: "notification-options", withExtension: "json"))
    let fixture = try JSONDecoder().decode(
      NotificationOptionsFixture.self, from: Data(contentsOf: url))
    let named: [String: NotificationRequestOptions] = [
      "alert": .alert, "badge": .badge, "sound": .sound,
      "criticalAlert": .criticalAlert, "provisional": .provisional,
      "providesAppNotificationSettings": .providesAppNotificationSettings,
    ]
    XCTAssertEqual(Set(fixture.namedOptions.map(\.name)), Set(named.keys))
    for item in fixture.namedOptions {
      let options = try XCTUnwrap(named[item.name])
      XCTAssertEqual(options.rawValue, item.rawValue, item.name)
      try assertNotificationWire(options, expected: item.rawValue)
    }
    for item in fixture.combinations {
      let options = try item.names.reduce(into: NotificationRequestOptions()) {
        $0.formUnion(try XCTUnwrap(named[$1]))
      }
      try assertNotificationWire(options, expected: item.rawValue)
    }
    for mask in fixture.rawMasks {
      let options = NotificationRequestOptions(rawValue: mask)
      try assertNotificationWire(options, expected: mask)
      XCTAssertTrue(PermissionOptions.notifications(options).applies(to: .notifications))
    }
  }

  func testTypedDefaultsProjectRustMetadata() {
    XCTAssertEqual(PermissionType.notifications.defaultOptions, .notifications(.default))
    XCTAssertEqual(PermissionType.photos.defaultOptions, .photos(.default))
  }

  func testPhotoAccessCasesAndRawValues() {
    XCTAssertEqual(PhotoAccessLevel.readWrite.rawValue, "readWrite")
    XCTAssertEqual(PhotoAccessLevel.addOnly.rawValue, "addOnly")
  }

  func testApplicabilityBridgesNativeValidation() {
    XCTAssertTrue(PermissionOptions.photos(.addOnly).applies(to: .photos))
    XCTAssertFalse(PermissionOptions.photos(.addOnly).applies(to: .notifications))
  }

  func testPermissionOptionsCodableUsesExplicitCaseAndPayloadKeys() throws {
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.sortedKeys]

    XCTAssertEqual(
      String(data: try encoder.encode(PermissionOptions.none), encoding: .utf8),
      #"{"kind":"none"}"#
    )
    XCTAssertEqual(
      String(
        data: try encoder.encode(PermissionOptions.notifications([.alert, .sound])),
        encoding: .utf8
      ),
      #"{"kind":"notifications","notificationOptions":5}"#
    )
    XCTAssertEqual(
      String(data: try encoder.encode(PermissionOptions.photos(.addOnly)), encoding: .utf8),
      #"{"kind":"photos","photoAccessLevel":"addOnly"}"#
    )

    XCTAssertEqual(
      try JSONDecoder().decode(
        PermissionOptions.self,
        from: Data(#"{"kind":"notifications","notificationOptions":7}"#.utf8)
      ),
      .notifications([.alert, .badge, .sound])
    )
    XCTAssertEqual(
      try JSONDecoder().decode(
        PermissionOptions.self,
        from: Data(#"{"kind":"photos","photoAccessLevel":"readWrite"}"#.utf8)
      ),
      .photos(.readWrite)
    )
  }

  func testPermissionOptionsCodableRejectsInvalidPayloadShapes() {
    assertPermissionOptionsDecodeFails(#"{"kind":"unknown"}"#)
    assertPermissionOptionsDecodeFails(#"{"kind":"none","notificationOptions":1}"#)
    assertPermissionOptionsDecodeFails(#"{"kind":"notifications"}"#)
    assertPermissionOptionsDecodeFails(#"{"kind":"notifications","photoAccessLevel":"addOnly"}"#)
    assertPermissionOptionsDecodeFails(#"{"kind":"photos"}"#)
    assertPermissionOptionsDecodeFails(#"{"kind":"photos","notificationOptions":1}"#)
    assertPermissionOptionsDecodeFails(
      #"{"kind":"photos","photoAccessLevel":"addOnly","extra":true}"#)
  }

  private func assertPermissionOptionsDecodeFails(
    _ json: String,
    file: StaticString = #filePath,
    line: UInt = #line
  ) {
    XCTAssertThrowsError(
      try JSONDecoder().decode(PermissionOptions.self, from: Data(json.utf8)),
      file: file,
      line: line
    )
  }

  private func assertNotificationWire(
    _ options: NotificationRequestOptions, expected: UInt64
  ) throws {
    let encoder = JSONEncoder()
    let decoder = JSONDecoder()
    let raw = try encoder.encode(options)
    XCTAssertEqual(String(decoding: raw, as: UTF8.self), String(expected))
    XCTAssertEqual(try decoder.decode(NotificationRequestOptions.self, from: raw), options)

    let data = try encoder.encode(PermissionOptions.notifications(options))
    let payload = try decoder.decode(NotificationWire.self, from: data)
    XCTAssertEqual(payload.kind, "notifications")
    XCTAssertEqual(payload.notificationOptions, expected)
    XCTAssertEqual(
      try decoder.decode(PermissionOptions.self, from: data),
      .notifications(.init(rawValue: expected)))
  }
}

private struct NotificationOptionsFixture: Decodable {
  struct NamedOption: Decodable {
    let name: String
    let rawValue: UInt64
  }
  struct Combination: Decodable {
    let names: [String]
    let rawValue: UInt64
  }
  let namedOptions: [NamedOption]
  let combinations: [Combination]
  let rawMasks: [UInt64]
}

private struct NotificationWire: Decodable {
  let kind: String
  let notificationOptions: UInt64
}
