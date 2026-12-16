import CSystemPermissions
import Foundation
import os

/// Bridges Rust-owned access observations and decodes projected C results.
package enum NativePermissions {
  package typealias Failure = PermissionContractError

  package typealias Access =
    @Sendable (PermissionType, PermissionOptions?, Bool) async -> AccessResult?

  // The native owner is immutable and Rust only borrows it for projection or completion.
  package final class AccessResult: @unchecked Sendable {
    fileprivate let owner: OpaquePointer

    fileprivate init(_ owner: OpaquePointer) { self.owner = owner }

    deinit { system_permissions_access_result_free(owner) }

    package func projected() -> PermissionOperationResult<PermissionStatus> {
      let result: PermissionOperationResult<PermissionStatus>? = try? NativePermissions.decode(
        system_permissions_access_result_json(owner),
        as: PermissionOperationResult<PermissionStatus>.self)
      return result ?? .failed(.apiUnavailable)
    }
  }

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

  package static func macosAccessAsync(
    _ type: PermissionType, options: PermissionOptions?, request: Bool
  ) async -> AccessResult? {
    guard !Task.isCancelled else { return nil }
    let data: Data
    do {
      try requireABI()
      var fields: [String: any Encodable] = ["permission": type.descriptor, "request": request]
      if let options { fields["options"] = options }
      data = try Request(fields: fields).encode()
    } catch {
      return nil
    }

    let cancelled = OSAllocatedUnfairLock(initialState: false)
    let result: AccessResult? = await withTaskCancellationHandler {
      await withCheckedContinuation { continuation in
        guard !Task.isCancelled else {
          continuation.resume(returning: nil)
          return
        }
        let pending = PendingAccess(cancelled: cancelled, continuation: continuation)
        let owner = Unmanaged.passRetained(pending)
        // Completion may be called inline or on the system framework's callback queue.
        let started = data.withUnsafeBytes { bytes in
          system_permissions_macos_access_result_async(
            bytes.bindMemory(to: UInt8.self).baseAddress, data.count, owner.toOpaque(),
            { context in
              guard let context else { return true }
              return Unmanaged<PendingAccess>.fromOpaque(context).takeUnretainedValue()
                .cancelled.withLock { $0 }
            },
            { context, result in
              guard let context else {
                system_permissions_access_result_free(result)
                return
              }
              let pending = Unmanaged<PendingAccess>.fromOpaque(context).takeRetainedValue()
              pending.continuation.resume(returning: result.map(AccessResult.init))
            })
        }
        if !started {
          owner.release()
          continuation.resume(returning: nil)
        }
      }
    } onCancel: {
      cancelled.withLock { $0 = true }
    }
    return Task.isCancelled ? nil : result
  }

  private final class PendingAccess {
    let cancelled: OSAllocatedUnfairLock<Bool>
    let continuation: CheckedContinuation<AccessResult?, Never>

    init(
      cancelled: OSAllocatedUnfairLock<Bool>,
      continuation: CheckedContinuation<AccessResult?, Never>
    ) {
      self.cancelled = cancelled
      self.continuation = continuation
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
    package let index: Int
    package let token: UInt64
  }
  package struct ScopedAdmission: Decodable {
    package enum Kind: String, Decodable {
      case untracked, invalidOptions, isolated, suppressed, stored
    }
    package let kind: Kind
    package let token: UInt64?
    package let options: PermissionOptions?
  }
  package enum OperationKind: String {
    case refresh
    case request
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

  package func admitScoped(
    _ type: PermissionType, options: PermissionOptions?,
    platform: @autoclosure () -> PermissionPlatform,
    kind: OperationKind, cancelled: Bool
  ) throws -> ScopedAdmission {
    var request: [String: any Encodable] = [
      "permission": type.descriptor, "kind": kind.rawValue, "cancelled": cancelled,
    ]
    if let options {
      request["op"] = "admitScoped"
      request["options"] = options
    } else {
      request["op"] = "admitScopedDefault"
      request["platform"] = platform().rawValue
    }
    return try call(request)
  }

  package func admitAllRefreshes() throws -> [RefreshAdmission] {
    try call(["op": "admitAllRefreshes"])
  }

  package func complete(
    _ tokens: [UInt64], observations: [PermissionOperationResult<PermissionStatus>?]?
  ) throws -> [ResultChange] {
    let data: Data
    do {
      data = try observations.map { try JSONEncoder().encode($0) } ?? Data()
    } catch {
      _ = try complete(tokens, data: Data())
      throw error
    }
    return try complete(tokens, data: data)
  }

  package func completeAccess(
    _ tokens: [UInt64], observations: [NativePermissions.AccessResult?]?
  ) throws -> [ResultChange] {
    if let observations, observations.count != tokens.count {
      _ = try complete(tokens, data: Data())
      throw NativePermissions.Failure(code: "invalidResult", message: "Invalid observation count.")
    }
    let owners = observations?.map { $0?.owner } ?? []
    return try withExtendedLifetime(observations) {
      try owners.withUnsafeBufferPointer { results in
        try tokens.withUnsafeBufferPointer { claims in
          try NativePermissions.decode(
            system_permissions_store_complete_access(
              owner, claims.baseAddress, claims.count,
              observations == nil ? nil : results.baseAddress),
            as: [ResultChange].self)
        }
      }
    }
  }

  private func complete(_ tokens: [UInt64], data: Data) throws -> [ResultChange] {
    try tokens.withUnsafeBufferPointer { claims in
      try data.withUnsafeBytes { bytes in
        try NativePermissions.decode(
          system_permissions_store_complete(
            owner, claims.baseAddress, claims.count, bytes.bindMemory(to: UInt8.self).baseAddress,
            bytes.count), as: [ResultChange].self)
      }
    }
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
