/// Default implementation that delegates permission operations to an environment.
public struct PermissionChecker: PermissionChecking {
  private let environment: PermissionEnvironment
  public var platform: PermissionPlatform { environment.platform }

  /// Creates a checker backed by the given environment.
  public init(environment: PermissionEnvironment) {
    self.environment = environment
  }

  /// Returns the current status for a permission type.
  public func status(
    for type: PermissionType,
    options: PermissionOptions
  ) async -> PermissionOperationResult<PermissionStatus> {
    await check(type, options: options, request: false)
  }

  /// Returns the current status with the defaults selected during admission.
  public func status(for type: PermissionType) async -> PermissionOperationResult<PermissionStatus>
  {
    await check(type, options: nil, request: false)
  }

  /// Requests access to a permission type.
  public func requestAccess(
    for type: PermissionType,
    options: PermissionOptions
  ) async -> PermissionOperationResult<PermissionStatus> {
    await check(type, options: options, request: true)
  }

  /// Requests access with the defaults selected during admission.
  public func requestAccess(for type: PermissionType) async
    -> PermissionOperationResult<PermissionStatus>
  {
    await check(type, options: nil, request: true)
  }

  /// Opens the Rust-validated Settings destination with cancellation checks.
  public func openSystemSettings(for type: PermissionType, options: PermissionOptions) async throws
    -> PermissionOperationResult<Bool>
  {
    try await openSettings(for: type, options: options)
  }

  /// Opens the default Settings destination selected during admission.
  public func openSystemSettings(for type: PermissionType) async throws
    -> PermissionOperationResult<Bool>
  {
    try await openSettings(for: type, options: nil)
  }

  private func openSettings(for type: PermissionType, options: PermissionOptions?) async throws
    -> PermissionOperationResult<Bool>
  {
    try Task.checkCancellation()
    var input: [String: any Encodable] = [
      "op": "admitSettings", "platform": platform.rawValue,
      "permission": type.descriptor,
    ]
    if let options { input["options"] = options }
    let admission = try NativePermissions.call(input, as: SettingsAdmission.self)
    try Task.checkCancellation()
    if let result = admission.result { return result }
    guard let url = admission.capability?.systemSettingsURL else {
      throw PermissionContractError(code: "invalidResult", message: nil)
    }
    let opened = try await environment.openURL(url)
    try Task.checkCancellation()
    return opened ? .supported(true) : .failed(.openFailed)
  }

  private func check(
    _ type: PermissionType, options: PermissionOptions?, request: Bool
  ) async -> PermissionOperationResult<PermissionStatus> {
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
    let result =
      if request {
        await environment.requestAccess(for: type, options: options)
      } else {
        await environment.status(for: type, options: options)
      }
    guard !Task.isCancelled else { return .supported(.unknown) }
    return result.validatedForState()
  }
}

private struct AccessAdmission: Decodable {
  let options: PermissionOptions?
  let result: PermissionOperationResult<PermissionStatus>?
}

private struct SettingsAdmission: Decodable {
  let capability: PermissionCapability?
  let result: PermissionOperationResult<Bool>?
}
