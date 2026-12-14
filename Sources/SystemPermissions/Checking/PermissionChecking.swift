/// Read-only capability for checking permission status.
/// Implementations must not request access or open System Settings from a status check.
public protocol PermissionStatusChecking: Sendable {
  /// Platform used for default permission options. Existing implementations default to macOS.
  var platform: PermissionPlatform { get }

  /// Returns the current status for a permission type.
  func status(for type: PermissionType, options: PermissionOptions) async
    -> PermissionOperationResult<PermissionStatus>

  /// Returns the current status using the default options for this platform.
  func status(for type: PermissionType) async -> PermissionOperationResult<PermissionStatus>
}

/// Contract for permission status, request, and System Settings opening behavior.
public protocol PermissionChecking: PermissionStatusChecking {
  /// Requests access and returns the resulting status.
  func requestAccess(for type: PermissionType, options: PermissionOptions) async
    -> PermissionOperationResult<PermissionStatus>

  /// Requests access using the default options for this platform.
  func requestAccess(for type: PermissionType) async -> PermissionOperationResult<PermissionStatus>

  /// Validates a Settings request before invoking effects and throws when cancelled.
  func openSystemSettings(for type: PermissionType, options: PermissionOptions) async throws
    -> PermissionOperationResult<Bool>

  /// Opens Settings using the default options for this platform.
  func openSystemSettings(for type: PermissionType) async throws
    -> PermissionOperationResult<Bool>
}

extension PermissionStatusChecking {
  public var platform: PermissionPlatform { .macOS }

  /// Convenience overload that uses the default options for the permission type.
  public func status(for type: PermissionType) async -> PermissionOperationResult<PermissionStatus>
  {
    guard !Task.isCancelled else { return .supported(.unknown) }
    let options = type.defaultOptions(on: platform)
    guard !Task.isCancelled else { return .supported(.unknown) }
    return await status(for: type, options: options)
  }
}

extension PermissionChecking {
  /// Convenience overload that uses the default options for the permission type.
  public func requestAccess(for type: PermissionType) async -> PermissionOperationResult<
    PermissionStatus
  > {
    await requestAccess(for: type, options: type.defaultOptions(on: platform))
  }

  /// Opens Settings with the default options for the permission type and platform.
  public func openSystemSettings(for type: PermissionType) async throws
    -> PermissionOperationResult<Bool>
  {
    try Task.checkCancellation()
    return try await openSystemSettings(for: type, options: type.defaultOptions(on: platform))
  }
}
