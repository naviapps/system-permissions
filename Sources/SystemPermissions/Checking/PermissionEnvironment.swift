import Foundation

/// Dependency container for permission status, request, and System Settings side effects.
///
/// Pass custom closures when tests or host apps need a controlled permission backend.
public struct PermissionEnvironment: Sendable {
  /// Platform whose permission metadata describes the injected effects.
  public let platform: PermissionPlatform

  let nativeAccess: NativePermissions.Access?
  private let accessHandler:
    @Sendable (PermissionType, PermissionOptions?, Bool) async
      -> PermissionOperationResult<PermissionStatus>
  private let settingsHandler:
    @MainActor @Sendable (PermissionType, PermissionOptions?) throws -> PermissionOperationResult<
      Bool
    >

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
    self.platform = platform
    self.nativeAccess = nil
    self.accessHandler = { type, options, request in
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
    self.settingsHandler = { type, options in
      var input: [String: any Encodable] = [
        "op": "admitSettings", "platform": platform.rawValue, "permission": type.descriptor,
      ]
      if let options { input["options"] = options }
      let admission = try NativePermissions.call(input, as: SettingsAdmission.self)
      try Task.checkCancellation()
      if let result = admission.result { return result }
      guard let url = admission.capability?.systemSettingsURL else {
        throw PermissionContractError(code: "invalidResult", message: nil)
      }
      return openURL(url) ? .supported(true) : .failed(.openFailed)
    }
  }

  /// Native adapters admit and execute the operation in a single call.
  package init(
    platform: PermissionPlatform,
    nativeAccess: @escaping NativePermissions.Access,
    nativeSettings:
      @escaping @MainActor @Sendable (PermissionType, PermissionOptions?) throws
      -> PermissionOperationResult<Bool>
  ) {
    self.platform = platform
    self.nativeAccess = nativeAccess
    self.accessHandler = { type, options, request in
      await nativeAccess(type, options, request)?.projected() ?? .failed(.apiUnavailable)
    }
    self.settingsHandler = nativeSettings
  }

  func access(
    for type: PermissionType,
    options: PermissionOptions?,
    request: Bool
  ) async -> PermissionOperationResult<PermissionStatus> {
    await accessHandler(type, options, request)
  }

  @MainActor
  func openSettings(for type: PermissionType, options: PermissionOptions?) throws
    -> PermissionOperationResult<Bool>
  {
    try Task.checkCancellation()
    let result = try settingsHandler(type, options)
    try Task.checkCancellation()
    return result
  }
}

private struct SettingsAdmission: Decodable {
  let capability: PermissionCapability?
  let result: PermissionOperationResult<Bool>?
}

private struct AccessAdmission: Decodable {
  let options: PermissionOptions?
  let result: PermissionOperationResult<PermissionStatus>?
}
