import SystemPermissions

extension PermissionChecker {
  /// Creates a checker backed by live macOS framework integrations.
  public init() {
    self.init(environment: .live)
  }

  /// Opens System Settings without choosing a specific pane.
  @MainActor
  public static func openSystemSettingsApp() -> PermissionOperationResult<Bool> {
    (try? NativePermissions.call(["op": "macosOpenSettingsApp"])) ?? .failed(.openFailed)
  }
}

extension PermissionEnvironment {
  static let live = PermissionEnvironment(
    platform: .macOS,
    nativeAccess: NativePermissions.macosAccessAsync,
    nativeSettings: { type, options in
      var input: [String: any Encodable] = [
        "op": "macosOpenSettings", "permission": type.descriptor,
      ]
      if let options { input["options"] = options }
      return try NativePermissions.call(input)
    })
}
