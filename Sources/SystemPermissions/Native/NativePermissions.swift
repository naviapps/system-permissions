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

    let result: AccessResult? = await waitForOperation { context in
      data.withUnsafeBytes { bytes in
        system_permissions_macos_access_result_async(
          bytes.bindMemory(to: UInt8.self).baseAddress, data.count, context,
          { @Sendable context in PendingOperation<AccessResult>.isCancelled(context) },
          { @Sendable context, result in
            guard let context else {
              system_permissions_access_result_free(result)
              return
            }
            PendingOperation<AccessResult>.resume(context, with: result.map(AccessResult.init))
          })
      }
    }
    return Task.isCancelled ? nil : result
  }

  // Transferred by the completion callback and consumed on the main actor.
  package final class RefreshBatch: @unchecked Sendable {
    private var owner: OpaquePointer?

    fileprivate init(_ owner: OpaquePointer) { self.owner = owner }

    deinit {
      if let owner {
        system_permissions_result_free(system_permissions_store_complete_refresh(owner, true))
      }
    }

    @MainActor
    package func complete() throws -> [PermissionState.ResultChange] {
      guard let owner else {
        throw Failure(code: "invalidResult", message: "Native refresh batch already completed.")
      }
      self.owner = nil
      return try decode(
        system_permissions_store_complete_refresh(owner, Task.isCancelled),
        as: [PermissionState.ResultChange].self)
    }
  }

  @MainActor
  fileprivate static func observeMacOSStore(_ store: OpaquePointer) async throws -> RefreshBatch? {
    let batch: RefreshBatch? = await waitForOperation { context in
      system_permissions_macos_store_refresh_all_async(
        store, context,
        { @Sendable context in PendingOperation<RefreshBatch>.isCancelled(context) },
        { @Sendable context, batch in
          guard let context else {
            system_permissions_result_free(system_permissions_store_complete_refresh(batch, true))
            return
          }
          PendingOperation<RefreshBatch>.resume(context, with: batch.map(RefreshBatch.init))
        })
    }
    if batch == nil, !Task.isCancelled {
      throw Failure(code: "invalidResult", message: "Missing native refresh batch.")
    }
    return batch
  }

  nonisolated(nonsending) private static func waitForOperation<Result: Sendable>(
    _ start: (UnsafeMutableRawPointer) -> Bool
  ) async -> Result? {
    let cancelled = OSAllocatedUnfairLock(initialState: false)
    return await withTaskCancellationHandler {
      await withCheckedContinuation { continuation in
        guard !Task.isCancelled else {
          continuation.resume(returning: nil)
          return
        }
        let pending = PendingOperation(cancelled: cancelled, continuation: continuation)
        let owner = Unmanaged.passRetained(pending)
        // Completion may be called inline or on a framework callback queue.
        if !start(owner.toOpaque()) {
          owner.release()
          continuation.resume(returning: nil)
        }
      }
    } onCancel: {
      cancelled.withLock { $0 = true }
    }
  }

  private final class PendingOperation<Result: Sendable> {
    let cancelled: OSAllocatedUnfairLock<Bool>
    let continuation: CheckedContinuation<Result?, Never>

    init(
      cancelled: OSAllocatedUnfairLock<Bool>,
      continuation: CheckedContinuation<Result?, Never>
    ) {
      self.cancelled = cancelled
      self.continuation = continuation
    }

    static func isCancelled(_ context: UnsafeMutableRawPointer?) -> Bool {
      guard let context else { return true }
      return Unmanaged<PendingOperation>.fromOpaque(context).takeUnretainedValue()
        .cancelled.withLock { $0 }
    }

    static func resume(_ context: UnsafeMutableRawPointer, with result: Result?) {
      Unmanaged<PendingOperation>.fromOpaque(context).takeRetainedValue()
        .continuation.resume(returning: result)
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

  @MainActor
  package func observeMacOS() async throws -> NativePermissions.RefreshBatch? {
    try await NativePermissions.observeMacOSStore(owner)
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
