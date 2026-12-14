import SystemPermissions
import XCTest

final class PermissionCheckerAccessTests: XCTestCase {
  func testAccessDistinguishesExplicitOptionsFromDefaults() async {
    for operation in AccessOperation.allCases {
      let recorder = InvocationRecorder()
      let checker = operation.checker { await recorder.grant($0, $1) }
      let notificationOptions: NotificationRequestOptions =
        operation == .status ? .init(rawValue: .max) : [.alert]
      let types: [PermissionType] = [
        .notifications, .photos, .notifications, .notifications, .photos,
      ]
      let options: [PermissionOptions?] = [
        .notifications(notificationOptions), .photos(.addOnly), PermissionOptions.none, nil, nil,
      ]

      for (type, option) in zip(types, options) {
        let result = await operation.check(checker, type, options: option)
        XCTAssertEqual(result, .supported(.granted), "\(operation)")
      }
      let invocations = await recorder.invocations
      XCTAssertEqual(invocations.map(\.type), types, "\(operation)")
      XCTAssertEqual(
        invocations.map(\.options),
        [
          .notifications(notificationOptions), .photos(.addOnly), .none,
          .notifications(.default), .photos(.default),
        ],
        "\(operation)")
    }
  }

  func testInvalidAutomationDescriptorDoesNotCallProvider() async {
    let checker = AccessOperation.status.checker { _, _ in
      XCTFail("An invalid Automation target must not reach the provider")
      return .supported(.granted)
    }
    let result = await checker.status(
      for: .automation(targetApplication: "invalid target"), options: .none)
    XCTAssertEqual(result, .failed(.invalidOptions))
  }

  func testStatusDelegatesSupportedPermissionToEnvironment() async {
    let checker = AccessOperation.status.checker { type, _ in
      XCTAssertEqual(type, .contacts)
      return .supported(.restricted)
    }
    let result = await checker.status(for: .contacts, options: .none)
    XCTAssertEqual(result, .supported(.restricted))
  }

  func testStatusPropagatesEnvironmentFailure() async {
    let checker = AccessOperation.status.checker { type, options in
      XCTAssertEqual(type, .camera)
      XCTAssertEqual(options, .none)
      return .failed(.apiUnavailable)
    }
    let result = await checker.status(for: .camera, options: .none)
    XCTAssertEqual(result, .failed(.apiUnavailable))
  }

  func testAccessRejectsOptionsForAnotherPermissionWithoutCallingEnvironment() async {
    for operation in AccessOperation.allCases {
      let type: PermissionType = operation == .status ? .camera : .notifications
      let result = await operation.check(operation.checker(), type, options: .photos(.addOnly))
      XCTAssertEqual(result, .failed(.invalidOptions), "\(operation)")
    }
  }

  func testSettingsOnlyAccessIsUnsupported() async {
    for operation in AccessOperation.allCases {
      let result = await operation.check(operation.checker(), .fullDiskAccess)
      XCTAssertEqual(result, .unsupported(PermissionType.fullDiskAccess.capability), "\(operation)")
    }
  }

  func testCustomAccessUnsupportedReturnsCustomCapability() async throws {
    for operation in AccessOperation.allCases {
      let capability = PermissionCapability(
        supportsStatusCheck: operation == .request,
        supportsRequest: operation == .status,
        systemSettingsURL: URL(string: "x-test:settings"),
        requiresRelaunch: true)
      let type = PermissionType.custom(
        try CustomPermission(identifier: "custom.\(operation)", capability: capability))
      let result = await operation.check(operation.checker(), type)
      XCTAssertEqual(result, .unsupported(capability), "\(operation)")
    }
  }

  func testCustomAccessSupportedUsesEnvironment() async throws {
    for operation in AccessOperation.allCases {
      let capability = PermissionCapability(
        supportsStatusCheck: operation == .status,
        supportsRequest: operation == .request,
        systemSettingsURL: nil,
        requiresRelaunch: false)
      let type = PermissionType.custom(
        try CustomPermission(identifier: "custom.\(operation)", capability: capability))
      let checker = operation.checker { receivedType, options in
        XCTAssertEqual(receivedType, type)
        XCTAssertEqual(options, .none)
        return .supported(.granted)
      }
      let result = await operation.check(checker, type)
      XCTAssertEqual(result, .supported(.granted), "\(operation)")
    }
  }
}

final class ProviderResultValidationTests: XCTestCase {
  func testMalformedProviderMetadataBecomesFailureInsteadOfAStoredGrant() async {
    let invalid = PermissionCapability(
      supportsStatusCheck: false, supportsRequest: false,
      systemSettingsURL: URL(string: "relative/path"), requiresRelaunch: false)
    let checker = AccessOperation.status.checker { _, _ in .unsupported(invalid) }
    let result = await checker.status(for: .camera)
    XCTAssertEqual(result, .failed(.apiUnavailable))
  }
}

private enum AccessOperation: String, CaseIterable {
  case status, request

  typealias Effect =
    @Sendable (PermissionType, PermissionOptions) async -> PermissionOperationResult<
      PermissionStatus
    >

  func checker(
    effect: @escaping Effect = { _, _ in
      XCTFail("Permission admission must complete without a provider")
      return .failed(.apiUnavailable)
    }
  ) -> PermissionChecker {
    let unexpected: Effect = { _, _ in
      XCTFail("Invoked the other permission operation")
      return .failed(.apiUnavailable)
    }
    return PermissionChecker(
      environment: .init(
        status: self == .status ? effect : unexpected,
        requestAccess: self == .request ? effect : unexpected,
        openURL: { _ in
          XCTFail("Access must not open Settings")
          return false
        }))
  }

  func check(
    _ checker: any PermissionChecking, _ type: PermissionType, options: PermissionOptions? = nil
  ) async -> PermissionOperationResult<PermissionStatus> {
    switch (self, options) {
    case (.status, let options?): await checker.status(for: type, options: options)
    case (.status, nil): await checker.status(for: type)
    case (.request, let options?): await checker.requestAccess(for: type, options: options)
    case (.request, nil): await checker.requestAccess(for: type)
    }
  }
}

private actor InvocationRecorder {
  private(set) var invocations: [(type: PermissionType, options: PermissionOptions)] = []

  func grant(_ type: PermissionType, _ options: PermissionOptions) -> PermissionOperationResult<
    PermissionStatus
  > {
    invocations.append((type, options))
    return .supported(.granted)
  }
}
