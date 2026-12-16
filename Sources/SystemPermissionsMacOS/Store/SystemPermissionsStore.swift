import Combine
import SystemPermissions

/// Observable macOS projection of a Rust-owned permission state store.
/// Hosts select tracked permissions and decide when requests may prompt.
@MainActor
public final class SystemPermissionsStore: ObservableObject {
  public let trackedTypes: [PermissionType]
  private let permissionChecker: any PermissionChecking
  private let nativeAccess: NativePermissions.Access?
  private let state: PermissionState
  private var results: [PermissionType: PermissionOperationResult<PermissionStatus>] = [:]

  /// Rejects invalid descriptors and conflicting metadata without starting OS operations.
  public init(
    trackedTypes: [PermissionType] = PermissionType.builtIn,
    permissionChecker: any PermissionChecking = PermissionChecker()
  ) throws {
    self.permissionChecker = permissionChecker
    self.nativeAccess = (permissionChecker as? PermissionChecker)?.nativeAccess
    let (state, snapshot) = try PermissionState.tracking(trackedTypes)
    self.state = state
    let initial = try Self.project(snapshot)
    self.trackedTypes = initial.map(\.0)
    results = Dictionary(uniqueKeysWithValues: initial)
  }

  /// The last stored status for the permission's default scope (read/write for Photos).
  public func status(for type: PermissionType) -> PermissionOperationResult<PermissionStatus>? {
    results[type]
  }

  public func allowsAccess(_ type: PermissionType) -> Bool? {
    guard case .supported(let value) = status(for: type) else { return nil }
    return value.allowsAccess
  }

  /// Batches status publication atomically. Cancellation keeps the previous view state.
  /// Permissions with a pending request for their stored scope are left unchanged by the batch.
  @discardableResult
  public func refreshAll() async throws -> [PermissionType: PermissionOperationResult<
    PermissionStatus
  >] {
    guard !Task.isCancelled else { return results }
    let admissions = try state.admitAllRefreshes()
    let tokens = admissions.map(\.token)
    guard admissions.allSatisfy({ trackedTypes.indices.contains($0.index) }) else {
      _ = try state.complete(tokens, observations: nil)
      throw PermissionContractError(code: "invalidResult", message: "Invalid tracked result index.")
    }
    if let nativeAccess {
      let observations = await collectRefreshes(admissions) { type in
        await nativeAccess(type, nil, false)
      }
      try publish(
        state.completeAccess(tokens, observations: Task.isCancelled ? nil : observations))
    } else {
      let observations = await collectRefreshes(admissions) { [permissionChecker] type in
        await permissionChecker.status(for: type)
      }
      try publish(state.complete(tokens, observations: Task.isCancelled ? nil : observations))
    }
    return results
  }

  private func collectRefreshes<Observation: Sendable>(
    _ admissions: [PermissionState.RefreshAdmission],
    observe: @escaping @Sendable (PermissionType) async -> Observation?
  ) async -> [Observation?] {
    await withTaskGroup(of: (Int, Observation?).self) { group in
      for (position, admission) in admissions.enumerated() {
        let type = trackedTypes[admission.index]
        let added = group.addTaskUnlessCancelled {
          return (position, Task.isCancelled ? nil : await observe(type))
        }
        if !added { break }
      }
      var observations = [Observation?](repeating: nil, count: admissions.count)
      for await (position, result) in group {
        observations[position] = result
      }
      return observations
    }
  }

  /// While a request for the stored scope is pending, returns the current value without checking.
  @discardableResult
  public func refresh(_ type: PermissionType) async throws -> PermissionOperationResult<
    PermissionStatus
  >? {
    try await run(type, options: nil, kind: .refresh)
  }

  /// An add-only Photos check returns its own observation without updating read/write status.
  @discardableResult
  public func refresh(_ type: PermissionType, options: PermissionOptions) async throws
    -> PermissionOperationResult<PermissionStatus>?
  {
    try await run(type, options: options, kind: .refresh)
  }

  /// An add-only Photos request returns its own result without updating read/write status.
  /// A cancelled add-only request returns unknown for that scope. Cancellation cannot dismiss
  /// a displayed OS prompt or reverse a granted permission.
  @discardableResult
  public func requestAccess(for type: PermissionType, options: PermissionOptions? = nil)
    async throws
    -> PermissionOperationResult<PermissionStatus>?
  {
    try await run(type, options: options, kind: .request)
  }

  private func run(
    _ type: PermissionType, options: PermissionOptions?, kind: PermissionState.OperationKind
  ) async throws -> PermissionOperationResult<PermissionStatus>? {
    let cancelled = Task.isCancelled
    if cancelled, status(for: type) == nil { return nil }
    let admission = try state.admitScoped(
      type, options: options, platform: permissionChecker.platform, kind: kind, cancelled: cancelled
    )
    let token: UInt64?
    switch admission.kind {
    case .untracked:
      return nil
    case .invalidOptions:
      return Task.isCancelled ? status(for: type) : .failed(.invalidOptions)
    case .suppressed:
      return status(for: type)
    case .isolated:
      token = nil
    case .stored:
      guard let storedToken = admission.token else {
        throw PermissionContractError(code: "invalidResult", message: "Missing admission token.")
      }
      token = storedToken
    }
    guard let options = options ?? admission.options else {
      if let token { _ = try state.complete([token], observations: nil) }
      throw PermissionContractError(code: "invalidResult", message: "Missing admission options.")
    }
    if let nativeAccess {
      let result = await nativeAccess(type, options, kind == .request)
      if let token {
        try publish(
          state.completeAccess([token], observations: Task.isCancelled ? nil : [result]))
        return status(for: type)
      }
      guard !Task.isCancelled else { return .supported(.unknown) }
      return result?.projected() ?? .failed(.apiUnavailable)
    }

    let result: PermissionOperationResult<PermissionStatus>?
    if Task.isCancelled {
      result = nil
    } else {
      switch kind {
      case .refresh:
        result = await permissionChecker.status(for: type, options: options)
      case .request:
        result = await permissionChecker.requestAccess(for: type, options: options)
      }
    }
    if let token {
      try publish(state.complete([token], observations: Task.isCancelled ? nil : [result]))
      return status(for: type)
    }
    guard !Task.isCancelled, let result else { return .supported(.unknown) }
    return result.validatedForState()
  }

  private func publish(_ changes: [PermissionState.ResultChange]) throws {
    guard !changes.isEmpty else { return }
    guard changes.allSatisfy({ trackedTypes.indices.contains($0.index) }) else {
      throw PermissionContractError(code: "invalidResult", message: "Invalid tracked result index.")
    }
    objectWillChange.send()
    for change in changes { results[trackedTypes[change.index]] = change.result }
  }

  private static func project(_ snapshot: PermissionState.Snapshot) throws
    -> [(PermissionType, PermissionOperationResult<PermissionStatus>)]
  {
    try snapshot.values.map {
      (try PermissionType(validatedDescriptor: $0.permission), $0.result)
    }
  }
}
