/// An Info.plist usage description key, including host-defined keys for custom permissions.
public struct UsageDescriptionKey: RawRepresentable, Codable, Hashable, Sendable {
  /// The exact spelling of the key.
  public let rawValue: String

  /// Creates a key validated by the shared permission contract.
  public init?(rawValue: String) {
    guard let key = try? Self.validated([rawValue]).first else { return nil }
    self = key
  }

  init(validatedValue: String) {
    rawValue = validatedValue
  }

  static func validated(_ keys: [String]) throws -> [Self] {
    let values: [String] = try NativePermissions.call([
      "op": "validateUsageDescriptionKeys", "keys": keys,
    ])
    return values.map(Self.init(validatedValue:))
  }

  public init(from decoder: Decoder) throws {
    let container = try decoder.singleValueContainer()
    guard let key = Self(rawValue: try container.decode(String.self)) else {
      throw DecodingError.dataCorruptedError(
        in: container, debugDescription: "Invalid usage description key.")
    }
    self = key
  }

  public func encode(to encoder: Encoder) throws {
    var container = encoder.singleValueContainer()
    try container.encode(rawValue)
  }

  public static func == (lhs: Self, rhs: Self) -> Bool {
    lhs.rawValue.utf8.elementsEqual(rhs.rawValue.utf8)
  }

  public func hash(into hasher: inout Hasher) {
    for byte in rawValue.utf8 { hasher.combine(byte) }
  }
}
