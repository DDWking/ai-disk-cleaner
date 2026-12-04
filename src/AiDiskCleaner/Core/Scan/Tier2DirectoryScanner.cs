using System.Collections.Concurrent;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Native;
using Microsoft.Win32.SafeHandles;

namespace AiDiskCleaner.Core.Scan;

/// <summary>
/// Configuration options for Tier-2 <c>NtQueryDirectoryFile</c> scanning.
/// </summary>
public sealed record Tier2ScanOptions(
    long LinkCountProbeThresholdBytes = 1024L * 1024L,
    int? MaxConcurrencyOverride = null,
    int EnumerationBufferBytes = 64 * 1024,
    bool ProbeDuplicateObservedFileIds = true);

/// <summary>
/// Result produced by <see cref="Tier2DirectoryScanner"/>.
/// </summary>
public sealed record Tier2ScanResult(
    ScanArena Arena,
    IReadOnlyList<BlockedSubtreeNotice> BlockedSubtrees,
    int ConcurrencyUsed,
    bool UsedExtendedFileIdClass);

/// <summary>
/// Tier-2 high-speed non-admin / non-NTFS / scoped-directory scanner powered by
/// <c>ntdll!NtQueryDirectoryFile(FileIdExtdDirectoryInformation = 60)</c> with automatic
/// fallback to <c>FileFullDirectoryInformation (2)</c>, SSD vs HDD concurrency scaling via
/// <c>IOCTL_STORAGE_QUERY_PROPERTY(StorageDeviceSeekPenaltyProperty)</c>,
/// reparse/cloud safety guards, resident-file cluster normalization, and lazy
/// <c>FileStandardInfo.NumberOfLinks</c> + FileId probing.
/// </summary>
public sealed class Tier2DirectoryScanner
{
    public Tier2ScanResult Scan(
        string rootPath,
        string volumeSerial,
        string driveLetter,
        Tier2ScanOptions? options = null,
        IProgress<string>? progress = null,
        CancellationToken ct = default,
        int bytesPerCluster = 0,
        bool isNtfsVolume = true)
    {
        options ??= new Tier2ScanOptions();
        string normalizedRoot = ScanArena.NormalizeRootPath(rootPath);
        using var rootChain = ScanPathSafety.OpenDirectory(normalizedRoot);
        string? physicalDrive = V4ScanNative.ExtractDrivePrefix(normalizedRoot);
        if (!string.Equals(physicalDrive, driveLetter.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase)
            || !V4ScanNative.TryGetVolumeInfo(physicalDrive + "\\", out var serial, out _)
            || !serial.Equals(rootChain.VolumeSerial.ToString("X8"), StringComparison.OrdinalIgnoreCase))
            throw new IOException("Tier-2 root handle does not belong to the requested volume.");

        if (bytesPerCluster <= 0)
        {
            V4ScanNative.TryGetDiskSpaceAndClusterSize(normalizedRoot, out _, out _, out _, out bytesPerCluster);
        }

        int concurrency = ResolveConcurrency(normalizedRoot, options.MaxConcurrencyOverride);
        var arena = new ScanArena(volumeSerial, driveLetter, normalizedRoot);

        ulong rootIdLow = 0UL;
        ulong rootIdHigh = 0UL;
        long rootMtime = 0L;
        long rootAtime = 0L;
        uint rootAttrs = V4ScanNative.FILE_ATTRIBUTE_DIRECTORY;
        ProbeRootMetadata(rootChain.RootHandle, ref rootIdLow, ref rootIdHigh, ref rootMtime, ref rootAtime, ref rootAttrs);
        int rootNodeIdx = arena.AddRootNode(rootIdLow, rootIdHigh, rootMtime, rootAtime, rootAttrs);

        var blocked = new ConcurrentBag<BlockedSubtreeNotice>();
        var queue = new ConcurrentQueue<(int NodeIdx, string DirPath)>();
        queue.Enqueue((rootNodeIdx, normalizedRoot));

        int pendingDirs = 1;
        int dirsProcessed = 0;
        int filesDiscovered = 0;
        int useFullInfoFallback = 0;
        int bufferSize = Math.Clamp(options.EnumerationBufferBytes, 16 * 1024, 256 * 1024);

        var arenaLock = new object();
        using var workSignal = new SemaphoreSlim(1);

        var multiLinkProbeQueue = new ConcurrentQueue<(int FileSlot, string FilePath)>();
        var probedSlots = new ConcurrentDictionary<int, byte>();

        void WorkerLoop()
        {
            byte[] buffer = new byte[bufferSize];
            var localEntries = new List<ScannedChild>(128);

            while (true)
            {
                if (ct.IsCancellationRequested)
                {
                    return;
                }

                if (!queue.TryDequeue(out var current))
                {
                    if (Volatile.Read(ref pendingDirs) == 0)
                    {
                        return;
                    }

                    try
                    {
                        workSignal.Wait(25, ct);
                    }
                    catch (OperationCanceledException)
                    {
                        return;
                    }

                    continue;
                }

                try
                {
                    localEntries.Clear();
                    EnumerateDirectory(
                        current.DirPath,
                        buffer,
                        bytesPerCluster,
                        isNtfsVolume,
                        ref useFullInfoFallback,
                        localEntries,
                        out int win32Err,
                        out string? errorReason,
                        ct);

                    if (win32Err != 0)
                    {
                        blocked.Add(new BlockedSubtreeNotice(
                            current.DirPath,
                            errorReason ?? new Win32Exception(win32Err).Message,
                            win32Err));

                        lock (arenaLock)
                        {
                            arena.MarkBlockedSubtree(current.NodeIdx);
                        }
                    }
                    else if (localEntries.Count > 0)
                    {
                        int newDirs = 0;
                        int newFiles = 0;

                        // File-level WOF/sparse/LinkCount/FileId probes outside the arena lock
                        for (int i = 0; i < localEntries.Count; i++)
                        {
                            ct.ThrowIfCancellationRequested();
                            ScannedChild item = localEntries[i];
                            if (item.IsDirectory)
                            {
                                continue;
                            }

                            if (!item.IsDehydratedCloud)
                            {
                                bool needsCompressedProbe =
                                    item.IsWofCompressed ||
                                    (item.FileAttributes & (V4ScanNative.FILE_ATTRIBUTE_SPARSE_FILE | V4ScanNative.FILE_ATTRIBUTE_COMPRESSED)) != 0;

                                if (needsCompressedProbe &&
                                    V4ScanNative.TryGetCompressedSize(item.FullPath, out long compressedBytes))
                                {
                                    item = item with { AllocatedSize = compressedBytes };
                                }

                                bool shouldProbeStandard =
                                    options.LinkCountProbeThresholdBytes >= 0 &&
                                    item.AllocatedSize >= options.LinkCountProbeThresholdBytes;

                                // On class-2 fallback (!HasValidFileId), recover FileId alongside NumberOfLinks
                                if (shouldProbeStandard || (!item.HasValidFileId && item.AllocatedSize > 0))
                                {
                                    if (!item.HasValidFileId)
                                    {
                                        if (V4ScanNative.TryProbeStandardAndFileId(
                                                item.FullPath,
                                                out var stdInfo,
                                                out ulong idLo,
                                                out ulong idHi,
                                                out bool hasId))
                                        {
                                            item = item with
                                            {
                                                FileIdLow = hasId ? idLo : item.FileIdLow,
                                                FileIdHigh = hasId ? idHi : item.FileIdHigh,
                                                HasValidFileId = hasId || item.HasValidFileId,
                                                LinkCount = stdInfo.NumberOfLinks > 0 ? (int)stdInfo.NumberOfLinks : item.LinkCount,
                                                IsLinkCountKnown = stdInfo.NumberOfLinks > 0 || item.IsLinkCountKnown,
                                            };
                                        }
                                    }
                                    else if (V4ScanNative.TryProbeStandardInfo(item.FullPath, out var stdInfo))
                                    {
                                        item = item with
                                        {
                                            LinkCount = (int)Math.Max(1u, stdInfo.NumberOfLinks),
                                            IsLinkCountKnown = true,
                                        };
                                    }
                                }
                            }

                            localEntries[i] = item;
                        }

                        lock (arenaLock)
                        {
                            for (int i = 0; i < localEntries.Count; i++)
                            {
                                ScannedChild item = localEntries[i];
                                int slot = arena.GetOrAddFileSlot(
                                    fileIdLow: item.FileIdLow,
                                    fileIdHigh: item.FileIdHigh,
                                    hasValidFileId: item.HasValidFileId,
                                    isDirectory: item.IsDirectory,
                                    logicalSize: item.LogicalSize,
                                    allocatedSize: item.AllocatedSize,
                                    cloudLogicalSize: item.CloudLogicalSize,
                                    mtimeUtcTicks: item.MtimeUtcTicks,
                                    atimeUtcTicks: item.AtimeUtcTicks,
                                    fileAttributes: item.FileAttributes,
                                    reparseTag: item.ReparseTag,
                                    linkCount: item.LinkCount,
                                    isLinkCountKnown: item.IsLinkCountKnown,
                                    isCloudPlaceholder: item.IsCloudPlaceholder,
                                    isWofCompressed: item.IsWofCompressed,
                                    isSystemMeta: false);

                                int nodeIdx = arena.AddTreeLink(current.NodeIdx, slot, item.Name);

                                if (item.IsDirectory)
                                {
                                    if (item.IsCloudPlaceholder)
                                    {
                                        // Cloud-tagged dir may contain locally pinned/hydrated files;
                                        // mark it unscanned so callers distinguish it from an empty folder.
                                        arena.MarkBlockedSubtree(nodeIdx);
                                        blocked.Add(new BlockedSubtreeNotice(
                                            item.FullPath,
                                            "Cloud placeholder directory skipped to prevent recall",
                                            0));
                                    }
                                    else if (!item.IsReparsePoint)
                                    {
                                        Interlocked.Increment(ref pendingDirs);
                                        queue.Enqueue((nodeIdx, item.FullPath));
                                        newDirs++;
                                    }
                                }
                                else
                                {
                                    newFiles++;
                                    if (options.ProbeDuplicateObservedFileIds &&
                                        !item.IsDehydratedCloud &&
                                        !arena.IsSlotLinkCountKnown(slot) &&
                                        arena.GetSlotObservedLinks(slot) >= 2 &&
                                        probedSlots.TryAdd(slot, 0))
                                    {
                                        multiLinkProbeQueue.Enqueue((slot, item.FullPath));
                                    }
                                }
                            }
                        }

                        if (newDirs > 0)
                        {
                            workSignal.Release(Math.Min(newDirs, concurrency));
                        }

                        if (newFiles > 0)
                        {
                            int totalFiles = Interlocked.Add(ref filesDiscovered, newFiles);
                            int totalDirs = Interlocked.Increment(ref dirsProcessed);
                            if (progress != null && (totalDirs % 128 == 0 || totalFiles % 2000 < newFiles))
                            {
                                progress.Report($"Tier-2 scanning {normalizedRoot}: {totalFiles:N0} files, {totalDirs:N0} dirs");
                            }
                        }
                    }
                }
                finally
                {
                    if (Interlocked.Decrement(ref pendingDirs) == 0)
                    {
                        workSignal.Release(concurrency);
                    }
                }
            }
        }

        if (concurrency <= 1)
        {
            WorkerLoop();
        }
        else
        {
            var tasks = new Task[concurrency];
            for (int i = 0; i < concurrency; i++)
            {
                tasks[i] = Task.Run(WorkerLoop, CancellationToken.None);
            }

            try
            {
                // Always wait for all worker tasks to exit before disposing workSignal
                Task.WaitAll(tasks);
            }
            catch (AggregateException ag) when (ag.InnerExceptions.All(e => e is OperationCanceledException))
            {
                ct.ThrowIfCancellationRequested();
            }
        }

        ct.ThrowIfCancellationRequested();

        while (multiLinkProbeQueue.TryDequeue(out var probeItem))
        {
            ct.ThrowIfCancellationRequested();
            if (V4ScanNative.TryProbeStandardInfo(probeItem.FilePath, out var stdInfo) &&
                stdInfo.NumberOfLinks > 0)
            {
                arena.UpdateKnownLinkCount(probeItem.FileSlot, (int)stdInfo.NumberOfLinks);
            }
        }

        arena.ComputeRollups();

        var blockedList = blocked.ToList();
        blockedList.Sort((a, b) => string.Compare(a.CanonicalPath, b.CanonicalPath, StringComparison.OrdinalIgnoreCase));

        return new Tier2ScanResult(
            Arena: arena,
            BlockedSubtrees: blockedList,
            ConcurrencyUsed: concurrency,
            UsedExtendedFileIdClass: Volatile.Read(ref useFullInfoFallback) == 0);
    }

    public static int ResolveConcurrency(string rootPath, int? overrideConcurrency)
    {
        if (overrideConcurrency.HasValue)
        {
            return Math.Clamp(overrideConcurrency.Value, 1, 16);
        }

        bool? hasSeekPenalty = V4ScanNative.TryQueryHasSeekPenalty(rootPath);
        if (hasSeekPenalty == true)
        {
            return 2;
        }

        return Math.Clamp(Environment.ProcessorCount, 4, 12);
    }

    public static bool TryProbeLinkCount(ScanArena arena, int fileSlot, string filePath)
    {
        if (!V4ScanNative.TryProbeStandardInfo(filePath, out var stdInfo) || stdInfo.NumberOfLinks == 0)
        {
            return false;
        }

        arena.UpdateKnownLinkCount(fileSlot, (int)stdInfo.NumberOfLinks);
        return true;
    }

    private static void EnumerateDirectory(
        string directoryPath,
        byte[] buffer,
        int bytesPerCluster,
        bool isNtfsVolume,
        ref int useFullInfoFallback,
        List<ScannedChild> results,
        out int win32Error,
        out string? errorReason,
        CancellationToken ct)
    {
        win32Error = 0;
        errorReason = null;

        using SafeFileHandle dirHandle = V4ScanNative.OpenDirectoryForQuery(directoryPath);
        if (dirHandle.IsInvalid)
        {
            win32Error = Marshal.GetLastWin32Error();
            if (win32Error == 0)
            {
                win32Error = V4ScanNative.ERROR_ACCESS_DENIED;
            }

            errorReason = win32Error == V4ScanNative.ERROR_ACCESS_DENIED
                ? "Access denied opening directory"
                : $"Win32 error {win32Error} opening directory";
            return;
        }

        bool restartScan = true;
        while (true)
        {
            ct.ThrowIfCancellationRequested();

            int infoClass = Volatile.Read(ref useFullInfoFallback) == 0
                ? V4ScanNative.FileIdExtdDirectoryInformation
                : V4ScanNative.FileFullDirectoryInformation;

            int status = V4ScanNative.NtQueryDirectoryFile(
                dirHandle,
                IntPtr.Zero,
                IntPtr.Zero,
                IntPtr.Zero,
                out V4ScanNative.IoStatusBlock ioStatus,
                buffer,
                (uint)buffer.Length,
                infoClass,
                returnSingleEntry: false,
                fileName: IntPtr.Zero,
                restartScan: restartScan);

            if (infoClass == V4ScanNative.FileIdExtdDirectoryInformation &&
                (status == V4ScanNative.STATUS_INVALID_INFO_CLASS ||
                 status == V4ScanNative.STATUS_NOT_SUPPORTED ||
                 status == V4ScanNative.STATUS_INVALID_PARAMETER))
            {
                Volatile.Write(ref useFullInfoFallback, 1);
                restartScan = true;
                continue;
            }

            restartScan = false;

            if (status == V4ScanNative.STATUS_NO_MORE_FILES || status == V4ScanNative.STATUS_NO_SUCH_FILE)
            {
                break;
            }

            if (status == V4ScanNative.STATUS_ACCESS_DENIED)
            {
                win32Error = V4ScanNative.ERROR_ACCESS_DENIED;
                errorReason = "Access denied enumerating directory";
                return;
            }

            if (status != V4ScanNative.STATUS_SUCCESS && status != V4ScanNative.STATUS_BUFFER_OVERFLOW)
            {
                win32Error = status;
                errorReason = $"NtQueryDirectoryFile returned NTSTATUS 0x{unchecked((uint)status):X8}";
                return;
            }

            int bytesFilled = (int)Math.Min((ulong)ioStatus.Information, (ulong)buffer.Length);
            if (bytesFilled <= 0)
            {
                break;
            }

            ReadOnlySpan<byte> slice = buffer.AsSpan(0, bytesFilled);
            int offset = 0;

            while (offset >= 0 && offset < slice.Length)
            {
                bool parsed = infoClass == V4ScanNative.FileIdExtdDirectoryInformation
                    ? V4ScanNative.TryReadFileIdExtdDirEntry(slice, offset, out var entry, out int nextOffset)
                    : V4ScanNative.TryReadFileFullDirEntry(slice, offset, out entry, out nextOffset);

                if (!parsed)
                {
                    break;
                }

                if (entry.Name.Length > 0 && entry.Name != "." && entry.Name != "..")
                {
                    bool isDir = (entry.FileAttributes & V4ScanNative.FILE_ATTRIBUTE_DIRECTORY) != 0;
                    bool isReparse = (entry.FileAttributes & V4ScanNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0;
                    bool isCloud = V4ScanNative.IsCloudPlaceholder(entry.FileAttributes, entry.ReparsePointTag);
                    bool isDehydratedCloud = !isDir && V4ScanNative.IsDehydratedCloudPlaceholder(entry.FileAttributes, entry.ReparsePointTag);
                    bool isWof = !isDir && V4ScanNative.IsWofCompressed(entry.ReparsePointTag);

                    long logicalSize = isDir ? 0L : entry.EndOfFile;
                    long allocSize = isDir
                        ? 0L
                        : V4ScanNative.NormalizeResidentAllocation(
                            entry.AllocationSize,
                            bytesPerCluster,
                            entry.FileAttributes,
                            isWof,
                            isNtfsVolume);
                    long cloudLogical = 0L;

                    if (!isDir && isCloud)
                    {
                        cloudLogical = logicalSize;
                        if (isDehydratedCloud)
                        {
                            allocSize = 0L;
                        }
                    }

                    string childPath = directoryPath.EndsWith('\\')
                        ? directoryPath + entry.Name
                        : directoryPath + "\\" + entry.Name;

                    results.Add(new ScannedChild(
                        Name: entry.Name,
                        FullPath: childPath,
                        FileIdLow: entry.FileIdLow,
                        FileIdHigh: entry.FileIdHigh,
                        HasValidFileId: entry.HasValidFileId,
                        IsDirectory: isDir,
                        IsReparsePoint: isReparse,
                        IsCloudPlaceholder: isCloud,
                        IsDehydratedCloud: isDehydratedCloud,
                        IsWofCompressed: isWof,
                        LogicalSize: logicalSize,
                        AllocatedSize: allocSize,
                        CloudLogicalSize: cloudLogical,
                        MtimeUtcTicks: V4ScanNative.FileTimeToUtcTicks(entry.LastWriteFileTime),
                        AtimeUtcTicks: V4ScanNative.FileTimeToUtcTicks(entry.LastAccessFileTime),
                        FileAttributes: entry.FileAttributes,
                        ReparseTag: entry.ReparsePointTag,
                        LinkCount: isDir ? 1 : 0,
                        IsLinkCountKnown: isDir));
                }

                if (nextOffset <= 0 || offset + nextOffset > slice.Length)
                {
                    break;
                }

                offset += nextOffset;
            }
        }
    }

    private static void ProbeRootMetadata(
        SafeFileHandle handle,
        ref ulong fileIdLow,
        ref ulong fileIdHigh,
        ref long mtimeUtc,
        ref long atimeUtc,
        ref uint attrs)
    {
        if (V4ScanNative.GetFileIdInfo(handle, V4ScanNative.FileIdInfoClass, out var idInfo,
                (uint)Marshal.SizeOf<V4ScanNative.FileIdInfo>()))
        {
            fileIdLow = idInfo.FileId.Low;
            fileIdHigh = idInfo.FileId.High;
        }

        if (V4ScanNative.GetFileBasicInfo(handle, V4ScanNative.FileBasicInfoClass, out var basicInfo,
                (uint)Marshal.SizeOf<V4ScanNative.FileBasicInfo>()))
        {
            mtimeUtc = V4ScanNative.FileTimeToUtcTicks(basicInfo.LastWriteTime);
            atimeUtc = V4ScanNative.FileTimeToUtcTicks(basicInfo.LastAccessTime);
            attrs = basicInfo.FileAttributes;
        }
    }

    private readonly record struct ScannedChild(
        string Name,
        string FullPath,
        ulong FileIdLow,
        ulong FileIdHigh,
        bool HasValidFileId,
        bool IsDirectory,
        bool IsReparsePoint,
        bool IsCloudPlaceholder,
        bool IsDehydratedCloud,
        bool IsWofCompressed,
        long LogicalSize,
        long AllocatedSize,
        long CloudLogicalSize,
        long MtimeUtcTicks,
        long AtimeUtcTicks,
        uint FileAttributes,
        uint ReparseTag,
        int LinkCount,
        bool IsLinkCountKnown);
}
