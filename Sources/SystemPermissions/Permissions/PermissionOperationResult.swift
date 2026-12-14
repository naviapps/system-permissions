/// Generic result for permission-related operations.
public enum PermissionOperationResult<Value: Sendable>: Sendable {
  /// The operation is supported and returned a value.
  case supported(Value)
  /// The operation is not supported; capability metadata is provided for fallback UI.
  case unsupported(PermissionCapability)
  /// The operation failed.
  case failed(PermissionError)
}

extension PermissionOperationResult: Codable where Value: Codable {
  private enum CodingKeys: String, CodingKey, CaseIterable {
    case kind
    case value
    case capability
    case error
  }

  private enum Kind: String, Codable {
    case supported
    case unsupported
    case failed
  }

  /// Decodes a permission operation result from explicit case and payload keys, rejecting invalid
  /// payload shapes.
  public init(from decoder: Decoder) throws {
    let container = try AnyPermissionCodingKey.strictContainer(
      in: decoder, keyedBy: CodingKeys.self,
      debugDescription: "Unknown permission operation result key.")
    let unexpected = "Unexpected payload key for permission operation result."

    switch try container.decode(Kind.self, forKey: .kind) {
    case .supported:
      try container.rejectKeys(except: [.kind, .value], debugDescription: unexpected)
      self = .supported(try container.decode(Value.self, forKey: .value))
    case .unsupported:
      try container.rejectKeys(except: [.kind, .capability], debugDescription: unexpected)
      self = .unsupported(try container.decode(PermissionCapability.self, forKey: .capability))
    case .failed:
      try container.rejectKeys(except: [.kind, .error], debugDescription: unexpected)
      self = .failed(try container.decode(PermissionError.self, forKey: .error))
    }
  }

  /// Encodes a permission operation result with explicit case and payload keys.
  public func encode(to encoder: Encoder) throws {
    var container = encoder.container(keyedBy: CodingKeys.self)

    switch self {
    case .supported(let value):
      try container.encode(Kind.supported, forKey: .kind)
      try container.encode(value, forKey: .value)
    case .unsupported(let capability):
      try container.encode(Kind.unsupported, forKey: .kind)
      try container.encode(capability, forKey: .capability)
    case .failed(let error):
      try container.encode(Kind.failed, forKey: .kind)
      try container.encode(error, forKey: .error)
    }
  }

}

extension PermissionOperationResult: Equatable where Value: Equatable {}
extension PermissionOperationResult: Hashable where Value: Hashable {}

extension PermissionOperationResult where Value == PermissionStatus {
  func validated() throws -> Self {
    // Supported statuses and failures carry enum values. Only capabilities need validation.
    guard case .unsupported = self else { return self }
    return try NativePermissions.call([
      "op": "validateResult", "result": self,
    ])
  }

  /// Native validation protects consumers from malformed injected-provider results.
  package func validatedForState() -> Self {
    return (try? validated()) ?? .failed(.apiUnavailable)
  }
}
