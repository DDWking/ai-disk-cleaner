using System.Collections.Concurrent;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Storage;
using AiDiskCleaner.Native;
using Microsoft.Win32.SafeHandles;

namespace AiDiskCleaner.Core.Scan;

public sealed record InMemoryVolumeScanResult(VolumeScanSnapshot Snapshot, ScanArena Arena);

public sealed class InMemoryVolumeScanService : IVolumeScanEngine
{
    private const int MftReadBlockSize = 16 * 1024 * 1024;
    private const ulong NtfsRootRecordNumber = 5;
    private const ulong NtfsExtendRecordNumber = 11;
    private const ulong NtfsFirstUserRecordNumber = 16;
    private readonly SqliteCatalogStore? _catalogStore;
    private readonly Tier2DirectoryScanner _tier2Scanner = new();
    private readonly Tier2ScanOptions _tier2Options;
    private readonly ConcurrentDictionary<string, VolumeLiveSession> _liveSessions = new(StringComparer.OrdinalIgnoreCase);

    public string Name => nameof(InMemoryVolumeScanService);

    public InMemoryVolumeScanService(SqliteCatalogStore? catalogStore = null, Tier2ScanOptions? tier2Options = null)
    {
        _catalogStore = catalogStore;
        _catalogStore?.InitializeSchema();
        _tier2Options = tier2Options ?? new Tier2ScanOptions();
    }

    public async Task<InMemoryVolumeScanResult> ScanVolumeWithArenaAsync(
        string driveLetterOrRoot,
        IProgress<string>? progress = null,
        CancellationToken ct = default)
    {
        if (string.IsNullOrWhiteSpace(driveLetterOrRoot))
            throw new ArgumentException("Drive letter or root path must be provided.", nameof(driveLetterOrRoot));
        ct.ThrowIfCancellationRequested();

        string root = ScanArena.NormalizeRootPath(driveLetterOrRoot);
        if (!Directory.Exists(root))
            throw new DirectoryNotFoundException($"Scan root does not exist: {root}");
        string drive = V4ScanNative.ExtractDrivePrefix(root) ?? "UNKNOWN:";
        string driveRoot = drive.Length == 2 && drive[1] == ':' ? drive + "\\" : root;
        bool fullDrive = drive.Length == 2 && string.Equals(root, driveRoot, StringComparison.OrdinalIgnoreCase);
        bool haveVolumeInfo = V4ScanNative.TryGetVolumeInfo(driveRoot, out string serialHex, out string fsType);
        string baseSerial = haveVolumeInfo ? $"{drive[0]}-{serialHex}" : $"VOL-{ComputeStableHexHash(driveRoot)}";
        string volumeSerial = fullDrive ? baseSerial : $"{baseSerial}:SCOPE:{ComputeStableHexHash(root)}";
        bool isNtfs = string.Equals(fsType, "NTFS", StringComparison.OrdinalIgnoreCase);
        V4ScanNative.TryGetDiskSpaceAndClusterSize(root, out long totalCapacity, out long totalUsed, out long freeBytes, out int bytesPerCluster);
        string scanId = $"scan_{DateTimeOffset.UtcNow:yyyyMMddHHmmssfff}_{Guid.NewGuid():N}";

        if (fullDrive && isNtfs)
        {
            V4ScanNative.TryEnableBackupPrivilege();
            using SafeFileHandle volumeHandle = OpenVolumeReadHandle(drive);
            if (!volumeHandle.IsInvalid && V4ScanNative.TryQueryNtfsVolumeData(volumeHandle, out var ntfs))
            {
                ScanArena? arena = null;
                try
                {
                    progress?.Report($"Reading raw $MFT for {drive}...");
                    arena = await Task.Run(
                        () => ScanMftPrivileged(volumeHandle, ntfs, volumeSerial, drive, root, progress, ct), ct)
                        .ConfigureAwait(false);
                }
                catch (OperationCanceledException) { throw; }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or Win32Exception)
                {
                    progress?.Report($"Raw $MFT scan unavailable ({ex.Message}); falling back to Tier-2 NtQueryDirectoryFile.");
                }

                if (arena is not null)
                {
                    if (ntfs.TotalClusters > 0 && ntfs.BytesPerCluster > 0)
                    {
                        long ntfsCapacity = ntfs.TotalClusters * (long)ntfs.BytesPerCluster;
                        long ntfsFree = Math.Max(0L, ntfs.FreeClusters) * ntfs.BytesPerCluster;
                        if (ntfsCapacity > 0)
                        {
                            totalCapacity = ntfsCapacity;
                            freeBytes = Math.Min(ntfsFree, ntfsCapacity);
                            totalUsed = Math.Max(0L, totalCapacity - freeBytes);
                        }
                    }

                    long reserved = Math.Max(0L, ntfs.TotalReserved) * ntfs.BytesPerCluster;
                    var reconciliation = arena.BuildReconciliation(totalCapacity, totalUsed, freeBytes, reserved);
                    DateTimeOffset scannedAt = DateTimeOffset.UtcNow;
                    var snapshot = new VolumeScanSnapshot(scanId, reconciliation, fsType, ScanTierMode.MftPrivileged,
                        0, 0, scannedAt, arena.BuildRootAndTopNodes(i => i, 64), Array.Empty<BlockedSubtreeNotice>());
                    var result = new InMemoryVolumeScanResult(snapshot, arena);
                    _liveSessions[volumeSerial] = new VolumeLiveSession(snapshot, arena);
                    await SaveVolumeSummaryAsync(reconciliation, fsType, scannedAt, ct).ConfigureAwait(false);
                    progress?.Report($"MFT scan complete for {drive}: {arena.NodeCount:N0} nodes resident in memory.");
                    return result;
                }
            }
        }

        progress?.Report($"Starting Tier-2 NtQueryDirectoryFile scan on {root}...");
        Tier2ScanResult tier2 = await Task.Run(
            () => _tier2Scanner.Scan(root, volumeSerial, drive, _tier2Options, progress, ct, bytesPerCluster, isNtfs), ct)
            .ConfigureAwait(false);
        var tier2Reconciliation = tier2.Arena.BuildReconciliation(totalCapacity, totalUsed, freeBytes);
        DateTimeOffset tier2ScannedAt = DateTimeOffset.UtcNow;
        var tier2Snapshot = new VolumeScanSnapshot(scanId, tier2Reconciliation, fsType,
            ScanTierMode.NtQueryDirectoryFallback, 0, 0, tier2ScannedAt,
            tier2.Arena.BuildRootAndTopNodes(i => i, 64), tier2.BlockedSubtrees);
        var tier2Result = new InMemoryVolumeScanResult(tier2Snapshot, tier2.Arena);
        _liveSessions[volumeSerial] = new VolumeLiveSession(tier2Snapshot, tier2.Arena);
        await SaveVolumeSummaryAsync(tier2Reconciliation, fsType, tier2ScannedAt, ct).ConfigureAwait(false);
        progress?.Report($"Tier-2 scan complete for {root}: {tier2.Arena.NodeCount:N0} nodes resident in memory.");
        return tier2Result;
    }

    public async Task<VolumeScanSnapshot> ScanVolumeAsync(
        string driveLetterOrRoot, bool allowIncrementalUsn, IProgress<string>? progress, CancellationToken ct)
    {
        _ = allowIncrementalUsn;
        return (await ScanVolumeWithArenaAsync(driveLetterOrRoot, progress, ct).ConfigureAwait(false)).Snapshot;
    }

    public bool TryGetLiveArena(string volumeSerial, out ScanArena? arena)
    {
        if (_liveSessions.TryGetValue(volumeSerial, out var session))
        {
            arena = session.Arena;
            return true;
        }
        arena = null;
        return false;
    }

    public static IReadOnlyList<ScannedNodeRecord> GetChildren(ScanArena arena, int parentNodeIdx, int limit = 0, int offset = 0)
    {
        ArgumentNullException.ThrowIfNull(arena);
        ArgumentOutOfRangeException.ThrowIfNegative(limit);
        ArgumentOutOfRangeException.ThrowIfNegative(offset);
        if ((uint)parentNodeIdx >= (uint)arena.NodeCount)
            throw new ArgumentOutOfRangeException(nameof(parentNodeIdx));

        var children = new List<ScannedNodeRecord>();
        for (int child = arena.GetFirstChild(parentNodeIdx); child >= 0; child = arena.GetNextSibling(child))
            children.Add(arena.BuildNodeRecord(child, child, parentNodeIdx));
        children.Sort(CompareNodes);
        if (offset >= children.Count) return Array.Empty<ScannedNodeRecord>();
        return children.Skip(offset).Take(limit == 0 ? int.MaxValue : limit).ToArray();
    }

    public static ScannedNodeRecord? ResolveNodeByPath(ScanArena arena, string canonicalPath)
    {
        ArgumentNullException.ThrowIfNull(arena);
        if (arena.RootNodeIdx < 0 || string.IsNullOrWhiteSpace(canonicalPath)) return null;
        string path = ScanArena.NormalizeRootPath(canonicalPath);
        string root = arena.RootCanonicalPath;
        if (string.Equals(path, root, StringComparison.OrdinalIgnoreCase))
            return arena.BuildNodeRecord(arena.RootNodeIdx, arena.RootNodeIdx, null);
        string prefix = root.EndsWith('\\') ? root : root + "\\";
        if (!path.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)) return null;

        int current = arena.RootNodeIdx;
        foreach (string segment in path[prefix.Length..].Split('\\', StringSplitOptions.RemoveEmptyEntries))
        {
            int match = -1;
            for (int child = arena.GetFirstChild(current); child >= 0; child = arena.GetNextSibling(child))
            {
                if (string.Equals(arena.GetNodeName(child), segment, StringComparison.OrdinalIgnoreCase))
                {
                    match = child;
                    break;
                }
            }
            if (match < 0) return null;
            current = match;
        }
        return arena.BuildNodeRecord(current, current, arena.GetParentNodeIdx(current) < 0 ? null : arena.GetParentNodeIdx(current));
    }

    public Task<IReadOnlyList<ScannedNodeRecord>> GetChildrenAsync(
        string volumeSerial, long? parentNodeId, int limit, CancellationToken ct, int offset = 0)
    {
        ct.ThrowIfCancellationRequested();
        ArgumentOutOfRangeException.ThrowIfNegative(limit);
        ArgumentOutOfRangeException.ThrowIfNegative(offset);
        if (!_liveSessions.TryGetValue(volumeSerial, out var session))
            return Task.FromResult<IReadOnlyList<ScannedNodeRecord>>(Array.Empty<ScannedNodeRecord>());
        if (parentNodeId.HasValue && (parentNodeId.Value < 0 || parentNodeId.Value >= session.Arena.NodeCount))
            return Task.FromResult<IReadOnlyList<ScannedNodeRecord>>(Array.Empty<ScannedNodeRecord>());
        int parent = parentNodeId.HasValue ? (int)parentNodeId.Value : session.Arena.RootNodeIdx;
        return Task.FromResult(GetChildren(session.Arena, parent, limit, offset));
    }

    public Task<ScannedNodeRecord?> GetNodeByPathAsync(string canonicalPath, CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        string path = ScanArena.NormalizeRootPath(canonicalPath);
        VolumeLiveSession? best = null;
        int bestRootLength = -1;
        foreach (var session in _liveSessions.Values)
        {
            string root = session.Arena.RootCanonicalPath;
            string prefix = root.EndsWith('\\') ? root : root + "\\";
            if ((string.Equals(path, root, StringComparison.OrdinalIgnoreCase) ||
                 path.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)) && root.Length > bestRootLength)
            {
                best = session;
                bestRootLength = root.Length;
            }
        }
        return Task.FromResult(best is null ? null : ResolveNodeByPath(best.Arena, path));
    }

    public Task<IReadOnlyList<ScannedNodeRecord>> QueryNodesAsync(
        string volumeSerial, string? pathPrefix, long minAllocatedBytes, int limit, CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        ArgumentOutOfRangeException.ThrowIfNegative(limit);
        if (!_liveSessions.TryGetValue(volumeSerial, out var session))
            return Task.FromResult<IReadOnlyList<ScannedNodeRecord>>(Array.Empty<ScannedNodeRecord>());
        string? prefix = string.IsNullOrWhiteSpace(pathPrefix) ? null : ScanArena.NormalizeRootPath(pathPrefix);
        var nodes = new List<ScannedNodeRecord>();
        for (int i = 0; i < session.Arena.NodeCount; i++)
        {
            if ((i & 0xFFF) == 0) ct.ThrowIfCancellationRequested();
            int parent = session.Arena.GetParentNodeIdx(i);
            var node = session.Arena.BuildNodeRecord(i, i, parent < 0 ? null : parent);
            if (node.AllocatedBytes >= minAllocatedBytes && (prefix is null || IsWithinPathPrefix(node.CanonicalPath, prefix)))
                nodes.Add(node);
        }
        nodes.Sort(CompareNodes);
        if (limit > 0 && nodes.Count > limit) nodes.RemoveRange(limit, nodes.Count - limit);
        return Task.FromResult<IReadOnlyList<ScannedNodeRecord>>(nodes);
    }

    public async Task<VolumeReconciliation?> GetVolumeReconciliationAsync(string volumeSerial, CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        if (_liveSessions.TryGetValue(volumeSerial, out var session)) return session.Snapshot.Reconciliation;
        if (_catalogStore is null) return null;

        using var conn = _catalogStore.OpenConnection();
        using var cmd = conn.CreateCommand();
        cmd.CommandText = """
            SELECT drive_letter, total_capacity_bytes, total_used_bytes, free_bytes,
                   deduped_mft_allocated_bytes, system_reserved_bytes, quarantine_pending_bytes,
                   hardlink_inflation_saved_bytes, cloud_placeholder_logical_bytes
            FROM volumes WHERE vol_serial = $serial;
            """;
        cmd.Parameters.AddWithValue("$serial", volumeSerial);
        using var reader = await cmd.ExecuteReaderAsync(ct).ConfigureAwait(false);
        if (!await reader.ReadAsync(ct).ConfigureAwait(false)) return null;
        return new VolumeReconciliation(volumeSerial, reader.GetString(0), reader.GetInt64(1), reader.GetInt64(2),
            reader.GetInt64(3), reader.GetInt64(4), reader.GetInt64(5), reader.GetInt64(6),
            reader.GetInt64(7), reader.GetInt64(8));
    }

    private async Task SaveVolumeSummaryAsync(VolumeReconciliation reconciliation, string fsType, DateTimeOffset scannedAt, CancellationToken ct)
    {
        if (_catalogStore is null) return;
        using var conn = _catalogStore.OpenConnection();
        using var cmd = conn.CreateCommand();
        cmd.CommandText = """
            INSERT INTO volumes (
                vol_serial, drive_letter, fs_type, total_capacity_bytes, total_used_bytes, free_bytes,
                deduped_mft_allocated_bytes, system_reserved_bytes, quarantine_pending_bytes, unindexed_gap_bytes,
                hardlink_inflation_saved_bytes, cloud_placeholder_logical_bytes, usn_journal_id, last_usn, scanned_at_utc)
            VALUES ($serial, $drive, $fs, $capacity, $used, $free, $deduped, $reserved, $quarantine, $gap,
                    $hardlink, $cloud, 0, 0, $scanned)
            ON CONFLICT(vol_serial) DO UPDATE SET
                drive_letter=excluded.drive_letter, fs_type=excluded.fs_type,
                total_capacity_bytes=excluded.total_capacity_bytes, total_used_bytes=excluded.total_used_bytes,
                free_bytes=excluded.free_bytes, deduped_mft_allocated_bytes=excluded.deduped_mft_allocated_bytes,
                system_reserved_bytes=excluded.system_reserved_bytes, quarantine_pending_bytes=excluded.quarantine_pending_bytes,
                unindexed_gap_bytes=excluded.unindexed_gap_bytes, hardlink_inflation_saved_bytes=excluded.hardlink_inflation_saved_bytes,
                cloud_placeholder_logical_bytes=excluded.cloud_placeholder_logical_bytes,
                usn_journal_id=0, last_usn=0, scanned_at_utc=excluded.scanned_at_utc;
            """;
        cmd.Parameters.AddWithValue("$serial", reconciliation.VolumeSerial);
        cmd.Parameters.AddWithValue("$drive", reconciliation.DriveLetter);
        cmd.Parameters.AddWithValue("$fs", fsType);
        cmd.Parameters.AddWithValue("$capacity", reconciliation.TotalCapacityBytes);
        cmd.Parameters.AddWithValue("$used", reconciliation.TotalUsedBytes);
        cmd.Parameters.AddWithValue("$free", reconciliation.FreeBytes);
        cmd.Parameters.AddWithValue("$deduped", reconciliation.DedupedMftAllocatedBytes);
        cmd.Parameters.AddWithValue("$reserved", reconciliation.SystemReservedBytes);
        cmd.Parameters.AddWithValue("$quarantine", reconciliation.QuarantinePendingBytes);
        cmd.Parameters.AddWithValue("$gap", reconciliation.UnindexedGapBytes);
        cmd.Parameters.AddWithValue("$hardlink", reconciliation.HardlinkInflationSavedBytes);
        cmd.Parameters.AddWithValue("$cloud", reconciliation.CloudPlaceholderLogicalBytes);
        cmd.Parameters.AddWithValue("$scanned", scannedAt.ToString("O"));
        await cmd.ExecuteNonQueryAsync(ct).ConfigureAwait(false);
    }

    private static ScanArena ScanMftPrivileged(
        SafeFileHandle volumeHandle, V4ScanNative.NtfsVolumeData volume, string serial, string drive, string root,
        IProgress<string>? progress, CancellationToken ct)
    {
        int recordSize = volume.BytesPerFileRecordSegment;
        int bytesPerCluster = volume.BytesPerCluster;
        long mftLength = volume.MftValidDataLength;
        if (recordSize < 512 || bytesPerCluster <= 0 || mftLength <= 0)
            throw new IOException("Invalid FSCTL_GET_NTFS_VOLUME_DATA values for $MFT scan.");
        int estimatedRecords = (int)Math.Clamp(mftLength / recordSize, 1024, 32_000_000);
        var records = new ParsedMftRecord?[estimatedRecords];
        var extensions = new List<ParsedMftRecord>(4096);
        var buffer = new byte[MftReadBlockSize];
        ulong recordNumber = 0;
        long totalBytesRead = 0;
        int validCount = 0;

        void EnsureCapacity(ulong record)
        {
            if (record < (ulong)records.Length) return;
            if (record >= int.MaxValue) throw new IOException("$MFT contains more records than the in-memory index supports.");
            Array.Resize(ref records, (int)Math.Max((long)records.Length * 2, (long)record + 8192));
        }

        void ParseChunk(int bytesRead)
        {
            for (int pos = 0; pos + recordSize <= bytesRead; pos += recordSize)
            {
                EnsureCapacity(recordNumber);
                var raw = buffer.AsSpan(pos, recordSize);
                ParsedMftRecord? parsed = MftRecordParser.ParseRecord(raw, recordNumber, bytesPerCluster, out bool usaMismatch, false);
                if (usaMismatch)
                {
                    byte[]? fresh = TryReadSingleNtfsRecord(volumeHandle, recordNumber, recordSize);
                    if (fresh is not null)
                        parsed = MftRecordParser.ParseRecord(fresh, recordNumber, bytesPerCluster, out _, false);
                }
                if (parsed is not null)
                {
                    if (parsed.IsExtensionRecord) extensions.Add(parsed);
                    else { records[(int)recordNumber] = parsed; validCount++; }
                }
                recordNumber++;
            }
            if (progress is not null && (recordNumber & 0xFFFF) == 0)
                progress.Report($"Parsing $MFT: {validCount:N0} active records ({recordNumber:N0} scanned)");
        }

        var mftId = V4ScanNative.FileIdDescriptor.FromFileId64(0);
        using SafeFileHandle mft = V4ScanNative.OpenFileById(volumeHandle, ref mftId, V4ScanNative.GENERIC_READ,
            V4ScanNative.FILE_SHARE_ALL, IntPtr.Zero,
            V4ScanNative.FILE_FLAG_BACKUP_SEMANTICS | V4ScanNative.FILE_FLAG_SEQUENTIAL_SCAN);
        if (mft.IsInvalid) throw new IOException($"Unable to open raw $MFT by file ID (Win32 {Marshal.GetLastWin32Error()}).");

        while (totalBytesRead < mftLength)
        {
            ct.ThrowIfCancellationRequested();
            int request = (int)Math.Min(buffer.Length, mftLength - totalBytesRead);
            if (!V4ScanNative.ReadFile(mft, buffer, (uint)request, out uint read, IntPtr.Zero))
            {
                int error = Marshal.GetLastWin32Error();
                if (error == V4ScanNative.ERROR_HANDLE_EOF) break;
                throw new IOException($"$MFT sequential ReadFile failed at record {recordNumber} (Win32 {error}).");
            }
            if (read == 0) break;
            if (read % recordSize != 0)
                throw new IOException($"$MFT read returned unaligned {read} bytes (< recordSize {recordSize}).");
            totalBytesRead += read;
            ParseChunk((int)read);
        }
        if (totalBytesRead < mftLength)
            throw new IOException($"Incomplete $MFT read: read {totalBytesRead:N0} of {mftLength:N0} expected bytes.");

        int totalRecords = (int)Math.Min((ulong)records.Length, recordNumber);
        foreach (var ext in extensions)
            if (ext.BaseRecordNumber < (ulong)totalRecords && records[(int)ext.BaseRecordNumber] is { } baseRecord)
                baseRecord.MergeExtension(ext);
        for (int i = 0; i < totalRecords; i++) records[i]?.FinalizeMetrics();
        return BuildArenaFromParsedMft(records, totalRecords, serial, drive, root, ct);
    }

    internal static ScanArena BuildArenaFromParsedMft(
        ParsedMftRecord?[] records, int totalRecords, string serial, string drive, string root, CancellationToken ct = default)
    {
        var arena = new ScanArena(serial, drive, root, Math.Max(64, totalRecords), Math.Max(64, totalRecords));
        ParsedMftRecord? rootRecord = NtfsRootRecordNumber < (ulong)totalRecords ? records[(int)NtfsRootRecordNumber] : null;
        int rootNode = arena.AddRootNode(rootRecord?.FullFileReferenceNumber ?? NtfsRootRecordNumber, 0,
            rootRecord?.MtimeUtcTicks ?? 0, rootRecord?.AtimeUtcTicks ?? 0,
            (rootRecord?.FileAttributes ?? 0) | V4ScanNative.FILE_ATTRIBUTE_DIRECTORY);
        var childDirectories = new Dictionary<ulong, List<(ulong Record, string Name)>>();
        for (int i = 0; i < totalRecords; i++)
        {
            var record = records[i];
            if (record is null) continue;
            foreach (var link in record.NameLinks)
            {
                if (link.ParentRecordNumber < (ulong)totalRecords && records[(int)link.ParentRecordNumber] is { } parent &&
                    parent.FullFileReferenceNumber != link.ParentFileReference)
                    throw new IOException("An MFT name refers to a recycled parent directory.");
                if (!record.IsDirectory || (ulong)i == NtfsRootRecordNumber || link.ParentRecordNumber == (ulong)i) continue;
                if (!childDirectories.TryGetValue(link.ParentRecordNumber, out var list))
                    childDirectories[link.ParentRecordNumber] = list = new List<(ulong, string)>(4);
                list.Add(((ulong)i, link.Name));
            }
        }

        var directoryNodes = new Dictionary<ulong, int> { [NtfsRootRecordNumber] = rootNode };
        var systemDirectories = new HashSet<ulong> { NtfsExtendRecordNumber };
        var queue = new Queue<ulong>();
        queue.Enqueue(NtfsRootRecordNumber);
        while (queue.Count > 0)
        {
            ct.ThrowIfCancellationRequested();
            ulong parentRecord = queue.Dequeue();
            if (!childDirectories.TryGetValue(parentRecord, out var children)) continue;
            foreach (var (childRecord, name) in children)
            {
                if (directoryNodes.ContainsKey(childRecord) || records[(int)childRecord] is not { } record) continue;
                bool system = systemDirectories.Contains(parentRecord) ||
                    (childRecord < NtfsFirstUserRecordNumber && childRecord != NtfsRootRecordNumber);
                if (system) systemDirectories.Add(childRecord);
                int slot = arena.GetOrAddFileSlot(record.FullFileReferenceNumber, 0, true, true, 0, 0, 0,
                    record.MtimeUtcTicks, record.AtimeUtcTicks, record.FileAttributes | V4ScanNative.FILE_ATTRIBUTE_DIRECTORY,
                    record.ReparseTag, Math.Max(1, record.NameLinks.Count), true, record.IsCloudPlaceholder, false, system);
                directoryNodes[childRecord] = arena.AddTreeLink(directoryNodes[parentRecord], slot, name);
                queue.Enqueue(childRecord);
            }
        }

        for (int i = 0; i < totalRecords; i++)
        {
            if ((i & 0xFFFF) == 0) ct.ThrowIfCancellationRequested();
            var record = records[i];
            if (record is null || record.IsDirectory) continue;
            bool system = (ulong)i < NtfsFirstUserRecordNumber ||
                (record.NameLinks.Count > 0 && record.NameLinks.All(link => systemDirectories.Contains(link.ParentRecordNumber)));
            int slot = arena.GetOrAddFileSlot(record.FullFileReferenceNumber, 0, true, false, record.LogicalSize,
                record.AllocatedBytes, record.CloudLogicalBytes, record.MtimeUtcTicks, record.AtimeUtcTicks,
                record.FileAttributes, record.ReparseTag, Math.Max(1, record.NameLinks.Count), true,
                record.IsCloudPlaceholder, record.IsWofCompressed, system);
            if (system) continue;
            foreach (var link in record.NameLinks)
                if (directoryNodes.TryGetValue(link.ParentRecordNumber, out int parentNode))
                    arena.AddTreeLink(parentNode, slot, link.Name);
        }
        arena.ComputeRollups();
        return arena;
    }

    private static byte[]? TryReadSingleNtfsRecord(SafeFileHandle volumeHandle, ulong recordNumber, int recordSize)
    {
        var input = new V4ScanNative.NtfsFileRecordInput { FileReferenceNumber = unchecked((long)recordNumber) };
        int inputSize = Marshal.SizeOf<V4ScanNative.NtfsFileRecordInput>();
        int outputSize = recordSize + 64;
        IntPtr inputPtr = Marshal.AllocHGlobal(inputSize);
        IntPtr outputPtr = Marshal.AllocHGlobal(outputSize);
        try
        {
            Marshal.StructureToPtr(input, inputPtr, false);
            bool ok = V4ScanNative.DeviceIoControl(volumeHandle, V4ScanNative.FSCTL_GET_NTFS_FILE_RECORD,
                inputPtr, (uint)inputSize, outputPtr, (uint)outputSize, out uint returned, IntPtr.Zero);
            if (!ok || returned < 12) return null;
            ulong returnedRecord = unchecked((ulong)Marshal.ReadInt64(outputPtr)) & 0x0000FFFFFFFFFFFFUL;
            int length = Marshal.ReadInt32(outputPtr, 8);
            if (returnedRecord != (recordNumber & 0x0000FFFFFFFFFFFFUL) || length <= 0 || length > (int)returned - 12)
                return null;
            var data = new byte[recordSize];
            Marshal.Copy(IntPtr.Add(outputPtr, 12), data, 0, Math.Min(recordSize, length));
            return data;
        }
        finally { Marshal.FreeHGlobal(inputPtr); Marshal.FreeHGlobal(outputPtr); }
    }

    private static SafeFileHandle OpenVolumeReadHandle(string drive) => V4ScanNative.CreateFileW(
        @"\\.\" + drive.TrimEnd('\\'), V4ScanNative.GENERIC_READ,
        V4ScanNative.FILE_SHARE_READ | V4ScanNative.FILE_SHARE_WRITE, IntPtr.Zero,
        V4ScanNative.OPEN_EXISTING, V4ScanNative.FILE_FLAG_SEQUENTIAL_SCAN, IntPtr.Zero);

    private static int CompareNodes(ScannedNodeRecord left, ScannedNodeRecord right)
    {
        int size = right.AllocatedBytes.CompareTo(left.AllocatedBytes);
        return size != 0 ? size : StringComparer.OrdinalIgnoreCase.Compare(left.Name, right.Name);
    }

    private static bool IsWithinPathPrefix(string path, string prefix) =>
        string.Equals(path, prefix, StringComparison.OrdinalIgnoreCase) ||
        path.StartsWith(prefix.EndsWith('\\') ? prefix : prefix + "\\", StringComparison.OrdinalIgnoreCase);

    private static string ComputeStableHexHash(string value) =>
        Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(value.Trim().ToUpperInvariant())).AsSpan(0, 6));

    private sealed record VolumeLiveSession(VolumeScanSnapshot Snapshot, ScanArena Arena);
}
