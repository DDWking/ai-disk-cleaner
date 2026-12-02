using System.IO;
using System.Runtime.InteropServices;
using AiDiskCleaner.Core.Contracts;
using Microsoft.Win32.SafeHandles;

namespace AiDiskCleaner.Core.Firewall;

/// <summary>
/// Pre-open Win32 attribute gate, ancestor reparse-point guard, and non-exclusive
/// no-recall file opener (FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT)
/// with post-open handle attribute TOCTOU verification.
/// </summary>
internal static class SafeNativeFileReader
{
    internal const uint FileAttributeDirectory = 0x00000010u;
    internal const uint FileAttributeReparsePoint = 0x00000400u;
    internal const uint FileAttributeOffline = 0x00001000u;
    internal const uint FileAttributeEncrypted = 0x00004000u;
    internal const uint FileAttributeRecallOnOpen = 0x00040000u;
    internal const uint FileAttributeUnpinned = 0x00100000u;
    internal const uint FileAttributeRecallOnDataAccess = 0x00400000u;
    internal const uint InvalidFileAttributes = 0xFFFFFFFFu;

    internal const uint CloudPlaceholderMask =
        FileAttributeOffline |
        FileAttributeRecallOnOpen |
        FileAttributeUnpinned |
        FileAttributeRecallOnDataAccess;

    private const uint GenericRead = 0x80000000u;
    private const uint FileShareAll = 0x00000001u | 0x00000002u | 0x00000004u; // Read | Write | Delete
    private const uint OpenExisting = 3u;
    private const uint FileFlagOpenNoRecall = 0x00100000u;
    private const uint FileFlagOpenReparsePoint = 0x00200000u;
    private const uint FileNameNormalized = 0x0u;

    private const int ErrorFileNotFound = 2;
    private const int ErrorPathNotFound = 3;
    private const int ErrorAccessDenied = 5;
    private const int ErrorSharingViolation = 32;
    private const int ErrorLockViolation = 33;

    public static bool ProbePathSafety(
        string canonicalPath,
        Func<string, uint>? getFileAttributesOverride,
        out uint targetAttributes,
        out string? errorCode)
    {
        targetAttributes = GetAttributes(canonicalPath, getFileAttributesOverride);

        if (targetAttributes != InvalidFileAttributes)
        {
            if (TryClassifyUnsafeAttributes(targetAttributes, out errorCode))
            {
                return false;
            }
        }

        // Ancestor junction / symlink / cloud placeholder escape defense (between volume root and target)
        var root = Path.GetPathRoot(canonicalPath) ?? string.Empty;
        var current = Path.GetDirectoryName(canonicalPath);
        while (!string.IsNullOrEmpty(current) && current.Length > root.Length)
        {
            uint ancestorAttrs = GetAttributes(current, getFileAttributesOverride);
            if (ancestorAttrs != InvalidFileAttributes &&
                TryClassifyUnsafeAttributes(ancestorAttrs, out errorCode))
            {
                return false;
            }

            current = Path.GetDirectoryName(current);
        }

        if (targetAttributes == InvalidFileAttributes)
        {
            errorCode = "ERR_NOT_FOUND";
            return false;
        }

        errorCode = null;
        return true;
    }

    public static bool IsSafeDirectEntry(
        string entryPath,
        Func<string, uint>? getFileAttributesOverride,
        out uint attrs)
    {
        attrs = GetAttributes(entryPath, getFileAttributesOverride);
        if (attrs == InvalidFileAttributes)
        {
            return false;
        }

        return !TryClassifyUnsafeAttributes(attrs, out _);
    }

    public static FileStream? OpenSafeReadStream(
        string canonicalPath,
        Func<string, uint>? getFileAttributesOverride,
        out string? errorCode)
    {
        if (!ProbePathSafety(canonicalPath, getFileAttributesOverride, out uint attrs, out errorCode))
        {
            return null;
        }

        if ((attrs & FileAttributeDirectory) != 0)
        {
            errorCode = "ERR_IS_DIRECTORY";
            return null;
        }

        var handle = NativeMethods.CreateFileW(
            canonicalPath,
            GenericRead,
            FileShareAll,
            IntPtr.Zero,
            OpenExisting,
            FileFlagOpenNoRecall | FileFlagOpenReparsePoint,
            IntPtr.Zero);

        if (handle.IsInvalid)
        {
            int win32Err = Marshal.GetLastWin32Error();
            handle.Dispose();
            errorCode = win32Err switch
            {
                ErrorFileNotFound or ErrorPathNotFound => "ERR_NOT_FOUND",
                ErrorAccessDenied => "ERR_ACCESS_DENIED",
                ErrorSharingViolation or ErrorLockViolation => "ERR_SHARING_VIOLATION",
                _ => "ERR_OPEN_FAILED",
            };
            return null;
        }

        try
        {
            // TOCTOU guard: re-verify file attributes on the opened handle before reading a single byte
            if (!NativeMethods.GetFileInformationByHandle(handle, out var info))
            {
                handle.Dispose();
                errorCode = "ERR_HANDLE_VERIFY_FAILED";
                return null;
            }

            if ((info.dwFileAttributes & FileAttributeDirectory) != 0)
            {
                handle.Dispose();
                errorCode = "ERR_IS_DIRECTORY";
                return null;
            }

            if (TryClassifyUnsafeAttributes(info.dwFileAttributes, out errorCode))
            {
                handle.Dispose();
                return null;
            }

            // One name cannot authorize the other hard links to this file's content.
            if (info.nNumberOfLinks != 1)
            {
                handle.Dispose();
                errorCode = "ERR_SHARED_FILE_CONTENT";
                return null;
            }

            // Authorization and tier checks apply to the requested path, not a different resolved target.
            var resolvedFinalPath = TryGetFinalPathName(handle);
            if (!string.Equals(resolvedFinalPath, canonicalPath, StringComparison.OrdinalIgnoreCase))
            {
                handle.Dispose();
                errorCode = "ERR_HANDLE_PATH_MISMATCH";
                return null;
            }

            if (PathTierClassifier.ClassifyPath(resolvedFinalPath) == ContentInspectionTier.Tier4HardDeny)
            {
                handle.Dispose();
                errorCode = "ERR_TIER4_HARD_DENY";
                return null;
            }

            errorCode = null;
            return new FileStream(handle, FileAccess.Read, bufferSize: 4096, isAsync: false);
        }
        catch
        {
            handle.Dispose();
            errorCode = "ERR_OPEN_FAILED";
            return null;
        }
    }

    internal static uint GetAttributes(string path, Func<string, uint>? getFileAttributesOverride)
    {
        if (getFileAttributesOverride is not null)
        {
            return getFileAttributesOverride(path);
        }

        return NativeMethods.GetFileAttributesW(path);
    }

    private static bool TryClassifyUnsafeAttributes(uint attrs, out string? errorCode)
    {
        if ((attrs & CloudPlaceholderMask) != 0)
        {
            errorCode = "ERR_CLOUD_PLACEHOLDER";
            return true;
        }

        if ((attrs & FileAttributeReparsePoint) != 0)
        {
            errorCode = "ERR_REPARSE_POINT_SKIPPED";
            return true;
        }

        if ((attrs & FileAttributeEncrypted) != 0)
        {
            errorCode = "ERR_ENCRYPTED_SKIPPED";
            return true;
        }

        errorCode = null;
        return false;
    }

    private static string? TryGetFinalPathName(SafeFileHandle handle)
    {
        var buffer = new char[1024];
        uint len = NativeMethods.GetFinalPathNameByHandleW(handle, buffer, (uint)buffer.Length, FileNameNormalized);
        if (len == 0)
        {
            return null;
        }

        if (len >= buffer.Length)
        {
            buffer = new char[len + 1];
            len = NativeMethods.GetFinalPathNameByHandleW(handle, buffer, (uint)buffer.Length, FileNameNormalized);
            if (len == 0 || len >= buffer.Length)
            {
                return null;
            }
        }

        var raw = new string(buffer, 0, (int)len);
        if (raw.StartsWith(@"\\?\UNC\", StringComparison.OrdinalIgnoreCase))
        {
            return @"\\" + raw[8..];
        }

        if (raw.StartsWith(@"\\?\", StringComparison.Ordinal))
        {
            return raw[4..];
        }

        return raw;
    }

    private static class NativeMethods
    {
        [DllImport("kernel32.dll", EntryPoint = "GetFileAttributesW", SetLastError = true, CharSet = CharSet.Unicode)]
        internal static extern uint GetFileAttributesW(string lpFileName);

        [DllImport("kernel32.dll", EntryPoint = "CreateFileW", SetLastError = true, CharSet = CharSet.Unicode)]
        internal static extern SafeFileHandle CreateFileW(
            string lpFileName,
            uint dwDesiredAccess,
            uint dwShareMode,
            IntPtr lpSecurityAttributes,
            uint dwCreationDisposition,
            uint dwFlagsAndAttributes,
            IntPtr hTemplateFile);

        [DllImport("kernel32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool GetFileInformationByHandle(
            SafeFileHandle hFile,
            out BY_HANDLE_FILE_INFORMATION lpFileInformation);

        [DllImport("kernel32.dll", EntryPoint = "GetFinalPathNameByHandleW", SetLastError = true, CharSet = CharSet.Unicode)]
        internal static extern uint GetFinalPathNameByHandleW(
            SafeFileHandle hFile,
            [Out] char[] lpszFilePath,
            uint cchFilePath,
            uint dwFlags);

        [StructLayout(LayoutKind.Sequential)]
        internal struct FILETIME
        {
            public uint dwLowDateTime;
            public uint dwHighDateTime;
        }

        [StructLayout(LayoutKind.Sequential)]
        internal struct BY_HANDLE_FILE_INFORMATION
        {
            public uint dwFileAttributes;
            public FILETIME ftCreationTime;
            public FILETIME ftLastAccessTime;
            public FILETIME ftLastWriteTime;
            public uint dwVolumeSerialNumber;
            public uint nFileSizeHigh;
            public uint nFileSizeLow;
            public uint nNumberOfLinks;
            public uint nFileIndexHigh;
            public uint nFileIndexLow;
        }
    }
}
