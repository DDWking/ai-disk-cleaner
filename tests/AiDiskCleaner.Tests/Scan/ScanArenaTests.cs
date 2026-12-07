using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Scan;
using AiDiskCleaner.Native;
using Xunit;

namespace AiDiskCleaner.Tests.Scan;

public sealed class ScanArenaTests
{
    [Fact]
    public void ComputeRollups_HardlinkAcrossSiblings_ComputesExactExclusiveVsSharedAndInflationSaved()
    {
        var arena = new ScanArena("VOL-HL", "C:", @"C:\");
        int root = arena.AddRootNode();

        int dirASlot = arena.GetOrAddFileSlot(10, 0, true, true, 0, 0, 0, 100, 100, V4ScanNative.FILE_ATTRIBUTE_DIRECTORY, 0, 1, true, false, false, false);
        int dirA = arena.AddTreeLink(root, dirASlot, "DirA");

        int dirBSlot = arena.GetOrAddFileSlot(11, 0, true, true, 0, 0, 0, 100, 100, V4ScanNative.FILE_ATTRIBUTE_DIRECTORY, 0, 1, true, false, false, false);
        int dirB = arena.AddTreeLink(root, dirBSlot, "DirB");

        // Unique file in DirA: 16 KiB
        int uniqueSlot = arena.GetOrAddFileSlot(100, 0, true, false, 12_000, 16_384, 0, 200, 200, 0, 0, 1, true, false, false, false);
        int uniqueNode = arena.AddTreeLink(dirA, uniqueSlot, "unique.dat");

        // Hardlinked file shared between DirA and DirB: 64 KiB, LinkCount = 2
        int sharedSlotA = arena.GetOrAddFileSlot(200, 0, true, false, 60_000, 65_536, 0, 300, 300, 0, 0, 2, true, false, false, false);
        int sharedSlotB = arena.GetOrAddFileSlot(200, 0, true, false, 60_000, 65_536, 0, 300, 300, 0, 0, 2, true, false, false, false);
        Assert.Equal(sharedSlotA, sharedSlotB);

        int linkA = arena.AddTreeLink(dirA, sharedSlotA, "shared_a.bin");
        int linkB = arena.AddTreeLink(dirB, sharedSlotB, "shared_b.bin");

        arena.ComputeRollups();

        Assert.Equal(16_384L + 65_536L, arena.DedupedMftAllocatedBytes);
        Assert.Equal(65_536L, arena.HardlinkInflationSavedBytes);

        var recRoot = arena.BuildNodeRecord(root, 1, null);
        var recA = arena.BuildNodeRecord(dirA, 2, 1);
        var recB = arena.BuildNodeRecord(dirB, 3, 1);
        var recUnique = arena.BuildNodeRecord(uniqueNode, 4, 2);
        var recLinkA = arena.BuildNodeRecord(linkA, 5, 2);
        var recLinkB = arena.BuildNodeRecord(linkB, 6, 3);

        // Single file nodes
        Assert.Equal(16_384L, recUnique.ExclusiveFreeableBytes);
        Assert.Equal(0L, recUnique.HardlinkSharedBytes);
        Assert.Equal(0L, recLinkA.ExclusiveFreeableBytes);
        Assert.Equal(65_536L, recLinkA.HardlinkSharedBytes);
        Assert.Equal(0L, recLinkB.ExclusiveFreeableBytes);
        Assert.Equal(65_536L, recLinkB.HardlinkSharedBytes);

        // DirA: deleting DirA only frees unique.dat (16 KiB), not shared_a.bin
        Assert.Equal(16_384L + 65_536L, recA.AllocatedBytes);
        Assert.Equal(16_384L, recA.ExclusiveFreeableBytes);
        Assert.Equal(65_536L, recA.HardlinkSharedBytes);

        // DirB: deleting DirB frees 0 bytes because DirA still holds a hardlink
        Assert.Equal(65_536L, recB.AllocatedBytes);
        Assert.Equal(0L, recB.ExclusiveFreeableBytes);
        Assert.Equal(65_536L, recB.HardlinkSharedBytes);

        // Root: deleting both DirA and DirB drops link count to 0 -> 100% exclusively freeable, 0 shared
        Assert.Equal(16_384L + 65_536L, recRoot.AllocatedBytes);
        Assert.Equal(16_384L + 65_536L, recRoot.ExclusiveFreeableBytes);
        Assert.Equal(0L, recRoot.HardlinkSharedBytes);
        Assert.Equal(@"C:\DirA\shared_a.bin", recLinkA.CanonicalPath);
    }

    [Fact]
    public void ComputeRollups_ExternalHardlink_RemainsSharedEvenAtRoot()
    {
        var arena = new ScanArena("VOL-EXT", "D:", @"D:\Scope");
        int root = arena.AddRootNode();

        // File has LinkCount = 3 on volume, only 2 links live inside D:\Scope
        int slot = arena.GetOrAddFileSlot(500, 0, true, false, 40_000, 40_960, 0, 100, 100, 0, 0, 3, true, false, false, false);
        arena.AddTreeLink(root, slot, "a.bin");
        arena.AddTreeLink(root, slot, "b.bin");

        arena.ComputeRollups();

        var recRoot = arena.BuildNodeRecord(root, 1, null);
        Assert.Equal(40_960L, recRoot.AllocatedBytes);
        Assert.Equal(0L, recRoot.ExclusiveFreeableBytes);
        Assert.Equal(40_960L, recRoot.HardlinkSharedBytes);
    }

    [Fact]
    public void ComputeRollups_UnknownTier2LinkCount_DegradesExclusiveFreeableToNull()
    {
        var arena = new ScanArena("VOL-T2", "E:", @"E:\");
        int root = arena.AddRootNode();
        int subSlot = arena.GetOrAddFileSlot(10, 0, true, true, 0, 0, 0, 0, 0, V4ScanNative.FILE_ATTRIBUTE_DIRECTORY, 0, 1, true, false, false, false);
        int sub = arena.AddTreeLink(root, subSlot, "UnprobedDir");

        // Tier-2 unprobed file (isLinkCountKnown = false)
        int fileSlot = arena.GetOrAddFileSlot(20, 0, true, false, 8_192, 8_192, 0, 0, 0, 0, 0, 0, false, false, false, false);
        int fileNode = arena.AddTreeLink(sub, fileSlot, "small.bin");

        arena.ComputeRollups();

        var recFile = arena.BuildNodeRecord(fileNode, 3, 2);
        var recSub = arena.BuildNodeRecord(sub, 2, 1);
        var recRoot = arena.BuildNodeRecord(root, 1, null);

        Assert.Null(recFile.ExclusiveFreeableBytes);
        Assert.Null(recSub.ExclusiveFreeableBytes);
        Assert.Null(recRoot.ExclusiveFreeableBytes);
        // Deduped allocation remains exact
        Assert.Equal(8_192L, recSub.AllocatedBytes);
        Assert.Equal(8_192L, recRoot.AllocatedBytes);
    }

    [Fact]
    public void BuildReconciliation_QuarantineAndSystemMeta_BalanceFiveTermIdentityCleanly()
    {
        var arena = new ScanArena("VOL-REC", "C:", @"C:\");
        int root = arena.AddRootNode();

        // Normal file: 100 MiB
        const long mib = 1024L * 1024L;
        int normalSlot = arena.GetOrAddFileSlot(100, 0, true, false, 100 * mib, 100 * mib, 0, 0, 0, 0, 0, 1, true, false, false, false);
        arena.AddTreeLink(root, normalSlot, "data.bin");

        // Cloud placeholder: 500 MiB logical, 0 B allocated
        int cloudSlot = arena.GetOrAddFileSlot(101, 0, true, false, 500 * mib, 0L, 500 * mib, 0, 0,
            V4ScanNative.FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, V4ScanNative.IO_REPARSE_TAG_CLOUD, 1, true, true, false, false);
        arena.AddTreeLink(root, cloudSlot, "onedrive.mp4");

        // Quarantine subtree: 20 MiB -> must go into LegacyVaultAllocatedBytes, NOT DedupedMftAllocatedBytes!
        int qDirSlot = arena.GetOrAddFileSlot(200, 0, true, true, 0, 0, 0, 0, 0, V4ScanNative.FILE_ATTRIBUTE_DIRECTORY, 0, 1, true, false, false, false);
        int qDir = arena.AddTreeLink(root, qDirSlot, ScanArena.QuarantineDirectoryName);
        int qFileSlot = arena.GetOrAddFileSlot(201, 0, true, false, 20 * mib, 20 * mib, 0, 0, 0, 0, 0, 1, true, false, false, false);
        arena.AddTreeLink(qDir, qFileSlot, "quarantined.bak");

        // System metadata ($MFT): 10 MiB -> must go into SystemReservedBytes!
        _ = arena.GetOrAddFileSlot(0, 0, true, false, 10 * mib, 10 * mib, 0, 0, 0, V4ScanNative.FILE_ATTRIBUTE_SYSTEM, 0, 1, true, false, false, isSystemMeta: true);

        arena.ComputeRollups();

        VolumeReconciliation recon = arena.BuildReconciliation(
            totalCapacityBytes: 200 * mib,
            totalUsedBytes: 131 * mib, // 100 + 10 + 20 + 1 MiB gap (< 2%)
            freeBytes: 69 * mib,
            extraSystemReservedBytes: 0L);

        Assert.Equal(100 * mib, recon.DedupedMftAllocatedBytes);
        Assert.Equal(30 * mib, recon.SystemReservedBytes);
        Assert.Equal(20 * mib, arena.LegacyVaultAllocatedBytes);
        Assert.Equal(130 * mib, recon.AccountedBytes);
        Assert.Equal(1 * mib, recon.UnindexedGapBytes);
        Assert.Equal(500 * mib, recon.CloudPlaceholderLogicalBytes);
        Assert.False(recon.HasGapWarning);

        // Root rollup excludes quarantine directory
        var topNodes = arena.BuildRootAndTopNodes(i => i, 20);
        Assert.DoesNotContain(topNodes, n => n.Name == ScanArena.QuarantineDirectoryName);
        Assert.Equal(100 * mib, topNodes[0].AllocatedBytes);
    }

    [Fact]
    public void ComputeRollups_ScanStartingInsideQuarantineVault_ClassifiesAllFilesAsQuarantinePending()
    {
        var arena = new ScanArena("VOL-Q", "C:", @"C:\.AiDiskCleaner.Quarantine\txn_2026");
        int root = arena.AddRootNode();
        int fileSlot = arena.GetOrAddFileSlot(999, 0, true, false, 8192, 8192, 0, 0, 0, 0, 0, 1, true, false, false, false);
        arena.AddTreeLink(root, fileSlot, "staged.bin");

        arena.ComputeRollups();

        Assert.Equal(0L, arena.DedupedMftAllocatedBytes);
        Assert.Equal(8192L, arena.LegacyVaultAllocatedBytes);
        Assert.True(arena.IsQuarantineNode(root));
    }
}
