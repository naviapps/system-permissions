import Foundation

/// Polls permission status using only status-checking capability.
/// Rust validates the full descriptor list before polling. Invalid lists finish without
/// invoking the options or status providers.
/// Rust validates each result. A rejected result stops polling. The streams deliver
/// buffered valid samples before finishing. `throwingUpdates` surfaces the error.
public enum PermissionStatusObserver {
  /// A single status-check result, including initial and unchanged samples.
  public struct Update: Sendable, Equatable, Hashable {
    /// Permission type that was checked.
    public let type: PermissionType
    /// Result returned by the status check.
    public let result: PermissionOperationResult<PermissionStatus>

    /// Creates a status sample.
    public init(type: PermissionType, result: PermissionOperationResult<PermissionStatus>) {
      self.type = type
      self.result = result
    }
  }

  /// Builds a stream that samples status immediately and on every poll.
  ///
  /// Unchanged, unsupported and failed results are emitted. The buffer retains at most
  /// the number of unique requested types. A slow consumer can miss intermediate samples;
  /// stable results are emitted again on the next poll.
  /// When `options` is omitted, each type uses the default for the checker's platform.
  /// Polling intervals below 250 milliseconds are clamped to 250 milliseconds.
  /// Consumer cancellation stops subsequent checks and discards a pending check's result.
  public static func updates(
    for types: [PermissionType],
    using checker: any PermissionStatusChecking,
    pollingInterval: Duration = .seconds(2),
    options: (@Sendable (PermissionType) -> PermissionOptions)? = nil
  ) -> AsyncStream<Update> {
    guard let permissions = try? prepare(types) else {
      return AsyncStream { $0.finish() }
    }

    let (stream, continuation) = AsyncStream<Update>.makeStream(
      bufferingPolicy: .bufferingNewest(permissions.count))
    let task = Task {
      defer { continuation.finish() }
      try? await poll(
        permissions, using: checker, pollingInterval: pollingInterval, options: options
      ) { continuation.yield($0) }
    }
    continuation.onTermination = { _ in task.cancel() }
    return stream
  }

  /// Builds a sample stream that throws `PermissionContractError` when Rust rejects
  /// a descriptor or provider result. Buffered valid updates are delivered before an error.
  ///
  /// Sampling, buffering, default options and cancellation follow `updates`.
  public static func throwingUpdates(
    for types: [PermissionType],
    using checker: any PermissionStatusChecking,
    pollingInterval: Duration = .seconds(2),
    options: (@Sendable (PermissionType) -> PermissionOptions)? = nil
  ) -> AsyncThrowingStream<Update, any Error> {
    let permissions: [PermissionType]?
    do {
      permissions = try prepare(types)
    } catch {
      return AsyncThrowingStream { $0.finish(throwing: error) }
    }
    guard let permissions else {
      return AsyncThrowingStream { $0.finish() }
    }

    let (stream, continuation) = AsyncThrowingStream<Update, any Error>.makeStream(
      bufferingPolicy: .bufferingNewest(permissions.count))
    let task = Task {
      do {
        try await poll(
          permissions, using: checker, pollingInterval: pollingInterval, options: options
        ) { continuation.yield($0) }
        continuation.finish()
      } catch {
        continuation.finish(throwing: error)
      }
    }
    continuation.onTermination = { _ in task.cancel() }
    return stream
  }

  private static func prepare(_ types: [PermissionType]) throws -> [PermissionType]? {
    guard !types.isEmpty, !Task.isCancelled else { return nil }
    let permissions: [PermissionDescriptor] = try NativePermissions.call([
      "op": "validateDescriptors", "permissions": types.map(\.descriptor),
    ])
    return try permissions.map(PermissionType.init(validatedDescriptor:))
  }

  private static func poll(
    _ types: [PermissionType],
    using checker: any PermissionStatusChecking,
    pollingInterval: Duration,
    options: (@Sendable (PermissionType) -> PermissionOptions)?,
    emit: @Sendable (Update) -> Void
  ) async throws {
    let interval = max(.milliseconds(250), pollingInterval)

    while !Task.isCancelled {
      for type in types {
        guard !Task.isCancelled else { return }
        let result: PermissionOperationResult<PermissionStatus>
        if let options {
          let selectedOptions = options(type)
          guard !Task.isCancelled else { return }
          result = await checker.status(for: type, options: selectedOptions)
        } else {
          result = await checker.status(for: type)
        }
        guard !Task.isCancelled else { return }
        _ = try result.validated()
        emit(Update(type: type, result: result))
      }
      try? await Task.sleep(for: interval)
    }
  }
}
