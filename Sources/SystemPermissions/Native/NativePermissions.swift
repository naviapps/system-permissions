import CSystemPermissions
import Foundation

/// Decodes owned C results. JSON is the shared Rust contract.
package enum NativePermissions {
  package typealias Failure = PermissionContractError

  static func requireABI(_ version: UInt32 = system_permissions_abi_version()) throws {
    guard version == SYSTEM_PERMISSIONS_ABI_VERSION else {
      throw Failure(
        code: "incompatibleAbi",
        message: "SystemPermissions requires native ABI \(SYSTEM_PERMISSIONS_ABI_VERSION).")
    }
  }

  fileprivate struct Request: Encodable {
    let fields: [String: any Encodable]

    func encode(to encoder: any Encoder) throws {
      var container = encoder.container(keyedBy: AnyPermissionCodingKey.self)
      for (key, value) in fields {
        try container.encode(value, forKey: AnyPermissionCodingKey(stringValue: key))
      }
    }

    func encode() throws -> Data { try JSONEncoder().encode(self) }
  }

  package static func call<T: Decodable>(
    _ request: [String: any Encodable], as _: T.Type = T.self
  ) throws -> T {
    try call(Request(fields: request).encode())
  }

  package static func decodeDescriptor(_ data: Data) throws -> PermissionDescriptor {
    try requireABI()
    return try data.withUnsafeBytes { bytes in
      try decode(
        system_permissions_decode_descriptor(
          bytes.bindMemory(to: UInt8.self).baseAddress, data.count),
        as: PermissionDescriptor.self)
    }
  }

  private static func call<T: Decodable>(_ data: Data) throws -> T {
    try requireABI()
    return try data.withUnsafeBytes { bytes in
      try decode(
        system_permissions_call(bytes.bindMemory(to: UInt8.self).baseAddress, data.count),
        as: T.self)
    }
  }

  package static func decode<T: Decodable>(_ owner: OpaquePointer?, as _: T.Type) throws -> T {
    guard let owner else {
      throw Failure(code: "unavailable", message: "Native result allocation failed.")
    }
    let view = system_permissions_result_view(owner)
    guard view.length <= 4 * 1024 * 1024, let bytes = view.data else {
      system_permissions_result_free(owner)
      throw Failure(code: "invalidResult", message: "Invalid native result view.")
    }
    // Tie the native allocation to the decoder's input storage.
    let data = Data(
      bytesNoCopy: UnsafeMutableRawPointer(mutating: bytes), count: view.length,
      deallocator: .custom { _, _ in system_permissions_result_free(owner) })
    let decoder = JSONDecoder()
    guard view.status == 0 else {
      throw try decoder.decode(Failure.self, from: data)
    }
    return try decoder.decode(T.self, from: data)
  }
}

/// Rust-owned generations and commits. The adapter owns scheduling and UI projection only.
package final class PermissionState {
  private let owner: OpaquePointer

  private init() throws {
    try NativePermissions.requireABI()
    guard let owner = system_permissions_store_new() else {
      throw NativePermissions.Failure(
        code: "unavailable", message: "Native permission store allocation failed.")
    }
    self.owner = owner
  }

  deinit { system_permissions_store_free(owner) }

  package struct Entry: Decodable {
    package let permission: PermissionDescriptor
    package let result: PermissionOperationResult<PermissionStatus>
  }
  package struct Snapshot: Decodable { package let values: [Entry] }
  package struct ResultChange: Decodable {
    package let index: Int
    package let result: PermissionOperationResult<PermissionStatus>
  }
  package struct RefreshAdmission: Decodable {
    package let permission: PermissionDescriptor
    package let token: UInt64
  }
  package struct ScopedAdmission: Decodable {
    package enum Kind: String, Decodable {
      case untracked, invalidOptions, isolated, suppressed, stored
    }
    package let kind: Kind
    package let token: UInt64?
  }
  package enum OperationKind: String {
    case refresh
    case request
  }
  private struct Update: Encodable {
    let permission: PermissionDescriptor
    let token: UInt64
    let result: PermissionOperationResult<PermissionStatus>
  }

  package static func tracking(_ types: [PermissionType]) throws
    -> (state: PermissionState, snapshot: Snapshot)
  {
    let state = try PermissionState()
    let snapshot: Snapshot = try state.call([
      "op": "track", "permissions": types.map(\.descriptor),
    ])
    return (state, snapshot)
  }

  static func trackingObservations(_ types: [PermissionType]) throws
    -> (state: PermissionState, types: [PermissionType])
  {
    let state = try PermissionState()
    let permissions: [PermissionDescriptor] = try state.call([
      "op": "trackObservations", "permissions": types.map(\.descriptor),
    ])
    return (state, try permissions.map { try PermissionType(validatedDescriptor: $0) })
  }

  package func admitScoped(
    _ type: PermissionType, options: PermissionOptions, kind: OperationKind, cancelled: Bool
  ) throws -> ScopedAdmission {
    try call([
      "op": "admitScoped", "permission": type.descriptor,
      "options": options, "kind": kind.rawValue, "cancelled": cancelled,
    ])
  }

  package func admitAllRefreshes() throws -> [RefreshAdmission] {
    try call(["op": "admitAllRefreshes"])
  }

  @discardableResult
  package func finish(_ tokens: [UInt64]) throws -> Int {
    guard !tokens.isEmpty else { return 0 }
    return try tokens.withUnsafeBufferPointer { buffer in
      try NativePermissions.decode(
        system_permissions_store_finish_many(owner, buffer.baseAddress, buffer.count), as: Int.self)
    }
  }

  package func applyChanges(
    _ updates: [(PermissionType, UInt64, PermissionOperationResult<PermissionStatus>)]
  ) throws -> [ResultChange] {
    let values = updates.map { type, token, result in
      Update(permission: type.descriptor, token: token, result: result)
    }
    return try call(["op": "applyChanges", "updates": values, "cancelled": false])
  }

  func recordTransition(
    at index: Int, result: PermissionOperationResult<PermissionStatus>
  ) throws -> PermissionOperationResult<PermissionStatus>? {
    try call([
      "op": "recordTransition", "index": index, "result": result,
    ])
  }

  private func call<T: Decodable>(
    _ request: [String: any Encodable], as _: T.Type = T.self
  ) throws -> T {
    let data = try NativePermissions.Request(fields: request).encode()
    return try data.withUnsafeBytes { bytes in
      try NativePermissions.decode(
        system_permissions_store_call(
          owner, bytes.bindMemory(to: UInt8.self).baseAddress, data.count), as: T.self)
    }
  }
}
