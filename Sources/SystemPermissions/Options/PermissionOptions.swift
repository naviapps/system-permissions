/// Options that affect permission status checks, requests, and metadata lookup.
public enum PermissionOptions: Sendable, Hashable {
  /// Use the default behavior for the permission type.
  case none
  /// Options for notification authorization.
  case notifications(NotificationRequestOptions)
  /// Access level for Photos authorization.
  case photos(PhotoAccessLevel)

  /// Returns whether these options apply to the given permission type.
  ///
  /// ``none`` is valid for every permission and resolves to the permission's default behavior.
  public func applies(to type: PermissionType) -> Bool {
    (try? NativePermissions.call(
      [
        "op": "validateOptions", "permission": type.descriptor,
        "options": self,
      ], as: PermissionOptions.self)) != nil
  }
}

extension PermissionOptions: Codable {
  private enum CodingKeys: String, CodingKey, CaseIterable {
    case kind
    case notificationOptions
    case photoAccessLevel
  }

  private enum Kind: String, Codable {
    case none
    case notifications
    case photos
  }

  /// Decodes permission options from an explicit option kind and payload, rejecting invalid
  /// payload shapes.
  public init(from decoder: Decoder) throws {
    let container = try AnyPermissionCodingKey.strictContainer(
      in: decoder, keyedBy: CodingKeys.self,
      debugDescription: "Unknown permission options key.")
    let unexpected = "Unexpected payload key for permission options."

    switch try container.decode(Kind.self, forKey: .kind) {
    case .none:
      try container.rejectKeys(except: [.kind], debugDescription: unexpected)
      self = .none
    case .notifications:
      try container.rejectKeys(except: [.kind, .notificationOptions], debugDescription: unexpected)
      let options = try container.decode(
        UInt64.self,
        forKey: .notificationOptions
      )
      self = .notifications(NotificationRequestOptions(rawValue: options))
    case .photos:
      try container.rejectKeys(except: [.kind, .photoAccessLevel], debugDescription: unexpected)
      let accessLevel = try container.decode(PhotoAccessLevel.self, forKey: .photoAccessLevel)
      self = .photos(accessLevel)
    }
  }

  /// Encodes permission options with an explicit option kind and payload.
  public func encode(to encoder: Encoder) throws {
    var container = encoder.container(keyedBy: CodingKeys.self)

    switch self {
    case .none:
      try container.encode(Kind.none, forKey: .kind)
    case .notifications(let options):
      try container.encode(Kind.notifications, forKey: .kind)
      try container.encode(options.rawValue, forKey: .notificationOptions)
    case .photos(let level):
      try container.encode(Kind.photos, forKey: .kind)
      try container.encode(level, forKey: .photoAccessLevel)
    }
  }

}
