using System.Text.Json.Serialization;

namespace NaviApps.SystemPermissions;

/// <summary>Owned Rust state. This adapter serializes native calls; Rust owns identity,
/// tracking, tokens, stale-result rejection, batch validation and access semantics.</summary>
public sealed class PermissionStore : IDisposable
{
    private static readonly Lazy<int> BatchLimit = new(
        () =>
        {
            int limit = Native.Call(new Command.Simple("storeBatchLimit"), Native.Read<int>);
            if (limit < 1) throw new PermissionContractException("Invalid native permission batch limit.", "invalidResult");
            return limit;
        }, LazyThreadSafetyMode.PublicationOnly);

    private readonly object gate = new();
    private readonly StoreHandle handle = new();
    private bool disposed;
    internal sealed record RefreshAdmission(PermissionDescriptor Permission, ulong Token);
    internal sealed record ScopedAdmission(AdmissionKind Kind, ulong? Token, PermissionDescriptor? Permission);
    [JsonUnmappedMemberHandling(JsonUnmappedMemberHandling.Skip)]
    internal readonly record struct BeginReply([property: JsonRequired] ulong? Token);

    internal enum AdmissionKind { Untracked, InvalidOptions, Isolated, Suppressed, Stored }

    private TResult Call<TCommand, TResult>(TCommand command, Native.ReadResponse<TResult> read, bool applySnapshot = false)
    {
        ObjectDisposedException.ThrowIf(disposed, this);
        return Native.Call(handle, command, read, applySnapshot);
    }

    // Consume host input before taking the store lock. Keeping the first excess
    // entry lets Rust apply its normal wire checks and reject the count.
    internal static List<T> CaptureBatch<T>(IEnumerable<T> values)
    {
        ArgumentNullException.ThrowIfNull(values);
        using var iterator = values.GetEnumerator();
        var batch = new List<T>();
        if (!iterator.MoveNext()) return batch;

        int limit = BatchLimit.Value;
        do { batch.Add(iterator.Current); }
        while (batch.Count <= limit && iterator.MoveNext());
        return batch;
    }

    public PermissionSnapshot Track(IEnumerable<PermissionDescriptor> permissions)
    {
        var batch = CaptureBatch(permissions);
        lock (gate) return Call(new Command.Track("track", batch), Native.Read<PermissionSnapshot>);
    }

    internal PermissionDescriptor[] TrackObservations(List<PermissionDescriptor> permissions)
    {
        lock (gate) return Call(new Command.Track("trackObservations", permissions), Native.Read<PermissionDescriptor[]>);
    }

    internal PermissionOperationResult? RecordTransition(int index, PermissionOperationResult result)
    {
        lock (gate) return Call(new Command.RecordTransition("recordTransition", index, result), Native.ReadOptional<PermissionOperationResult>);
    }

    public PermissionOperationResult? Get(PermissionDescriptor permission)
    {
        lock (gate) return ReadStatus(permission);
    }
    public ulong? Begin(PermissionDescriptor permission)
    {
        lock (gate) return Call(new Command.WithPermission("begin", permission), Native.Read<BeginReply>).Token;
    }
    public PermissionApplyOutcome Apply(IEnumerable<PermissionUpdate> updates, bool cancelled = false)
    {
        var values = CaptureBatch(updates);
        lock (gate) return Call(new Command.Apply("apply", values, cancelled), Native.Read<PermissionApplyOutcome>);
    }
    public PermissionSnapshot Snapshot
    {
        get { lock (gate) return ReadSnapshot(); }
    }

    /// <summary>Checks only. A pending request for this scope returns stored status without invoking the checker.</summary>
    public Task<PermissionOperationResult> RefreshAsync(IPermissionStatusChecking checker, PermissionDescriptor permission,
        PermissionOptions? options = null, CancellationToken cancellationToken = default)
        => RunAsync(checker.StatusAsync, permission, options, "refresh", cancellationToken);

    /// <summary>Checks only, using the status capability of an interactive checker.</summary>
    public Task<PermissionOperationResult> RefreshAsync(IPermissionChecking checker, PermissionDescriptor permission,
        PermissionOptions? options = null, CancellationToken cancellationToken = default)
        => RefreshAsync((IPermissionStatusChecking)checker, permission, options, cancellationToken);

    /// <summary>Checks currently tracked permissions and commits their results together.
    /// Pending requests are skipped. Cancellation before commit leaves stored results unchanged.</summary>
    public async Task<PermissionSnapshot> RefreshAllAsync(IPermissionStatusChecking checker, CancellationToken cancellationToken = default)
    {
        cancellationToken.ThrowIfCancellationRequested();
        RefreshAdmission[] admissions;
        lock (gate) admissions = Call(new Command.Simple("admitAllRefreshes"), Native.Read<RefreshAdmission[]>);
        try
        {
            var updates = await Task.WhenAll(admissions.Select(async admission =>
            {
                cancellationToken.ThrowIfCancellationRequested();
                var result = await checker.StatusAsync(admission.Permission, cancellationToken: cancellationToken)
                    .WaitAsync(cancellationToken).ConfigureAwait(false);
                return new PermissionUpdate(admission.Permission, admission.Token, result);
            })).ConfigureAwait(false);

            lock (gate)
            {
                bool cancelled = cancellationToken.IsCancellationRequested;
                var snapshot = Call(new Command.Apply("apply", updates, cancelled),
                    Native.ReadOptional<PermissionSnapshot>, applySnapshot: true);
                if (cancelled) cancellationToken.ThrowIfCancellationRequested();
                return snapshot ?? throw new PermissionContractException("Missing native snapshot.", "invalidResult");
            }
        }
        finally
        {
            lock (gate) Finish(admissions.Select(admission => admission.Token).ToArray());
        }
    }

    /// <summary>Explicit user request. New requests supersede older work; pending requests suppress refresh admission.</summary>
    public Task<PermissionOperationResult> RequestAsync(IPermissionChecking checker, PermissionDescriptor permission,
        PermissionOptions? options = null, CancellationToken cancellationToken = default)
        => RunAsync(checker.RequestAsync, permission, options, "request", cancellationToken);

    private async Task<PermissionOperationResult> RunAsync(
        Func<PermissionDescriptor, PermissionOptions?, CancellationToken, Task<PermissionOperationResult>> check,
        PermissionDescriptor permission, PermissionOptions? options, string kind, CancellationToken cancellationToken)
    {
        bool custom = permission is { Custom: not null };
        ScopedAdmission admission;
        lock (gate)
        {
            cancellationToken.ThrowIfCancellationRequested();
            admission = Call(new Command.AdmitScoped(
                custom ? "admitScopedPermission" : "admitScoped",
                permission, options ?? PermissionOptions.None, kind, Cancelled: false),
                Native.Read<ScopedAdmission>);
            switch (admission.Kind)
            {
                case AdmissionKind.Untracked:
                    throw new InvalidOperationException("Permission is not tracked by this store.");
                case AdmissionKind.InvalidOptions:
                    return PermissionOperationResult.Failed(PermissionError.InvalidOptions);
                case AdmissionKind.Suppressed:
                    cancellationToken.ThrowIfCancellationRequested();
                    return ReadStatus(permission) ?? PermissionOperationResult.Supported(PermissionStatus.Unknown);
            }
        }

        Task<PermissionOperationResult> CheckAsync()
        {
            cancellationToken.ThrowIfCancellationRequested();
            var canonical = custom
                ? admission.Permission ?? throw new PermissionContractException("Missing admitted permission.", "invalidResult")
                : permission;
            return check(canonical, options, cancellationToken).WaitAsync(cancellationToken);
        }

        if (admission.Kind == AdmissionKind.Isolated)
        {
            var scopedResult = await CheckAsync().ConfigureAwait(false);
            cancellationToken.ThrowIfCancellationRequested();
            return PermissionContract.Validate(scopedResult);
        }

        ulong token = admission.Token ?? throw new PermissionContractException("Missing admission token.", "invalidResult");
        bool completed = false;
        try
        {
            var result = await CheckAsync().ConfigureAwait(false);
            lock (gate)
            {
                bool cancelled = cancellationToken.IsCancellationRequested;
                var stored = Call(new Command.CompleteScoped("completeScoped", new PermissionUpdate(permission, token, result), cancelled),
                    Native.ReadOptional<PermissionOperationResult>);
                completed = true;
                if (cancelled) cancellationToken.ThrowIfCancellationRequested();
                return stored ?? PermissionOperationResult.Supported(PermissionStatus.Unknown);
            }
        }
        finally
        {
            if (!completed)
                lock (gate) Finish([token]);
        }
    }

    private PermissionSnapshot ReadSnapshot() => Call(new Command.Simple("snapshot"), Native.Read<PermissionSnapshot>);

    private PermissionOperationResult? ReadStatus(PermissionDescriptor permission) =>
        Call(new Command.WithPermission("get", permission), Native.ReadOptional<PermissionOperationResult>);

    private void Finish(ReadOnlySpan<ulong> tokens)
    {
        // Disposal already destroys all work.
        if (!disposed && !tokens.IsEmpty) Native.Finish(handle, tokens);
    }

    public void Dispose()
    {
        lock (gate)
        {
            if (disposed) return;
            disposed = true;
            handle.Dispose();
        }
    }
}
