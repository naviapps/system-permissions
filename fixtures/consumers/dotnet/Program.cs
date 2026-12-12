using System;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using NaviApps.SystemPermissions;
#if WINDOWS_ADAPTER
using NaviApps.SystemPermissions.Windows;
#endif

AppContext.SetSwitch("System.Text.Json.JsonSerializer.IsReflectionEnabledByDefault", false);
if (JsonSerializer.IsReflectionEnabledByDefault)
    throw new Exception("The package fixture requires reflection-based JSON serialization to be disabled.");

var camera = PermissionContract.DecodeDescriptorJson("{\"id\":\"camera\"}"u8);
if (camera != PermissionDescriptor.Camera ||
    !PermissionContract.Metadata(camera, PermissionPlatform.Windows).Capability.SupportsStatusCheck)
    throw new Exception("The packaged native contract did not load.");
using var store = new PermissionStore();
var photos = PermissionDescriptor.Photos;
var metadata = new CustomPermission(new PermissionCapability(true, true, null, false),
    ["HostKey", "OtherKey", "HostKey"]);
var custom = new PermissionDescriptor("com.example.fixture", Custom: metadata);
var statusProvider = new FixtureStatus(custom with
{
    Custom = metadata with { UsageDescriptionKeys = ["HostKey", "OtherKey"] }
});
var unavailable = PermissionOperationResult.Failed(PermissionError.ApiUnavailable);
store.Track([photos, custom]);
if (await store.RefreshAsync(statusProvider, photos) != unavailable || store.Get(photos) != unavailable)
    throw new Exception("The packaged native store did not retain the read/write failure.");
var addOnly = await store.RefreshAsync(statusProvider, photos, PermissionOptions.Photos(PhotoAccessLevel.AddOnly));
if (addOnly != PermissionOperationResult.Supported(PermissionStatus.Granted) || store.Get(photos) != unavailable)
    throw new Exception("The add-only grant must leave the stored read/write result unchanged.");
var customStatus = await store.RefreshAsync(statusProvider, custom);
if (customStatus != PermissionOperationResult.Supported(PermissionStatus.Granted) || store.Get(custom) != customStatus)
    throw new Exception("The custom status must use the canonical tracked descriptor.");
#if WINDOWS_ADAPTER
var environment = new WindowsPermissionEnvironment(new NeverDispatch());
var checker = new PermissionChecker(environment);
var request = await checker.RequestAsync(camera);
if (request.Kind != "unsupported" || request.Capability is not { SupportsRequest: false, SystemSettingsURL: "ms-settings:privacy-webcam" })
    throw new Exception("The packaged Windows checker did not report unsupported consent and retain Settings guidance.");
var settings = await checker.OpenSettingsAsync(PermissionDescriptor.Accessibility);
if (settings.Kind != "unsupported")
    throw new Exception("The packaged Windows checker did not apply Settings admission.");
if (OperatingSystem.IsWindows())
{
    var status = await environment.StatusAsync(camera, PermissionOptions.None, default);
    if (status != PermissionOperationResult.Failed(PermissionError.ApiUnavailable))
        throw new Exception("The unpackaged Windows adapter did not report unavailable status.");
    var directRequest = await environment.RequestAsync(camera, PermissionOptions.None, default);
    if (directRequest != request)
        throw new Exception("The native Windows adapter changed the unsupported request result.");
}
Console.WriteLine("Clean NuGet consumer loaded the packaged native code and Windows adapter.");
#else
Console.WriteLine("Clean NuGet consumer loaded the packaged native code.");
#endif

sealed class FixtureStatus(PermissionDescriptor canonicalCustom) : IPermissionStatusChecking
{
    public Task<PermissionOperationResult> StatusAsync(PermissionDescriptor permission, PermissionOptions? options = null,
        CancellationToken cancellationToken = default)
    {
        if (permission == canonicalCustom)
            return Task.FromResult(PermissionOperationResult.Supported(PermissionStatus.Granted));
        if (permission != PermissionDescriptor.Photos)
            throw new Exception("Unexpected descriptor from packaged admission.");
        return Task.FromResult(options switch
        {
            null => PermissionOperationResult.Failed(PermissionError.ApiUnavailable),
            { Kind: "photos", PhotoAccessLevel: PhotoAccessLevel.AddOnly } => PermissionOperationResult.Supported(PermissionStatus.Granted),
            _ => throw new Exception("Unexpected photo access scope.")
        });
    }
}

#if WINDOWS_ADAPTER
sealed class NeverDispatch : IWindowsPermissionDispatcher
{
    public Task<T> InvokeAsync<T>(Func<T> action, CancellationToken token) =>
        throw new Exception("The package fixture must not dispatch native effects.");
}
#endif
