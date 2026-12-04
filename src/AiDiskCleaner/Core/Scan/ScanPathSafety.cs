using System.IO;
using System.Runtime.InteropServices;
using AiDiskCleaner.Core.Graph;
using AiDiskCleaner.Native;
using Microsoft.Win32.SafeHandles;

namespace AiDiskCleaner.Core.Scan;

/// <summary>Pins each directory from the volume root before opening any descendant.</summary>
internal sealed class ScanPathSafety : IDisposable
{
    private readonly List<SafeFileHandle> _handles = [];
    internal readonly record struct Metadata(uint Attributes, uint ReparseTag, uint VolumeSerial, string FinalPath);
    internal SafeFileHandle RootHandle => _handles[^1];
    internal uint VolumeSerial { get; private set; }

    internal static ScanPathSafety OpenDirectory(string path)
    {
        var chain = new ScanPathSafety();
        try
        {
            chain.VolumeSerial = ValidateDirectoryChain(path, current =>
            {
                var handle = OpenPinned(current, V4ScanNative.FILE_READ_ATTRIBUTES);
                chain._handles.Add(handle);
                return InspectHandle(handle);
            });
            return chain;
        }
        catch
        {
            chain.Dispose();
            throw;
        }
    }

    internal static uint ValidateDirectoryChain(string path, Func<string, Metadata> inspect)
    {
        if (!UnifiedPathGuard.TryNormalizeLocalWindowsPath(path, out _, out var segments, out _))
            throw new IOException("Scan path must be a local absolute Windows path.");
        string current = segments[0] + "\\";
        uint? serial = null;
        for (int i = 0; i < segments.Length; i++)
        {
            if (i > 0) current = Path.Join(current, segments[i]);
            var metadata = inspect(current);
            ValidateEntry(current, metadata, serial, isDirectory: true);
            serial ??= metadata.VolumeSerial;
        }
        return serial!.Value;
    }

    internal static void ValidateEntry(string path, Metadata metadata, uint? expectedSerial, bool isDirectory)
    {
        if ((metadata.Attributes & (V4ScanNative.FILE_ATTRIBUTE_REPARSE_POINT | V4ScanNative.FILE_ATTRIBUTE_OFFLINE
                | V4ScanNative.FILE_ATTRIBUTE_UNPINNED)) != 0 || metadata.ReparseTag != 0
            || V4ScanNative.IsCloudPlaceholder(metadata.Attributes, metadata.ReparseTag))
            throw new IOException("Reparse or cloud-backed scan path is not safe to traverse.");
        if (((metadata.Attributes & V4ScanNative.FILE_ATTRIBUTE_DIRECTORY) != 0) != isDirectory)
            throw new IOException("Scan path type changed during validation.");
        if (expectedSerial.HasValue && expectedSerial.Value != metadata.VolumeSerial)
            throw new IOException("Scan path crossed a physical volume boundary.");
        if (!UnifiedPathGuard.TryNormalizeLocalWindowsPath(metadata.FinalPath, out var final, out _, out _)
            || !UnifiedPathGuard.TryNormalizeLocalWindowsPath(path, out var requested, out _, out _)
            || !string.Equals(final, requested, StringComparison.OrdinalIgnoreCase))
            throw new IOException("Scan handle resolved to a different physical path.");
    }

    internal static SafeFileHandle OpenPinned(string path, uint access)
    {
        var handle = V4ScanNative.CreateFileW(V4ScanNative.ToExtendedPath(path), access,
            V4ScanNative.FILE_SHARE_READ | V4ScanNative.FILE_SHARE_WRITE, IntPtr.Zero,
            V4ScanNative.OPEN_EXISTING, V4ScanNative.SAFE_METADATA_OPEN_FLAGS, IntPtr.Zero);
        if (!handle.IsInvalid) return handle;
        handle.Dispose();
        throw new IOException("Cannot open scan path without recall or reparse traversal.");
    }

    internal static Metadata InspectHandle(SafeFileHandle handle)
    {
        if (!V4ScanNative.GetFileInformationByHandle(handle, out var info)
            || !V4ScanNative.TryGetAttributeTagOrFallback(handle, info.FileAttributes, out uint attrs, out uint reparseTag))
            throw new IOException("Cannot verify scan handle metadata and volume identity.");
        var buffer = new char[32768];
        uint length = V4ScanNative.GetFinalPathNameByHandleW(handle, buffer, (uint)buffer.Length, 0);
        if (length == 0 || length >= buffer.Length) throw new IOException("Cannot resolve physical scan path.");
        return new Metadata(attrs, reparseTag, info.VolumeSerialNumber, new string(buffer, 0, (int)length));
    }

    internal static byte[]? TryReadMetadata(string path, int maxBytes)
    {
        try
        {
            string? parent = Path.GetDirectoryName(path);
            if (parent is null) return null;
            using var chain = OpenDirectory(parent);
            using var handle = OpenPinned(path, V4ScanNative.GENERIC_READ);
            ValidateEntry(path, InspectHandle(handle), chain.VolumeSerial, isDirectory: false);
            using var stream = new FileStream(handle, FileAccess.Read);
            long length = stream.Length;
            if (length < 0 || length > maxBytes) return null;
            var bytes = new byte[(int)length];
            stream.ReadExactly(bytes);
            return stream.ReadByte() == -1 ? bytes : null;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException)
        {
            return null;
        }
    }

    public void Dispose()
    {
        for (int i = _handles.Count - 1; i >= 0; i--) _handles[i].Dispose();
        _handles.Clear();
    }
}
