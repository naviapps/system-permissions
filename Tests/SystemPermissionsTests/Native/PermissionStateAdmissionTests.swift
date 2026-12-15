import XCTest

@testable import SystemPermissions

final class PermissionStateAdmissionTests: XCTestCase {
  func testRejectsPreviousNativeABI() {
    XCTAssertThrowsError(try NativePermissions.requireABI(1)) { error in
      XCTAssertEqual((error as? PermissionContractError)?.code, "incompatibleAbi")
    }
  }

  func testNativeReplyRemainsReadableThroughTheDecoderLifetime() throws {
    struct DeferredValue: Decodable {
      let decoder: any Decoder

      init(from decoder: any Decoder) {
        self.decoder = decoder
      }
    }

    let key = "Host" + String(repeating: "Long", count: 64) + "UsageDescription"
    let deferred: DeferredValue = try NativePermissions.call([
      "op": "validateUsageDescriptionKeys", "keys": [key],
    ])
    XCTAssertEqual(try [String](from: deferred.decoder), [key])
  }

  func testScopedAdmissionReturnsOnlyChangedTrackingPositions() throws {
    let (state, initial) = try PermissionState.tracking([.microphone, .camera])
    XCTAssertEqual(initial.values.map(\.result), [.supported(.unknown), .supported(.unknown)])
    let admission = try state.admitScoped(
      .camera, options: PermissionOptions.none, platform: .macOS, kind: .refresh, cancelled: false)
    XCTAssertEqual(admission.kind, .stored)
    let token = try XCTUnwrap(admission.token)
    let changes = try state.complete([token], observations: [.supported(.limited)])
    XCTAssertEqual(changes.map(\.index), [1])
    XCTAssertEqual(changes.map(\.result), [.supported(.limited)])
    XCTAssertTrue(try state.complete([token], observations: [.supported(.denied)]).isEmpty)
    let refresh = try state.admitScoped(
      .camera, options: nil, platform: .macOS, kind: .refresh, cancelled: false)
    XCTAssertEqual(refresh.options, PermissionOptions.none)
    let nextToken = try XCTUnwrap(refresh.token)
    XCTAssertTrue(try state.complete([nextToken], observations: [.supported(.limited)]).isEmpty)
  }
}
