using System.Buffers;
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
                var handle = OpenPinned(current, V4ScanNative.FILE_LIST_DIRECTORY | V4ScanNative.FILE_READ_ATTRIBUTES);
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

    internal static void WalkDirectories(string root, bool strict, CancellationToken ct,
        Func<string, bool> visit, int maxDepth = int.MaxValue)
        => WalkDirectories(root, strict, ct, (path, _) => visit(path), maxDepth);

    internal static void WalkDirectories(string root, bool strict, CancellationToken ct,
        Func<string, uint, bool> visit, int maxDepth = int.MaxValue)
    {
        var stack = new Stack<(string Path, int Depth, ScanPathSafety Chain, IEnumerator<string> Children)>();
        try
        {
            if (!Enter(root, 0, null)) return;
            while (stack.TryPeek(out var current))
            {
                ct.ThrowIfCancellationRequested();
                bool next;
                try { next = current.Children.MoveNext(); }
                catch (OperationCanceledException) { throw; }
                catch (Exception) when (!strict)
                { Leave(); continue; }
                if (!next) { Leave(); continue; }
                if (!Enter(current.Children.Current, current.Depth + 1, current.Chain)) return;
            }
        }
        finally { while (stack.Count > 0) Leave(); }

        bool Enter(string path, int depth, ScanPathSafety? parent)
        {
            ScanPathSafety? chain = null;
            try
            {
                ct.ThrowIfCancellationRequested();
                if (parent is null) chain = OpenDirectory(path);
                else
                {
                    if ((File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0) return true;
                    // The DFS stack keeps every ancestor pinned until its descendants have finished.
                    chain = new ScanPathSafety { VolumeSerial = parent.VolumeSerial };
                    var handle = OpenPinned(path, V4ScanNative.FILE_LIST_DIRECTORY | V4ScanNative.FILE_READ_ATTRIBUTES);
                    chain._handles.Add(handle);
                    ValidateEntry(path, InspectHandle(handle), parent.VolumeSerial, isDirectory: true);
                }
                if (!visit(path, chain.VolumeSerial)) return false;
                ct.ThrowIfCancellationRequested();
                if (depth >= maxDepth) return true;
                stack.Push((path, depth, chain, Directory.EnumerateDirectories(path).GetEnumerator()));
                chain = null;
                return true;
            }
            catch (OperationCanceledException) { throw; }
            catch (Exception) when (!strict) { return true; }
            finally { chain?.Dispose(); }
        }

        void Leave()
        {
            var current = stack.Pop();
            current.Children.Dispose();
            current.Chain.Dispose();
        }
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
        int error = Marshal.GetLastWin32Error();
        handle.Dispose();
        if (error == 5) throw new UnauthorizedAccessException("Access denied opening scan path.");
        throw new IOException("Cannot open scan path without recall or reparse traversal.");
    }

    internal static Metadata InspectHandle(SafeFileHandle handle)
    {
        if (!V4ScanNative.GetFileInformationByHandle(handle, out var info)
            || !V4ScanNative.TryGetAttributeTagOrFallback(handle, info.FileAttributes, out uint attrs, out uint reparseTag))
            throw new IOException("Cannot verify scan handle metadata and volume identity.");
        char[] buffer = ArrayPool<char>.Shared.Rent(1024);
        try
        {
            uint length = V4ScanNative.GetFinalPathNameByHandleW(handle, buffer, (uint)buffer.Length, 0);
            if (length >= buffer.Length && length <= 32768)
            {
                int needed = Math.Min(checked((int)length + 1), 32769);
                char[] larger = ArrayPool<char>.Shared.Rent(needed);
                ArrayPool<char>.Shared.Return(buffer);
                buffer = larger;
                length = V4ScanNative.GetFinalPathNameByHandleW(handle, buffer, (uint)buffer.Length, 0);
            }
            if (length == 0 || length >= buffer.Length) throw new IOException("Cannot resolve physical scan path.");
            return new Metadata(attrs, reparseTag, info.VolumeSerialNumber, new string(buffer, 0, (int)length));
        }
        finally
        {
            ArrayPool<char>.Shared.Return(buffer);
        }
    }

    public void Dispose()
    {
        for (int i = _handles.Count - 1; i >= 0; i--) _handles[i].Dispose();
        _handles.Clear();
    }
}
