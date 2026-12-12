namespace NaviApps.SystemPermissions;

/// <summary>Shared Rust metadata and validation. Calling these methods never requests OS access.</summary>
public static class PermissionContract
{
    /// <summary>Decodes and validates one portable descriptor from its original UTF-8 JSON bytes.
    /// Rust rejects malformed objects, including duplicate fields.</summary>
    public static PermissionDescriptor DecodeDescriptorJson(ReadOnlySpan<byte> utf8Json) =>
        Native.DecodeDescriptor(utf8Json);

    public static PermissionDescriptor Validate(PermissionDescriptor permission)
    {
        return Native.Call(new Command.WithPermission("validateDescriptor", permission), Native.Read<PermissionDescriptor>);
    }
    public static PermissionOptions Validate(PermissionDescriptor permission, PermissionOptions options)
    {
        return Native.Call(new Command.WithOptions("validateOptions", permission, options), Native.Read<PermissionOptions>);
    }
    public static PermissionOperationResult Validate(PermissionOperationResult result)
    {
        return Native.Call(new Command.WithResult<PermissionOperationResult>("validateResult", result), Native.Read<PermissionOperationResult>);
    }
    public static PermissionSettingsResult Validate(PermissionSettingsResult result)
        => Native.Call(new Command.WithResult<PermissionSettingsResult>("validateSettingsResult", result), Native.Read<PermissionSettingsResult>);
    /// <summary>Validates a usage description key and preserves its exact spelling.</summary>
    public static string ValidateUsageDescriptionKey(string key)
    {
        ArgumentNullException.ThrowIfNull(key);
        return Native.Call(new Command.UsageDescriptionKeys("validateUsageDescriptionKeys", [key]), Native.Read<string[]>)[0];
    }
    public static PermissionMetadata Metadata(PermissionDescriptor permission, PermissionPlatform platform, PermissionOptions? options = null)
        => Native.Call(new Command.ForPlatform("metadata", permission, platform, options ?? PermissionOptions.None), Native.Read<PermissionMetadata>);
    public static IReadOnlyList<PermissionDescriptor> BuiltIns
        => Native.Call(new Command.Simple("builtIns"), Native.Read<PermissionDescriptor[]>);
    public static bool AllowsAccess(PermissionStatus status)
        => Native.Call(new Command.WithStatus("allowsAccess", status), Native.Read<bool>);
    public static bool AllowsAccess(PermissionOperationResult result)
        => Native.Call(new Command.WithResult<PermissionOperationResult>("resultAllowsAccess", result), Native.Read<bool>);
}
