using System.Text.Json;

namespace NaviApps.SystemPermissions;

/// <summary>Host scheduling and effects. Implementations must never prompt from StatusAsync.</summary>
public interface IPermissionEnvironment
{
    PermissionPlatform Platform { get; }
    Task<PermissionOperationResult> StatusAsync(PermissionDescriptor permission, PermissionOptions options, CancellationToken cancellationToken);
    Task<PermissionOperationResult> RequestAsync(PermissionDescriptor permission, PermissionOptions options, CancellationToken cancellationToken);
    Task<PermissionSettingsResult> OpenSettingsAsync(PermissionDescriptor permission, PermissionOptions options, CancellationToken cancellationToken);
}

/// <summary>Read-only capability. A status check never requests access or opens Settings.</summary>
public interface IPermissionStatusChecking
{
    Task<PermissionOperationResult> StatusAsync(PermissionDescriptor permission, PermissionOptions? options = null, CancellationToken cancellationToken = default);
}

public interface IPermissionChecking : IPermissionStatusChecking
{
    new Task<PermissionOperationResult> StatusAsync(PermissionDescriptor permission, PermissionOptions? options = null, CancellationToken cancellationToken = default);
    Task<PermissionOperationResult> IPermissionStatusChecking.StatusAsync(PermissionDescriptor permission, PermissionOptions? options, CancellationToken cancellationToken)
        => StatusAsync(permission, options, cancellationToken);

    Task<PermissionOperationResult> RequestAsync(PermissionDescriptor permission, PermissionOptions? options = null, CancellationToken cancellationToken = default);
    Task<PermissionSettingsResult> OpenSettingsAsync(PermissionDescriptor permission, PermissionOptions? options = null, CancellationToken cancellationToken = default);
}

/// <summary>Rust validates values and metadata before any host effect is invoked.</summary>
public sealed class PermissionChecker(IPermissionEnvironment environment) : IPermissionChecking
{
    public Task<PermissionOperationResult> StatusAsync(PermissionDescriptor permission, PermissionOptions? options = null, CancellationToken cancellationToken = default)
        => Execute(permission, options, request: false, cancellationToken);
    public Task<PermissionOperationResult> RequestAsync(PermissionDescriptor permission, PermissionOptions? options = null, CancellationToken cancellationToken = default)
        => Execute(permission, options, request: true, cancellationToken);
    public async Task<PermissionSettingsResult> OpenSettingsAsync(PermissionDescriptor permission, PermissionOptions? options = null, CancellationToken cancellationToken = default)
    {
        cancellationToken.ThrowIfCancellationRequested();
        var admitted = Admit<SettingsAdmission>(new Command.Admit("admitSettings", permission, options));
        if (admitted is null) return PermissionSettingsResult.Failed(PermissionError.InvalidOptions);
        var admission = admitted.For(environment.Platform);
        cancellationToken.ThrowIfCancellationRequested();
        if (admission.Result is { } completed) return completed;
        if (admission.Capability?.SystemSettingsURL is null)
            throw new PermissionContractException("Missing Settings destination.", "invalidResult");
        var result = await environment.OpenSettingsAsync(admitted.Permission, options ?? PermissionOptions.None, cancellationToken)
            .WaitAsync(cancellationToken).ConfigureAwait(false);
        cancellationToken.ThrowIfCancellationRequested();
        return PermissionContract.Validate(result);
    }

    internal sealed record SettingsAdmission(PermissionCapability? Capability, PermissionSettingsResult? Result);

    internal sealed record AccessAdmission(PermissionOptions? Options, PermissionOperationResult? Result);

    internal sealed record PlatformAdmissions<T>(PermissionDescriptor Permission, T Macos, T Windows)
    {
        internal T For(PermissionPlatform platform) => platform switch
        {
            PermissionPlatform.MacOS => Macos,
            PermissionPlatform.Windows => Windows,
            _ => throw new JsonException("Invalid permission platform.")
        };
    }

    private static PlatformAdmissions<T>? Admit<T>(Command.Admit command)
    {
        try
        {
            return Native.Call(command, Native.Read<PlatformAdmissions<T>>);
        }
        catch (PermissionContractException error) when (error.Error == "invalidOptions")
        {
            return null;
        }
        catch (Exception error) when (error is PermissionContractException or JsonException)
        {
            // The combined request can fail before Rust reads the descriptor. Preserve descriptor error priority.
            _ = PermissionContract.Validate(command.Permission);
            if (error is JsonException) throw;
            return null;
        }
    }

    private async Task<PermissionOperationResult> Execute(PermissionDescriptor permission, PermissionOptions? options, bool request, CancellationToken cancellationToken)
    {
        cancellationToken.ThrowIfCancellationRequested();
        var admitted = Admit<AccessAdmission>(new Command.Admit("admitAccess", permission, options, request));
        if (admitted is null) return PermissionOperationResult.Failed(PermissionError.InvalidOptions);
        var admission = admitted.For(environment.Platform);
        cancellationToken.ThrowIfCancellationRequested();
        if (admission.Result is { } completed) return completed;
        var effectiveOptions = admission.Options ?? throw new PermissionContractException("Missing admitted options.", "invalidResult");
        var work = request
            ? environment.RequestAsync(admitted.Permission, effectiveOptions, cancellationToken)
            : environment.StatusAsync(admitted.Permission, effectiveOptions, cancellationToken);
        var result = await work.WaitAsync(cancellationToken).ConfigureAwait(false);
        cancellationToken.ThrowIfCancellationRequested();
        return PermissionContract.Validate(result);
    }
}
