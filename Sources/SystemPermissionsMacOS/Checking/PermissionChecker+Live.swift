import AppKit
import SystemPermissions

extension PermissionChecker {
  static let systemSettingsAppIdentifier = "com.apple.systempreferences"

  /// Creates a checker backed by live macOS framework integrations.
  public init() {
    self.init(environment: .live)
  }

  /// Opens System Settings without choosing a specific pane.
  @MainActor
  public static func openSystemSettingsApp() -> PermissionOperationResult<Bool> {
    guard
      let app = NSWorkspace.shared.urlForApplication(
        withBundleIdentifier: systemSettingsAppIdentifier), NSWorkspace.shared.open(app)
    else { return .failed(.openFailed) }
    return .supported(true)
  }
}
