using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Native;
using Microsoft.Win32.SafeHandles;

namespace AiDiskCleaner.Core.Execution;

internal sealed class RetainedPathSafetyException(string message) : UnauthorizedAccessException(message);

/// <summary>Pins the verified object and each ancestor until its handle-based mutation completes.</summary>
internal sealed class RetainedPathHandle : IDisposable
{
    private readonly List<SafeFileHandle> _handles = new();
    internal SafeFileHandle Handle => _handles[^1];
    internal string CanonicalPath { get; private set; } = string.Empty;
    internal uint Attributes { get; private set; }
    internal uint ReparseTag { get; private set; }
    internal string VolumeSerial { get; private set; } = string.Empty;
    internal string Identity => ReviewTargetIdentity.ReadIdentity(Handle)
        ?? throw new IOException($"Cannot read retained identity: '{CanonicalPath}'.");
    internal bool IsDirectory => (Attributes & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) != 0;

    internal static RetainedPathHandle Open(string path, bool deleteAccess = false,
        bool directoryOnly = false, bool createDirectories = false, bool allowLeafReparse = false)
    {
        if (!ExecutionPathFence.TryValidateAndCanonicalize(path, out var canonical, out var error))
            throw SafetyFailure(error);
        var retained = new RetainedPathHandle();
        try
        {
            var root = Path.GetPathRoot(canonical)!;
            var components = canonical[root.Length..].Split('\\', StringSplitOptions.RemoveEmptyEntries);
            if (components.Length == 0 && deleteAccess) throw SafetyFailure("Cannot mutate a drive root.");
            var current = root;
            retained.AddHandle(current, components.Length == 0 && deleteAccess, true, false, false);
            for (var i = 0; i < components.Length; i++)
            {
                current = Path.Combine(current, components[i]);
                var leaf = i == components.Length - 1;
                retained.AddHandle(current, leaf && deleteAccess, !leaf || directoryOnly, createDirectories, leaf && allowLeafReparse, retained.Handle);
            }
            return retained;
        }
        catch { retained.Dispose(); throw; }
    }

    // Shell must be able to remove the leaf while every ancestor remains pinned.
    internal static RetainedPathHandle OpenAncestors(string path)
    {
        if (!ExecutionPathFence.TryValidateAndCanonicalize(path, out var canonical, out var error))
            throw SafetyFailure(error);
        var retained = new RetainedPathHandle();
        try
        {
            var root = Path.GetPathRoot(canonical)!;
            var components = canonical[root.Length..].Split('\\', StringSplitOptions.RemoveEmptyEntries);
            if (components.Length == 0) throw SafetyFailure("Cannot mutate a drive root.");
            var current = root;
            retained.AddHandle(current, false, true, false, false);
            for (var i = 0; i < components.Length - 1; i++)
            {
                current = Path.Combine(current, components[i]);
                retained.AddHandle(current, false, true, false, false, retained.Handle);
            }
            return retained;
        }
        catch { retained.Dispose(); throw; }
    }

    // The caller retains the parent (and its ancestors) for the child's entire lifetime.
    internal RetainedPathHandle OpenChild(string name, bool allowReparse = false, bool deleteAccess = true)
    {
        if (!IsDirectory || name is "" or "." or ".." || name.IndexOfAny(['\\', '/', ':']) >= 0)
            throw new IOException("Invalid retained child name.");
        var child = new RetainedPathHandle();
        try
        {
            child.AddHandle(Path.Combine(CanonicalPath, name), deleteAccess, false, false, allowReparse, Handle);
            return child;
        }
        catch { child.Dispose(); throw; }
    }

    private void AddHandle(string path, bool deleteAccess, bool directoryOnly, bool createDirectory, bool allowReparse,
        SafeFileHandle? parent = null)
    {
        // Metadata-only access does NOT participate in Windows share checks; traverse/delete access does.
        var access = ExecutionNative.FILE_READ_ATTRIBUTES | ExecutionNative.SYNCHRONIZE |
                     (deleteAccess ? ExecutionNative.DELETE_ACCESS : ExecutionNative.FILE_TRAVERSE);
        var share = ExecutionNative.FILE_SHARE_READ | (directoryOnly && !deleteAccess ? ExecutionNative.FILE_SHARE_WRITE : 0);
        var handle = parent is null ? ExecutionNative.CreateFileW(ExecutionNative.ToExtendedPath(path), access,
            share, IntPtr.Zero, ExecutionNative.OPEN_EXISTING,
            ExecutionNative.FILE_FLAG_BACKUP_SEMANTICS | ExecutionNative.FILE_FLAG_OPEN_REPARSE_POINT |
            ExecutionNative.FILE_FLAG_OPEN_NO_RECALL, IntPtr.Zero)
            : OpenRelative(parent, Path.GetFileName(path), access, share, directoryOnly, createDirectory, allowReparse);
        _handles.Add(handle);
        if (handle.IsInvalid)
            throw new IOException($"Cannot retain '{path}'.", new Win32Exception(Marshal.GetLastWin32Error()));
        if (!ExecutionNative.GetFileInformationByHandle(handle, out var info) ||
            !V4ScanNative.TryGetAttributeTagOrFallback(handle, info.dwFileAttributes, out uint attrs, out uint reparseTag))
            throw new IOException($"Cannot read retained attributes '{path}'.", new Win32Exception(Marshal.GetLastWin32Error()));
        if (ExecutionNative.IsCloudPlaceholderAttributes(attrs) ||
            ExecutionNative.IsCloudReparseTag(reparseTag) ||
            (!allowReparse && (attrs & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0) ||
            (directoryOnly && (attrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) == 0))
            throw SafetyFailure($"Cannot verify retained path '{path}' (reparse, cloud, type or final path mismatch).");
        if (!ExecutionNative.TryGetFinalPathName(handle, out var finalPath))
            throw new IOException($"Cannot read retained final path '{path}'.", new Win32Exception(Marshal.GetLastWin32Error()));
        if (!string.Equals(finalPath.TrimEnd('\\'), path.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase))
            throw SafetyFailure($"Cannot verify retained path '{path}' (reparse, cloud, type or final path mismatch).");
        CanonicalPath = path;
        Attributes = attrs;
        ReparseTag = reparseTag;
        VolumeSerial = info.dwVolumeSerialNumber.ToString("X8");
    }

    // Preserve the IOException contract for handle callers; the executor translates only marked safety failures.
    private static IOException SafetyFailure(string message) => new(message, new RetainedPathSafetyException(message));

    private static SafeFileHandle OpenRelative(SafeFileHandle parent, string name, uint access, uint share,
        bool directoryOnly, bool createDirectory, bool allowReparse)
    {
        var nameBuffer = Marshal.StringToHGlobalUni(name);
        var stringBuffer = Marshal.AllocHGlobal(Marshal.SizeOf<ExecutionNative.UNICODE_STRING>());
        try
        {
            var length = checked((ushort)(name.Length * sizeof(char)));
            Marshal.StructureToPtr(new ExecutionNative.UNICODE_STRING
                { Length = length, MaximumLength = length, Buffer = nameBuffer }, stringBuffer, false);
            var attributes = new ExecutionNative.OBJECT_ATTRIBUTES
            {
                Length = Marshal.SizeOf<ExecutionNative.OBJECT_ATTRIBUTES>(),
                RootDirectory = parent.DangerousGetHandle(),
                ObjectName = stringBuffer,
                Attributes = 0x40u | (allowReparse ? 0u : 0x1000u), // OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE
            };
            // Open the reparse object itself with no data-read access; reject cloud tags before traversal.
            const uint safeOptions = 0x00200000 | 0x00004000 | 0x00000020;
            // FILE_OPEN_REPARSE_POINT | FILE_OPEN_FOR_BACKUP_INTENT | FILE_SYNCHRONOUS_IO_NONALERT
            var status = ExecutionNative.NtCreateFile(out var handle, access, ref attributes, out _, IntPtr.Zero, 0,
                share, createDirectory ? 3u : 1u, safeOptions | (directoryOnly ? 1u : 0u), IntPtr.Zero, 0);
            GC.KeepAlive(parent);
            if (status < 0)
            {
                handle?.Dispose();
                // STATUS_REPARSE_POINT_ENCOUNTERED / STATUS_NOT_A_DIRECTORY are path safety rejections.
                if (status is unchecked((int)0xC000050B) or unchecked((int)0xC0000103))
                    throw SafetyFailure($"Cannot open retained child '{name}' (reparse or type mismatch).");
                throw new IOException($"Cannot open retained child '{name}'.",
                    new Win32Exception((int)ExecutionNative.RtlNtStatusToDosError(status)));
            }
            return handle;
        }
        finally { Marshal.FreeHGlobal(stringBuffer); Marshal.FreeHGlobal(nameBuffer); }
    }

    internal void VerifyApproval(string options)
    {
        if (!ReviewTargetIdentity.VerifyTarget(options, CanonicalPath, Handle))
            throw new UnauthorizedAccessException("Target identity changed or was not recorded. Review this path again.");
    }

    internal void Delete()
    {
        var readOnly = (Attributes & ExecutionNative.FILE_ATTRIBUTE_READONLY) != 0;
        var flags = ExecutionNative.FileDispositionDelete |
                    (readOnly ? ExecutionNative.FileDispositionIgnoreReadonlyAttribute : 0);
        if (!ExecutionNative.SetFileInformationByHandle(Handle,
                readOnly ? ExecutionNative.FileDispositionInfoEx : ExecutionNative.FileDispositionInfo, in flags, sizeof(uint)))
            throw new IOException($"Cannot delete retained target '{CanonicalPath}'.", new Win32Exception(Marshal.GetLastWin32Error()));
    }

    internal void RenameTo(RetainedPathHandle destinationDirectory, string leafName)
    {
        if (!destinationDirectory.IsDirectory || leafName is "" or "." or ".." ||
            leafName.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0 ||
            !string.Equals(VolumeSerial, destinationDirectory.VolumeSerial, StringComparison.Ordinal))
            throw new IOException("Rename requires a valid leaf name and a retained directory on the same volume.");

        // FILE_RENAME_INFO: BOOLEAN/flags, pointer-aligned HANDLE, DWORD byte length, UTF-16 name.
        var name = Encoding.Unicode.GetBytes(leafName);
        var rootOffset = IntPtr.Size;
        var lengthOffset = rootOffset + IntPtr.Size;
        var nameOffset = lengthOffset + sizeof(uint);
        var bufferSize = nameOffset + name.Length + IntPtr.Size;
        var buffer = Marshal.AllocHGlobal(bufferSize);
        try
        {
            Marshal.Copy(new byte[bufferSize], 0, buffer, bufferSize);
            Marshal.WriteIntPtr(buffer, rootOffset, destinationDirectory.Handle.DangerousGetHandle());
            Marshal.WriteInt32(buffer, lengthOffset, name.Length);
            Marshal.Copy(name, 0, IntPtr.Add(buffer, nameOffset), name.Length);
            var status = ExecutionNative.NtSetInformationFile(Handle, out _, buffer, (uint)bufferSize, 10); // FileRenameInformation
            if (status < 0)
                throw new IOException($"Cannot atomically rename retained target '{CanonicalPath}'.",
                    new Win32Exception((int)ExecutionNative.RtlNtStatusToDosError(status)));
        }
        finally { GC.KeepAlive(destinationDirectory); Marshal.FreeHGlobal(buffer); }
    }

    public void Dispose()
    {
        for (var i = _handles.Count - 1; i >= 0; i--) _handles[i].Dispose();
        _handles.Clear();
    }
}
