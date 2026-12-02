using System.Collections;
using System.IO;
using System.Text;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Native;

namespace AiDiskCleaner.Core.Scan;

/// <summary>
/// Structure-of-Arrays (SoA) memory arena separating physical storage entities
/// (<see cref="UniqueFileTable"/>) from namespace directory edges (<see cref="TreeLinkTable"/>)
/// and computed directory rollups (<see cref="DirRollupTable"/>).
/// Guarantees NTFS hardlinks are never double-counted in volume allocation and computes
/// exact subtree <c>ExclusiveFreeableBytes</c> vs <c>HardlinkSharedBytes</c>.
/// </summary>
public sealed class ScanArena
{
    public const string QuarantineDirectoryName = ".AiDiskCleaner.Quarantine";

    // StateFlags bit positions for UniqueFileTable
    private const byte FlagIsDirectory = 1 << 0;
    private const byte FlagIsCloudPlaceholder = 1 << 1;
    private const byte FlagIsWofCompressed = 1 << 2;
    private const byte FlagIsReparsePoint = 1 << 3;
    private const byte FlagIsSystemMeta = 1 << 4;
    private const byte FlagLinkCountKnown = 1 << 5;

    // Tree node flags
    private const byte NodeFlagQuarantine = 1 << 0;
    private const byte NodeFlagBlockedDescendant = 1 << 1;

    // =========================================================================
    // UniqueFileTable (indexed by fileSlot)
    // =========================================================================
    private ulong[] _fileIdLow;
    private ulong[] _fileIdHigh;
    private long[] _logicalSize;
    private long[] _allocatedSize;
    private long[] _cloudLogicalSize;
    private long[] _mtimeUtcTicks;
    private long[] _atimeUtcTicks;
    private uint[] _fileAttributes;
    private uint[] _reparseTag;
    private int[] _linkCount;
    private int[] _observedLinks;
    private byte[] _fileFlags;
    private int _fileSlotCount;

    private readonly Dictionary<(ulong Low, ulong High), int> _fileIdToSlot;

    // =========================================================================
    // TreeLinkTable (indexed by nodeIdx)
    // =========================================================================
    private int[] _parentNodeIdx;
    private int[] _nodeFileSlot;
    private int[] _firstChild;
    private int[] _nextSibling;
    private int[] _nameOffset;
    private ushort[] _nameLength;
    private byte[] _nodeFlags;
    private int _nodeCount;

    // Contiguous UTF-8 name arena (zero FullPath strings stored per node)
    private byte[] _utf8NameArena;
    private int _utf8NameUsed;

    // =========================================================================
    // DirRollupTable (indexed by nodeIdx, populated by ComputeRollups)
    // =========================================================================
    private long[] _rollupLogical = Array.Empty<long>();
    private long[] _rollupAllocated = Array.Empty<long>();
    private long[] _rollupExclusive = Array.Empty<long>();
    private bool[] _rollupExclusiveKnown = Array.Empty<bool>();
    private long[] _rollupShared = Array.Empty<long>();
    private long[] _rollupCloudLogical = Array.Empty<long>();
    private int[] _rollupFileCount = Array.Empty<int>();
    private int[] _rollupDirCount = Array.Empty<int>();
    private long[] _rollupMaxMtime = Array.Empty<long>();
    private bool _rollupsComputed;

    public string VolumeSerial { get; }
    public string DriveLetter { get; }
    public string RootCanonicalPath { get; }
    public int RootNodeIdx { get; private set; } = -1;
    public int FileSlotCount => _fileSlotCount;
    public int NodeCount => _nodeCount;

    // Volume-level reconciliation aggregates computed in ComputeRollups()
    public long DedupedMftAllocatedBytes { get; private set; }
    public long SystemMetaAllocatedBytes { get; private set; }
    public long QuarantinePendingBytes { get; private set; }
    public long HardlinkInflationSavedBytes { get; private set; }
    public long CloudPlaceholderLogicalBytes { get; private set; }

    public ScanArena(
        string volumeSerial,
        string driveLetter,
        string rootCanonicalPath,
        int initialFileCapacity = 1024,
        int initialNodeCapacity = 1024)
    {
        VolumeSerial = volumeSerial;
        DriveLetter = driveLetter;
        RootCanonicalPath = NormalizeRootPath(rootCanonicalPath);

        int fileCap = Math.Max(64, initialFileCapacity);
        int nodeCap = Math.Max(64, initialNodeCapacity);

        _fileIdLow = new ulong[fileCap];
        _fileIdHigh = new ulong[fileCap];
        _logicalSize = new long[fileCap];
        _allocatedSize = new long[fileCap];
        _cloudLogicalSize = new long[fileCap];
        _mtimeUtcTicks = new long[fileCap];
        _atimeUtcTicks = new long[fileCap];
        _fileAttributes = new uint[fileCap];
        _reparseTag = new uint[fileCap];
        _linkCount = new int[fileCap];
        _observedLinks = new int[fileCap];
        _fileFlags = new byte[fileCap];
        _fileIdToSlot = new Dictionary<(ulong, ulong), int>(fileCap);

        _parentNodeIdx = new int[nodeCap];
        _nodeFileSlot = new int[nodeCap];
        _firstChild = new int[nodeCap];
        _nextSibling = new int[nodeCap];
        _nameOffset = new int[nodeCap];
        _nameLength = new ushort[nodeCap];
        _nodeFlags = new byte[nodeCap];
        Array.Fill(_parentNodeIdx, -1);
        Array.Fill(_firstChild, -1);
        Array.Fill(_nextSibling, -1);

        _utf8NameArena = new byte[Math.Max(4096, nodeCap * 24)];
    }

    public int AddRootNode(
        ulong fileIdLow = 5UL,
        ulong fileIdHigh = 0UL,
        long mtimeUtcTicks = 0L,
        long atimeUtcTicks = 0L,
        uint fileAttributes = V4ScanNative.FILE_ATTRIBUTE_DIRECTORY)
    {
        if (RootNodeIdx >= 0)
        {
            return RootNodeIdx;
        }

        int slot = GetOrAddFileSlot(
            fileIdLow: fileIdLow,
            fileIdHigh: fileIdHigh,
            hasValidFileId: fileIdLow != 0UL || fileIdHigh != 0UL,
            isDirectory: true,
            logicalSize: 0L,
            allocatedSize: 0L,
            cloudLogicalSize: 0L,
            mtimeUtcTicks: mtimeUtcTicks,
            atimeUtcTicks: atimeUtcTicks,
            fileAttributes: fileAttributes | V4ScanNative.FILE_ATTRIBUTE_DIRECTORY,
            reparseTag: 0u,
            linkCount: 1,
            isLinkCountKnown: true,
            isCloudPlaceholder: false,
            isWofCompressed: false,
            isSystemMeta: false);

        RootNodeIdx = AddTreeLink(-1, slot, RootCanonicalPath);
        return RootNodeIdx;
    }

    /// <summary>
    /// Registers or reuses a physical <c>FileSlot</c> in <c>UniqueFileTable</c>.
    /// Hardlinks sharing the same <c>(FileIdLow, FileIdHigh)</c> resolve to the identical slot.
    /// </summary>
    public int GetOrAddFileSlot(
        ulong fileIdLow,
        ulong fileIdHigh,
        bool hasValidFileId,
        bool isDirectory,
        long logicalSize,
        long allocatedSize,
        long cloudLogicalSize,
        long mtimeUtcTicks,
        long atimeUtcTicks,
        uint fileAttributes,
        uint reparseTag,
        int linkCount,
        bool isLinkCountKnown,
        bool isCloudPlaceholder,
        bool isWofCompressed,
        bool isSystemMeta)
    {
        _rollupsComputed = false;

        if (hasValidFileId && _fileIdToSlot.TryGetValue((fileIdLow, fileIdHigh), out int existingSlot))
        {
            // Merge stronger metadata if a subsequent probe or link supplied known LinkCount/size
            if (isLinkCountKnown && linkCount > 0)
            {
                _linkCount[existingSlot] = linkCount;
                _fileFlags[existingSlot] |= FlagLinkCountKnown;
            }

            if (isWofCompressed)
            {
                _fileFlags[existingSlot] |= FlagIsWofCompressed;
                if (allocatedSize >= 0 && allocatedSize < _allocatedSize[existingSlot])
                {
                    _allocatedSize[existingSlot] = allocatedSize;
                }
            }

            if (isCloudPlaceholder)
            {
                _fileFlags[existingSlot] |= FlagIsCloudPlaceholder;
                if (cloudLogicalSize > _cloudLogicalSize[existingSlot])
                {
                    _cloudLogicalSize[existingSlot] = cloudLogicalSize;
                }
            }

            return existingSlot;
        }

        int slot = _fileSlotCount++;
        EnsureFileCapacity(_fileSlotCount);

        _fileIdLow[slot] = fileIdLow;
        _fileIdHigh[slot] = fileIdHigh;
        _logicalSize[slot] = Math.Max(0L, logicalSize);
        _allocatedSize[slot] = Math.Max(0L, allocatedSize);
        _cloudLogicalSize[slot] = Math.Max(0L, cloudLogicalSize);
        _mtimeUtcTicks[slot] = mtimeUtcTicks;
        _atimeUtcTicks[slot] = atimeUtcTicks;
        _fileAttributes[slot] = fileAttributes;
        _reparseTag[slot] = reparseTag;
        _linkCount[slot] = isLinkCountKnown ? Math.Max(1, linkCount) : 0;
        _observedLinks[slot] = 0;

        byte flags = 0;
        if (isDirectory) flags |= FlagIsDirectory;
        if (isCloudPlaceholder) flags |= FlagIsCloudPlaceholder;
        if (isWofCompressed) flags |= FlagIsWofCompressed;
        if ((fileAttributes & V4ScanNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0 || reparseTag != 0)
            flags |= FlagIsReparsePoint;
        if (isSystemMeta) flags |= FlagIsSystemMeta;
        if (isLinkCountKnown) flags |= FlagLinkCountKnown;
        _fileFlags[slot] = flags;

        if (hasValidFileId)
        {
            _fileIdToSlot[(fileIdLow, fileIdHigh)] = slot;
        }

        return slot;
    }

    public void UpdateKnownLinkCount(int fileSlot, int numberOfLinks)
    {
        if ((uint)fileSlot >= (uint)_fileSlotCount || numberOfLinks <= 0)
        {
            return;
        }

        _linkCount[fileSlot] = numberOfLinks;
        _fileFlags[fileSlot] |= FlagLinkCountKnown;
        _rollupsComputed = false;
    }

    public void UpdateAllocatedBytes(int fileSlot, long allocatedBytes, bool isWofCompressed = false)
    {
        if ((uint)fileSlot >= (uint)_fileSlotCount)
        {
            return;
        }

        _allocatedSize[fileSlot] = Math.Max(0L, allocatedBytes);
        if (isWofCompressed)
        {
            _fileFlags[fileSlot] |= FlagIsWofCompressed;
        }

        _rollupsComputed = false;
    }

    /// <summary>
    /// Appends a directory tree edge referencing <paramref name="fileSlot"/>.
    /// </summary>
    public int AddTreeLink(int parentNodeIdx, int fileSlot, string name)
    {
        _rollupsComputed = false;

        int nodeIdx = _nodeCount++;
        EnsureNodeCapacity(_nodeCount);

        _parentNodeIdx[nodeIdx] = parentNodeIdx;
        _nodeFileSlot[nodeIdx] = fileSlot;
        _firstChild[nodeIdx] = -1;
        _nextSibling[nodeIdx] = -1;

        WriteUtf8Name(nodeIdx, name);

        byte nFlags = 0;
        if (parentNodeIdx < 0)
        {
            if (IsPathInsideQuarantineVault(RootCanonicalPath))
            {
                nFlags |= NodeFlagQuarantine;
            }
        }
        else
        {
            if ((_nodeFlags[parentNodeIdx] & NodeFlagQuarantine) != 0 ||
                (parentNodeIdx == RootNodeIdx &&
                 string.Equals(name, QuarantineDirectoryName, StringComparison.OrdinalIgnoreCase)))
            {
                nFlags |= NodeFlagQuarantine;
            }

            _nextSibling[nodeIdx] = _firstChild[parentNodeIdx];
            _firstChild[parentNodeIdx] = nodeIdx;
        }

        _nodeFlags[nodeIdx] = nFlags;
        _observedLinks[fileSlot]++;
        return nodeIdx;
    }

    /// <summary>
    /// Marks a directory node as having an ACL-blocked or unreadable subtree,
    /// forcing <c>ExclusiveFreeableBytes = null</c> for that directory and its ancestors.
    /// </summary>
    public void MarkBlockedSubtree(int nodeIdx)
    {
        if ((uint)nodeIdx >= (uint)_nodeCount)
        {
            return;
        }

        _nodeFlags[nodeIdx] |= NodeFlagBlockedDescendant;
        _rollupsComputed = false;
    }

    public bool IsDirectoryNode(int nodeIdx) => (_fileFlags[_nodeFileSlot[nodeIdx]] & FlagIsDirectory) != 0;
    public bool IsQuarantineNode(int nodeIdx) => (_nodeFlags[nodeIdx] & NodeFlagQuarantine) != 0;
    public bool IsSystemMetaNode(int nodeIdx) => (_fileFlags[_nodeFileSlot[nodeIdx]] & FlagIsSystemMeta) != 0;
    public int GetFileSlot(int nodeIdx) => _nodeFileSlot[nodeIdx];
    public int GetParentNodeIdx(int nodeIdx) => _parentNodeIdx[nodeIdx];
    public int GetFirstChild(int nodeIdx) => _firstChild[nodeIdx];
    public int GetNextSibling(int nodeIdx) => _nextSibling[nodeIdx];
    public long GetSlotAllocatedBytes(int fileSlot) => _allocatedSize[fileSlot];
    public long GetSlotLogicalBytes(int fileSlot) => _logicalSize[fileSlot];
    public int GetSlotObservedLinks(int fileSlot) => _observedLinks[fileSlot];
    public bool IsSlotLinkCountKnown(int fileSlot) => (_fileFlags[fileSlot] & FlagLinkCountKnown) != 0;
    public bool IsReparsePointNode(int nodeIdx) => (_fileFlags[_nodeFileSlot[nodeIdx]] & FlagIsReparsePoint) != 0;
    public bool IsCloudPlaceholderNode(int nodeIdx) => (_fileFlags[_nodeFileSlot[nodeIdx]] & FlagIsCloudPlaceholder) != 0;
    public uint GetNodeAttributes(int nodeIdx) => _fileAttributes[_nodeFileSlot[nodeIdx]];
    public uint GetNodeReparseTag(int nodeIdx) => _reparseTag[_nodeFileSlot[nodeIdx]];
    public long GetNodeMtimeUtcTicks(int nodeIdx) => _mtimeUtcTicks[_nodeFileSlot[nodeIdx]];
    public (ulong Low, ulong High) GetSlotFileId(int fileSlot) => (_fileIdLow[fileSlot], _fileIdHigh[fileSlot]);
    public bool IsSlotDirectory(int fileSlot) => (_fileFlags[fileSlot] & FlagIsDirectory) != 0;
    public bool IsSlotSystemMeta(int fileSlot) => (_fileFlags[fileSlot] & FlagIsSystemMeta) != 0;
    public long GetSlotCloudLogicalBytes(int fileSlot) => _cloudLogicalSize[fileSlot];
    public long GetRollupAllocatedBytes(int nodeIdx) { if (!_rollupsComputed) ComputeRollups(); return _rollupAllocated[nodeIdx]; }
    public long? GetRollupExclusiveFreeableBytes(int nodeIdx) { if (!_rollupsComputed) ComputeRollups(); return _rollupExclusiveKnown[nodeIdx] ? _rollupExclusive[nodeIdx] : null; }
    public long GetRollupHardlinkSharedBytes(int nodeIdx) { if (!_rollupsComputed) ComputeRollups(); return _rollupShared[nodeIdx]; }
    public long GetRollupCloudLogicalBytes(int nodeIdx) { if (!_rollupsComputed) ComputeRollups(); return _rollupCloudLogical[nodeIdx]; }
    public int GetRollupFileCount(int nodeIdx) { if (!_rollupsComputed) ComputeRollups(); return _rollupFileCount[nodeIdx]; }
    public int GetRollupDirCount(int nodeIdx) { if (!_rollupsComputed) ComputeRollups(); return _rollupDirCount[nodeIdx]; }
    public long GetRollupMaxMtimeUtcTicks(int nodeIdx) { if (!_rollupsComputed) ComputeRollups(); return _rollupMaxMtime[nodeIdx]; }

    public string GetNodeName(int nodeIdx)
    {
        int len = _nameLength[nodeIdx];
        if (len == 0)
        {
            return string.Empty;
        }

        return Encoding.UTF8.GetString(_utf8NameArena, _nameOffset[nodeIdx], len);
    }

    /// <summary>
    /// Reconstructs the canonical path on demand by walking <c>ParentNodeIdx</c> up to the root.
    /// </summary>
    public string GetCanonicalPath(int nodeIdx)
    {
        if (nodeIdx == RootNodeIdx)
        {
            return RootCanonicalPath;
        }

        var segments = new List<string>(8);
        int cur = nodeIdx;
        int guard = 0;
        while (cur >= 0 && cur != RootNodeIdx && guard++ < 4096)
        {
            segments.Add(GetNodeName(cur));
            cur = _parentNodeIdx[cur];
        }

        var sb = new StringBuilder(RootCanonicalPath.Length + segments.Count * 16);
        sb.Append(RootCanonicalPath);
        for (int i = segments.Count - 1; i >= 0; i--)
        {
            if (sb.Length > 0 && sb[^1] != '\\')
            {
                sb.Append('\\');
            }

            sb.Append(segments[i]);
        }

        return sb.ToString();
    }

    /// <summary>
    /// Performs iterative bottom-up post-order tree aggregation using small-to-large multi-link
    /// set merging, plus BitArray-deduped volume-level reconciliation accounting.
    /// </summary>
    public void ComputeRollups()
    {
        _rollupLogical = new long[_nodeCount];
        _rollupAllocated = new long[_nodeCount];
        _rollupExclusive = new long[_nodeCount];
        _rollupExclusiveKnown = new bool[_nodeCount];
        _rollupShared = new long[_nodeCount];
        _rollupCloudLogical = new long[_nodeCount];
        _rollupFileCount = new int[_nodeCount];
        _rollupDirCount = new int[_nodeCount];
        _rollupMaxMtime = new long[_nodeCount];

        if (RootNodeIdx < 0 || _nodeCount == 0)
        {
            DedupedMftAllocatedBytes = 0;
            SystemMetaAllocatedBytes = 0;
            QuarantinePendingBytes = 0;
            HardlinkInflationSavedBytes = 0;
            CloudPlaceholderLogicalBytes = 0;
            _rollupsComputed = true;
            return;
        }

        // Build iterative DFS pre-order so reverse iteration gives exact post-order (cycle-safe)
        var visitedNode = new BitArray(_nodeCount);
        var order = new List<int>(_nodeCount);
        var stack = new Stack<int>(256);
        stack.Push(RootNodeIdx);
        visitedNode[RootNodeIdx] = true;

        while (stack.Count > 0)
        {
            int u = stack.Pop();
            order.Add(u);
            int child = _firstChild[u];
            while (child >= 0)
            {
                if (!visitedNode[child])
                {
                    visitedNode[child] = true;
                    stack.Push(child);
                }

                child = _nextSibling[child];
            }
        }

        // Per-node active multi-link dictionaries (null for leaves and single-link-only dirs)
        var activeMaps = new Dictionary<int, int>?[_nodeCount];
        var baseLogical = new long[_nodeCount];
        var baseAlloc = new long[_nodeCount];
        var baseExclusive = new long[_nodeCount];
        var baseCloud = new long[_nodeCount];
        var activeLogical = new long[_nodeCount];
        var activeAlloc = new long[_nodeCount];
        var activeShared = new long[_nodeCount];
        var activeCloud = new long[_nodeCount];

        // Compute effective expected total links per fileSlot
        for (int i = order.Count - 1; i >= 0; i--)
        {
            int u = order[i];
            int uSlot = _nodeFileSlot[u];
            byte uFlags = _fileFlags[uSlot];
            bool uIsDir = (uFlags & FlagIsDirectory) != 0;

            _rollupMaxMtime[u] = _mtimeUtcTicks[uSlot];

            if (!uIsDir)
            {
                long logSz = _logicalSize[uSlot];
                long allocSz = _allocatedSize[uSlot];
                long cloudSz = _cloudLogicalSize[uSlot];
                bool linkKnown = (uFlags & FlagLinkCountKnown) != 0;
                int totalLinks = linkKnown ? Math.Max(_linkCount[uSlot], _observedLinks[uSlot]) : _observedLinks[uSlot];

                _rollupLogical[u] = logSz;
                _rollupAllocated[u] = allocSz;
                _rollupCloudLogical[u] = cloudSz;
                _rollupFileCount[u] = 0;
                _rollupDirCount[u] = 0;

                if (!linkKnown)
                {
                    _rollupExclusiveKnown[u] = false;
                    _rollupExclusive[u] = 0;
                    _rollupShared[u] = _observedLinks[uSlot] > 1 ? allocSz : 0;
                }
                else if (totalLinks <= 1)
                {
                    _rollupExclusiveKnown[u] = true;
                    _rollupExclusive[u] = allocSz;
                    _rollupShared[u] = 0;
                }
                else
                {
                    // Deleting a single hardlink of a multi-link file frees 0 bytes
                    _rollupExclusiveKnown[u] = true;
                    _rollupExclusive[u] = 0;
                    _rollupShared[u] = allocSz;
                }

                continue;
            }

            // Directory node aggregation
            bool exclKnown = (_nodeFlags[u] & NodeFlagBlockedDescendant) == 0;
            long bLog = 0, bAlloc = 0, bExcl = 0, bCloud = 0;
            int files = 0, dirs = 0;
            long maxMtime = _mtimeUtcTicks[uSlot];

            // Find child directory with largest activeMap for O(1) small-to-large steal
            int biggestChild = -1;
            int biggestCount = 0;
            int child = _firstChild[u];
            while (child >= 0)
            {
                // Root excludes quarantine and system metadata from normal directory rollup
                if (u == RootNodeIdx && (IsQuarantineNode(child) || IsSystemMetaNode(child)))
                {
                    child = _nextSibling[child];
                    continue;
                }

                var cm = activeMaps[child];
                if (cm != null && cm.Count > biggestCount)
                {
                    biggestCount = cm.Count;
                    biggestChild = child;
                }

                child = _nextSibling[child];
            }

            Dictionary<int, int>? merged = null;
            long aLog = 0, aAlloc = 0, aShared = 0, aCloud = 0;

            if (biggestChild >= 0)
            {
                merged = activeMaps[biggestChild];
                activeMaps[biggestChild] = null;
                aLog = activeLogical[biggestChild];
                aAlloc = activeAlloc[biggestChild];
                aShared = activeShared[biggestChild];
                aCloud = activeCloud[biggestChild];
            }

            child = _firstChild[u];
            while (child >= 0)
            {
                if (u == RootNodeIdx && (IsQuarantineNode(child) || IsSystemMetaNode(child)))
                {
                    child = _nextSibling[child];
                    continue;
                }

                if (_rollupMaxMtime[child] > maxMtime)
                {
                    maxMtime = _rollupMaxMtime[child];
                }

                int cSlot = _nodeFileSlot[child];
                byte cFlags = _fileFlags[cSlot];
                bool cIsDir = (cFlags & FlagIsDirectory) != 0;

                if (cIsDir)
                {
                    dirs += 1 + _rollupDirCount[child];
                    files += _rollupFileCount[child];
                    bLog += baseLogical[child];
                    bAlloc += baseAlloc[child];
                    bExcl += baseExclusive[child];
                    bCloud += baseCloud[child];
                    if (!_rollupExclusiveKnown[child])
                    {
                        exclKnown = false;
                    }

                    if (child != biggestChild && activeMaps[child] is { Count: > 0 } otherMap)
                    {
                        merged ??= new Dictionary<int, int>(otherMap.Count);
                        foreach (var kv in otherMap)
                        {
                            MergeMultiLinkSlot(
                                merged, kv.Key, kv.Value,
                                ref bLog, ref bAlloc, ref bExcl, ref bCloud,
                                ref aLog, ref aAlloc, ref aShared, ref aCloud);
                        }

                        activeMaps[child] = null;
                    }
                }
                else
                {
                    files += 1;
                    bool linkKnown = (cFlags & FlagLinkCountKnown) != 0;
                    int observed = _observedLinks[cSlot];
                    int totalLinks = linkKnown ? Math.Max(_linkCount[cSlot], observed) : observed;

                    if (!linkKnown)
                    {
                        exclKnown = false;
                    }

                    if (totalLinks <= 1 && linkKnown)
                    {
                        // Fast path: 85%+ of files are known single-link — zero dictionary touch!
                        bLog += _logicalSize[cSlot];
                        bAlloc += _allocatedSize[cSlot];
                        bExcl += _allocatedSize[cSlot];
                        bCloud += _cloudLogicalSize[cSlot];
                    }
                    else if (!linkKnown && observed <= 1)
                    {
                        // Tier-2 single observed link with unknown total LinkCount
                        bLog += _logicalSize[cSlot];
                        bAlloc += _allocatedSize[cSlot];
                        bCloud += _cloudLogicalSize[cSlot];
                    }
                    else
                    {
                        // Multi-link file (or known LinkCount > 1)
                        merged ??= new Dictionary<int, int>(4);
                        MergeMultiLinkSlot(
                            merged, cSlot, 1,
                            ref bLog, ref bAlloc, ref bExcl, ref bCloud,
                            ref aLog, ref aAlloc, ref aShared, ref aCloud);
                    }
                }

                child = _nextSibling[child];
            }

            baseLogical[u] = bLog;
            baseAlloc[u] = bAlloc;
            baseExclusive[u] = bExcl;
            baseCloud[u] = bCloud;

            if (merged is { Count: > 0 })
            {
                activeMaps[u] = merged;
                activeLogical[u] = aLog;
                activeAlloc[u] = aAlloc;
                activeShared[u] = aShared;
                activeCloud[u] = aCloud;
            }

            _rollupLogical[u] = bLog + aLog;
            _rollupAllocated[u] = bAlloc + aAlloc;
            _rollupExclusiveKnown[u] = exclKnown;
            _rollupExclusive[u] = exclKnown ? bExcl : 0L;
            _rollupShared[u] = aShared;
            _rollupCloudLogical[u] = bCloud + aCloud;
            _rollupFileCount[u] = files;
            _rollupDirCount[u] = dirs;
            _rollupMaxMtime[u] = maxMtime;
        }

        // Volume-level BitArray deduplication across Normal / Quarantine / SystemMeta buckets
        // Ensures each unique physical fileSlot is counted at most once across reconciliation terms.
        var countedSlots = new BitArray(_fileSlotCount);
        long dedupedNormalAlloc = 0L;
        long rawNormalAllocSum = 0L;
        long cloudLogicalTotal = 0L;
        long quarantineAlloc = 0L;
        long systemMetaAlloc = 0L;

        // Pass 1: Normal non-quarantine, non-system files
        for (int n = 0; n < _nodeCount; n++)
        {
            if (IsQuarantineNode(n) || IsSystemMetaNode(n))
            {
                continue;
            }

            int slot = _nodeFileSlot[n];
            if ((_fileFlags[slot] & FlagIsDirectory) != 0)
            {
                continue;
            }

            rawNormalAllocSum += _allocatedSize[slot];
            if (!countedSlots[slot])
            {
                countedSlots[slot] = true;
                dedupedNormalAlloc += _allocatedSize[slot];
                cloudLogicalTotal += _cloudLogicalSize[slot];
            }
        }

        // Pass 2: Quarantine subtree files (.AiDiskCleaner.Quarantine)
        for (int n = 0; n < _nodeCount; n++)
        {
            if (!IsQuarantineNode(n))
            {
                continue;
            }

            int slot = _nodeFileSlot[n];
            if ((_fileFlags[slot] & FlagIsDirectory) != 0)
            {
                continue;
            }

            if (!countedSlots[slot])
            {
                countedSlots[slot] = true;
                quarantineAlloc += _allocatedSize[slot];
            }
        }

        // Pass 3: System metadata records ($MFT, $LogFile, $Bitmap, $UsnJrnl, etc.)
        for (int slot = 0; slot < _fileSlotCount; slot++)
        {
            if ((_fileFlags[slot] & FlagIsSystemMeta) == 0 ||
                (_fileFlags[slot] & FlagIsDirectory) != 0)
            {
                continue;
            }

            if (!countedSlots[slot])
            {
                countedSlots[slot] = true;
                systemMetaAlloc += _allocatedSize[slot];
            }
        }

        DedupedMftAllocatedBytes = dedupedNormalAlloc;
        QuarantinePendingBytes = quarantineAlloc;
        SystemMetaAllocatedBytes = systemMetaAlloc;
        HardlinkInflationSavedBytes = Math.Max(0L, rawNormalAllocSum - dedupedNormalAlloc);
        CloudPlaceholderLogicalBytes = cloudLogicalTotal;
        _rollupsComputed = true;
    }

    private void MergeMultiLinkSlot(
        Dictionary<int, int> merged,
        int slot,
        int addedHits,
        ref long bLog,
        ref long bAlloc,
        ref long bExcl,
        ref long bCloud,
        ref long aLog,
        ref long aAlloc,
        ref long aShared,
        ref long aCloud)
    {
        bool linkKnown = (_fileFlags[slot] & FlagLinkCountKnown) != 0;
        int observed = _observedLinks[slot];
        int totalKnownLinks = linkKnown ? Math.Max(_linkCount[slot], observed) : 0;

        long logSz = _logicalSize[slot];
        long allocSz = _allocatedSize[slot];
        long cloudSz = _cloudLogicalSize[slot];

        if (!merged.TryGetValue(slot, out int prevHits))
        {
            if (linkKnown && addedHits >= totalKnownLinks)
            {
                bLog += logSz;
                bAlloc += allocSz;
                bExcl += allocSz;
                bCloud += cloudSz;
                return;
            }

            if (!linkKnown && addedHits >= observed)
            {
                bLog += logSz;
                bAlloc += allocSz;
                bCloud += cloudSz;
                return;
            }

            merged[slot] = addedHits;
            aLog += logSz;
            aAlloc += allocSz;
            aCloud += cloudSz;
            // Partially inside this subtree => shared with outside link(s)
            aShared += allocSz;
            return;
        }

        int newHits = prevHits + addedHits;
        if (linkKnown && newHits >= totalKnownLinks)
        {
            // All hardlinks of this file have converged inside this directory!
            merged.Remove(slot);
            aLog -= logSz;
            aAlloc -= allocSz;
            aShared -= allocSz;
            aCloud -= cloudSz;

            bLog += logSz;
            bAlloc += allocSz;
            bExcl += allocSz;
            bCloud += cloudSz;
            return;
        }

        if (!linkKnown && newHits >= observed)
        {
            // All observed links converged (LinkCount remains unknown -> exclKnown is already false)
            merged.Remove(slot);
            aLog -= logSz;
            aAlloc -= allocSz;
            aShared -= allocSz;
            aCloud -= cloudSz;

            bLog += logSz;
            bAlloc += allocSz;
            bCloud += cloudSz;
            return;
        }

        merged[slot] = newHits;
    }

    /// <summary>
    /// Path-free lightweight projection used during bulk SQLite persistence so inserts never allocate
    /// discarded <c>CanonicalPath</c> strings.
    /// </summary>
    internal PersistenceNodeRow BuildPersistenceRow(int nodeIdx)
    {
        if (!_rollupsComputed)
        {
            ComputeRollups();
        }

        int slot = _nodeFileSlot[nodeIdx];
        byte fFlags = _fileFlags[slot];
        bool isDir = (fFlags & FlagIsDirectory) != 0;
        bool linkKnown = (fFlags & FlagLinkCountKnown) != 0;
        int linkCount = linkKnown
            ? Math.Max(_linkCount[slot], _observedLinks[slot])
            : Math.Max(1, _observedLinks[slot]);

        return new PersistenceNodeRow(
            FileSlot: slot,
            Name: GetNodeName(nodeIdx),
            IsDirectory: isDir,
            LogicalBytes: _rollupLogical[nodeIdx],
            AllocatedBytes: _rollupAllocated[nodeIdx],
            ExclusiveFreeableBytes: _rollupExclusiveKnown[nodeIdx] ? _rollupExclusive[nodeIdx] : null,
            HardlinkSharedBytes: _rollupShared[nodeIdx],
            CloudLogicalBytes: _rollupCloudLogical[nodeIdx],
            FileCount: _rollupFileCount[nodeIdx],
            DirCount: _rollupDirCount[nodeIdx],
            MtimeUtcTicks: isDir ? _rollupMaxMtime[nodeIdx] : _mtimeUtcTicks[slot],
            AtimeUtcTicks: _atimeUtcTicks[slot],
            FileAttributes: _fileAttributes[slot],
            ReparseTag: _reparseTag[slot],
            LinkCount: linkCount);
    }

    internal readonly record struct PersistenceNodeRow(
        int FileSlot,
        string Name,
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
        int LinkCount);

    public static bool IsPathInsideQuarantineVault(string normalizedPath)
    {
        if (string.IsNullOrWhiteSpace(normalizedPath))
        {
            return false;
        }

        string[] segments = normalizedPath.Split('\\', StringSplitOptions.RemoveEmptyEntries);
        for (int i = 0; i < segments.Length; i++)
        {
            if (string.Equals(segments[i], QuarantineDirectoryName, StringComparison.OrdinalIgnoreCase))
            {
                return true;
            }
        }

        return false;
    }

    public ScannedNodeRecord BuildNodeRecord(int nodeIdx, long globalNodeId, long? globalParentId)
    {
        if (!_rollupsComputed)
        {
            ComputeRollups();
        }

        int slot = _nodeFileSlot[nodeIdx];
        byte fFlags = _fileFlags[slot];
        bool isDir = (fFlags & FlagIsDirectory) != 0;
        bool linkKnown = (fFlags & FlagLinkCountKnown) != 0;
        int linkCount = linkKnown
            ? Math.Max(_linkCount[slot], _observedLinks[slot])
            : Math.Max(1, _observedLinks[slot]);

        return new ScannedNodeRecord(
            NodeId: globalNodeId,
            ParentId: globalParentId,
            FileSlot: slot,
            VolumeSerial: VolumeSerial,
            Name: GetNodeName(nodeIdx),
            CanonicalPath: GetCanonicalPath(nodeIdx),
            IsDirectory: isDir,
            LogicalBytes: _rollupLogical[nodeIdx],
            AllocatedBytes: _rollupAllocated[nodeIdx],
            ExclusiveFreeableBytes: _rollupExclusiveKnown[nodeIdx] ? _rollupExclusive[nodeIdx] : null,
            HardlinkSharedBytes: _rollupShared[nodeIdx],
            CloudLogicalBytes: _rollupCloudLogical[nodeIdx],
            FileCount: _rollupFileCount[nodeIdx],
            DirCount: _rollupDirCount[nodeIdx],
            MtimeUtcTicks: isDir ? _rollupMaxMtime[nodeIdx] : _mtimeUtcTicks[slot],
            AtimeUtcTicks: _atimeUtcTicks[slot],
            FileAttributes: _fileAttributes[slot],
            ReparseTag: _reparseTag[slot],
            LinkCount: linkCount,
            IsCloudPlaceholder: (fFlags & FlagIsCloudPlaceholder) != 0,
            IsWofCompressed: (fFlags & FlagIsWofCompressed) != 0,
            IsReparsePoint: (fFlags & FlagIsReparsePoint) != 0,
            EntityId: null);
    }

    /// <summary>
    /// Returns the root node followed by top immediate children sorted by descending allocated bytes
    /// (excluding quarantine and system metadata pseudo-nodes).
    /// </summary>
    public IReadOnlyList<ScannedNodeRecord> BuildRootAndTopNodes(
        Func<int, long> nodeIdMapper,
        int maxTopChildren = 64)
    {
        if (!_rollupsComputed)
        {
            ComputeRollups();
        }

        if (RootNodeIdx < 0)
        {
            return Array.Empty<ScannedNodeRecord>();
        }

        var result = new List<ScannedNodeRecord>(Math.Min(maxTopChildren + 1, _nodeCount));
        long rootGlobalId = nodeIdMapper(RootNodeIdx);
        result.Add(BuildNodeRecord(RootNodeIdx, rootGlobalId, null));

        var childIndices = new List<int>();
        int child = _firstChild[RootNodeIdx];
        while (child >= 0)
        {
            if (!IsQuarantineNode(child) && !IsSystemMetaNode(child))
            {
                childIndices.Add(child);
            }

            child = _nextSibling[child];
        }

        childIndices.Sort((a, b) =>
        {
            int cmp = _rollupAllocated[b].CompareTo(_rollupAllocated[a]);
            return cmp != 0 ? cmp : _rollupLogical[b].CompareTo(_rollupLogical[a]);
        });

        int take = Math.Min(maxTopChildren, childIndices.Count);
        for (int i = 0; i < take; i++)
        {
            int c = childIndices[i];
            result.Add(BuildNodeRecord(c, nodeIdMapper(c), rootGlobalId));
        }

        return result;
    }

    public VolumeReconciliation BuildReconciliation(
        long totalCapacityBytes,
        long totalUsedBytes,
        long freeBytes,
        long extraSystemReservedBytes = 0L)
    {
        if (!_rollupsComputed)
        {
            ComputeRollups();
        }

        return new VolumeReconciliation(
            VolumeSerial: VolumeSerial,
            DriveLetter: DriveLetter,
            TotalCapacityBytes: Math.Max(0L, totalCapacityBytes),
            TotalUsedBytes: Math.Max(0L, totalUsedBytes),
            FreeBytes: Math.Max(0L, freeBytes),
            DedupedMftAllocatedBytes: DedupedMftAllocatedBytes,
            SystemReservedBytes: Math.Max(0L, SystemMetaAllocatedBytes + extraSystemReservedBytes),
            QuarantinePendingBytes: QuarantinePendingBytes,
            HardlinkInflationSavedBytes: HardlinkInflationSavedBytes,
            CloudPlaceholderLogicalBytes: CloudPlaceholderLogicalBytes);
    }

    private void WriteUtf8Name(int nodeIdx, string name)
    {
        if (string.IsNullOrEmpty(name))
        {
            _nameOffset[nodeIdx] = _utf8NameUsed;
            _nameLength[nodeIdx] = 0;
            return;
        }

        int byteCount = Encoding.UTF8.GetByteCount(name);
        if (byteCount > ushort.MaxValue)
        {
            byteCount = ushort.MaxValue;
        }

        if (_utf8NameUsed + byteCount > _utf8NameArena.Length)
        {
            int newSize = Math.Max(_utf8NameArena.Length * 2, _utf8NameUsed + byteCount + 4096);
            Array.Resize(ref _utf8NameArena, newSize);
        }

        int written = Encoding.UTF8.GetBytes(name, 0, name.Length, _utf8NameArena, _utf8NameUsed);
        _nameOffset[nodeIdx] = _utf8NameUsed;
        _nameLength[nodeIdx] = (ushort)Math.Min(written, ushort.MaxValue);
        _utf8NameUsed += written;
    }

    private void EnsureFileCapacity(int required)
    {
        if (required <= _fileIdLow.Length)
        {
            return;
        }

        int next = Math.Max(_fileIdLow.Length * 2, required + 256);
        Array.Resize(ref _fileIdLow, next);
        Array.Resize(ref _fileIdHigh, next);
        Array.Resize(ref _logicalSize, next);
        Array.Resize(ref _allocatedSize, next);
        Array.Resize(ref _cloudLogicalSize, next);
        Array.Resize(ref _mtimeUtcTicks, next);
        Array.Resize(ref _atimeUtcTicks, next);
        Array.Resize(ref _fileAttributes, next);
        Array.Resize(ref _reparseTag, next);
        Array.Resize(ref _linkCount, next);
        Array.Resize(ref _observedLinks, next);
        Array.Resize(ref _fileFlags, next);
    }

    private void EnsureNodeCapacity(int required)
    {
        if (required <= _parentNodeIdx.Length)
        {
            return;
        }

        int oldLen = _parentNodeIdx.Length;
        int next = Math.Max(oldLen * 2, required + 256);
        Array.Resize(ref _parentNodeIdx, next);
        Array.Resize(ref _nodeFileSlot, next);
        Array.Resize(ref _firstChild, next);
        Array.Resize(ref _nextSibling, next);
        Array.Resize(ref _nameOffset, next);
        Array.Resize(ref _nameLength, next);
        Array.Resize(ref _nodeFlags, next);

        Array.Fill(_parentNodeIdx, -1, oldLen, next - oldLen);
        Array.Fill(_firstChild, -1, oldLen, next - oldLen);
        Array.Fill(_nextSibling, -1, oldLen, next - oldLen);
    }

    public static string NormalizeRootPath(string path)
    {
        string p = path.Trim().Replace('/', '\\');
        if (p.Length == 1 && char.IsAsciiLetter(p[0]))
        {
            return $"{char.ToUpperInvariant(p[0])}:\\";
        }

        if (p.Length == 2 && char.IsAsciiLetter(p[0]) && p[1] == ':')
        {
            return $"{char.ToUpperInvariant(p[0])}:\\";
        }

        if (p.Length == 3 && char.IsAsciiLetter(p[0]) && p[1] == ':' && p[2] == '\\')
        {
            return $"{char.ToUpperInvariant(p[0])}:\\";
        }

        p = p.TrimEnd('\\');
        if (p.Length >= 2 && char.IsAsciiLetter(p[0]) && p[1] == ':')
        {
            p = char.ToUpperInvariant(p[0]) + p[1..];
        }

        return p;
    }
}
