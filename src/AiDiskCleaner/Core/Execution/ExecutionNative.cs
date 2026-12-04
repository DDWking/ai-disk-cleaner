using System.IO;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace AiDiskCleaner.Core.Execution;

/// <summary>
/// Isolated Win32 P/Invoke definitions for Track 4 DP7 execution primitives:
/// atomic same-volume handle rename/disposition, Restart Manager (rstrtmgr.dll), SHFileOperationW,
/// handle-anchored directory verification, NTFS FileStandardInfo allocation accounting,
/// volume/drive-type inspection, and reparse/cloud-safe filesystem probing.
/// </summary>
internal static class ExecutionNative
{
    // File attributes
    internal const uint INVALID_FILE_ATTRIBUTES = 0xFFFFFFFF;
    internal const uint FILE_ATTRIBUTE_READONLY = 0x00000001;
    internal const uint FILE_ATTRIBUTE_DIRECTORY = 0x00000010;
    internal const uint FILE_ATTRIBUTE_REPARSE_POINT = 0x00000400;
    internal const uint FILE_ATTRIBUTE_OFFLINE = 0x00001000;
    internal const uint FILE_ATTRIBUTE_RECALL_ON_OPEN = 0x00040000;
    internal const uint FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS = 0x00400000;

    // CFAPI cloud reparse tags (IO_REPARSE_TAG_CLOUD .. IO_REPARSE_TAG_CLOUD_F and OneDrive)
    private const uint IO_REPARSE_TAG_CLOUD_BASE = 0x9000001A;
    private const uint IO_REPARSE_TAG_CLOUD_MASK = 0x0000F000;
    private const uint IO_REPARSE_TAG_ONEDRIVE = 0x80000021;

    // CreateFileW access, share, disposition, flags
    internal const uint DELETE_ACCESS = 0x00010000;
    internal const uint FILE_READ_ATTRIBUTES = 0x00000080;
    internal const uint FILE_TRAVERSE = 0x00000020;
    internal const uint SYNCHRONIZE = 0x00100000;
    internal const uint FILE_SHARE_READ = 0x00000001;
    internal const uint FILE_SHARE_WRITE = 0x00000002;
    internal const uint FILE_SHARE_DELETE = 0x00000004;
    internal const uint OPEN_EXISTING = 3;
    internal const uint FILE_FLAG_OPEN_NO_RECALL = 0x00100000;
    internal const uint FILE_FLAG_OPEN_REPARSE_POINT = 0x00200000;
    internal const uint FILE_FLAG_BACKUP_SEMANTICS = 0x02000000;

    // GetDriveTypeW values
    internal const uint DRIVE_REMOVABLE = 2;
    internal const uint DRIVE_FIXED = 3;

    // GetFileInformationByHandleEx class & GetFinalPathNameByHandleW flags
    private const int FileStandardInfoClass = 1;
    private const uint FILE_NAME_NORMALIZED = 0x0;

    // Win32 error codes
    internal const int ERROR_SUCCESS = 0;
    internal const int ERROR_FILE_NOT_FOUND = 2;
    internal const int ERROR_PATH_NOT_FOUND = 3;
    internal const int ERROR_ACCESS_DENIED = 5;
    internal const int ERROR_NOT_SAME_DEVICE = 17;
    internal const int ERROR_NO_MORE_FILES = 18;
    internal const int ERROR_SHARING_VIOLATION = 32;
    internal const int ERROR_LOCK_VIOLATION = 33;
    internal const int ERROR_FILE_EXISTS = 80;
    internal const int ERROR_ALREADY_EXISTS = 183;
    internal const int ERROR_MORE_DATA = 234;

    internal const uint INVALID_FILE_SIZE = 0xFFFFFFFF;
    internal static readonly IntPtr INVALID_HANDLE_VALUE = new(-1);

    // Restart Manager constants
    internal const int CCH_RM_MAX_APP_NAME = 255;
    internal const int CCH_RM_MAX_SVC_NAME = 63;
    internal const int CCH_RM_SESSION_KEY = 32;

    // SHFileOperationW constants
    internal const uint FO_DELETE = 0x0003;
    internal const ushort FOF_SILENT = 0x0004;
    internal const ushort FOF_NOCONFIRMATION = 0x0010;
    internal const ushort FOF_ALLOWUNDO = 0x0040;
    internal const ushort FOF_NOERRORUI = 0x0400;

    internal static bool IsCloudPlaceholderAttributes(uint attributes)
        => (attributes & (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_RECALL_ON_OPEN)) != 0;

    internal static bool IsCloudReparseTag(uint reparseTag)
        => reparseTag != 0 &&
           (((reparseTag & ~IO_REPARSE_TAG_CLOUD_MASK) == IO_REPARSE_TAG_CLOUD_BASE) ||
            reparseTag == IO_REPARSE_TAG_ONEDRIVE);

    internal static string ToExtendedPath(string canonicalPath)
    {
        if (string.IsNullOrWhiteSpace(canonicalPath))
        {
            throw new ArgumentException("Path cannot be empty.", nameof(canonicalPath));
        }

        if (canonicalPath.StartsWith(@"\\?\", StringComparison.Ordinal))
        {
            return canonicalPath;
        }

        return @"\\?\" + canonicalPath;
    }

    internal static string StripExtendedPrefix(string path)
    {
        return path.StartsWith(@"\\?\", StringComparison.Ordinal)
            ? path[4..]
            : path;
    }

    internal static bool IsLocalFixedOrRemovableDrive(string driveRoot)
    {
        if (string.IsNullOrWhiteSpace(driveRoot))
        {
            return false;
        }

        var normalizedRoot = driveRoot.EndsWith('\\') ? driveRoot : driveRoot + "\\";
        var driveType = GetDriveTypeW(normalizedRoot);
        return driveType is DRIVE_FIXED or DRIVE_REMOVABLE;
    }

    internal static bool TryGetAttributes(string path, out uint attributes, out int win32Error)
    {
        attributes = GetFileAttributesW(ToExtendedPath(path));
        if (attributes == INVALID_FILE_ATTRIBUTES)
        {
            win32Error = Marshal.GetLastWin32Error();
            return false;
        }

        win32Error = ERROR_SUCCESS;
        return true;
    }

    internal static bool TryGetReparseTag(string path, out uint reparseTag)
    {
        reparseTag = 0;
        var handle = FindFirstFileW(ToExtendedPath(path), out var findData);
        if (handle == INVALID_HANDLE_VALUE)
        {
            return false;
        }

        try
        {
            if ((findData.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0)
            {
                reparseTag = findData.dwReserved0;
                return true;
            }

            return false;
        }
        finally
        {
            FindClose(handle);
        }
    }

    internal static bool TryGetFinalPathName(SafeFileHandle handle, out string finalPath)
    {
        finalPath = string.Empty;
        var needed = GetFinalPathNameByHandleW(handle, null, 0, FILE_NAME_NORMALIZED);
        if (needed == 0)
        {
            return false;
        }

        var buf = new char[needed + 1];
        var written = GetFinalPathNameByHandleW(handle, buf, (uint)buf.Length, FILE_NAME_NORMALIZED);
        if (written == 0 || written >= buf.Length)
        {
            return false;
        }

        finalPath = StripExtendedPrefix(new string(buf, 0, (int)written)).TrimEnd('\\');
        if (finalPath.Length == 2 && finalPath[1] == ':')
        {
            finalPath += "\\";
        }

        return true;
    }

    internal static bool TryGetPhysicalFileAllocation(
        string extendedPath,
        long fallbackLogicalSize,
        out long allocationBytes,
        out uint volumeSerial,
        out ulong fileIndex,
        out uint linkCount)
    {
        allocationBytes = fallbackLogicalSize;
        volumeSerial = 0;
        fileIndex = 0;
        linkCount = 1;

        const uint flags = FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT;
        using var handle = CreateFileW(
            extendedPath,
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            IntPtr.Zero,
            OPEN_EXISTING,
            flags,
            IntPtr.Zero);

        if (handle.IsInvalid)
        {
            allocationBytes = TryGetCompressedFileSize(extendedPath, fallbackLogicalSize);
            return false;
        }

        if (GetFileInformationByHandle(handle, out var info))
        {
            volumeSerial = info.dwVolumeSerialNumber;
            fileIndex = ((ulong)info.nFileIndexHigh << 32) | info.nFileIndexLow;
            linkCount = Math.Max(1u, info.nNumberOfLinks);
        }

        if (GetFileInformationByHandleEx(
                handle,
                FileStandardInfoClass,
                out FILE_STANDARD_INFO stdInfo,
                (uint)Marshal.SizeOf<FILE_STANDARD_INFO>()))
        {
            // For compressed/sparse files, GetCompressedFileSizeW reflects actual clusters on disk;
            // for ordinary NTFS files, FILE_STANDARD_INFO.AllocationSize gives exact cluster allocation
            // (whereas GetCompressedFileSizeW returns logical EndOfFile).
            if ((info.dwFileAttributes & 0x00000A00u) != 0) // FILE_ATTRIBUTE_SPARSE_FILE (0x200) | FILE_ATTRIBUTE_COMPRESSED (0x800)
            {
                allocationBytes = TryGetCompressedFileSize(extendedPath, stdInfo.AllocationSize);
            }
            else
            {
                allocationBytes = Math.Max(0L, stdInfo.AllocationSize);
            }

            return true;
        }

        allocationBytes = TryGetCompressedFileSize(extendedPath, fallbackLogicalSize);
        return false;
    }

    internal static bool TryGetVolumeIdentity(string path, out string volumeRoot, out string volumeSerial)
    {
        volumeRoot = string.Empty;
        volumeSerial = string.Empty;

        var cleanPath = StripExtendedPrefix(path);
        var buf = new char[Math.Max(260, cleanPath.Length + 16)];
        string resolvedRoot;
        if (GetVolumePathNameW(cleanPath, buf, (uint)buf.Length))
        {
            var nullIdx = Array.IndexOf(buf, '\0');
            resolvedRoot = nullIdx >= 0 ? new string(buf, 0, nullIdx) : new string(buf);
        }
        else
        {
            resolvedRoot = Path.GetPathRoot(cleanPath) ?? string.Empty;
        }

        if (string.IsNullOrWhiteSpace(resolvedRoot))
        {
            return false;
        }

        if (!resolvedRoot.EndsWith('\\'))
        {
            resolvedRoot += "\\";
        }

        var volName = new StringBuilder(261);
        var fsName = new StringBuilder(261);
        if (!GetVolumeInformationW(
                resolvedRoot,
                volName,
                (uint)volName.Capacity,
                out var serial,
                out _,
                out _,
                fsName,
                (uint)fsName.Capacity))
        {
            volumeRoot = resolvedRoot.ToUpperInvariant();
            volumeSerial = "UNKNOWN";
            return false;
        }

        volumeRoot = resolvedRoot.ToUpperInvariant();
        volumeSerial = serial.ToString("X8");
        return true;
    }

    internal static long TryGetCompressedFileSize(string extendedPath, long fallbackLogicalSize)
    {
        var low = GetCompressedFileSizeW(extendedPath, out var high);
        if (low == INVALID_FILE_SIZE)
        {
            var err = Marshal.GetLastWin32Error();
            if (err != ERROR_SUCCESS)
            {
                return fallbackLogicalSize;
            }
        }

        return ((long)high << 32) | low;
    }

    internal static (int ResultCode, bool Aborted) SendToRecycleBinNative(string canonicalPath)
    {
        // SHFileOperationW does not accept \\?\ extended prefixes and requires double-null termination.
        var cleanPath = StripExtendedPrefix(canonicalPath);
        var doubleNullPath = cleanPath + "\0\0";
        const ushort flags = FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT;

        if (IntPtr.Size == 8)
        {
            var op64 = new SHFILEOPSTRUCTW64
            {
                hwnd = IntPtr.Zero,
                wFunc = FO_DELETE,
                pFrom = doubleNullPath,
                pTo = null,
                fFlags = flags,
                fAnyOperationsAborted = false,
                hNameMappings = IntPtr.Zero,
                lpszProgressTitle = null,
            };
            var rc = SHFileOperationW64(ref op64);
            return (rc, op64.fAnyOperationsAborted);
        }
        else
        {
            var op32 = new SHFILEOPSTRUCTW32
            {
                hwnd = IntPtr.Zero,
                wFunc = FO_DELETE,
                pFrom = doubleNullPath,
                pTo = null,
                fFlags = flags,
                fAnyOperationsAborted = false,
                hNameMappings = IntPtr.Zero,
                lpszProgressTitle = null,
            };
            var rc = SHFileOperationW32(ref op32);
            return (rc, op32.fAnyOperationsAborted);
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct UNICODE_STRING
    {
        internal ushort Length;
        internal ushort MaximumLength;
        internal IntPtr Buffer;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct OBJECT_ATTRIBUTES
    {
        internal int Length;
        internal IntPtr RootDirectory;
        internal IntPtr ObjectName;
        internal uint Attributes;
        internal IntPtr SecurityDescriptor;
        internal IntPtr SecurityQualityOfService;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct IO_STATUS_BLOCK
    {
        internal IntPtr Status;
        internal UIntPtr Information;
    }

    [DllImport("ntdll.dll", ExactSpelling = true)]
    internal static extern int NtCreateFile(out SafeFileHandle file, uint access, ref OBJECT_ATTRIBUTES attributes,
        out IO_STATUS_BLOCK status, IntPtr allocationSize, uint fileAttributes, uint shareAccess,
        uint disposition, uint options, IntPtr eaBuffer, uint eaLength);

    [DllImport("ntdll.dll", ExactSpelling = true)]
    internal static extern int NtSetInformationFile(SafeFileHandle file, out IO_STATUS_BLOCK status,
        IntPtr information, uint size, int infoClass);

    [DllImport("ntdll.dll", ExactSpelling = true)]
    internal static extern uint RtlNtStatusToDosError(int status);

    [DllImport("kernel32.dll", EntryPoint = "GetFileAttributesW", SetLastError = true, CharSet = CharSet.Unicode, ExactSpelling = true)]
    internal static extern uint GetFileAttributesW(string lpFileName);

    [DllImport("kernel32.dll", EntryPoint = "GetCompressedFileSizeW", SetLastError = true, CharSet = CharSet.Unicode, ExactSpelling = true)]
    internal static extern uint GetCompressedFileSizeW(string lpFileName, out uint lpFileSizeHigh);

    [DllImport("kernel32.dll", EntryPoint = "GetDriveTypeW", CharSet = CharSet.Unicode, ExactSpelling = true)]
    internal static extern uint GetDriveTypeW(string lpRootPathName);

    [DllImport("kernel32.dll", EntryPoint = "GetVolumePathNameW", SetLastError = true, CharSet = CharSet.Unicode, ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool GetVolumePathNameW(
        string lpszFileName,
        [Out] char[] lpszVolumePathName,
        uint cchBufferLength);

    [DllImport("kernel32.dll", EntryPoint = "GetVolumeInformationW", SetLastError = true, CharSet = CharSet.Unicode, ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool GetVolumeInformationW(
        string lpRootPathName,
        StringBuilder lpVolumeNameBuffer,
        uint nVolumeNameSize,
        out uint lpVolumeSerialNumber,
        out uint lpMaximumComponentLength,
        out uint lpFileSystemFlags,
        StringBuilder lpFileSystemNameBuffer,
        uint nFileSystemNameSize);

    [DllImport("kernel32.dll", EntryPoint = "CreateFileW", SetLastError = true, CharSet = CharSet.Unicode, ExactSpelling = true)]
    internal static extern SafeFileHandle CreateFileW(
        string lpFileName,
        uint dwDesiredAccess,
        uint dwShareMode,
        IntPtr lpSecurityAttributes,
        uint dwCreationDisposition,
        uint dwFlagsAndAttributes,
        IntPtr hTemplateFile);

    [DllImport("kernel32.dll", EntryPoint = "GetFileInformationByHandle", SetLastError = true, ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool GetFileInformationByHandle(
        SafeFileHandle hFile,
        out BY_HANDLE_FILE_INFORMATION lpFileInformation);

    internal const int FileDispositionInfo = 4;
    internal const int FileDispositionInfoEx = 21;
    internal const uint FileDispositionDelete = 1;
    internal const uint FileDispositionIgnoreReadonlyAttribute = 0x10;

    [DllImport("kernel32.dll", SetLastError = true, ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool SetFileInformationByHandle(SafeFileHandle file, int infoClass, in uint disposition, uint size);

    [DllImport("kernel32.dll", EntryPoint = "GetFileInformationByHandleEx", SetLastError = true, ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetFileInformationByHandleEx(
        SafeFileHandle hFile,
        int fileInformationClass,
        out FILE_STANDARD_INFO lpFileInformation,
        uint dwBufferSize);

    [DllImport("kernel32.dll", EntryPoint = "GetFinalPathNameByHandleW", SetLastError = true, CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern uint GetFinalPathNameByHandleW(
        SafeFileHandle hFile,
        [Out] char[]? lpszFilePath,
        uint cchFilePath,
        uint dwFlags);

    [DllImport("kernel32.dll", EntryPoint = "FindFirstFileW", SetLastError = true, CharSet = CharSet.Unicode, ExactSpelling = true)]
    internal static extern IntPtr FindFirstFileW(string lpFileName, out WIN32_FIND_DATAW lpFindFileData);

    [DllImport("kernel32.dll", EntryPoint = "FindNextFileW", SetLastError = true, CharSet = CharSet.Unicode, ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool FindNextFileW(IntPtr hFindFile, out WIN32_FIND_DATAW lpFindFileData);

    [DllImport("kernel32.dll", EntryPoint = "FindClose", SetLastError = true, ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool FindClose(IntPtr hFindFile);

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

    [StructLayout(LayoutKind.Sequential)]
    private struct FILE_STANDARD_INFO
    {
        public long AllocationSize;
        public long EndOfFile;
        public uint NumberOfLinks;
        [MarshalAs(UnmanagedType.U1)]
        public bool DeletePending;
        [MarshalAs(UnmanagedType.U1)]
        public bool Directory;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    internal struct WIN32_FIND_DATAW
    {
        public uint dwFileAttributes;
        public FILETIME ftCreationTime;
        public FILETIME ftLastAccessTime;
        public FILETIME ftLastWriteTime;
        public uint nFileSizeHigh;
        public uint nFileSizeLow;
        public uint dwReserved0;
        public uint dwReserved1;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)]
        public string cFileName;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 14)]
        public string cAlternateFileName;
    }

    // Restart Manager P/Invoke (read-only query APIs only; RmShutdown is never declared or called)
    [StructLayout(LayoutKind.Sequential)]
    internal struct RM_UNIQUE_PROCESS
    {
        public int dwProcessId;
        public FILETIME ProcessStartTime;
    }

    internal enum RM_APP_TYPE
    {
        RmUnknownApp = 0,
        RmMainWindow = 1,
        RmOtherWindow = 2,
        RmService = 3,
        RmExplorer = 4,
        RmConsole = 5,
        RmCritical = 1000,
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    internal struct RM_PROCESS_INFO
    {
        public RM_UNIQUE_PROCESS Process;

        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = CCH_RM_MAX_APP_NAME + 1)]
        public string strAppName;

        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = CCH_RM_MAX_SVC_NAME + 1)]
        public string strServiceShortName;

        public RM_APP_TYPE ApplicationType;
        public uint AppStatus;
        public uint TSSessionId;

        [MarshalAs(UnmanagedType.Bool)]
        public bool bRestartable;
    }

    [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    internal static extern int RmStartSession(out uint pSessionHandle, int dwSessionFlags, [Out] char[] strSessionKey);

    [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    internal static extern int RmRegisterResources(
        uint pSessionHandle,
        uint nFiles,
        string[]? rgsFileNames,
        uint nApplications,
        RM_UNIQUE_PROCESS[]? rgApplications,
        uint nServices,
        string[]? rgsServiceNames);

    [DllImport("rstrtmgr.dll", ExactSpelling = true)]
    internal static extern int RmGetList(
        uint dwSessionHandle,
        out uint pnProcInfoNeeded,
        ref uint pnProcInfo,
        [In, Out] RM_PROCESS_INFO[]? rgAffectedApps,
        out uint lpdwRebootReasons);

    [DllImport("rstrtmgr.dll", ExactSpelling = true)]
    internal static extern int RmEndSession(uint pSessionHandle);

    // SHFileOperationW (separate x64 natural alignment vs x86 1-byte pack)
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct SHFILEOPSTRUCTW64
    {
        public IntPtr hwnd;
        public uint wFunc;
        [MarshalAs(UnmanagedType.LPWStr)]
        public string pFrom;
        [MarshalAs(UnmanagedType.LPWStr)]
        public string? pTo;
        public ushort fFlags;
        [MarshalAs(UnmanagedType.Bool)]
        public bool fAnyOperationsAborted;
        public IntPtr hNameMappings;
        [MarshalAs(UnmanagedType.LPWStr)]
        public string? lpszProgressTitle;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode, Pack = 1)]
    private struct SHFILEOPSTRUCTW32
    {
        public IntPtr hwnd;
        public uint wFunc;
        [MarshalAs(UnmanagedType.LPWStr)]
        public string pFrom;
        [MarshalAs(UnmanagedType.LPWStr)]
        public string? pTo;
        public ushort fFlags;
        [MarshalAs(UnmanagedType.Bool)]
        public bool fAnyOperationsAborted;
        public IntPtr hNameMappings;
        [MarshalAs(UnmanagedType.LPWStr)]
        public string? lpszProgressTitle;
    }

    [DllImport("shell32.dll", EntryPoint = "SHFileOperationW", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern int SHFileOperationW64(ref SHFILEOPSTRUCTW64 lpFileOp);

    [DllImport("shell32.dll", EntryPoint = "SHFileOperationW", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern int SHFileOperationW32(ref SHFILEOPSTRUCTW32 lpFileOp);
}
