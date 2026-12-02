namespace AiDiskCleaner.Core.Contracts;

/// <summary>
/// Physical volume scan execution tier selected according to privilege and filesystem capabilities.
/// </summary>
public enum ScanTierMode
{
    MftPrivileged = 0,
    UsnDeltaSync = 1,
    NtQueryDirectoryFallback = 2,
    CachedSnapshot = 3,
}

/// <summary>
/// Immutable row representation of a physical file/directory node from ScanArena / SQLite WAL catalog.
/// </summary>
public sealed record ScannedNodeRecord(
    long NodeId,
    long? ParentId,
    int FileSlot,
    string VolumeSerial,
    string Name,
    string CanonicalPath,
    bool IsDirectory,
    long LogicalBytes,
    long AllocatedBytes,
    long? ExclusiveFreeableBytes,
    long HardlinkSharedBytes,
    long CloudLogicalBytes,
    int FileCount,
    int DirCount,
    long MtimeUtcTicks,
    long AtimeUtcTicks,
    uint FileAttributes,
    uint ReparseTag,
    int LinkCount,
    bool IsCloudPlaceholder,
    bool IsWofCompressed,
    bool IsReparsePoint,
    string? EntityId = null);

/// <summary>
/// Source channel of a live system anchor discovered during sub-200ms anchor collection.
/// </summary>
public enum AnchorKind
{
    Win32RegistryUninstall = 0,
    StoreAppx = 1,
    PackageManager = 2,
    RunningProcess = 3,
    WindowsServiceOrTask = 4,
    ShellShortcut = 5,
}

/// <summary>
/// Installed app, runtime, active process, service, scheduled task, or shortcut anchor.
/// Ghost registry entries have IsGhostRegistry = true and remain strictly read-only in MVP.
/// </summary>
public sealed record LiveAnchorRecord(
    string AnchorId,
    AnchorKind Kind,
    string DisplayName,
    string? Publisher,
    string? Version,
    string? InstallPath,
    string? ExecutablePath,
    string? UninstallCommand = null,
    string? QuietUninstallCommand = null,
    long? EstimatedSizeBytes = null,
    bool IsRunning = false,
    bool IsGhostRegistry = false,
    string? SourceKeyOrPath = null);

/// <summary>
/// Unreadable subtree recorded during Tier-2 non-admin or ACL-restricted directory enumeration.
/// </summary>
public sealed record BlockedSubtreeNotice(
    string CanonicalPath,
    string Reason,
    int Win32ErrorCode);

/// <summary>
/// Complete physical scan result for a single volume with 5-term reconciliation and USN cursor.
/// </summary>
public sealed record VolumeScanSnapshot(
    string ScanId,
    VolumeReconciliation Reconciliation,
    string FileSystemType,
    ScanTierMode TierMode,
    ulong UsnJournalId,
    long NextUsn,
    DateTimeOffset ScannedAtUtc,
    IReadOnlyList<ScannedNodeRecord> RootAndTopNodes,
    IReadOnlyList<BlockedSubtreeNotice> BlockedSubtrees)
{
    // RootAndTopNodes normally contains a preview. Only full catalog hydration sets this flag.
    public bool HasCompleteNodeIndex { get; init; }
}

/// <summary>
/// DP0 full physical scan & SQLite-backed tree query contract implemented by Track 1.
/// </summary>
public interface IVolumeScanEngine : IScanCatalog
{
    Task<VolumeScanSnapshot> ScanVolumeAsync(
        string driveLetterOrRoot,
        bool allowIncrementalUsn,
        IProgress<string>? progress,
        CancellationToken ct);

    Task<IReadOnlyList<ScannedNodeRecord>> GetChildrenAsync(
        string volumeSerial,
        long? parentNodeId,
        int limit,
        CancellationToken ct,
        int offset = 0);

    Task<ScannedNodeRecord?> GetNodeByPathAsync(
        string canonicalPath,
        CancellationToken ct);

    Task<IReadOnlyList<ScannedNodeRecord>> QueryNodesAsync(
        string volumeSerial,
        string? pathPrefix,
        long minAllocatedBytes,
        int limit,
        CancellationToken ct);
}

/// <summary>
/// Sub-200ms 6-channel live anchor collector implemented by Track 1.
/// </summary>
public interface ILiveAnchorCollector : INamed
{
    Task<IReadOnlyList<LiveAnchorRecord>> CollectAnchorsAsync(CancellationToken ct);
}
