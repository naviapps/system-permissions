import Foundation

/// Operating system whose permission contract is being queried.
public enum PermissionPlatform: String, Codable, Sendable {
  case macOS = "macos"
  case windows
}

extension PermissionType {
  /// Platform-specific capabilities and defaults, validated by the shared Rust core.
  public struct Metadata: Decodable, Sendable {
    public let defaultOptions: PermissionOptions
    public let usageDescriptionKeys: [UsageDescriptionKey]
    public let capability: PermissionCapability
  }

  private struct NativeMetadata: Decodable {
    let defaultOptions: PermissionOptions
    let usageDescriptionKeys: [String]
    let capability: PermissionCapability
  }

  public func metadata(on platform: PermissionPlatform, options: PermissionOptions = .none) throws
    -> Metadata
  {
    let native: NativeMetadata = try NativePermissions.call([
      "op": "metadata", "platform": platform.rawValue,
      "permission": descriptor,
      "options": options,
    ])
    return Metadata(
      defaultOptions: native.defaultOptions,
      usageDescriptionKeys: native.usageDescriptionKeys.map(
        UsageDescriptionKey.init(validatedValue:)),
      capability: native.capability)
  }

  /// Usage description keys required for this permission type and permission options.
  public func usageDescriptionKeys(for options: PermissionOptions) -> [UsageDescriptionKey] {
    (try? metadata(on: .macOS, options: options))?.usageDescriptionKeys ?? []
  }

  /// Default options for the macOS adapter.
  public var defaultOptions: PermissionOptions {
    defaultOptions(on: .macOS)
  }
  /// macOS capability metadata. Invalid descriptors do not advertise available operations.
  public var capability: PermissionCapability {
    (try? metadata(on: .macOS))?.capability
      ?? PermissionCapability(
        supportsStatusCheck: false, supportsRequest: false, systemSettingsURL: nil,
        requiresRelaunch: false)
  }

  package func defaultOptions(on platform: PermissionPlatform) -> PermissionOptions {
    (try? NativePermissions.call([
      "op": "defaultOptions", "platform": platform.rawValue, "permission": descriptor,
    ])) ?? .none
  }
}
