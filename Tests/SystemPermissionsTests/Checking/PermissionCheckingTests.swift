import SystemPermissions
import XCTest

final class PermissionCheckingTests: XCTestCase {
  func testStatusOverloadUsesDefaultOptions() async {
    let checker = RecordingPermissionChecker()
    let statusChecker: any PermissionStatusChecking = checker
    XCTAssertEqual(statusChecker.platform, .macOS)

    _ = await statusChecker.status(for: .notifications)
    _ = await statusChecker.status(for: .photos)
    _ = await statusChecker.status(for: .camera)

    XCTAssertEqual(
      checker.observedOptions,
      [
        .notifications(.default),
        .photos(.default),
        .none,
      ]
    )
  }

  func testInteractiveOverloadsUseDefaultOptions() async throws {
    let checker = RecordingPermissionChecker()
    let permissionChecker: any PermissionChecking = checker

    _ = await permissionChecker.requestAccess(for: .notifications)
    _ = await permissionChecker.requestAccess(for: .photos)
    _ = await permissionChecker.requestAccess(for: .camera)

    XCTAssertEqual(
      checker.permissionOptions,
      [
        .notifications(.default),
        .photos(.default),
        .none,
      ]
    )

    let settings = try await permissionChecker.openSystemSettings(for: .notifications)
    XCTAssertEqual(settings, .supported(true))
    XCTAssertEqual(checker.settingsOptions, [.notifications(.default)])
  }

  func testInjectedWindowsCheckerUsesItsPlatformContractForAllEffects() async throws {
    let checker: any PermissionChecking = PermissionChecker(
      environment: .init(
        platform: .windows,
        status: { type, options in
          XCTAssertEqual(type, .location)
          XCTAssertEqual(options, .none)
          return .supported(.restricted)
        },
        requestAccess: { _, _ in
          XCTFail("Windows desktop admission must reject a native direct consent request")
          return .failed(.apiUnavailable)
        },
        openURL: { url in
          XCTAssertEqual(url.scheme, "ms-settings")
          return true
        }))
    XCTAssertEqual(checker.platform, .windows)

    let status = await checker.status(for: .location)
    let request = await checker.requestAccess(for: .location)
    XCTAssertEqual(status, .supported(.restricted))
    let locationCapability = try PermissionType.location.metadata(on: .windows).capability
    XCTAssertEqual(request, .unsupported(locationCapability))
    let settings = try await checker.openSystemSettings(for: .location)
    XCTAssertEqual(settings, .supported(true))

    let capability = try PermissionType.accessibility.metadata(on: .windows).capability
    let unsupportedStatus = await checker.status(for: .accessibility)
    let unsupportedRequest = await checker.requestAccess(for: .accessibility)
    XCTAssertEqual(unsupportedStatus, .unsupported(capability))
    XCTAssertEqual(unsupportedRequest, .unsupported(capability))
    let unsupportedSettings = try await checker.openSystemSettings(for: .accessibility)
    XCTAssertEqual(unsupportedSettings, .unsupported(capability))

    let stream = PermissionStatusObserver.updates(for: [.location], using: checker)
    var iterator = stream.makeAsyncIterator()
    let observed = await iterator.next()
    XCTAssertEqual(observed, .init(type: .location, result: .supported(.restricted)))
  }
}

private final class RecordingPermissionChecker: PermissionChecking, @unchecked Sendable {
  private let lock = NSLock()
  private(set) var observedOptions: [PermissionOptions] = []
  private(set) var permissionOptions: [PermissionOptions] = []
  private(set) var settingsOptions: [PermissionOptions] = []

  func status(for _: PermissionType, options: PermissionOptions) async
    -> PermissionOperationResult<PermissionStatus>
  {
    lock.withLock {
      observedOptions.append(options)
    }
    return .supported(.granted)
  }

  func requestAccess(for _: PermissionType, options: PermissionOptions) async
    -> PermissionOperationResult<PermissionStatus>
  {
    lock.withLock {
      permissionOptions.append(options)
    }
    return .supported(.granted)
  }

  func openSystemSettings(for _: PermissionType, options: PermissionOptions) async
    -> PermissionOperationResult<Bool>
  {
    lock.withLock {
      settingsOptions.append(options)
    }
    return .supported(true)
  }
}
