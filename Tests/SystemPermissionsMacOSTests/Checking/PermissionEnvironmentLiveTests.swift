import SystemPermissions
import XCTest

@testable import SystemPermissionsMacOS

final class PermissionEnvironmentLiveTests: XCTestCase {
  func testEventPostingObservesAndRequestsItsOwnGrant() {
    var requests = 0
    func request() -> PermissionOperationResult<PermissionStatus> {
      requests += 1
      return .supported(.granted)
    }
    XCTAssertEqual(
      eventPostingAccess(preflight: { .supported(.granted) }, request: request),
      .supported(.granted))
    XCTAssertEqual(
      eventPostingAccess(preflight: { .failed(.apiUnavailable) }, request: request),
      .failed(.apiUnavailable))
    XCTAssertEqual(requests, 0)
    XCTAssertEqual(
      eventPostingAccess(preflight: { .supported(.denied) }, request: request), .supported(.granted)
    )
    XCTAssertEqual(requests, 1)
  }

  func testEventPostingCancellationBetweenPreflightAndRequestSkipsPrompt() async {
    let task = Task {
      eventPostingAccess(
        preflight: {
          withUnsafeCurrentTask { $0?.cancel() }
          return .supported(.denied)
        },
        request: {
          XCTFail("Cancellation before the request must skip the prompt")
          return .supported(.granted)
        })
    }
    let result = await task.value
    XCTAssertEqual(result, .supported(.unknown))
  }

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

  func testNativeAccessRejectsInvalidInputBeforeRequestingPermissions() async {
    let checker = PermissionChecker()
    let wrongOptions = await checker.requestAccess(
      for: .eventPosting, options: .photos(.addOnly))
    let wrongAsyncOptions = await checker.requestAccess(
      for: .notifications, options: .photos(.addOnly))
    let invalidTarget = await checker.requestAccess(
      for: .automation(targetApplication: "invalid target"))

    XCTAssertEqual(wrongOptions, .failed(.invalidOptions))
    XCTAssertEqual(wrongAsyncOptions, .failed(.invalidOptions))
    XCTAssertEqual(invalidTarget, .failed(.invalidOptions))
  }
}
