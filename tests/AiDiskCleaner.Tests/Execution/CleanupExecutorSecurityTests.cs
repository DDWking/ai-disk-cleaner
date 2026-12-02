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
    private readonly string _vaultRoot;
    private readonly SqliteCatalogStore _store;
    private readonly QuarantineVaultService _vault;

    public CleanupExecutorSecurityTests()
    {
        _tempRoot = Path.Combine(Path.GetTempPath(), "AiDiskCleaner_T4Exec_" + Guid.NewGuid().ToString("N"));
        _vaultRoot = Path.Combine(_tempRoot, "Vault");
        Directory.CreateDirectory(_tempRoot);
        Directory.CreateDirectory(_vaultRoot);

        _store = new SqliteCatalogStore(Path.Combine(_tempRoot, "catalog.db"));
        _store.InitializeSchema();
        _vault = new QuarantineVaultService(_store, vaultRootOverride: _vaultRoot);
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
    public async Task Gate1_TamperedActionFromQuarantineToDirectDelete_RejectedInvalidSignature_ZeroMutation()
    {
        var targetFile = Path.Combine(_tempRoot, "important_cache.dat");
        await File.WriteAllTextAsync(targetFile, "must-survive-tamper");

        // Signed specifically for QuarantineVault
        var sig = ReviewSignatureCodec.Compute(
            "scan_gate1",
            ExecutorAction.QuarantineVault,
            new[] { targetFile });

        // Attacker mutates Action -> DirectDelete without changing signature
        var tamperedOrder = new SignedCleanupOrder(
            OrderId: "ord_tamper_1",
            ScanId: "scan_gate1",
            CardId: "card_1",
            Action: ExecutorAction.DirectDelete,
            ApprovedCanonicalPaths: new[] { targetFile },
            SelectedSubsetPaths: new[] { targetFile },
            CanonicalCommand: null,
            ActionOptionsJson: "{}",
            ReviewSignature: sig,
            EstimatedBytes: 100);

        var executor = new V4CleanupExecutor(_store, _vault);
        var report = await executor.ExecuteOrdersAsync(new[] { tamperedOrder }, dryRunOnly: false, progress: null, CancellationToken.None);

        Assert.Single(report.ItemOutcomes);
        Assert.Equal(CleanupDisposition.RejectedInvalidSignature, report.ItemOutcomes[0].Disposition);
        Assert.True(File.Exists(targetFile));
        Assert.Equal("must-survive-tamper", await File.ReadAllTextAsync(targetFile));

        // Verify audit_log captured the rejected attempt
        Assert.Equal(1, CountAuditRows("RejectedInvalidSignature"));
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
        var sig = ReviewSignatureCodec.Compute("scan_gate2", ExecutorAction.DirectDelete, approved, null, options);

        // 1. Scope expansion attempt -> RejectedScopeExpansion, nothing deleted
        var expandedOrder = new SignedCleanupOrder(
            OrderId: "ord_expand",
            ScanId: "scan_gate2",
            CardId: "card_expand",
            Action: ExecutorAction.DirectDelete,
            ApprovedCanonicalPaths: approved,
            SelectedSubsetPaths: new[] { fileA, fileOutside },
            CanonicalCommand: null,
            ActionOptionsJson: options,
            ReviewSignature: sig,
            EstimatedBytes: 100);

        var executor = new V4CleanupExecutor(_store, _vault);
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
            CanonicalCommand: null,
            ActionOptionsJson: options,
            ReviewSignature: sig,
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
        QuarantineVaultTests.CreateJunction(junctionPath, preciousDir);

        var executor = new V4CleanupExecutor(_store, _vault);

        // Case A: Attempting to delete a file THROUGH an ancestor junction -> Gate 3 blocks!
        var throughJunctionTarget = Path.Combine(junctionPath, "secret.txt");
        var sigA = ReviewSignatureCodec.Compute("scan_junc", ExecutorAction.DirectDelete, new[] { throughJunctionTarget });
        var orderA = new SignedCleanupOrder(
            "ord_junc_ancestor", "scan_junc", "card_a", ExecutorAction.DirectDelete,
            new[] { throughJunctionTarget }, new[] { throughJunctionTarget },
            null, "{}", sigA, 100);

        var reportA = await executor.ExecuteOrdersAsync(new[] { orderA }, dryRunOnly: false, progress: null, CancellationToken.None);
        Assert.Single(reportA.ItemOutcomes);
        Assert.Equal(CleanupDisposition.SkippedProtected, reportA.ItemOutcomes[0].Disposition);
        Assert.True(File.Exists(preciousSecret));

        // Case B: Attempting to delete the junction itself directly -> Gate 3 blocks!
        var sigB = ReviewSignatureCodec.Compute("scan_junc", ExecutorAction.DirectDelete, new[] { junctionPath });
        var orderB = new SignedCleanupOrder(
            "ord_junc_self", "scan_junc", "card_b", ExecutorAction.DirectDelete,
            new[] { junctionPath }, new[] { junctionPath },
            null, "{}", sigB, 100);

        var reportB = await executor.ExecuteOrdersAsync(new[] { orderB }, dryRunOnly: false, progress: null, CancellationToken.None);
        Assert.Single(reportB.ItemOutcomes);
        Assert.Equal(CleanupDisposition.SkippedProtected, reportB.ItemOutcomes[0].Disposition);
        Assert.True(File.Exists(preciousSecret));

        // Case C: DirectDelete of normal parent directory containing child junction -> deletes parent & cache.tmp,
        // unlinks junction ONLY, and NEVER deletes files inside junction target!
        var parentOptions = ReviewTargetIdentity.CaptureOptions(new[] { parentDir });
        var sigC = ReviewSignatureCodec.Compute("scan_junc", ExecutorAction.DirectDelete, new[] { parentDir }, null, parentOptions);
        var orderC = new SignedCleanupOrder(
            "ord_junc_parent", "scan_junc", "card_c", ExecutorAction.DirectDelete,
            new[] { parentDir }, new[] { parentDir },
            null, parentOptions, sigC, 100);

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
            var sig = ReviewSignatureCodec.Compute("scan_lock", ExecutorAction.DirectDelete, new[] { lockedDir }, null, options);
            var order = new SignedCleanupOrder(
                "ord_locked", "scan_lock", "card_locked", ExecutorAction.DirectDelete,
                new[] { lockedDir }, new[] { lockedDir },
                null, options, sig, 1024);

            var executor = new V4CleanupExecutor(_store, _vault);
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
        var recycleSig = ReviewSignatureCodec.Compute("scan_g5", ExecutorAction.RecycleBin, new[] { sampleFile }, null, recycleOptions);
        var recycleOrder = new SignedCleanupOrder(
            "ord_recycle", "scan_g5", "card_r1", ExecutorAction.RecycleBin,
            new[] { sampleFile }, new[] { sampleFile },
            null, recycleOptions, recycleSig, 12);

        const string recycleBinPath = @"C:\$Recycle.Bin";
        var purgeSig = ReviewSignatureCodec.Compute("scan_g5", ExecutorAction.DirectDelete, new[] { recycleBinPath });
        var purgeOrder = new SignedCleanupOrder(
            "ord_purge_bin", "scan_g5", "card_r2", ExecutorAction.DirectDelete,
            new[] { recycleBinPath }, new[] { recycleBinPath },
            null, "{}", purgeSig, 0);

        var fakeRecycle = new FakeRecycleBinService();
        var executor = new V4CleanupExecutor(_store, _vault, recycleBinService: fakeRecycle);
        var report = await executor.ExecuteOrdersAsync(
            new[] { recycleOrder, purgeOrder },
            dryRunOnly: false,
            progress: null,
            CancellationToken.None);

        Assert.Equal(2, report.ItemOutcomes.Count);
        Assert.Equal(CleanupDisposition.Executed, report.ItemOutcomes[0].Disposition);
        Assert.Single(fakeRecycle.RecycledPaths);
        Assert.Equal(CleanupDisposition.SkippedProtected, report.ItemOutcomes[1].Disposition);
        Assert.Contains("Gate 5", report.ItemOutcomes[1].DetailMessage, StringComparison.OrdinalIgnoreCase);
    }

    [Theory]
    [InlineData("cmd.exe /c del /f /q C:\\temp\\x")]
    [InlineData("powershell -Command Remove-Item C:\\temp\\x")]
    [InlineData("npm cache clean --force && calc.exe")]
    [InlineData("uv cache prune | findstr foo")]
    [InlineData("dism.exe /Online /Cleanup-Image /StartComponentCleanup /ResetBase")]
    [InlineData("go clean -modcache")]
    public async Task NativeCommand_NonWhitelistedOrInjectionAttempt_RejectedAsSkippedProtected(string dangerousCommand)
    {
        var sig = ReviewSignatureCodec.Compute(
            "scan_cmd_reject",
            ExecutorAction.NativeCommand,
            Array.Empty<string>(),
            dangerousCommand,
            "{}");

        var order = new SignedCleanupOrder(
            "ord_cmd_bad", "scan_cmd_reject", "card_cmd_bad", ExecutorAction.NativeCommand,
            Array.Empty<string>(), Array.Empty<string>(),
            dangerousCommand, "{}", sig, 0);

        var fakeRunner = new FakeCommandRunner();
        var executor = new V4CleanupExecutor(_store, _vault, commandRunner: fakeRunner);
        var report = await executor.ExecuteOrdersAsync(new[] { order }, dryRunOnly: false, progress: null, CancellationToken.None);

        Assert.Single(report.ItemOutcomes);
        Assert.Equal(CleanupDisposition.SkippedProtected, report.ItemOutcomes[0].Disposition);
        Assert.Empty(fakeRunner.ExecutedCommands);
    }

    [Fact]
    public async Task NativeCommand_WhitelistedCommandAndCompactOsAndSkipKeepAndNativeUninstallLeftovers()
    {
        var fakeRunner = new FakeCommandRunner { CacheRoot = Path.Combine(_tempRoot, "uv-cache") };

        // 1. Whitelisted NativeCommand
        const string allowedCmd = "uv cache prune";
        var cmdSig = ReviewSignatureCodec.Compute("scan_9state", ExecutorAction.NativeCommand, Array.Empty<string>(), allowedCmd, "{}");
        var cmdOrder = new SignedCleanupOrder(
            "ord_uv", "scan_9state", "card_uv", ExecutorAction.NativeCommand,
            Array.Empty<string>(), Array.Empty<string>(), allowedCmd, "{}", cmdSig, 0);

        // 2. CompactOs valid command
        var compactDir = Path.Combine(_tempRoot, "CompactTarget");
        Directory.CreateDirectory(compactDir);
        await File.WriteAllTextAsync(Path.Combine(compactDir, "big.log"), new string('A', 4096));
        var compactCmd = $"compact.exe /c \"/s:{compactDir}\" /i /q /exe:lzx";
        var compactSig = ReviewSignatureCodec.Compute("scan_9state", ExecutorAction.CompactOs, new[] { compactDir }, compactCmd, "{}");
        var compactOrder = new SignedCleanupOrder(
            "ord_compact", "scan_9state", "card_compact", ExecutorAction.CompactOs,
            new[] { compactDir }, new[] { compactDir }, compactCmd, "{}", compactSig, 4096);

        // 3. SkipAndRememberKeep -> writes Keep row to user_decisions, 0 bytes deleted
        var keepFile = Path.Combine(_tempRoot, "keep_forever.bin");
        await File.WriteAllTextAsync(keepFile, "pinned-asset");
        var keepSig = ReviewSignatureCodec.Compute("scan_9state", ExecutorAction.SkipAndRememberKeep, new[] { keepFile }, null, "{\"note\":\"Pinned by user\"}");
        var keepOrder = new SignedCleanupOrder(
            "ord_keep", "scan_9state", "card_keep", ExecutorAction.SkipAndRememberKeep,
            new[] { keepFile }, new[] { keepFile }, null, "{\"note\":\"Pinned by user\"}", keepSig, 0);

        // 4. NativeUninstall -> leftover directory routed EXCLUSIVELY to QuarantineVault
        var leftoverDir = Path.Combine(_tempRoot, "UninstalledAppLeftover");
        Directory.CreateDirectory(leftoverDir);
        await File.WriteAllTextAsync(Path.Combine(leftoverDir, "leftover.cfg"), "residual-config");
        var fakeUninstaller = new FakeUninstallHandler(new[] { leftoverDir });
        var uninstallSig = ReviewSignatureCodec.Compute("scan_9state", ExecutorAction.NativeUninstall, Array.Empty<string>(), null, "{\"displayName\":\"DemoApp\"}");
        var uninstallOrder = new SignedCleanupOrder(
            "ord_uninst", "scan_9state", "card_uninst", ExecutorAction.NativeUninstall,
            Array.Empty<string>(), Array.Empty<string>(), null, "{\"displayName\":\"DemoApp\"}", uninstallSig, 128);

        // 5. V2-gated action -> SkippedProtected in MVP
        var v2Sig = ReviewSignatureCodec.Compute("scan_9state", ExecutorAction.RegistryBackupClean, Array.Empty<string>(), null, "{}");
        var v2Order = new SignedCleanupOrder(
            "ord_v2", "scan_9state", "card_v2", ExecutorAction.RegistryBackupClean,
            Array.Empty<string>(), Array.Empty<string>(), null, "{}", v2Sig, 0);

        var executor = new V4CleanupExecutor(_store, _vault, uninstallHandler: fakeUninstaller, commandRunner: fakeRunner);
        var report = await executor.ExecuteOrdersAsync(
            new[] { cmdOrder, compactOrder, keepOrder, uninstallOrder, v2Order },
            dryRunOnly: false,
            progress: null,
            CancellationToken.None);

        Assert.Equal(3, fakeRunner.ExecutedCommands.Count);
        Assert.True(fakeRunner.ExecutedCommands[0].IsReadOnlyProbe);
        Assert.Equal(new[] { "cache", "dir" }, fakeRunner.ExecutedCommands[0].Arguments);
        Assert.Equal(new[] { "cache", "prune" }, fakeRunner.ExecutedCommands[1].Arguments);
        Assert.Contains("/exe:lzx", fakeRunner.ExecutedCommands[2].Arguments);

        Assert.True(File.Exists(keepFile));
        Assert.Equal(1, CountUserKeepDecisions());

        // Verify uninstall leftover was quarantined (not permanently destroyed) and can be restored!
        Assert.False(Directory.Exists(leftoverDir));
        var activeQuarantine = await _vault.ListActiveEntriesAsync(null, CancellationToken.None);
        Assert.Single(activeQuarantine);
        Assert.Equal(ExecutorAction.NativeUninstall, activeQuarantine[0].OriginAction);
        Assert.True(await _vault.RestoreFromQuarantineAsync(activeQuarantine[0].TransactionId, activeQuarantine[0].ItemHash, CancellationToken.None));
        Assert.True(File.Exists(Path.Combine(leftoverDir, "leftover.cfg")));

        // Verify V2 action blocked
        Assert.Contains(report.ItemOutcomes, o => o.Action == ExecutorAction.RegistryBackupClean && o.Disposition == CleanupDisposition.SkippedProtected);
    }

    [Theory]
    [InlineData("compact.exe /c /s:TARGET /f /exe:lzx")]
    [InlineData("compact.exe /c /s:TARGET /exe:lzma")]
    [InlineData("compact.exe /c /s:TARGET")]
    [InlineData("compact.exe /u /s:TARGET")]
    [InlineData("compact.exe /c /u /s:TARGET /exe:lzx")]
    [InlineData("compact.exe /c /s:TARGET && whoami")]
    public async Task CompactOs_InvalidFlagsOrAlgorithmOrInjection_RejectedAsSkippedProtected(string templateCmd)
    {
        var compactDir = Path.Combine(_tempRoot, "CompactBad_" + Guid.NewGuid().ToString("N")[..6]);
        Directory.CreateDirectory(compactDir);
        var cmd = templateCmd.Replace("TARGET", $"\"{compactDir}\"", StringComparison.Ordinal);

        var sig = ReviewSignatureCodec.Compute("scan_compact_bad", ExecutorAction.CompactOs, new[] { compactDir }, cmd, "{}");
        var order = new SignedCleanupOrder(
            "ord_compact_bad", "scan_compact_bad", "card_cb", ExecutorAction.CompactOs,
            new[] { compactDir }, new[] { compactDir }, cmd, "{}", sig, 0);

        var fakeRunner = new FakeCommandRunner();
        var executor = new V4CleanupExecutor(_store, _vault, commandRunner: fakeRunner);
        var report = await executor.ExecuteOrdersAsync(new[] { order }, dryRunOnly: false, progress: null, CancellationToken.None);

        Assert.Single(report.ItemOutcomes);
        Assert.Equal(CleanupDisposition.SkippedProtected, report.ItemOutcomes[0].Disposition);
        Assert.Empty(fakeRunner.ExecutedCommands);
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
        var sig = ReviewSignatureCodec.Compute("scan_desc", ExecutorAction.DirectDelete, new[] { workspace }, null, options);
        var order = new SignedCleanupOrder(
            "ord_desc", "scan_desc", "card_desc", ExecutorAction.DirectDelete,
            new[] { workspace }, new[] { workspace }, null, options, sig, 64);

        var executor = new V4CleanupExecutor(_store, _vault);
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

        var executor = new V4CleanupExecutor(_store, _vault, commandRunner: new FakeCommandRunner());

        // 1. Mixed ScanId batch rejected with 0 mutation
        var o1 = new SignedCleanupOrder("o1", "scan_A", "c1", ExecutorAction.DirectDelete, new[] { f1 }, new[] { f1 }, null, "{}",
            ReviewSignatureCodec.Compute("scan_A", ExecutorAction.DirectDelete, new[] { f1 }), 1);
        var o2 = new SignedCleanupOrder("o2", "scan_B", "c2", ExecutorAction.DirectDelete, new[] { f2 }, new[] { f2 }, null, "{}",
            ReviewSignatureCodec.Compute("scan_B", ExecutorAction.DirectDelete, new[] { f2 }), 1);

        var mixedReport = await executor.ExecuteOrdersAsync(new[] { o1, o2 }, dryRunOnly: false, progress: null, CancellationToken.None);
        Assert.All(mixedReport.ItemOutcomes, o => Assert.Equal(CleanupDisposition.RejectedInvalidSignature, o.Disposition));
        Assert.True(File.Exists(f1));
        Assert.True(File.Exists(f2));

        // 2. Narrowed NativeCommand rejected (cannot restrict global npm/uv cache prune to a single child)
        var cmdSig = ReviewSignatureCodec.Compute("scan_narrow", ExecutorAction.NativeCommand, new[] { _tempRoot }, "uv cache prune", "{}");
        var narrowedCmdOrder = new SignedCleanupOrder(
            "o_narrow", "scan_narrow", "c_n", ExecutorAction.NativeCommand,
            new[] { _tempRoot }, new[] { f1 }, "uv cache prune", "{}", cmdSig, 0);
        var narrowReport = await executor.ExecuteOrdersAsync(new[] { narrowedCmdOrder }, dryRunOnly: false, progress: null, CancellationToken.None);
        Assert.Equal(CleanupDisposition.RejectedScopeExpansion, narrowReport.ItemOutcomes[0].Disposition);

        // 3. ActionOptionsJson = "null" handled safely without throwing InvalidOperationException
        var nullOptsSig = ReviewSignatureCodec.Compute("scan_nullopt", ExecutorAction.SkipAndRememberKeep, new[] { f1 }, null, "null");
        var nullOptsOrder = new SignedCleanupOrder(
            "o_nullopt", "scan_nullopt", "c_no", ExecutorAction.SkipAndRememberKeep,
            new[] { f1 }, new[] { f1 }, null, "null", nullOptsSig, 0);
        var nullOptsReport = await executor.ExecuteOrdersAsync(new[] { nullOptsOrder }, dryRunOnly: true, progress: null, CancellationToken.None);
        Assert.Equal(CleanupDisposition.SkippedProtected, nullOptsReport.ItemOutcomes[0].Disposition);
    }

    [Fact]
    public async Task V2SafeRelocate_BlockedInMvpByDefault()
    {
        var dir = Path.Combine(_tempRoot, "RelocateCandidate");
        Directory.CreateDirectory(dir);
        var sig = ReviewSignatureCodec.Compute("scan_reloc", ExecutorAction.SafeRelocate, new[] { dir });
        var order = new SignedCleanupOrder(
            "ord_reloc", "scan_reloc", "card_reloc", ExecutorAction.SafeRelocate,
            new[] { dir }, new[] { dir }, null, "{}", sig, 0);

        var executor = new V4CleanupExecutor(_store, _vault);
        Assert.False(executor.SupportsAction(ExecutorAction.SafeRelocate));
        Assert.False(executor.SupportsAction(ExecutorAction.RegistryBackupClean));

        var report = await executor.ExecuteOrdersAsync(new[] { order }, dryRunOnly: false, progress: null, CancellationToken.None);
        Assert.Single(report.ItemOutcomes);
        Assert.Equal(CleanupDisposition.SkippedProtected, report.ItemOutcomes[0].Disposition);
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

    private sealed class FakeCommandRunner : IProcessCommandRunner
    {
        public string? CacheRoot { get; init; }
        public List<ValidatedCommandSpec> ExecutedCommands { get; } = new();

        public Task<CommandRunResult> RunAsync(ValidatedCommandSpec command, CancellationToken ct)
        {
            ExecutedCommands.Add(command);
            var output = command.Arguments is ["cache", "dir"] ? CacheRoot ?? string.Empty : "ok";
            return Task.FromResult(new CommandRunResult(0, output, string.Empty));
        }
    }

    private sealed class FakeRecycleBinService : IRecycleBinService
    {
        public List<string> RecycledPaths { get; } = new();

        public void SendToRecycleBin(string canonicalPath)
        {
            RecycledPaths.Add(canonicalPath);
        }
    }

    private sealed class FakeUninstallHandler : INativeUninstallHandler
    {
        private readonly IReadOnlyList<string> _leftovers;

        public FakeUninstallHandler(IReadOnlyList<string> leftovers)
        {
            _leftovers = leftovers;
        }

        public Task<NativeUninstallResult> UninstallAsync(SignedCleanupOrder order, bool dryRunOnly, IReadOnlySet<string> keptPaths, CancellationToken ct)
            => Task.FromResult(new NativeUninstallResult(true, "Simulated uninstall ok", _leftovers));
    }
}
