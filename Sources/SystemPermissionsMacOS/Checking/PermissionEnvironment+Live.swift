import AppKit
import Foundation
import SystemPermissions

extension PermissionEnvironment {
  /// Rust admits and dispatches permission operations. AppKit opens Settings.
  static let live = PermissionEnvironment(
    platform: .macOS,
    nativeAccess: NativePermissions.macosAccessAsync,
    openURL: { url in
      if url.absoluteString
        == "x-apple.systempreferences:\(PermissionChecker.systemSettingsAppIdentifier)"
      {
        return PermissionChecker.openSystemSettingsApp() == .supported(true)
      }
      return NSWorkspace.shared.open(url)
    }
  )
}
