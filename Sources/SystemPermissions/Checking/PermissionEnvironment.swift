import Foundation

/// Dependency container for permission status, request, and System Settings side effects.
///
/// Pass custom closures when tests or host apps need a controlled permission backend.
public struct PermissionEnvironment: Sendable {
  /// Platform whose permission metadata describes the injected effects.
  public let platform: PermissionPlatform

  package typealias NativeAccess =
    @Sendable (PermissionType, PermissionOptions?, Bool) async -> PermissionOperationResult<
      PermissionStatus
    >?

  private let accessHandler:
    @Sendable (PermissionType, PermissionOptions?, Bool) async
      -> PermissionOperationResult<PermissionStatus>
  private let openURLHandler: @MainActor @Sendable (URL) -> Bool

  /// Creates a macOS environment from side-effect closures.
  public init(
    status:
      @escaping @Sendable (PermissionType, PermissionOptions) async ->
      PermissionOperationResult<PermissionStatus>,
    requestAccess:
      @escaping @Sendable (PermissionType, PermissionOptions) async ->
      PermissionOperationResult<PermissionStatus>,
    openURL: @escaping @MainActor @Sendable (URL) -> Bool
  ) {
    self.init(platform: .macOS, status: status, requestAccess: requestAccess, openURL: openURL)
  }

  /// Creates an environment whose side effects use the selected platform's contract.
  public init(
    platform: PermissionPlatform,
    status:
      @escaping @Sendable (PermissionType, PermissionOptions) async ->
      PermissionOperationResult<PermissionStatus>,
    requestAccess:
      @escaping @Sendable (PermissionType, PermissionOptions) async ->
      PermissionOperationResult<PermissionStatus>,
    openURL: @escaping @MainActor @Sendable (URL) -> Bool
  ) {
    self.init(
      platform: platform, nativeAccess: nil, status: status,
      requestAccess: requestAccess, openURL: openURL)
  }

  /// Native adapters may complete a permission that they admit and execute in one call.
  package init(
    platform: PermissionPlatform,
    nativeAccess: NativeAccess?,
    status:
      @escaping @Sendable (PermissionType, PermissionOptions) async
      -> PermissionOperationResult<PermissionStatus>,
    requestAccess:
      @escaping @Sendable (PermissionType, PermissionOptions) async
      -> PermissionOperationResult<PermissionStatus>,
    openURL: @escaping @MainActor @Sendable (URL) -> Bool
  ) {
    self.platform = platform
    self.accessHandler = { type, options, request in
      if let nativeAccess, let result = await nativeAccess(type, options, request) {
        return result
      }
      guard !Task.isCancelled else { return .supported(.unknown) }
      var input: [String: any Encodable] = [
        "op": "admitAccess", "platform": platform.rawValue, "request": request,
        "permission": type.descriptor,
      ]
      if let options { input["options"] = options }
      guard let admission = try? NativePermissions.call(input, as: AccessAdmission.self) else {
        return .failed(.invalidOptions)
      }
      guard !Task.isCancelled else { return .supported(.unknown) }
      if let completed = admission.result { return completed }
      guard let options = admission.options else { return .failed(.invalidOptions) }
      let provider = request ? requestAccess : status
      let result = await provider(type, options)
      return Task.isCancelled ? .supported(.unknown) : result.validatedForState()
    }
    self.openURLHandler = openURL
  }

  func access(
    for type: PermissionType,
    options: PermissionOptions?,
    request: Bool
  ) async -> PermissionOperationResult<PermissionStatus> {
    await accessHandler(type, options, request)
  }

  @MainActor
  func openURL(_ url: URL) throws -> Bool {
    try Task.checkCancellation()
    return openURLHandler(url)
  }
}

private struct AccessAdmission: Decodable {
  let options: PermissionOptions?
  let result: PermissionOperationResult<PermissionStatus>?
}
