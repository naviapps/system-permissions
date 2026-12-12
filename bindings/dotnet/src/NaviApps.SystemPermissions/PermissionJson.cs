using System.Text.Json.Serialization;

namespace NaviApps.SystemPermissions;

internal static class Command
{
    internal sealed record Simple(string Op);
    internal sealed record WithPermission(string Op, PermissionDescriptor Permission);
    internal sealed record WithOptions(string Op, PermissionDescriptor Permission, PermissionOptions Options);
    internal sealed record ForPlatform(string Op, PermissionDescriptor Permission, PermissionPlatform Platform, PermissionOptions Options);
    internal sealed record Admit(string Op, PermissionDescriptor Permission, PermissionOptions? Options, bool? Request = null);
    internal sealed record WithResult<T>(string Op, T Result);
    internal sealed record WithStatus(string Op, PermissionStatus Status);
    internal sealed record UsageDescriptionKeys(string Op, string[] Keys);
    internal sealed record Track(string Op, List<PermissionDescriptor> Permissions);
    internal sealed record RecordTransition(string Op, int Index, PermissionOperationResult Result);
    internal sealed record Apply(string Op, IReadOnlyList<PermissionUpdate> Updates, bool Cancelled);
    internal sealed record CompleteScoped(string Op, PermissionUpdate Update, bool Cancelled);
    internal sealed record AdmitScoped(string Op, PermissionDescriptor Permission, PermissionOptions Options, string Kind, bool Cancelled);
}

[JsonSourceGenerationOptions(GenerationMode = JsonSourceGenerationMode.Metadata)]
[JsonSerializable(typeof(Command.Simple))]
[JsonSerializable(typeof(Command.WithPermission))]
[JsonSerializable(typeof(Command.WithOptions))]
[JsonSerializable(typeof(Command.ForPlatform))]
[JsonSerializable(typeof(Command.Admit))]
[JsonSerializable(typeof(Command.WithResult<PermissionOperationResult>))]
[JsonSerializable(typeof(Command.WithResult<PermissionSettingsResult>))]
[JsonSerializable(typeof(Command.WithStatus))]
[JsonSerializable(typeof(Command.UsageDescriptionKeys))]
[JsonSerializable(typeof(Command.Track))]
[JsonSerializable(typeof(Command.RecordTransition))]
[JsonSerializable(typeof(Command.Apply))]
[JsonSerializable(typeof(Command.CompleteScoped))]
[JsonSerializable(typeof(Command.AdmitScoped))]
[JsonSerializable(typeof(PermissionDescriptor[]))]
[JsonSerializable(typeof(PermissionMetadata))]
[JsonSerializable(typeof(PermissionChecker.PlatformAdmissions<PermissionChecker.AccessAdmission>))]
[JsonSerializable(typeof(PermissionChecker.PlatformAdmissions<PermissionChecker.SettingsAdmission>))]
[JsonSerializable(typeof(PermissionSnapshot))]
[JsonSerializable(typeof(PermissionApplyOutcome))]
[JsonSerializable(typeof(PermissionStore.RefreshAdmission[]))]
[JsonSerializable(typeof(PermissionStore.ScopedAdmission))]
[JsonSerializable(typeof(PermissionStore.BeginReply))]
[JsonSerializable(typeof(Native.Failure))]
[JsonSerializable(typeof(Native.StatusResult))]
[JsonSerializable(typeof(bool))]
[JsonSerializable(typeof(int))]
internal sealed partial class PermissionJson : JsonSerializerContext;
