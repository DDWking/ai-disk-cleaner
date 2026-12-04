using System.Buffers.Binary;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace AiDiskCleaner.Native;

/// <summary>
/// Safe P/Invoke declarations, NTFS/USN/Tier-2 directory enumeration structures,
/// and Win32 helpers for AiDiskCleaner v4 DP0 physical scan engine.
/// Every handle wrapper uses <see cref="SafeFileHandle"/> and enforces
/// <c>FILE_FLAG_OPEN_NO_RECALL</c> so CFAPI cloud placeholders are never hydrated.
/// </summary>
public static class V4ScanNative
{
    // Access rights
    public const uint GENERIC_READ = 0x80000000u;
    public const uint FILE_LIST_DIRECTORY = 0x00000001u;
    public const uint FILE_READ_ATTRIBUTES = 0x00000080u;
    public const uint SYNCHRONIZE = 0x00100000u;

    // Share modes
    public const uint FILE_SHARE_READ = 0x00000001u;
    public const uint FILE_SHARE_WRITE = 0x00000002u;
    public const uint FILE_SHARE_DELETE = 0x00000004u;
    public const uint FILE_SHARE_ALL = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

    // Creation dispositions
    public const uint OPEN_EXISTING = 3u;

    // File flags
    public const uint FILE_FLAG_OPEN_NO_RECALL = 0x00100000u;
    public const uint FILE_FLAG_OPEN_REPARSE_POINT = 0x00200000u;
    public const uint FILE_FLAG_BACKUP_SEMANTICS = 0x02000000u;
    public const uint FILE_FLAG_SEQUENTIAL_SCAN = 0x08000000u;

    /// <summary>
    /// Mandatory open flags for metadata probing and directory enumeration:
    /// bypasses cloud hydration, avoids reparse traversal, and allows directory/backup opens.
    /// </summary>
    public const uint SAFE_METADATA_OPEN_FLAGS =
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL;

    // Win32 FileAttributes flags (verified against Windows SDK winnt.h 10.0.26100.0)
    public const uint FILE_ATTRIBUTE_HIDDEN = 0x00000002u;
    public const uint FILE_ATTRIBUTE_SYSTEM = 0x00000004u;
    public const uint FILE_ATTRIBUTE_DIRECTORY = 0x00000010u;
    public const uint FILE_ATTRIBUTE_SPARSE_FILE = 0x00000200u;
    public const uint FILE_ATTRIBUTE_REPARSE_POINT = 0x00000400u;
    public const uint FILE_ATTRIBUTE_COMPRESSED = 0x00000800u;
    public const uint FILE_ATTRIBUTE_OFFLINE = 0x00001000u;
    public const uint FILE_ATTRIBUTE_ENCRYPTED = 0x00004000u;
    public const uint FILE_ATTRIBUTE_RECALL_ON_OPEN = 0x00040000u;
    public const uint FILE_ATTRIBUTE_PINNED = 0x00080000u;
    public const uint FILE_ATTRIBUTE_UNPINNED = 0x00100000u;
    public const uint FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS = 0x00400000u;

    // Reparse tags (winnt.h)
    public const uint IO_REPARSE_TAG_MOUNT_POINT = 0xA0000003u;
    public const uint IO_REPARSE_TAG_SYMLINK = 0xA000000Cu;
    public const uint IO_REPARSE_TAG_WOF = 0x80000017u;
    public const uint IO_REPARSE_TAG_CLOUD = 0x9000001Au;
    public const uint IO_REPARSE_TAG_CLOUD_MASK = 0x0000F000u;

    // NTFS & Storage IOCTLs (verified against Windows SDK winioctl.h 10.0.26100.0)
    public const uint FSCTL_GET_NTFS_VOLUME_DATA = 0x00090064u;
    public const uint FSCTL_GET_NTFS_FILE_RECORD = 0x00090068u;
    public const uint FSCTL_GET_RETRIEVAL_POINTERS = 0x00090073u;
    public const uint FSCTL_ENUM_USN_DATA = 0x000900B3u;
    public const uint FSCTL_READ_USN_JOURNAL = 0x000900BBu;
    public const uint FSCTL_QUERY_USN_JOURNAL = 0x000900F4u;
    public const uint IOCTL_STORAGE_QUERY_PROPERTY = 0x002D1400u;

    // Storage property constants
    public const uint StorageDeviceSeekPenaltyProperty = 7u;
    public const uint PropertyStandardQuery = 0u;

    // FILE_ID_TYPE enum
    public const uint FileIdType64 = 0u;
    public const uint ExtendedFileIdType128 = 2u;

    // FILE_INFORMATION_CLASS values for ntdll!NtQueryDirectoryFile
    public const int FileFullDirectoryInformation = 2;
    public const int FileIdExtdDirectoryInformation = 60;

    // FS_INFORMATION_CLASS values for ntdll!NtQueryVolumeInformationFile
    public const int FileFsFullSizeInformationClass = 7;

    // FILE_INFO_BY_HANDLE_CLASS values for kernel32!GetFileInformationByHandleEx
    public const int FileBasicInfoClass = 0;
    public const int FileStandardInfoClass = 1;
    public const int FileNameInfoClass = 2;
    public const int FileCompressionInfoClass = 8;
    public const int FileAttributeTagInfoClass = 9;
    public const int FileIdInfoClass = 18;

    // USN Reason flags
    public const uint USN_REASON_DATA_OVERWRITE = 0x00000001u;
    public const uint USN_REASON_DATA_EXTEND = 0x00000002u;
    public const uint USN_REASON_DATA_TRUNCATION = 0x00000004u;
    public const uint USN_REASON_NAMED_DATA_OVERWRITE = 0x00000010u;
    public const uint USN_REASON_NAMED_DATA_EXTEND = 0x00000020u;
    public const uint USN_REASON_NAMED_DATA_TRUNCATION = 0x00000040u;
    public const uint USN_REASON_FILE_CREATE = 0x00000100u;
    public const uint USN_REASON_FILE_DELETE = 0x00000200u;
    public const uint USN_REASON_RENAME_OLD_NAME = 0x00001000u;
    public const uint USN_REASON_RENAME_NEW_NAME = 0x00002000u;
    public const uint USN_REASON_BASIC_INFO_CHANGE = 0x00008000u;
    public const uint USN_REASON_HARD_LINK_CHANGE = 0x00010000u;
    public const uint USN_REASON_COMPRESSION_CHANGE = 0x00020000u;
    public const uint USN_REASON_REPARSE_POINT_CHANGE = 0x00100000u;
    public const uint USN_REASON_CLOSE = 0x80000000u;

    // NTSTATUS codes
    public const int STATUS_SUCCESS = 0x00000000;
    public const int STATUS_BUFFER_OVERFLOW = unchecked((int)0x80000005);
    public const int STATUS_NO_MORE_FILES = unchecked((int)0x80000006);
    public const int STATUS_INVALID_INFO_CLASS = unchecked((int)0xC0000003);
    public const int STATUS_INVALID_PARAMETER = unchecked((int)0xC000000D);
    public const int STATUS_NO_SUCH_FILE = unchecked((int)0xC000000F);
    public const int STATUS_ACCESS_DENIED = unchecked((int)0xC0000022);
    public const int STATUS_NOT_SUPPORTED = unchecked((int)0xC00000BB);

    // Common Win32 error codes
    public const int ERROR_SUCCESS = 0;
    public const int ERROR_FILE_NOT_FOUND = 2;
    public const int ERROR_PATH_NOT_FOUND = 3;
    public const int ERROR_ACCESS_DENIED = 5;
    public const int ERROR_HANDLE_EOF = 38;
    public const int ERROR_MORE_DATA = 234;
    public const int ERROR_JOURNAL_NOT_ACTIVE = 1179;
    public const int ERROR_JOURNAL_DELETE_IN_PROGRESS = 1178;
    public const int ERROR_JOURNAL_ENTRY_DELETED = 1181;
    public const uint INVALID_FILE_SIZE = 0xFFFFFFFFu;

    // Token privileges
    internal const uint TOKEN_ADJUST_PRIVILEGES = 0x0020u;
    internal const uint TOKEN_QUERY = 0x0008u;
    internal const uint SE_PRIVILEGE_ENABLED = 0x00000002u;

    // =========================================================================
    // P/Invoke Imports
    // =========================================================================

    [DllImport("kernel32.dll", EntryPoint = "CreateFileW", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern SafeFileHandle CreateFileW(
        string lpFileName,
        uint dwDesiredAccess,
        uint dwShareMode,
        IntPtr lpSecurityAttributes,
        uint dwCreationDisposition,
        uint dwFlagsAndAttributes,
        IntPtr hTemplateFile);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool ReadFile(
        SafeFileHandle hFile,
        byte[] lpBuffer,
        uint nNumberOfBytesToRead,
        out uint lpNumberOfBytesRead,
        IntPtr lpOverlapped);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool SetFilePointerEx(
        SafeFileHandle hFile,
        long liDistanceToMove,
        out long lpNewFilePointer,
        uint dwMoveMethod);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool DeviceIoControl(
        SafeFileHandle hDevice,
        uint dwIoControlCode,
        IntPtr lpInBuffer,
        uint nInBufferSize,
        IntPtr lpOutBuffer,
        uint nOutBufferSize,
        out uint lpBytesReturned,
        IntPtr lpOverlapped);

    [DllImport("kernel32.dll", EntryPoint = "DeviceIoControl", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool DeviceIoControlBuffer(
        SafeFileHandle hDevice,
        uint dwIoControlCode,
        IntPtr lpInBuffer,
        uint nInBufferSize,
        byte[] lpOutBuffer,
        uint nOutBufferSize,
        out uint lpBytesReturned,
        IntPtr lpOverlapped);

    [DllImport("kernel32.dll", EntryPoint = "DeviceIoControl", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool DeviceIoControlLongIn(
        SafeFileHandle hDevice,
        uint dwIoControlCode,
        ref long lpInBuffer,
        uint nInBufferSize,
        byte[] lpOutBuffer,
        uint nOutBufferSize,
        out uint lpBytesReturned,
        IntPtr lpOverlapped);

    [DllImport("kernel32.dll", EntryPoint = "DeviceIoControl", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool DeviceIoControlQuerySeekPenalty(
        SafeFileHandle hDevice,
        uint dwIoControlCode,
        ref StoragePropertyQuery lpInBuffer,
        uint nInBufferSize,
        out DeviceSeekPenaltyDescriptor lpOutBuffer,
        uint nOutBufferSize,
        out uint lpBytesReturned,
        IntPtr lpOverlapped);

    [DllImport("kernel32.dll", EntryPoint = "DeviceIoControl", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool DeviceIoControlQueryUsnJournalV0(
        SafeFileHandle hDevice,
        uint dwIoControlCode,
        IntPtr lpInBuffer,
        uint nInBufferSize,
        out UsnJournalDataV0 lpOutBuffer,
        uint nOutBufferSize,
        out uint lpBytesReturned,
        IntPtr lpOverlapped);

    [DllImport("kernel32.dll", EntryPoint = "DeviceIoControl", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool DeviceIoControlQueryUsnJournalV1(
        SafeFileHandle hDevice,
        uint dwIoControlCode,
        IntPtr lpInBuffer,
        uint nInBufferSize,
        out UsnJournalDataV1 lpOutBuffer,
        uint nOutBufferSize,
        out uint lpBytesReturned,
        IntPtr lpOverlapped);

    [DllImport("kernel32.dll", EntryPoint = "DeviceIoControl", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool DeviceIoControlReadUsnJournalV1(
        SafeFileHandle hDevice,
        uint dwIoControlCode,
        ref ReadUsnJournalDataV1 lpInBuffer,
        uint nInBufferSize,
        byte[] lpOutBuffer,
        uint nOutBufferSize,
        out uint lpBytesReturned,
        IntPtr lpOverlapped);

    [DllImport("kernel32.dll", EntryPoint = "DeviceIoControl", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool DeviceIoControlReadUsnJournalV0(
        SafeFileHandle hDevice,
        uint dwIoControlCode,
        ref ReadUsnJournalDataV0 lpInBuffer,
        uint nInBufferSize,
        byte[] lpOutBuffer,
        uint nOutBufferSize,
        out uint lpBytesReturned,
        IntPtr lpOverlapped);

    [DllImport("kernel32.dll", EntryPoint = "DeviceIoControl", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool DeviceIoControlEnumUsnData(
        SafeFileHandle hDevice,
        uint dwIoControlCode,
        ref MftEnumDataV0 lpInBuffer,
        uint nInBufferSize,
        byte[] lpOutBuffer,
        uint nOutBufferSize,
        out uint lpBytesReturned,
        IntPtr lpOverlapped);

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern SafeFileHandle OpenFileById(
        SafeFileHandle hVolumeHint,
        ref FileIdDescriptor lpFileId,
        uint dwDesiredAccess,
        uint dwShareMode,
        IntPtr lpSecurityAttributes,
        uint dwFlagsAndAttributes);

    [DllImport("ntdll.dll")]
    public static extern int NtQueryDirectoryFile(
        SafeFileHandle fileHandle,
        IntPtr eventHandle,
        IntPtr apcRoutine,
        IntPtr apcContext,
        out IoStatusBlock ioStatusBlock,
        byte[] fileInformation,
        uint length,
        int fileInformationClass,
        [MarshalAs(UnmanagedType.U1)] bool returnSingleEntry,
        IntPtr fileName,
        [MarshalAs(UnmanagedType.U1)] bool restartScan);

    [DllImport("ntdll.dll")]
    public static extern int NtQueryVolumeInformationFile(
        SafeFileHandle fileHandle,
        out IoStatusBlock ioStatusBlock,
        out FileFsFullSizeInformation fsInformation,
        uint length,
        int fsInformationClass);

    [DllImport("kernel32.dll", EntryPoint = "GetFileInformationByHandleEx", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool GetFileStandardInfo(
        SafeFileHandle hFile,
        int fileInformationClass,
        out FileStandardInfo lpFileInformation,
        uint dwBufferSize);

    [DllImport("kernel32.dll", EntryPoint = "GetFileInformationByHandleEx", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool GetFileBasicInfo(
        SafeFileHandle hFile,
        int fileInformationClass,
        out FileBasicInfo lpFileInformation,
        uint dwBufferSize);

    [DllImport("kernel32.dll", EntryPoint = "GetFileInformationByHandleEx", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool GetFileAttributeTagInfo(
        SafeFileHandle hFile,
        int fileInformationClass,
        out FileAttributeTagInfo lpFileInformation,
        uint dwBufferSize);

    [DllImport("kernel32.dll", EntryPoint = "GetFileInformationByHandleEx", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool GetFileCompressionInfo(
        SafeFileHandle hFile,
        int fileInformationClass,
        out FileCompressionInfo lpFileInformation,
        uint dwBufferSize);

    [DllImport("kernel32.dll", EntryPoint = "GetFileInformationByHandleEx", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool GetFileIdInfo(
        SafeFileHandle hFile,
        int fileInformationClass,
        out FileIdInfo lpFileInformation,
        uint dwBufferSize);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool GetFileInformationByHandle(
        SafeFileHandle hFile,
        out ByHandleFileInformation lpFileInformation);

    [DllImport("kernel32.dll", EntryPoint = "GetCompressedFileSizeW", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern uint GetCompressedFileSizeW(string lpFileName, out uint lpFileSizeHigh);

    [DllImport("kernel32.dll", EntryPoint = "GetDiskFreeSpaceExW", SetLastError = true, CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool GetDiskFreeSpaceExW(
        string lpDirectoryName,
        out ulong lpFreeBytesAvailableToCaller,
        out ulong lpTotalNumberOfBytes,
        out ulong lpTotalNumberOfFreeBytes);

    [DllImport("kernel32.dll", EntryPoint = "GetVolumeInformationW", SetLastError = true, CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool GetVolumeInformationW(
        string lpRootPathName,
        [Out] char[]? lpVolumeNameBuffer,
        uint nVolumeNameSize,
        out uint lpVolumeSerialNumber,
        out uint lpMaximumComponentLength,
        out uint lpFileSystemFlags,
        [Out] char[]? lpFileSystemNameBuffer,
        uint nFileSystemNameSize);

    [DllImport("kernel32.dll", EntryPoint = "GetFinalPathNameByHandleW", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern uint GetFinalPathNameByHandleW(
        SafeFileHandle hFile,
        [Out] char[] lpszFilePath,
        uint cchFilePath,
        uint dwFlags);

    [DllImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool OpenProcessToken(
        IntPtr processHandle,
        uint desiredAccess,
        out IntPtr tokenHandle);

    [DllImport("advapi32.dll", EntryPoint = "LookupPrivilegeValueW", SetLastError = true, CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool LookupPrivilegeValueW(
        string? lpSystemName,
        string lpName,
        out Luid luid);

    [DllImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool AdjustTokenPrivileges(
        IntPtr tokenHandle,
        [MarshalAs(UnmanagedType.Bool)] bool disableAllPrivileges,
        ref TokenPrivileges newState,
        uint bufferLength,
        IntPtr previousState,
        IntPtr returnLength);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    internal static extern bool CloseHandle(IntPtr hObject);

    // =========================================================================
    // Native Structures (Verified against Windows Kits 10.0.26100.0)
    // =========================================================================

    [StructLayout(LayoutKind.Sequential)]
    public struct IoStatusBlock
    {
        public IntPtr StatusOrPointer;
        public UIntPtr Information;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct FileFsFullSizeInformation
    {
        public long TotalAllocationUnits;
        public long CallerAvailableAllocationUnits;
        public long ActualAvailableAllocationUnits;
        public uint SectorsPerAllocationUnit;
        public uint BytesPerSector;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct FileBasicInfo
    {
        public long CreationTime;
        public long LastAccessTime;
        public long LastWriteTime;
        public long ChangeTime;
        public uint FileAttributes;
        private uint _padding;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct FileStandardInfo
    {
        public long AllocationSize;
        public long EndOfFile;
        public uint NumberOfLinks;
        public byte DeletePending;
        public byte Directory;
        private ushort _padding;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct FileAttributeTagInfo
    {
        public uint FileAttributes;
        public uint ReparseTag;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct FileCompressionInfo
    {
        public long CompressedFileSize;
        public ushort CompressionFormat;
        public byte CompressionUnitShift;
        public byte ChunkShift;
        public byte ClusterShift;
        private byte _reserved0;
        private byte _reserved1;
        private byte _reserved2;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct FileId128
    {
        public ulong Low;
        public ulong High;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct FileIdInfo
    {
        public ulong VolumeSerialNumber;
        public FileId128 FileId;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct Win32FileTime
    {
        public uint LowDateTime;
        public uint HighDateTime;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct ByHandleFileInformation
    {
        public uint FileAttributes;
        public Win32FileTime CreationTime;
        public Win32FileTime LastAccessTime;
        public Win32FileTime LastWriteTime;
        public uint VolumeSerialNumber;
        public uint FileSizeHigh;
        public uint FileSizeLow;
        public uint NumberOfLinks;
        public uint FileIndexHigh;
        public uint FileIndexLow;
    }

    [StructLayout(LayoutKind.Explicit, Size = 24)]
    public struct FileIdDescriptor
    {
        [FieldOffset(0)] public uint Size;
        [FieldOffset(4)] public uint Type;
        [FieldOffset(8)] public ulong FileIdLow;
        [FieldOffset(16)] public ulong FileIdHigh;

        public static FileIdDescriptor FromFileId64(ulong fileId) => new()
        {
            Size = 24u,
            Type = FileIdType64,
            FileIdLow = fileId,
            FileIdHigh = 0UL,
        };

        public static FileIdDescriptor FromFileId128(ulong low, ulong high) => new()
        {
            Size = 24u,
            Type = ExtendedFileIdType128,
            FileIdLow = low,
            FileIdHigh = high,
        };
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct NtfsVolumeData
    {
        public long VolumeSerialNumber;
        public long NumberSectors;
        public long TotalClusters;
        public long FreeClusters;
        public long TotalReserved;
        public int BytesPerSector;
        public int BytesPerCluster;
        public int BytesPerFileRecordSegment;
        public int ClustersPerFileRecordSegment;
        public long MftValidDataLength;
        public long MftStartLcn;
        public long Mft2StartLcn;
        public long MftZoneStart;
        public long MftZoneEnd;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct NtfsFileRecordInput
    {
        public long FileReferenceNumber;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct UsnJournalDataV0
    {
        public ulong UsnJournalId;
        public long FirstUsn;
        public long NextUsn;
        public long LowestValidUsn;
        public long MaxUsn;
        public ulong MaximumSize;
        public ulong AllocationDelta;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct UsnJournalDataV1
    {
        public ulong UsnJournalId;
        public long FirstUsn;
        public long NextUsn;
        public long LowestValidUsn;
        public long MaxUsn;
        public ulong MaximumSize;
        public ulong AllocationDelta;
        public ushort MinSupportedMajorVersion;
        public ushort MaxSupportedMajorVersion;
        private uint _padding;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct ReadUsnJournalDataV0
    {
        public long StartUsn;
        public uint ReasonMask;
        public uint ReturnOnlyOnClose;
        public ulong Timeout;
        public ulong BytesToWaitFor;
        public ulong UsnJournalId;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct ReadUsnJournalDataV1
    {
        public long StartUsn;
        public uint ReasonMask;
        public uint ReturnOnlyOnClose;
        public ulong Timeout;
        public ulong BytesToWaitFor;
        public ulong UsnJournalId;
        public ushort MinMajorVersion;
        public ushort MaxMajorVersion;
        private uint _padding;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct MftEnumDataV0
    {
        public ulong StartFileReferenceNumber;
        public long LowUsn;
        public long HighUsn;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct StoragePropertyQuery
    {
        public uint PropertyId;
        public uint QueryType;
        public uint AdditionalParameters;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct DeviceSeekPenaltyDescriptor
    {
        public uint Version;
        public uint Size;
        public byte IncursSeekPenalty;
        private byte _pad1;
        private byte _pad2;
        private byte _pad3;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct Luid
    {
        public uint LowPart;
        public int HighPart;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct LuidAndAttributes
    {
        public Luid Luid;
        public uint Attributes;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct TokenPrivileges
    {
        public uint PrivilegeCount;
        public LuidAndAttributes Privileges;
    }

    // =========================================================================
    // Classification & Safe Managed Helpers
    // =========================================================================

    /// <summary>
    /// Matches specifically the Windows CFAPI cloud reparse-tag family
    /// (<c>IO_REPARSE_TAG_CLOUD</c> <c>0x9000001A</c> through <c>IO_REPARSE_TAG_CLOUD_F</c> <c>0x9000F01A</c>),
    /// avoiding unrelated tags like <c>IO_REPARSE_TAG_PROJFS</c> (<c>0x9000001C</c>).
    /// </summary>
    public static bool IsCloudReparseTag(uint reparseTag)
        => (reparseTag & ~IO_REPARSE_TAG_CLOUD_MASK) == IO_REPARSE_TAG_CLOUD;

    /// <summary>
    /// Returns true if the attribute flags or reparse tag identify a CFAPI cloud placeholder/item.
    /// </summary>
    public static bool IsCloudPlaceholder(uint fileAttributes, uint reparseTag)
    {
        if ((fileAttributes & (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_RECALL_ON_OPEN)) != 0)
        {
            return true;
        }

        return IsCloudReparseTag(reparseTag);
    }

    /// <summary>
    /// Returns true when a CFAPI cloud file is dehydrated / online-only (occupying 0 local allocated bytes).
    /// Locally hydrated cloud files (whether explicitly <c>PINNED</c> or hydrated on open without <c>PINNED</c>)
    /// return <c>false</c> so their real physical clusters on disk remain accurately accounted.
    /// </summary>
    public static bool IsDehydratedCloudPlaceholder(uint fileAttributes, uint reparseTag)
    {
        if ((fileAttributes & (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_RECALL_ON_OPEN)) != 0)
        {
            return true;
        }

        if (IsCloudReparseTag(reparseTag))
        {
            bool hasOfflineOrUnpinned = (fileAttributes & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_UNPINNED)) != 0;
            bool isPinned = (fileAttributes & FILE_ATTRIBUTE_PINNED) != 0;
            if (hasOfflineOrUnpinned && !isPinned)
            {
                return true;
            }
        }

        return false;
    }

    /// <summary>
    /// Returns true when a CFAPI cloud item is locally hydrated (either pinned or hydrated-on-open)
    /// and its physical allocated bytes represent real local disk clusters.
    /// </summary>
    public static bool IsLocallyHydratedCloudFile(uint fileAttributes, uint reparseTag)
        => IsCloudPlaceholder(fileAttributes, reparseTag) && !IsDehydratedCloudPlaceholder(fileAttributes, reparseTag);

    public static bool IsWofCompressed(uint reparseTag) => reparseTag == IO_REPARSE_TAG_WOF;

    /// <summary>
    /// Normalizes NTFS resident inline allocation (reported by Win32/NTFS as &lt; cluster size)
    /// to 0 separately reclaimable cluster bytes so Tier-2 and USN replay match Tier-1 MFT accounting.
    /// </summary>
    public static long NormalizeResidentAllocation(
        long allocatedBytes,
        int bytesPerCluster,
        uint fileAttributes,
        bool isWofCompressed,
        bool isNtfsVolume)
    {
        if (!isNtfsVolume || allocatedBytes <= 0 || bytesPerCluster <= 0)
        {
            return Math.Max(0L, allocatedBytes);
        }

        if (isWofCompressed ||
            (fileAttributes & (FILE_ATTRIBUTE_SPARSE_FILE | FILE_ATTRIBUTE_COMPRESSED)) != 0)
        {
            return allocatedBytes;
        }

        // Resident files stored inline inside the MFT record report allocation < BytesPerCluster (e.g. 8..700 B)
        return allocatedBytes < bytesPerCluster ? 0L : allocatedBytes;
    }

    public static string ToExtendedPath(string path)
    {
        if (string.IsNullOrEmpty(path))
        {
            return path;
        }

        if (path.StartsWith(@"\\?\", StringComparison.Ordinal) ||
            path.StartsWith(@"\\.\", StringComparison.Ordinal))
        {
            return path;
        }

        if (path.StartsWith(@"\\", StringComparison.Ordinal))
        {
            return @"\\?\UNC\" + path[2..];
        }

        return @"\\?\" + path;
    }

    /// <summary>
    /// Opens a file or directory for metadata inspection without triggering cloud hydration
    /// or following reparse points.
    /// </summary>
    public static SafeFileHandle OpenMetadataHandle(string path, uint desiredAccess = FILE_READ_ATTRIBUTES)
    {
        return CreateFileW(
            ToExtendedPath(path),
            desiredAccess,
            FILE_SHARE_ALL,
            IntPtr.Zero,
            OPEN_EXISTING,
            SAFE_METADATA_OPEN_FLAGS,
            IntPtr.Zero);
    }

    /// <summary>
    /// Opens a directory handle suitable for synchronous <see cref="NtQueryDirectoryFile"/> calls.
    /// </summary>
    public static SafeFileHandle OpenDirectoryForQuery(string path)
    {
        return CreateFileW(
            ToExtendedPath(path),
            FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            FILE_SHARE_ALL,
            IntPtr.Zero,
            OPEN_EXISTING,
            SAFE_METADATA_OPEN_FLAGS,
            IntPtr.Zero);
    }

    /// <summary>
    /// Probes <see cref="FileStandardInfo"/> (including <c>NumberOfLinks</c> and <c>AllocationSize</c>)
    /// safely without hydrating cloud files.
    /// </summary>
    public static bool TryProbeStandardInfo(string path, out FileStandardInfo info)
    {
        info = default;
        using var handle = OpenMetadataHandle(path, FILE_READ_ATTRIBUTES);
        if (handle.IsInvalid)
        {
            return false;
        }

        return GetFileStandardInfo(handle, FileStandardInfoClass, out info, (uint)Marshal.SizeOf<FileStandardInfo>());
    }

    /// <summary>
    /// Probes both <see cref="FileStandardInfo"/> and 128-bit/64-bit FileId in a single safe handle open
    /// (used to recover file identity when class-60 directory enumeration falls back to class-2).
    /// </summary>
    public static bool TryProbeStandardAndFileId(
        string path,
        out FileStandardInfo stdInfo,
        out ulong fileIdLow,
        out ulong fileIdHigh,
        out bool hasFileId)
    {
        stdInfo = default;
        fileIdLow = 0UL;
        fileIdHigh = 0UL;
        hasFileId = false;

        using var handle = OpenMetadataHandle(path, FILE_READ_ATTRIBUTES);
        if (handle.IsInvalid)
        {
            return false;
        }

        bool gotStd = GetFileStandardInfo(handle, FileStandardInfoClass, out stdInfo, (uint)Marshal.SizeOf<FileStandardInfo>());

        if (GetFileIdInfo(handle, FileIdInfoClass, out var idInfo, (uint)Marshal.SizeOf<FileIdInfo>()))
        {
            fileIdLow = idInfo.FileId.Low;
            fileIdHigh = idInfo.FileId.High;
            hasFileId = fileIdLow != 0UL || fileIdHigh != 0UL;
        }
        else if (GetFileInformationByHandle(handle, out var byHandle))
        {
            fileIdLow = ((ulong)byHandle.FileIndexHigh << 32) | byHandle.FileIndexLow;
            fileIdHigh = 0UL;
            hasFileId = fileIdLow != 0UL;
            if (!gotStd)
            {
                stdInfo = new FileStandardInfo
                {
                    NumberOfLinks = byHandle.NumberOfLinks,
                    EndOfFile = unchecked((long)(((ulong)byHandle.FileSizeHigh << 32) | byHandle.FileSizeLow)),
                    Directory = (byte)((byHandle.FileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0 ? 1 : 0),
                };
                gotStd = true;
            }
        }

        return gotStd || hasFileId;
    }

    internal static bool ResolveAttributeTagFallback(
        bool tagSucceeded,
        int lastWin32Error,
        uint tagAttributes,
        uint tagReparseTag,
        uint knownAttributes,
        out uint attributes,
        out uint reparseTag)
    {
        if (tagSucceeded)
        {
            attributes = tagAttributes;
            reparseTag = tagReparseTag;
            return true;
        }

        // FAT32/exFAT return ERROR_INVALID_PARAMETER (87), ERROR_NOT_SUPPORTED (50),
        // or ERROR_INVALID_FUNCTION (1) for FileAttributeTagInfo because reparse tags do not exist there.
        // Fail closed when a reparse attribute is set or the failure is an access/handle error.
        if (lastWin32Error is 87 or 50 or 1 && (knownAttributes & FILE_ATTRIBUTE_REPARSE_POINT) == 0)
        {
            attributes = knownAttributes;
            reparseTag = 0u;
            return true;
        }

        attributes = 0u;
        reparseTag = 0u;
        return false;
    }

    public static bool TryGetAttributeTagOrFallback(
        SafeFileHandle handle,
        uint knownAttributes,
        out uint attributes,
        out uint reparseTag)
    {
        if (GetFileAttributeTagInfo(handle, FileAttributeTagInfoClass, out var tag, (uint)Marshal.SizeOf<FileAttributeTagInfo>()))
        {
            return ResolveAttributeTagFallback(true, 0, tag.FileAttributes, tag.ReparseTag, knownAttributes, out attributes, out reparseTag);
        }

        int err = Marshal.GetLastWin32Error();
        return ResolveAttributeTagFallback(false, err, 0u, 0u, knownAttributes, out attributes, out reparseTag);
    }

    /// <summary>
    /// Reads physical on-disk compressed/sparse size via <c>GetCompressedFileSizeW</c>.
    /// Callers MUST NOT call this on unhydrated cloud placeholders without guarding first.
    /// </summary>
    public static bool TryGetCompressedSize(string path, out long compressedBytes)
    {
        compressedBytes = 0;
        uint low = GetCompressedFileSizeW(ToExtendedPath(path), out uint high);
        if (low == INVALID_FILE_SIZE && Marshal.GetLastWin32Error() != ERROR_SUCCESS)
        {
            return false;
        }

        compressedBytes = unchecked((long)(((ulong)high << 32) | low));
        return compressedBytes >= 0;
    }

    /// <summary>
    /// Queries <c>IOCTL_STORAGE_QUERY_PROPERTY (StorageDeviceSeekPenaltyProperty)</c>
    /// to detect whether the backing volume incurs rotational seek penalties (HDD vs SSD/NVMe).
    /// Returns <c>null</c> when the query is unsupported (e.g., network share or virtual volume).
    /// </summary>
    public static bool? TryQueryHasSeekPenalty(string driveLetterOrRoot)
    {
        string? drive = ExtractDrivePrefix(driveLetterOrRoot);
        if (drive == null)
        {
            return null;
        }

        string devicePath = @"\\.\" + drive;
        using var handle = CreateFileW(
            devicePath,
            0u, // Metadata query only — works without elevated privileges
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            IntPtr.Zero,
            OPEN_EXISTING,
            0u,
            IntPtr.Zero);

        if (handle.IsInvalid)
        {
            return null;
        }

        var query = new StoragePropertyQuery
        {
            PropertyId = StorageDeviceSeekPenaltyProperty,
            QueryType = PropertyStandardQuery,
            AdditionalParameters = 0u,
        };

        bool ok = DeviceIoControlQuerySeekPenalty(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            ref query,
            (uint)Marshal.SizeOf<StoragePropertyQuery>(),
            out DeviceSeekPenaltyDescriptor desc,
            (uint)Marshal.SizeOf<DeviceSeekPenaltyDescriptor>(),
            out uint returned,
            IntPtr.Zero);

        if (!ok || returned < 9)
        {
            return null;
        }

        return desc.IncursSeekPenalty != 0;
    }

    public static bool TryQueryNtfsVolumeData(SafeFileHandle volumeHandle, out NtfsVolumeData data)
    {
        data = default;
        int size = Marshal.SizeOf<NtfsVolumeData>();
        IntPtr ptr = Marshal.AllocHGlobal(size);
        try
        {
            bool ok = DeviceIoControl(
                volumeHandle,
                FSCTL_GET_NTFS_VOLUME_DATA,
                IntPtr.Zero,
                0u,
                ptr,
                (uint)size,
                out _,
                IntPtr.Zero);
            if (!ok)
            {
                return false;
            }

            data = Marshal.PtrToStructure<NtfsVolumeData>(ptr);
            return data.BytesPerCluster > 0 && data.BytesPerFileRecordSegment >= 512;
        }
        finally
        {
            Marshal.FreeHGlobal(ptr);
        }
    }

    public static bool TryQueryUsnJournal(SafeFileHandle volumeHandle, out UsnJournalDataV1 journal, out int win32Error)
    {
        journal = default;
        win32Error = 0;

        bool ok = DeviceIoControlQueryUsnJournalV1(
            volumeHandle,
            FSCTL_QUERY_USN_JOURNAL,
            IntPtr.Zero,
            0u,
            out journal,
            (uint)Marshal.SizeOf<UsnJournalDataV1>(),
            out _,
            IntPtr.Zero);

        if (ok)
        {
            return true;
        }

        bool okV0 = DeviceIoControlQueryUsnJournalV0(
            volumeHandle,
            FSCTL_QUERY_USN_JOURNAL,
            IntPtr.Zero,
            0u,
            out UsnJournalDataV0 v0,
            (uint)Marshal.SizeOf<UsnJournalDataV0>(),
            out _,
            IntPtr.Zero);

        if (okV0)
        {
            journal = new UsnJournalDataV1
            {
                UsnJournalId = v0.UsnJournalId,
                FirstUsn = v0.FirstUsn,
                NextUsn = v0.NextUsn,
                LowestValidUsn = v0.LowestValidUsn,
                MaxUsn = v0.MaxUsn,
                MaximumSize = v0.MaximumSize,
                AllocationDelta = v0.AllocationDelta,
                MinSupportedMajorVersion = 2,
                MaxSupportedMajorVersion = 2,
            };
            return true;
        }

        win32Error = Marshal.GetLastWin32Error();
        return false;
    }

    public static bool TryGetVolumeInfo(
        string driveRootWithSlash,
        out string volumeSerialHex,
        out string fileSystemName)
    {
        volumeSerialHex = string.Empty;
        fileSystemName = "UNKNOWN";

        var volName = new char[261];
        var fsName = new char[64];
        bool ok = GetVolumeInformationW(
            driveRootWithSlash,
            volName,
            (uint)volName.Length,
            out uint serial,
            out _,
            out _,
            fsName,
            (uint)fsName.Length);

        if (!ok)
        {
            return false;
        }

        volumeSerialHex = $"{serial:X8}";
        int nullIdx = Array.IndexOf(fsName, '\0');
        fileSystemName = nullIdx >= 0 ? new string(fsName, 0, nullIdx) : new string(fsName).TrimEnd('\0');
        if (string.IsNullOrWhiteSpace(fileSystemName))
        {
            fileSystemName = "UNKNOWN";
        }

        return true;
    }

    /// <summary>
    /// Reads physically consistent volume capacity, used bytes, free bytes, and cluster size.
    /// Prefers <c>NtQueryVolumeInformationFile(FileFsFullSizeInformation)</c> which reports
    /// volume-wide physical allocation units immune to per-user Windows disk quota distortion,
    /// falling back to quota-consistent <c>GetDiskFreeSpaceExW</c> metrics when unavailable.
    /// </summary>
    public static bool TryGetDiskFreeSpace(
        string directoryPath,
        out long totalCapacityBytes,
        out long totalUsedBytes,
        out long freeBytes)
        => TryGetDiskSpaceAndClusterSize(directoryPath, out totalCapacityBytes, out totalUsedBytes, out freeBytes, out _);

    public static bool TryGetDiskSpaceAndClusterSize(
        string directoryPath,
        out long totalCapacityBytes,
        out long totalUsedBytes,
        out long freeBytes,
        out int bytesPerCluster)
    {
        totalCapacityBytes = 0L;
        totalUsedBytes = 0L;
        freeBytes = 0L;
        bytesPerCluster = 4096;

        // 1. Prefer NtQueryVolumeInformationFile(FileFsFullSizeInformation): volume-wide physical totals
        using (SafeFileHandle dirHandle = OpenMetadataHandle(directoryPath, FILE_READ_ATTRIBUTES))
        {
            if (!dirHandle.IsInvalid)
            {
                int status = NtQueryVolumeInformationFile(
                    dirHandle,
                    out _,
                    out FileFsFullSizeInformation fsInfo,
                    (uint)Marshal.SizeOf<FileFsFullSizeInformation>(),
                    FileFsFullSizeInformationClass);

                if (status == STATUS_SUCCESS &&
                    fsInfo.TotalAllocationUnits > 0 &&
                    fsInfo.SectorsPerAllocationUnit > 0 &&
                    fsInfo.BytesPerSector > 0)
                {
                    long bpc = (long)fsInfo.SectorsPerAllocationUnit * fsInfo.BytesPerSector;
                    if (bpc > 0 && bpc <= int.MaxValue)
                    {
                        bytesPerCluster = (int)bpc;
                    }

                    ulong cap = (ulong)fsInfo.TotalAllocationUnits * (ulong)bpc;
                    ulong actualFree = (ulong)Math.Max(0L, fsInfo.ActualAvailableAllocationUnits) * (ulong)bpc;
                    totalCapacityBytes = unchecked((long)Math.Min(cap, (ulong)long.MaxValue));
                    freeBytes = unchecked((long)Math.Min(actualFree, (ulong)totalCapacityBytes));
                    totalUsedBytes = Math.Max(0L, totalCapacityBytes - freeBytes);
                    return true;
                }
            }
        }

        // 2. Fallback: GetDiskFreeSpaceExW using compatible caller-scoped (total, callerFree)
        // when per-user disk quotas make totalNumberOfBytes < totalNumberOfFreeBytes
        if (!GetDiskFreeSpaceExW(directoryPath, out ulong callerFree, out ulong total, out ulong volumeFree))
        {
            return false;
        }

        ulong compatibleFree = volumeFree > total ? Math.Min(callerFree, total) : volumeFree;
        totalCapacityBytes = unchecked((long)Math.Min(total, (ulong)long.MaxValue));
        freeBytes = unchecked((long)Math.Min(compatibleFree, (ulong)totalCapacityBytes));
        totalUsedBytes = Math.Max(0L, totalCapacityBytes - freeBytes);
        return true;
    }

    /// <summary>
    /// Best-effort enables SeBackupPrivilege for raw volume / $MFT reads when elevated.
    /// </summary>
    public static void TryEnableBackupPrivilege()
    {
        IntPtr tokenPtr = IntPtr.Zero;
        try
        {
            using var proc = System.Diagnostics.Process.GetCurrentProcess();
            if (!OpenProcessToken(proc.Handle, TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, out tokenPtr) ||
                tokenPtr == IntPtr.Zero)
            {
                return;
            }

            if (!LookupPrivilegeValueW(null, "SeBackupPrivilege", out Luid luid))
            {
                return;
            }

            var tp = new TokenPrivileges
            {
                PrivilegeCount = 1u,
                Privileges = new LuidAndAttributes
                {
                    Luid = luid,
                    Attributes = SE_PRIVILEGE_ENABLED,
                },
            };

            AdjustTokenPrivileges(tokenPtr, false, ref tp, 0u, IntPtr.Zero, IntPtr.Zero);
        }
        catch
        {
            // Non-admin processes simply continue without backup privilege.
        }
        finally
        {
            if (tokenPtr != IntPtr.Zero)
            {
                CloseHandle(tokenPtr);
            }
        }
    }

    /// <summary>
    /// Extracts a drive prefix like "C:" from "C", "C:", "C:\", or "C:\Users\...".
    /// </summary>
    public static string? ExtractDrivePrefix(string pathOrDrive)
    {
        if (string.IsNullOrWhiteSpace(pathOrDrive))
        {
            return null;
        }

        string trimmed = pathOrDrive.Trim();
        if (trimmed.StartsWith(@"\\?\", StringComparison.Ordinal) ||
            trimmed.StartsWith(@"\\.\", StringComparison.Ordinal))
        {
            trimmed = trimmed[4..];
        }

        if (trimmed.Length == 1 && char.IsAsciiLetter(trimmed[0]))
        {
            return $"{char.ToUpperInvariant(trimmed[0])}:";
        }

        if (trimmed.Length >= 2 && char.IsAsciiLetter(trimmed[0]) && trimmed[1] == ':')
        {
            return $"{char.ToUpperInvariant(trimmed[0])}:";
        }

        return null;
    }

    /// <summary>
    /// Parses a single <c>FILE_ID_EXTD_DIR_INFO</c> (class 60) entry from a raw buffer slice.
    /// </summary>
    public static bool TryReadFileIdExtdDirEntry(
        ReadOnlySpan<byte> buffer,
        int offset,
        out DirectoryEntryInfo entry,
        out int nextEntryOffset)
    {
        entry = default;
        nextEntryOffset = 0;

        if (offset < 0 || offset + 0x58 > buffer.Length)
        {
            return false;
        }

        ReadOnlySpan<byte> s = buffer[offset..];
        nextEntryOffset = unchecked((int)BinaryPrimitives.ReadUInt32LittleEndian(s));
        long atime = BinaryPrimitives.ReadInt64LittleEndian(s[0x10..]);
        long mtime = BinaryPrimitives.ReadInt64LittleEndian(s[0x18..]);
        long endOfFile = BinaryPrimitives.ReadInt64LittleEndian(s[0x28..]);
        long allocationSize = BinaryPrimitives.ReadInt64LittleEndian(s[0x30..]);
        uint fileAttributes = BinaryPrimitives.ReadUInt32LittleEndian(s[0x38..]);
        uint fileNameLengthBytes = BinaryPrimitives.ReadUInt32LittleEndian(s[0x3C..]);
        uint reparseTag = BinaryPrimitives.ReadUInt32LittleEndian(s[0x44..]);
        ulong fileIdLow = BinaryPrimitives.ReadUInt64LittleEndian(s[0x48..]);
        ulong fileIdHigh = BinaryPrimitives.ReadUInt64LittleEndian(s[0x50..]);

        if (fileNameLengthBytes > (uint)(s.Length - 0x58) || (fileNameLengthBytes & 1u) != 0)
        {
            return false;
        }

        string name = System.Text.Encoding.Unicode.GetString(s.Slice(0x58, (int)fileNameLengthBytes));
        entry = new DirectoryEntryInfo(
            Name: name,
            FileIdLow: fileIdLow,
            FileIdHigh: fileIdHigh,
            HasValidFileId: fileIdLow != 0UL || fileIdHigh != 0UL,
            EndOfFile: Math.Max(0L, endOfFile),
            AllocationSize: Math.Max(0L, allocationSize),
            LastWriteFileTime: mtime,
            LastAccessFileTime: atime,
            FileAttributes: fileAttributes,
            ReparsePointTag: (fileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0 ? reparseTag : 0u);
        return true;
    }

    /// <summary>
    /// Parses a single <c>FILE_FULL_DIR_INFO</c> (class 2) fallback entry from a raw buffer slice.
    /// </summary>
    public static bool TryReadFileFullDirEntry(
        ReadOnlySpan<byte> buffer,
        int offset,
        out DirectoryEntryInfo entry,
        out int nextEntryOffset)
    {
        entry = default;
        nextEntryOffset = 0;

        if (offset < 0 || offset + 0x44 > buffer.Length)
        {
            return false;
        }

        ReadOnlySpan<byte> s = buffer[offset..];
        nextEntryOffset = unchecked((int)BinaryPrimitives.ReadUInt32LittleEndian(s));
        long atime = BinaryPrimitives.ReadInt64LittleEndian(s[0x10..]);
        long mtime = BinaryPrimitives.ReadInt64LittleEndian(s[0x18..]);
        long endOfFile = BinaryPrimitives.ReadInt64LittleEndian(s[0x28..]);
        long allocationSize = BinaryPrimitives.ReadInt64LittleEndian(s[0x30..]);
        uint fileAttributes = BinaryPrimitives.ReadUInt32LittleEndian(s[0x38..]);
        uint fileNameLengthBytes = BinaryPrimitives.ReadUInt32LittleEndian(s[0x3C..]);
        uint eaSizeOrReparse = BinaryPrimitives.ReadUInt32LittleEndian(s[0x40..]);

        if (fileNameLengthBytes > (uint)(s.Length - 0x44) || (fileNameLengthBytes & 1u) != 0)
        {
            return false;
        }

        string name = System.Text.Encoding.Unicode.GetString(s.Slice(0x44, (int)fileNameLengthBytes));
        entry = new DirectoryEntryInfo(
            Name: name,
            FileIdLow: 0UL,
            FileIdHigh: 0UL,
            HasValidFileId: false,
            EndOfFile: Math.Max(0L, endOfFile),
            AllocationSize: Math.Max(0L, allocationSize),
            LastWriteFileTime: mtime,
            LastAccessFileTime: atime,
            FileAttributes: fileAttributes,
            ReparsePointTag: (fileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0 ? eaSizeOrReparse : 0u);
        return true;
    }

    public readonly record struct DirectoryEntryInfo(
        string Name,
        ulong FileIdLow,
        ulong FileIdHigh,
        bool HasValidFileId,
        long EndOfFile,
        long AllocationSize,
        long LastWriteFileTime,
        long LastAccessFileTime,
        uint FileAttributes,
        uint ReparsePointTag);

    /// <summary>
    /// Converts a Windows FILETIME (100ns ticks since 1601-01-01 UTC) to CLR UTC ticks (since 0001-01-01 UTC).
    /// Returns 0 for invalid/empty FILETIMEs without throwing.
    /// </summary>
    public static long FileTimeToUtcTicks(long fileTime)
    {
        if (fileTime <= 0)
        {
            return 0L;
        }

        const long fileTimeOffsetTicks = 504_911_232_000_000_000L; // 1601-01-01T00:00:00Z
        const long maxUtcTicks = 3_155_378_975_999_999_999L;       // DateTime.MaxValue.Ticks
        if (fileTime > maxUtcTicks - fileTimeOffsetTicks)
        {
            return 0L;
        }

        return fileTime + fileTimeOffsetTicks;
    }
}
