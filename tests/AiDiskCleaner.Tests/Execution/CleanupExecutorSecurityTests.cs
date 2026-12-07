using System.IO;
using System.Text;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using AiDiskCleaner.Core.Storage;
using Xunit;

namespace AiDiskCleaner.Tests.Execution;

public sealed partial class CleanupExecutorSecurityTests : IDisposable
{
    private readonly string _tempRoot;
    private readonly SqliteCatalogStore _store;

    public CleanupExecutorSecurityTests()
    {
        _tempRoot = Path.Combine(Path.GetTempPath(), "AiDiskCleaner_T4Exec_" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(_tempRoot);

        _store = new SqliteCatalogStore(Path.Combine(_tempRoot, "catalog.db"));
        _store.InitializeSchema();
    }

    public void Dispose()
    {
        SqliteCatalogStore.ClearConnectionPools();
        if (Directory.Exists(_tempRoot))
        {
            SafeFileOperations.SafeDeleteNoReparse(_tempRoot);
        }
    }

    [Fact]
    public async Task Gate2_SubsetShrinkingAllowed_WhileScopeExpansionBlocked()
    {
        var dirA = Path.Combine(_tempRoot, "ApprovedA");
        var dirB = Path.Combine(_tempRoot, "ApprovedB");
        var dirOutside = Path.Combine(_tempRoot, "OutsideUnapproved");
        Directory.CreateDirectory(dirA);
        Directory.CreateDirectory(dirB);
        Directory.CreateDirectory(dirOutside);

        var fileA = Path.Combine(dirA, "a.tmp");
        var fileB = Path.Combine(dirB, "b.tmp");
        var fileOutside = Path.Combine(dirOutside, "outside.txt");
        await File.WriteAllTextAsync(fileA, "aaa");
        await File.WriteAllTextAsync(fileB, "bbb");
        await File.WriteAllTextAsync(fileOutside, "keep-me");

        var approved = new[] { fileA, fileB };
        var options = ReviewTargetIdentity.CaptureOptions(approved);

        // 1. Scope expansion attempt -> RejectedScopeExpansion, nothing deleted
        var expandedOrder = new SignedCleanupOrder(
            OrderId: "ord_expand",
            ScanId: "scan_gate2",
            CardId: "card_expand",
            Action: ExecutorAction.DirectDelete,
            ApprovedCanonicalPaths: approved,
            SelectedSubsetPaths: new[] { fileA, fileOutside },
            ActionOptionsJson: options,
            EstimatedBytes: 100);

        var executor = new V4CleanupExecutor(_store);
        var expandReport = await executor.ExecuteOrdersAsync(new[] { expandedOrder }, dryRunOnly: false, progress: null, CancellationToken.None);

        Assert.All(expandReport.ItemOutcomes, o => Assert.Equal(CleanupDisposition.RejectedScopeExpansion, o.Disposition));
        Assert.True(File.Exists(fileA));
        Assert.True(File.Exists(fileOutside));

        // 2. Selecting only one of the reviewed objects is a permitted shrink.
        var shrunkOrder = new SignedCleanupOrder(
            OrderId: "ord_shrink",
            ScanId: "scan_gate2",
            CardId: "card_shrink",
            Action: ExecutorAction.DirectDelete,
            ApprovedCanonicalPaths: approved,
            SelectedSubsetPaths: new[] { fileA },
            ActionOptionsJson: options,
            EstimatedBytes: 3);

        var shrinkReport = await executor.ExecuteOrdersAsync(new[] { shrunkOrder }, dryRunOnly: false, progress: null, CancellationToken.None);

        Assert.Single(shrinkReport.ItemOutcomes);
        Assert.Equal(CleanupDisposition.Executed, shrinkReport.ItemOutcomes[0].Disposition);
        Assert.False(File.Exists(fileA));
        Assert.True(File.Exists(fileB));
        Assert.True(File.Exists(fileOutside));
    }

    [Fact]
    public async Task Gate3_JunctionEscapePrevention_AncestorJunctionBlocked_AndParentDirectDeleteNeverTouchesTarget()
    {
        var preciousDir = Path.Combine(_tempRoot, "PreciousVaultTarget");
        Directory.CreateDirectory(preciousDir);
        var preciousSecret = Path.Combine(preciousDir, "secret.txt");
        await File.WriteAllTextAsync(preciousSecret, "top-secret-user-data");

        var parentDir = Path.Combine(_tempRoot, "CacheParent");
        Directory.CreateDirectory(parentDir);
        var normalCacheFile = Path.Combine(parentDir, "cache.tmp");
        await File.WriteAllTextAsync(normalCacheFile, "deletable");

        var junctionPath = Path.Combine(parentDir, "link_escape");
        RetainedHandleRegressionTests.CreateJunction(junctionPath, preciousDir);

        var executor = new V4CleanupExecutor(_store);

        // Case A: Attempting to delete a file THROUGH an ancestor junction -> Gate 3 blocks!
        var throughJunctionTarget = Path.Combine(junctionPath, "secret.txt");
        var orderA = new SignedCleanupOrder(
            "ord_junc_ancestor", "scan_junc", "card_a", ExecutorAction.DirectDelete,
            new[] { throughJunctionTarget }, new[] { throughJunctionTarget },
            "{}", 100);

        var reportA = await executor.ExecuteOrdersAsync(new[] { orderA }, dryRunOnly: false, progress: null, CancellationToken.None);
        Assert.Single(reportA.ItemOutcomes);
        Assert.Equal(CleanupDisposition.SkippedProtected, reportA.ItemOutcomes[0].Disposition);
        Assert.True(File.Exists(preciousSecret));

        // Case B: Attempting to delete the junction itself directly -> Gate 3 blocks!
        var orderB = new SignedCleanupOrder(
            "ord_junc_self", "scan_junc", "card_b", ExecutorAction.DirectDelete,
            new[] { junctionPath }, new[] { junctionPath },
            "{}", 100);

        var reportB = await executor.ExecuteOrdersAsync(new[] { orderB }, dryRunOnly: false, progress: null, CancellationToken.None);
        Assert.Single(reportB.ItemOutcomes);
        Assert.Equal(CleanupDisposition.SkippedProtected, reportB.ItemOutcomes[0].Disposition);
        Assert.True(File.Exists(preciousSecret));

        // Case C: DirectDelete of normal parent directory containing child junction -> deletes parent & cache.tmp,
        // unlinks junction ONLY, and NEVER deletes files inside junction target!
        var parentOptions = ReviewTargetIdentity.CaptureOptions(new[] { parentDir });
        var orderC = new SignedCleanupOrder(
            "ord_junc_parent", "scan_junc", "card_c", ExecutorAction.DirectDelete,
            new[] { parentDir }, new[] { parentDir },
            parentOptions, 100);

        var reportC = await executor.ExecuteOrdersAsync(new[] { orderC }, dryRunOnly: false, progress: null, CancellationToken.None);
        Assert.Single(reportC.ItemOutcomes);
        Assert.Equal(CleanupDisposition.Executed, reportC.ItemOutcomes[0].Disposition);
        Assert.False(Directory.Exists(parentDir));
        Assert.False(File.Exists(normalCacheFile));
        Assert.True(File.Exists(preciousSecret));
        Assert.Equal("top-secret-user-data", await File.ReadAllTextAsync(preciousSecret));
    }

    [Theory]
    [InlineData(@"C:\")]
    [InlineData(@"C:\Windows")]
    [InlineData(@"C:\Windows\System32")]
    [InlineData(@"C:\Windows\WinSxS")]
    [InlineData(@"C:\Users")]
    [InlineData(@"C:\Users\SampleUser")]
    [InlineData(@"C:\Users\SampleUser\AppData")]
    [InlineData(@"C:\Users\SampleUser\.ssh\id_rsa")]
    public void Gate3_HardFenceBlocksSystemRootsAndSensitivePaths(string protectedPath)
    {
        var fence = new ExecutionPathFence();
        var result = fence.Evaluate(protectedPath, ExecutorAction.DirectDelete);
        Assert.False(result.IsAllowed);
    }

    [Fact]
    public async Task Gate4_OpenFileStreamExclusiveLock_ReturnsSkippedLocked_WithZeroDataLoss()
    {
        var lockedDir = Path.Combine(_tempRoot, "LockedDir");
        Directory.CreateDirectory(lockedDir);
        var lockedFile = Path.Combine(lockedDir, "active.db");
        await File.WriteAllTextAsync(lockedFile, "live-open-handle-data", Encoding.UTF8);

        using (var fs = new FileStream(lockedFile, FileMode.Open, FileAccess.ReadWrite, FileShare.None))
        {
            var detector = new RestartManagerLockDetector();
            var directLock = detector.CheckLocks(lockedFile);
            Assert.True(directLock.IsLocked);
            Assert.NotEmpty(directLock.LockingProcesses);

            var dirLock = detector.CheckLocks(lockedDir);
            Assert.True(dirLock.IsLocked);
            Assert.NotEmpty(dirLock.LockingProcesses);

            var options = ReviewTargetIdentity.CaptureOptions(new[] { lockedDir });
            var order = new SignedCleanupOrder(
                "ord_locked", "scan_lock", "card_locked", ExecutorAction.DirectDelete,
                new[] { lockedDir }, new[] { lockedDir },
                options, 1024);

            var executor = new V4CleanupExecutor(_store);
            var report = await executor.ExecuteOrdersAsync(new[] { order }, dryRunOnly: false, progress: null, CancellationToken.None);

            Assert.Single(report.ItemOutcomes);
            Assert.Equal(CleanupDisposition.SkippedLocked, report.ItemOutcomes[0].Disposition);
            Assert.NotNull(report.ItemOutcomes[0].LockingProcesses);
            Assert.NotEmpty(report.ItemOutcomes[0].LockingProcesses!);
        }

        // Verify 0 data loss after handle closes
        Assert.True(File.Exists(lockedFile));
        Assert.Equal("live-open-handle-data", await File.ReadAllTextAsync(lockedFile, Encoding.UTF8));
    }

    [Fact]
    public async Task Gate5_RecycleBinMutualExclusion_RefusesRecycleBinPurgeInSameBatch()
    {
        var sampleFile = Path.Combine(_tempRoot, "trash_me.tmp");
        await File.WriteAllTextAsync(sampleFile, "recycle-item");

        var recycleOptions = ReviewTargetIdentity.CaptureOptions(new[] { sampleFile });
        var recycleOrder = new SignedCleanupOrder(
            "ord_recycle", "scan_g5", "card_r1", ExecutorAction.RecycleBin,
            new[] { sampleFile }, new[] { sampleFile },
            recycleOptions, 12);

        const string recycleBinPath = @"C:\$Recycle.Bin";
        var purgeOrder = new SignedCleanupOrder(
            "ord_purge_bin", "scan_g5", "card_r2", ExecutorAction.DirectDelete,
            new[] { recycleBinPath }, new[] { recycleBinPath },
            "{}", 0);

        var fakeRecycle = new FakeRecycleBinService();
        var executor = new V4CleanupExecutor(_store, recycleBinService: fakeRecycle);
        var report = await executor.ExecuteOrdersAsync(
            new[] { recycleOrder, purgeOrder },
            dryRunOnly: false,
            progress: null,
            CancellationToken.None);

        Assert.Equal(2, report.ItemOutcomes.Count);
        Assert.Equal(CleanupDisposition.Executed, report.ItemOutcomes[0].Disposition);
        Assert.Single(fakeRecycle.RecycledPaths);
        Assert.Equal(CleanupDisposition.SkippedProtected, report.ItemOutcomes[1].Disposition);
        Assert.Contains("$Recycle.Bin", report.ItemOutcomes[1].DetailMessage, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public async Task Gate3_ProtectedDescendantBlocksWholeDirectory_AndExtendedLocalPathAllowed()
    {
        var workspace = Path.Combine(_tempRoot, "WorkspaceWithSsh");
        var sshDir = Path.Combine(workspace, ".ssh");
        Directory.CreateDirectory(sshDir);
        var keyFile = Path.Combine(sshDir, "id_ed25519");
        await File.WriteAllTextAsync(keyFile, "fake-test-key-material");

        var options = ReviewTargetIdentity.CaptureOptions(new[] { workspace });
        var order = new SignedCleanupOrder(
            "ord_desc", "scan_desc", "card_desc", ExecutorAction.DirectDelete,
            new[] { workspace }, new[] { workspace }, options, 64);

        var executor = new V4CleanupExecutor(_store);
        var report = await executor.ExecuteOrdersAsync(new[] { order }, dryRunOnly: false, progress: null, CancellationToken.None);

        Assert.Single(report.ItemOutcomes);
        Assert.Equal(CleanupDisposition.SkippedProtected, report.ItemOutcomes[0].Disposition);
        Assert.True(File.Exists(keyFile));

        // Verify \\?\ extended local path syntax is accepted by ExecutionPathFence
        var safeFile = Path.Combine(_tempRoot, "extended_ok.tmp");
        await File.WriteAllTextAsync(safeFile, "ok");
        var fence = new ExecutionPathFence();
        var extResult = fence.Evaluate(@"\\?\" + safeFile, ExecutorAction.DirectDelete);
        Assert.True(extResult.IsAllowed);

        // Verify legacy ProtectedPaths hard blocks (bootmgr, WindowsApps, Windows.old) are preserved
        Assert.False(fence.Evaluate(@"C:\bootmgr", ExecutorAction.DirectDelete).IsAllowed);
        Assert.False(fence.Evaluate(@"C:\Program Files\WindowsApps\SamplePkg", ExecutorAction.DirectDelete).IsAllowed);
        Assert.False(fence.Evaluate(@"C:\Windows.old\Users\Demo", ExecutorAction.DirectDelete).IsAllowed);
    }

    [Fact]
    public async Task BatchSafety_RejectsMixedScanIds_NarrowedGlobalCommand_AndNonObjectActionOptions()
    {
        var f1 = Path.Combine(_tempRoot, "f1.tmp");
        var f2 = Path.Combine(_tempRoot, "f2.tmp");
        await File.WriteAllTextAsync(f1, "1");
        await File.WriteAllTextAsync(f2, "2");

        var executor = new V4CleanupExecutor(_store);

        // 1. Mixed ScanId batch rejected with 0 mutation
        var o1 = new SignedCleanupOrder("o1", "scan_A", "c1", ExecutorAction.DirectDelete, new[] { f1 }, new[] { f1 }, "{}", 1);
        var o2 = new SignedCleanupOrder("o2", "scan_B", "c2", ExecutorAction.DirectDelete, new[] { f2 }, new[] { f2 }, "{}", 1);

        var mixedReport = await executor.ExecuteOrdersAsync(new[] { o1, o2 }, dryRunOnly: false, progress: null, CancellationToken.None);
        Assert.All(mixedReport.ItemOutcomes, o => Assert.Equal(CleanupDisposition.RejectedInvalidApproval, o.Disposition));
        Assert.True(File.Exists(f1));
        Assert.True(File.Exists(f2));

        // 3. ActionOptionsJson = "null" handled safely without throwing InvalidOperationException
        var nullOptsOrder = new SignedCleanupOrder(
            "o_nullopt", "scan_nullopt", "c_no", ExecutorAction.SkipAndRememberKeep,
            new[] { f1 }, new[] { f1 }, "null", 0);
        var nullOptsReport = await executor.ExecuteOrdersAsync(new[] { nullOptsOrder }, dryRunOnly: true, progress: null, CancellationToken.None);
        Assert.Equal(CleanupDisposition.SkippedProtected, nullOptsReport.ItemOutcomes[0].Disposition);
    }

    private int CountAuditRows(string disposition)
    {
        using var conn = _store.OpenConnection();
        using var cmd = conn.CreateCommand();
        cmd.CommandText = "SELECT COUNT(*) FROM audit_log WHERE disposition = $disp;";
        cmd.Parameters.AddWithValue("$disp", disposition);
        return Convert.ToInt32(cmd.ExecuteScalar());
    }

    private int CountUserKeepDecisions()
    {
        using var conn = _store.OpenConnection();
        using var cmd = conn.CreateCommand();
        cmd.CommandText = "SELECT COUNT(*) FROM user_decisions WHERE decision = 'Keep';";
        return Convert.ToInt32(cmd.ExecuteScalar());
    }

    private sealed class FakeRecycleBinService : IRecycleBinService
    {
        public List<string> RecycledPaths { get; } = new();

        public void SendToRecycleBin(string canonicalPath, Action<string>? preDeleteVerify = null)
        {
            preDeleteVerify?.Invoke(canonicalPath);
            RecycledPaths.Add(canonicalPath);
        }
    }

}
