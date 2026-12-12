using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Text.Json.Serialization.Metadata;
using Microsoft.Win32.SafeHandles;

[assembly: InternalsVisibleTo("NaviApps.SystemPermissions.Windows")]
[assembly: InternalsVisibleTo("SystemPermissions.Tests")]

namespace NaviApps.SystemPermissions;

internal sealed class StoreHandle : SafeHandleZeroOrMinusOneIsInvalid
{
    internal StoreHandle() : base(true)
    {
        SetHandle(Native.CreateStore());
        if (IsInvalid) throw new PermissionContractException("Native store allocation failed.");
    }
    protected override bool ReleaseHandle() { Native.StoreFree(handle); return true; }
}

internal static class Native
{
    private const string Library = "system_permissions";
    internal static readonly JsonSerializerOptions Json = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull,
        UnmappedMemberHandling = JsonUnmappedMemberHandling.Disallow,
        TypeInfoResolver = PermissionJson.Default,
        Converters =
        {
            new ExactStringConverter(),
            new JsonStringEnumConverter<PermissionPlatform>(JsonNamingPolicy.CamelCase, allowIntegerValues: false),
            new JsonStringEnumConverter<PermissionStatus>(JsonNamingPolicy.CamelCase, allowIntegerValues: false),
            new JsonStringEnumConverter<PermissionError>(JsonNamingPolicy.CamelCase, allowIntegerValues: false),
            new JsonStringEnumConverter<PhotoAccessLevel>(JsonNamingPolicy.CamelCase, allowIntegerValues: false),
            new JsonStringEnumConverter<PermissionStore.AdmissionKind>(JsonNamingPolicy.CamelCase, allowIntegerValues: false),
        },
    };

    internal static JsonTypeInfo<T> TypeInfo<T>()
    {
        Json.MakeReadOnly();
        return (JsonTypeInfo<T>)Json.GetTypeInfo(typeof(T));
    }

    private sealed class ExactStringConverter : JsonConverter<string>
    {
        private static readonly UTF8Encoding StrictUtf8 = new(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: true);

        public override string? Read(ref Utf8JsonReader reader, Type typeToConvert, JsonSerializerOptions options) =>
            reader.GetString();

        public override void Write(Utf8JsonWriter writer, string value, JsonSerializerOptions options)
        {
            // The default JSON encoder replaces unpaired surrogates with a different scalar.
            try { _ = StrictUtf8.GetByteCount(value); }
            catch (EncoderFallbackException)
            {
                throw new PermissionContractException("Permission data contains an unpaired Unicode surrogate.", "invalidJson");
            }
            writer.WriteStringValue(value);
        }
    }

    [DllImport(Library, EntryPoint = "system_permissions_abi_version", CallingConvention = CallingConvention.Cdecl)]
    internal static extern uint AbiVersion();
    [DllImport(Library, EntryPoint = "system_permissions_call", CallingConvention = CallingConvention.Cdecl)]
    private static extern IntPtr Dispatch(byte[] data, nuint length);
    [DllImport(Library, EntryPoint = "system_permissions_decode_descriptor", CallingConvention = CallingConvention.Cdecl)]
    private static extern unsafe IntPtr DecodeDescriptor(byte* data, nuint length);
    [DllImport(Library, EntryPoint = "system_permissions_store_new", CallingConvention = CallingConvention.Cdecl)]
    private static extern IntPtr StoreNew();
    [DllImport(Library, EntryPoint = "system_permissions_store_free", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void StoreFree(IntPtr handle);
    [DllImport(Library, EntryPoint = "system_permissions_store_call", CallingConvention = CallingConvention.Cdecl)]
    private static extern IntPtr StoreDispatch(StoreHandle handle, byte[] data, nuint length);
    [DllImport(Library, EntryPoint = "system_permissions_store_apply_snapshot", CallingConvention = CallingConvention.Cdecl)]
    private static extern IntPtr StoreApplySnapshot(StoreHandle handle, byte[] data, nuint length, [MarshalAs(UnmanagedType.I1)] bool resultsOnlyWhenChanged);
    [DllImport(Library, EntryPoint = "system_permissions_store_finish_many", CallingConvention = CallingConvention.Cdecl)]
    private static extern unsafe IntPtr StoreFinishMany(StoreHandle handle, ulong* tokens, nuint count);
    [DllImport(Library, EntryPoint = "system_permissions_result_status", CallingConvention = CallingConvention.Cdecl)]
    private static extern uint Status(IntPtr result);
    [DllImport(Library, EntryPoint = "system_permissions_result_data", CallingConvention = CallingConvention.Cdecl)]
    private static extern IntPtr Data(IntPtr result);
    [DllImport(Library, EntryPoint = "system_permissions_result_len", CallingConvention = CallingConvention.Cdecl)]
    private static extern nuint Length(IntPtr result);
    [DllImport(Library, EntryPoint = "system_permissions_result_free", CallingConvention = CallingConvention.Cdecl)]
    private static extern void Free(IntPtr result);

    internal static void RequireAbi(uint version)
    {
        if (version != 2)
            throw new PermissionContractException("SystemPermissions requires native ABI 2.", "incompatibleAbi");
    }

    internal static IntPtr CreateStore()
    {
        RequireAbi(AbiVersion());
        return StoreNew();
    }

    internal delegate TResult ReadResponse<TResult>(ReadOnlySpan<byte> bytes);

    private static TResult DispatchBytes<TResult>(byte[] bytes, ReadResponse<TResult> read)
    {
        RequireAbi(AbiVersion());
        return Consume(Dispatch(bytes, (nuint)bytes.Length), read);
    }

    private static unsafe TResult Consume<TResult>(IntPtr owner, ReadResponse<TResult> read)
    {
        if (owner == IntPtr.Zero) throw new PermissionContractException("Missing native result.");
        try
        {
            var size = Length(owner);
            var pointer = Data(owner);
            if (pointer == IntPtr.Zero || size > 4 * 1024 * 1024)
                throw new PermissionContractException("Invalid native result buffer.");
            var bytes = new ReadOnlySpan<byte>(pointer.ToPointer(), checked((int)size));
            if (Status(owner) != 0)
            {
                var failure = Read<Failure>(bytes);
                var code = failure.Error ?? "invalidResult";
                throw new PermissionContractException(
                    "Native permission contract rejected the call: " + code, code, failure.Reason);
            }
            return read(bytes);
        }
        finally { Free(owner); }
    }
    [JsonUnmappedMemberHandling(JsonUnmappedMemberHandling.Skip)]
    internal sealed record Failure([property: JsonRequired] string? Error, string? Reason);

    [JsonUnmappedMemberHandling(JsonUnmappedMemberHandling.Skip)]
    internal sealed record StatusResult([property: JsonRequired] PermissionOperationResult? Result);

    internal static TResult Call<TCommand, TResult>(TCommand command, ReadResponse<TResult> read)
    {
        byte[] bytes = JsonSerializer.SerializeToUtf8Bytes(command, TypeInfo<TCommand>());
        return DispatchBytes(bytes, read);
    }

    internal static unsafe PermissionDescriptor DecodeDescriptor(ReadOnlySpan<byte> utf8Json)
    {
        RequireAbi(AbiVersion());
        fixed (byte* input = utf8Json)
        {
            try { return Consume(DecodeDescriptor(input, (nuint)utf8Json.Length), Read<PermissionDescriptor>); }
            catch (PermissionContractException error) when (error.Error == "inputTooLarge")
            {
                throw new PermissionContractException("Permission input exceeds the native JSON limit.", "inputTooLarge");
            }
        }
    }

    internal static TResult Call<TCommand, TResult>(StoreHandle store, TCommand command, ReadResponse<TResult> read, bool applySnapshot = false)
    {
        byte[] bytes = JsonSerializer.SerializeToUtf8Bytes(command, TypeInfo<TCommand>());
        var owner = applySnapshot ? StoreApplySnapshot(store, bytes, (nuint)bytes.Length, false)
            : StoreDispatch(store, bytes, (nuint)bytes.Length);
        return Consume(owner, read);
    }

    internal static unsafe void Finish(StoreHandle store, ReadOnlySpan<ulong> tokens)
    {
        fixed (ulong* input = tokens)
            _ = Consume(StoreFinishMany(store, input, (nuint)tokens.Length), Read<int>);
    }

    internal static T Read<T>(ReadOnlySpan<byte> bytes) =>
        JsonSerializer.Deserialize(bytes, TypeInfo<T>()) ?? throw new PermissionContractException("Missing native value.");

    internal static T? ReadOptional<T>(ReadOnlySpan<byte> bytes) where T : class =>
        JsonSerializer.Deserialize(bytes, TypeInfo<T>());
}
