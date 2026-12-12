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

  func testScopedAdmissionBridgesTokenCommitAndSnapshot() throws {
    let (state, initial) = try PermissionState.tracking([.camera])
    XCTAssertEqual(initial.values.first?.result, .supported(.unknown))
    let admission = try state.admitScoped(.camera, options: .none, kind: .refresh, cancelled: false)
    XCTAssertEqual(admission.kind, .stored)
    let token = try XCTUnwrap(admission.token)
    let results = try XCTUnwrap(state.applyResults([(.camera, token, .supported(.limited))]))
    XCTAssertEqual(results, [.supported(.limited)])
    XCTAssertNil(try state.applyResults([(.camera, token, .supported(.limited))]))
    XCTAssertEqual(try state.finish([token]), 1)
    XCTAssertNil(try state.applyResults([(.camera, token, .supported(.denied))]))
  }
}
