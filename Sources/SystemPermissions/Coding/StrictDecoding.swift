struct AnyPermissionCodingKey: CodingKey {
  let stringValue: String
  let intValue: Int?

  init(stringValue: String) {
    self.stringValue = stringValue
    intValue = nil
  }

  init?(intValue: Int) {
    stringValue = String(intValue)
    self.intValue = intValue
  }

  static func strictContainer<Key: CodingKey & CaseIterable>(
    in decoder: Decoder, keyedBy type: Key.Type,
    debugDescription: String
  ) throws -> KeyedDecodingContainer<Key> {
    let container = try decoder.container(keyedBy: Self.self)
    let allowedKeyNames = Set(Key.allCases.map(\.stringValue))

    for key in container.allKeys where !allowedKeyNames.contains(key.stringValue) {
      throw DecodingError.dataCorruptedError(
        forKey: key,
        in: container,
        debugDescription: debugDescription
      )
    }
    return try decoder.container(keyedBy: type)
  }
}

extension KeyedDecodingContainer where Key: CaseIterable & Equatable {
  func rejectKeys(except allowed: [Key], debugDescription: String) throws {
    for key in Key.allCases where !allowed.contains(key) && contains(key) {
      throw DecodingError.dataCorruptedError(
        forKey: key, in: self, debugDescription: debugDescription)
    }
  }
}
