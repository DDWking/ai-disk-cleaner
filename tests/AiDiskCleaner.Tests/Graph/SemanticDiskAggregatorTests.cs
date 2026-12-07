using System.Diagnostics;
using System.IO;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using AiDiskCleaner.Core.Graph;
using AiDiskCleaner.Core.Scan;
using Xunit;
using Xunit.Abstractions;

namespace AiDiskCleaner.Tests.Graph;

public sealed class SemanticDiskAggregatorTests(ITestOutputHelper output)
{
    private const long MiB = 1024L * 1024;
    private const string ScanId = "synthetic-slice-2a";
    private static readonly RuleDefinition CacheRule = new("dev.cache", "构建缓存", "dev-cache", RiskTier.T1SafeRegenerable,
        new RuleAnchors(PathSegments: ["node_modules/.cache"], Contains: ["stamp.tmp"]), DirectDeleteAllowed: true,
        SideEffects: "下次构建时会重新生成缓存。");

    [Fact]
    public void ProtectedAliasesWinBeforeCandidatesAndReparseDescendantsAreNeverVisited()
    {
        var tree = new Tree();
        tree.Dir(@"repo\.git");
        int shared = tree.File(@"repo\visible.bin", 8 * MiB, links: 2);
        int linkedMeta = tree.Dir("mount", UnifiedPathGuard.FileAttributeReparsePoint, 0xA0000003);
        Assert.True(tree.Arena.IsReparsePointNode(linkedMeta));
        tree.Link(@"mount\hidden\alias.bin", shared);
        tree.File(@"mount\hidden\node_modules\.cache\stamp.tmp", 3 * MiB);
        tree.File(@"Windows\System32\core.dll", MiB);
        tree.File(@"$Recycle.Bin\recycled", MiB);
        tree.File("cloud.bin", MiB, attrs: UnifiedPathGuard.FileAttributeRecallOnDataAccess, cloud: true);
        tree.File("$MFT", 17 * MiB, meta: true);
        tree.File(ScanArena.QuarantineDirectoryName + @"\pending", 19 * MiB);
        int inVault = tree.File(ScanArena.QuarantineDirectoryName + @"\alias", 2 * MiB, links: 2);
        tree.Link(@"repo\outside-vault.bin", inVault);
        int projectFile = tree.File(@"repo\payload.bin", 7 * MiB, links: 2);
        tree.Link(@"repo\payload-copy.bin", projectFile);
        tree.File("loose.txt", 123);
        var guard = new RecordingGuard();
        var result = new SemanticDiskAggregator(Rules(CacheRule), pathGuard: guard).Aggregate(ScanId, [tree.Arena], []);

        AssertClosed(result, tree);
        Assert.Equal(14 * MiB, result.Accounting.Zone0ProtectedBytes);
        Assert.Equal(0L, result.Accounting.Zone1KnownRuleAndActiveBytes);
        Assert.Equal(9 * MiB, result.Accounting.Zone2AiCandidateBytes);
        Assert.Equal(123L, result.Accounting.Zone3MicroClusterBytes);
        var project = Assert.Single(result.AiUnits, u => u.Domain == SemanticUnitDomain.DevEnvAndVirtualDisk);
        Assert.Equal(2, project.Dossier.FileCount);
        Assert.Equal(7 * MiB, project.ExclusiveFreeableBytes);
        Assert.Equal(2 * MiB, project.HardlinkSharedBytes);
        Assert.Empty(result.OfflineT1Cards);
        Assert.Contains(@"D:\mount", guard.Paths);
        Assert.DoesNotContain(guard.Paths, p => p.StartsWith(@"D:\mount\", StringComparison.OrdinalIgnoreCase));
        Assert.DoesNotContain(result.AiUnits.SelectMany(u => u.MemberPaths), p => p.StartsWith(@"D:\mount", StringComparison.OrdinalIgnoreCase));
    }

    [Fact]
    public void ProjectExcludesNestedOfflineCacheAndSignsOnlyTheVerifiedChineseCard()
    {
        var tree = new Tree();
        tree.Dir(@"work\demo\.git");
        tree.File(@"work\demo\src\code.cs", 11 * MiB, ticks: 100);
        tree.File(@"work\demo\package.json", 25, ticks: 200);
        tree.File(@"work\demo\node_modules\.cache\stamp.tmp", 3 * MiB, ticks: 50);
        tree.File(@"work\demo\node_modules\.cache\cache.bin", 5 * MiB, ticks: 400);
        var result = new SemanticDiskAggregator(Rules(CacheRule)).Aggregate(ScanId, [tree.Arena], []);

        AssertClosed(result, tree);
        Assert.Equal(8 * MiB, result.Accounting.Zone1KnownRuleAndActiveBytes);
        var project = Assert.Single(result.AiUnits);
        Assert.Equal(@"D:\work\demo", project.PrimaryPath);
        Assert.Equal(SemanticUnitDomain.DevEnvAndVirtualDisk, project.Domain);
        Assert.Equal(11 * MiB + 25, project.AllocatedBytes);
        Assert.Equal(project.AllocatedBytes, project.Dossier.ExclusiveFreeableBytes);
        Assert.Equal(2, project.Dossier.FileCount);
        Assert.Equal(3, project.Dossier.DirCount); // .git, src and node_modules, excluding its separately owned cache.
        Assert.Equal(100L, project.Dossier.OldestMtimeUtcTicks);
        Assert.Equal(200L, project.Dossier.NewestMtimeUtcTicks);
        Assert.Contains(project.RelatedEdges, e => e.Kind == DependencyEdgeKind.GitOrAdjacentMarker);
        var card = Assert.Single(result.OfflineT1Cards);
        Assert.Equal(8 * MiB, card.TotalAllocatedBytes);
        Assert.Equal(@"D:\work\demo\node_modules\.cache", Assert.Single(card.TargetPaths));
        Assert.Equal(CacheRule.SideEffects, card.DeleteConsequenceSummary);
        Assert.Equal("构建缓存", card.Title);
        AssertChineseCard(card);
    }

    [Fact]
    public void MultipleDirectoriesMatchingSameRuleConsolidateIntoOneNamedCard()
    {
        var tree = new Tree();
        tree.File(@"work\app-a\node_modules\.cache\stamp.tmp", 3 * MiB, ticks: 100);
        tree.File(@"work\app-b\node_modules\.cache\stamp.tmp", 5 * MiB, ticks: 200);
        var result = new SemanticDiskAggregator(Rules(CacheRule)).Aggregate(ScanId, [tree.Arena], []);

        AssertClosed(result, tree);
        var card = Assert.Single(result.OfflineT1Cards);
        Assert.Equal(8 * MiB, card.TotalAllocatedBytes);
        Assert.Equal(8 * MiB, card.ExclusiveFreeableBytes);
        Assert.Equal("构建缓存", card.Title);
        Assert.Equal(2, card.TargetPaths.Count);
        Assert.Contains(@"D:\work\app-a\node_modules\.cache", card.TargetPaths);
        Assert.Contains(@"D:\work\app-b\node_modules\.cache", card.TargetPaths);
        AssertChineseCard(card);
    }

    [Fact]
    public void OfflineCacheWithUnknownExclusiveBytesStillProducesACard()
    {
        var tree = new Tree();
        tree.File(@"work\demo\node_modules\.cache\stamp.tmp", 8 * MiB, links: 0);
        var result = new SemanticDiskAggregator(Rules(CacheRule)).Aggregate(ScanId, [tree.Arena], []);

        AssertClosed(result, tree);
        var card = Assert.Single(result.OfflineT1Cards);
        Assert.Null(card.ExclusiveFreeableBytes);
        Assert.Equal(0, card.ReclaimableNowBytes);
        Assert.Equal(8 * MiB, card.TotalAllocatedBytes);
        AssertChineseCard(card);
    }

    [Fact]
    public void KeptAndGuardedChildrenAreOutsideEverySignedDeleteTarget()
    {
        var tree = new Tree();
        const string cache = @"saved\node_modules\.cache";
        tree.File(cache + @"\stamp.tmp", 1);
        tree.File(cache + @"\safe\payload", 4 * MiB);
        tree.File(cache + @"\saved\mine", 6 * MiB);
        tree.File(cache + @"\.ssh\key", 7 * MiB);
        var kept = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        {
            @"d:\SAVED\node_modules\.cache\saved", @"D:\saved\node_modules\.cache\safe\unindexed\keep.txt",
        };
        var result = new SemanticDiskAggregator(Rules(CacheRule with { SideEffects = "DP1 cache rule" }))
            .Aggregate(ScanId, [tree.Arena], [], persistentKeepPaths: kept);

        AssertClosed(result, tree);
        Assert.Equal(7 * MiB, result.Accounting.Zone0ProtectedBytes);
        Assert.Equal(10 * MiB + 1, result.Accounting.Zone1KnownRuleAndActiveBytes);
        var card = Assert.Single(result.OfflineT1Cards);
        AssertChineseCard(card);
        Assert.Equal(4 * MiB + 1, card.TotalAllocatedBytes);
        Assert.Equal(new[] { @"D:\saved\node_modules\.cache\safe\payload", @"D:\saved\node_modules\.cache\stamp.tmp" }, card.TargetPaths);
        Assert.Contains(result.ProtectedItems, p => p.CanonicalPath.EndsWith(@"\.cache\saved", StringComparison.Ordinal) && p.AllocatedBytes == 6 * MiB);
        Assert.Empty(result.AiUnits);
    }

    [Fact]
    public void ProtectedAppDataStillAllowsItsExplicitSafeSubdirectory()
    {
        var tree = new Tree();
        const string app = @"Users\U\AppData\Local\Chat";
        tree.File(app + @"\FileRecv\Cache\photo", 6 * MiB);
        tree.File(app + @"\Cache\thumbnail", 2 * MiB);
        tree.File(app + @"\settings", MiB);
        var rule = new RuleDefinition("chat", "聊天资料", "im", RiskTier.T3ProtectedAsset, new RuleAnchors(["Local/Chat"]),
            SafeSubs: ["Cache"], ProtectSubs: ["FileRecv"], NeverBlanket: true, DirectDeleteAllowed: true);
        var result = new SemanticDiskAggregator(Rules(rule)).Aggregate(ScanId, [tree.Arena], []);

        AssertClosed(result, tree);
        Assert.Equal(9 * MiB, result.Accounting.Zone1KnownRuleAndActiveBytes);
        Assert.Contains(result.ProtectedItems, p => p.CanonicalPath.EndsWith(@"\FileRecv", StringComparison.Ordinal) && p.AllocatedBytes == 6 * MiB);
        Assert.Equal(2 * MiB, Assert.Single(result.OfflineT1Cards).TotalAllocatedBytes);
        Assert.Empty(result.AiUnits);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void ActiveInstallKeepsBinariesAndExposesTheTwentyMiBUnmatchedChild(bool useInstallPath)
    {
        var tree = new Tree();
        const string install = @"Program Files\Acme";
        tree.File(install + @"\app.exe", 60 * MiB);
        tree.File(install + @"\scratch\plugin.dll", 30 * MiB);
        tree.File(install + @"\scratch\history.bin", 20 * MiB);
        tree.File(install + @"\small\data.bin", 20 * MiB - 1);
        tree.File(@"Program Files\Ghost\leftover.bin", 22 * MiB);
        var active = new LiveAnchorRecord("app", AnchorKind.Win32RegistryUninstall, "Acme", null, null,
            useInstallPath ? @"D:\Program Files\Acme" : null, useInstallPath ? null : @"D:\Program Files\Acme\app.exe", IsRunning: true);
        var ghost = active with { AnchorId = "ghost", DisplayName = "Ghost", IsRunning = false, IsGhostRegistry = true, InstallPath = @"D:\Program Files\Ghost", ExecutablePath = null };
        var result = new SemanticDiskAggregator(Rules()).Aggregate(ScanId, [tree.Arena], [ghost, active]);

        AssertClosed(result, tree);
        Assert.Equal(110 * MiB - 1, result.Accounting.Zone1KnownRuleAndActiveBytes);
        var candidate = Assert.Single(result.AiUnits, u => u.Domain == SemanticUnitDomain.ActiveAppUnmatchedSubdir);
        Assert.Equal(20 * MiB, candidate.AllocatedBytes);
        Assert.Equal(@"D:\Program Files\Acme\scratch", candidate.PrimaryPath);
        Assert.Equal(@"D:\Program Files\Acme\scratch\history.bin", Assert.Single(candidate.MemberPaths));
        Assert.Equal(active, candidate.MatchedAnchor);
        Assert.Contains(candidate.RelatedEdges, e => e.Kind == DependencyEdgeKind.LiveProcessOrLock && e.BlocksDeletion);
        Assert.Contains("Acme", candidate.Dossier.AnchorStatusSummary);
        Assert.Equal(ghost, Assert.Single(result.GhostRegistryItems));
        Assert.Equal(active, Assert.Single(result.ActiveAnchors));
        Assert.Contains(result.AiUnits, u => u.Domain == SemanticUnitDomain.AppDataOrphan && u.AllocatedBytes == 22 * MiB && u.MatchedAnchor is null);
    }

    [Fact]
    public void DossierSortsByAllocatedBytesAndReportsEveryOmittedLargeAndSpecialFile()
    {
        var tree = new Tree();
        for (int i = 0; i < 7; i++) tree.File($"large-{i}.{(i % 2 == 0 ? "bin" : "zip")}", (50 + i) * MiB, ticks: 10 + i);
        tree.File("virtual.vhdx", MiB, ticks: 3);
        tree.File("model.gguf", 2 * MiB, ticks: 90);
        tree.File("stray.txt", 12);
        var result = new SemanticDiskAggregator(Rules()).Aggregate(ScanId, [tree.Arena], []);

        AssertClosed(result, tree);
        var unit = Assert.Single(result.AiUnits, u => u.Zone == DiskZoneKind.Zone2SemanticAiCandidate);
        Assert.Equal(@"D:\", unit.PrimaryPath);
        Assert.Equal(9, unit.MemberPaths.Count);
        Assert.DoesNotContain(@"D:\", unit.MemberPaths);
        var d = unit.Dossier;
        Assert.Equal(Enumerable.Range(52, 5).Reverse().Select(i => i * MiB), d.TopLargeFiles.Select(f => f.AllocatedBytes));
        Assert.Equal(2, d.OmittedLargeFileCount);
        Assert.Equal(101 * MiB, d.OmittedLargeFileBytes);
        Assert.Contains(".bin", d.OmittedLargeFileByExtSummary);
        Assert.Contains(".zip", d.OmittedLargeFileByExtSummary);
        Assert.Equal(new[] { "model.gguf", "virtual.vhdx" }, d.SpecialExtensionFiles.Select(f => f.FileName));
        Assert.Equal(9, d.FileCount);
        Assert.Equal(0, d.DirCount);
        Assert.Equal(3L, d.OldestMtimeUtcTicks);
        Assert.Equal(90L, d.NewestMtimeUtcTicks);
        Assert.Equal(new[] { ".bin", ".zip", ".gguf" }, d.TopExtensions.Select(e => e.Extension));
        Assert.Equal(212d / 374, d.TopExtensions[0].ByteShare, 12);
        Assert.Equal(12L, result.Accounting.Zone3MicroClusterBytes);
    }

    [Fact]
    public void ExcessSpecialFilesKeepLargestSixteenAndExposeOverflowCount()
    {
        var tree = new Tree();
        for (int i = 1; i <= 19; i++) tree.File($"memory-{i}.dmp", i);
        var d = Assert.Single(new SemanticDiskAggregator(Rules()).Aggregate(ScanId, [tree.Arena], []).AiUnits).Dossier;
        Assert.Equal(Enumerable.Range(4, 16).Reverse().Select(i => (long)i), d.SpecialExtensionFiles.Select(f => f.AllocatedBytes));
        Assert.Contains(d.DependencySummaries, s => s.Contains("另有 3 个", StringComparison.Ordinal));
        Assert.Empty(d.TopLargeFiles);
    }

    [Fact]
    public void AdaptiveBudgetKeepsPriorityAndEveryByteAcross301ProjectsAnd301MicroContainers()
    {
        var tree = new Tree();
        for (int i = 0; i < 301; i++)
        {
            tree.Dir($@"projects\repo-{i:D3}\.git");
            if (i != 2) tree.File($@"projects\repo-{i:D3}\readme", i + 1);
            tree.File($@"micros\parent-{i:D3}\tiny\one", i + 1);
        }
        tree.File(@"projects\repo-000\special.iso", 1);
        tree.File(@"projects\repo-001\large.bin", 100 * MiB);
        var aggregator = new SemanticDiskAggregator(Rules());
        var result = aggregator.Aggregate(ScanId, [tree.Arena], []);
        var oversizedLimit = aggregator.Aggregate(ScanId, [tree.Arena], [], maxAiUnits: 999);
        AssertClosed(oversizedLimit, tree);
        Assert.Equal(602, oversizedLimit.AiUnits.Count);
        Assert.All(oversizedLimit.AiUnits, u => Assert.False(u.IsOverflowSummary));

        AssertClosed(result, tree);
        Assert.Equal(602, result.RawZone2And3CountBeforeCap);
        Assert.Equal(120, result.Coverage!.DirectUnitCount);
        Assert.True(result.Coverage.DirectCoverageRatio >= 0.985);
        Assert.True(result.OverflowMergedCount > 0);
        Assert.Contains(result.AiUnits, u => u.PrimaryPath.EndsWith("repo-000", StringComparison.Ordinal) && !u.IsOverflowSummary);
        Assert.Contains(result.AiUnits, u => u.PrimaryPath.EndsWith("repo-001", StringComparison.Ordinal) && !u.IsOverflowSummary);
        Assert.Contains(result.AiUnits, u => u.Zone == DiskZoneKind.Zone3MicroOrphanCluster && u.IsOverflowSummary);
        Assert.All(result.AiUnits.Where(u => u.IsOverflowSummary), u =>
        {
            Assert.Equal(SemanticUnitDomain.OverflowSummary, u.Domain);
            Assert.InRange(u.MemberPaths.Count, 1, 64);
        });
    }

    [Theory]
    [InlineData(0, 0)]
    [InlineData(300, 10)]
    [InlineData(321, 10)]
    [InlineData(500, 100)]
    [InlineData(600, 10)]
    public void DefaultPolicyKeepsEveryUnitThroughSoftBudget(int count, int sizeMiB)
    {
        var tree = new Tree();
        for (int i = 0; i < count; i++) tree.File($@"dir-{i:D4}\payload", sizeMiB * MiB);
        var result = new SemanticDiskAggregator(Rules()).Aggregate(ScanId, [tree.Arena], []);

        AssertClosed(result, tree);
        var coverage = Assert.IsType<AggregationCoverageMetrics>(result.Coverage);
        Assert.Equal(count, coverage.RawCandidateCount);
        Assert.Equal(count, coverage.DirectUnitCount);
        Assert.Equal(0, coverage.OverflowUnitCount);
        Assert.Equal(0, result.OverflowMergedCount);
        Assert.Equal(count * sizeMiB * MiB, coverage.DirectlyReviewedBytes);
        Assert.Equal(1.0, coverage.DirectCoverageRatio);
        Assert.Equal(Math.Clamp((long)(count * sizeMiB * MiB * 0.0005), 5 * MiB, 50 * MiB), coverage.ComputedFloorBytes);
    }

    [Theory]
    [InlineData(1, 10)]
    [InlineData(10, 10)]
    [InlineData(12, 12)]
    [InlineData(999, 999)]
    [InlineData(2000, 1200)]
    public void ExplicitCeilingPacksExactlyToClampedBudget(int requested, int expected)
    {
        var tree = new Tree();
        for (int i = 0; i < 1300; i++) tree.File($@"dir-{i:D4}\payload", 10 * MiB);
        var result = new SemanticDiskAggregator(Rules()).Aggregate(ScanId, [tree.Arena], [], maxAiUnits: requested);

        AssertClosed(result, tree);
        Assert.Equal(expected, result.AiUnits.Count);
        Assert.Equal(expected - 1, result.Coverage!.DirectUnitCount);
        Assert.Equal(1, result.Coverage.OverflowUnitCount);
        Assert.Equal(1300 - expected + 1, result.OverflowMergedCount);
    }

    [Theory]
    [InlineData(false, 64)]
    [InlineData(true, 7)]
    public void OverflowSamplesLargestTargetsBeforeAlphabeticalTail(bool adaptive, int samplePaths)
    {
        var tree = new Tree('Z');
        for (int i = 0; i < 12; i++) tree.File($@"large-{i:D2}\payload", 100 * MiB);
        for (int i = 0; i < 81; i++) tree.File($@"A_{i:D2}\payload", MiB);
        tree.File(@"zz_largest\payload", 4 * MiB);
        var policy = adaptive ? new AdaptiveAggregationPolicy(SoftMaxUnits: 10, HardCeilingUnits: 12,
            MaxOverflowSamplePaths: samplePaths) : null;
        var result = new SemanticDiskAggregator(Rules()).Aggregate(ScanId, [tree.Arena], [], maxAiUnits: 10, policy: policy);

        AssertClosed(result, tree);
        var overflow = Assert.Single(result.AiUnits, u => u.IsOverflowSummary && u.Zone == DiskZoneKind.Zone3MicroOrphanCluster);
        Assert.Equal(samplePaths, overflow.MemberPaths.Count);
        Assert.Equal(@"Z:\zz_largest", overflow.MemberPaths[0]);
        Assert.Equal(Enumerable.Range(0, samplePaths - 1).Select(i => $@"Z:\A_{i:D2}"), overflow.MemberPaths.Skip(1));
        Assert.Equal(85 * MiB, overflow.AllocatedBytes);
        Assert.Equal(82, overflow.Dossier.FileCount);
    }

    [Theory]
    [InlineData(0.0, 10)]
    [InlineData(0.5, 20)]
    [InlineData(0.8, 32)]
    [InlineData(1.0, 40)]
    public void ExplicitPolicyStopsAtCoverageAfterSoftBudgetAndOverridesLegacyCeiling(double target, int directCount)
    {
        var tree = new Tree();
        for (int i = 0; i < 40; i++) tree.File($@"dir-{i:D2}\payload", 10 * MiB);
        var policy = new AdaptiveAggregationPolicy(TargetUnknownCoverageRatio: target, MinFloorBytes: 20 * MiB,
            SoftMaxUnits: 10, HardCeilingUnits: 60);
        var result = new SemanticDiskAggregator(Rules()).Aggregate(ScanId, [tree.Arena], [], maxAiUnits: 10, policy: policy);

        AssertClosed(result, tree);
        Assert.Equal(directCount, result.Coverage!.DirectUnitCount);
        Assert.Equal(directCount == 40 ? 0 : 1, result.Coverage.OverflowUnitCount);
        Assert.Equal(directCount * 10 * MiB, result.Coverage.DirectlyReviewedBytes);
        Assert.Equal(20 * MiB, result.Coverage.ComputedFloorBytes);
        Assert.True(result.Coverage.DirectCoverageRatio >= target);
    }

    [Fact]
    public void PriorityUnitsRemainDirectAfterCoverageAndSoftBudgetAreSatisfied()
    {
        var tree = new Tree();
        for (int i = 0; i < 20; i++) tree.File($@"large-{i:D2}\payload", 100 * MiB);
        for (int i = 0; i < 20; i++) tree.File($@"special-{i:D2}\model.gguf", 1);
        var result = new SemanticDiskAggregator(Rules()).Aggregate(ScanId, [tree.Arena], [],
            policy: new AdaptiveAggregationPolicy(TargetUnknownCoverageRatio: 0.5, SoftMaxUnits: 10, HardCeilingUnits: 60));

        AssertClosed(result, tree);
        Assert.Equal(40, result.Coverage!.DirectUnitCount);
        Assert.Equal(0, result.Coverage.OverflowUnitCount);
    }

    [Fact]
    public void FragmentedDriveReachesCoverageBeyondSoftBudgetWithoutReviewingTinyTail()
    {
        var tree = new Tree();
        for (int i = 0; i < 700; i++) tree.File($@"large-{i:D4}\payload", 10 * MiB);
        for (int i = 0; i < 1300; i++)
        {
            tree.Dir($@"tiny-{i:D4}\.git");
            tree.File($@"tiny-{i:D4}\readme", 1024);
        }
        var result = new SemanticDiskAggregator(Rules()).Aggregate(ScanId, [tree.Arena], []);

        AssertClosed(result, tree);
        Assert.Equal(2000, result.Coverage!.RawCandidateCount);
        Assert.Equal(690, result.Coverage.DirectUnitCount);
        Assert.InRange(result.Coverage.DirectCoverageRatio, 0.985, 0.987);
        Assert.Equal(1310, result.OverflowMergedCount);
        Assert.InRange(result.AiUnits.Count, 600, 1200);
    }

    [Fact]
    public void HardCeilingIncludesOverflowEvenWhenPriorityCoverageCannotFit()
    {
        var tree = new Tree();
        for (int i = 0; i < 1300; i++) tree.File($@"large-{i:D4}\payload", 100 * MiB);
        var result = new SemanticDiskAggregator(Rules()).Aggregate(ScanId, [tree.Arena], []);

        AssertClosed(result, tree);
        Assert.Equal(1200, result.AiUnits.Count);
        Assert.Equal(1199, result.Coverage!.DirectUnitCount);
        Assert.Equal(1, result.Coverage.OverflowUnitCount);
        Assert.Equal(50 * MiB, result.Coverage.ComputedFloorBytes);
        Assert.True(result.Coverage.DirectCoverageRatio < 0.985);
    }

    [Fact]
    public void TightAdaptiveBudgetMergesOverflowByZoneToPreserveDirectSlots()
    {
        var trees = new[] { new Tree('D'), new Tree('E'), new Tree('F') };
        for (int v = 0; v < trees.Length; v++)
            for (int i = 0; i < 10; i++) trees[v].File($@"dir-{v}-{i:D2}\payload", 10 * MiB);
        var result = new SemanticDiskAggregator(Rules()).Aggregate(ScanId, trees.Select(t => t.Arena).ToArray(), [],
            policy: new AdaptiveAggregationPolicy(TargetUnknownCoverageRatio: 1.0, SoftMaxUnits: 10, HardCeilingUnits: 12));

        AssertClosed(result, trees);
        Assert.Equal(11, result.Coverage!.DirectUnitCount);
        Assert.Equal(1, result.Coverage.OverflowUnitCount);
        Assert.True(Assert.Single(result.AiUnits, u => u.IsOverflowSummary).VolumeSerials.Count > 1);
    }

    [Fact]
    public void SkewedDriveStopsSubFloorShardsAtLeanSoftBudgetOnceCoverageIsMet()
    {
        var tree = new Tree();
        for (int i = 0; i < 20; i++) tree.File($@"big-{i:D2}\payload.bin", 200 * MiB);
        for (int i = 0; i < 200; i++) tree.File($@"top-{i:D3}\leaf\tiny.bin", 180 * 1024);
        var result = new SemanticDiskAggregator(Rules()).Aggregate(ScanId, [tree.Arena], []);

        AssertClosed(result, tree);
        Assert.Equal(220, result.Coverage!.RawCandidateCount);
        Assert.Equal(120, result.Coverage.DirectUnitCount);
        Assert.Equal(1, result.Coverage.OverflowUnitCount);
        Assert.Equal(100, result.OverflowMergedCount);
        Assert.True(result.Coverage.DirectCoverageRatio >= 0.985);
    }

    [Fact]
    public void InvalidPolicyRejectsUnusableCoverageFloorsAndBudgets()
    {
        var policy = new AdaptiveAggregationPolicy();
        AdaptiveAggregationPolicy[] invalid =
        [
            policy with { TargetUnknownCoverageRatio = double.NaN },
            policy with { TargetUnknownCoverageRatio = 1.1 },
            policy with { MinFloorBytes = -1 },
            policy with { MaxFloorBytes = 4 * MiB },
            policy with { SoftMaxUnits = 0 },
            policy with { HardCeilingUnits = 1 },
            policy with { MaxOverflowSamplePaths = 0 },
        ];
        var aggregator = new SemanticDiskAggregator(Rules());
        foreach (var candidate in invalid)
            Assert.Throws<ArgumentOutOfRangeException>(() => aggregator.Aggregate(ScanId, [], [], policy: candidate));
    }

    [Fact]
    public void CrossVolumeAndAppDataMergesPreserveAllMembersAndIgnoreGenericNames()
    {
        var c = new Tree('C');
        var d = new Tree('D');
        const string local = @"Users\U\AppData\loCAL\Ac-me";
        const string program = @"ProgramData\ACME";
        int shared = c.File(local + @"\deep\one.dat", 6 * MiB, links: 2);
        c.Link(program + @"\two.dat", shared);
        c.File(program + @"\unique.dat", 7 * MiB);
        d.File(@"Program Files (x86)\Acme\many\levels\payload", 8 * MiB);
        c.File(@"ProgramData\cache\cache.bin", 5 * MiB);
        d.File(@"ProgramData\cache\cache.bin", 5 * MiB);
        var aggregate = new SemanticDiskAggregator(Rules());
        var result = aggregate.Aggregate(ScanId, [d.Arena, c.Arena], []);

        AssertClosed(result, c, d);
        Assert.Equal(3, result.AiUnits.Count);
        var app = Assert.Single(result.AiUnits, u => u.VolumeSerials.Count == 2);
        Assert.Equal(new[] { @"C:\ProgramData\ACME", @"C:\Users\U\AppData\loCAL\Ac-me", @"D:\Program Files (x86)\Acme" }, app.MemberPaths);
        Assert.Equal(21 * MiB, app.AllocatedBytes);
        Assert.Equal(app.AllocatedBytes, app.Dossier.ExclusiveFreeableBytes);
        Assert.Equal(0L, app.HardlinkSharedBytes);
        Assert.Equal(3, app.Dossier.FileCount);
    }

    [Theory]
    [InlineData("unit_13800138000", "unit_<REDACTED_PHONE>")]
    [InlineData("13800138000 bytes", "<REDACTED_PHONE> bytes")]
    public void MachineSummaryScrubsActiveNamesBeforeStructuredFormatting(string name, string expected)
    {
        var tree = new Tree();
        tree.File(@"Backups\archive", MiB);
        var anchor = new LiveAnchorRecord("fixture", AnchorKind.Win32RegistryUninstall, name, null, null, null, null);
        var result = new SemanticDiskAggregator(Rules()).Aggregate(ScanId, [tree.Arena], [anchor]);
        Assert.Contains(expected, result.MachineSummaryBlock1a);
        Assert.DoesNotContain("13800138000", result.MachineSummaryBlock1a);
    }

    [Fact]
    public void SameAnchorUnitesDifferentAppNamesAndLeavesOtherDirectoriesSeparate()
    {
        var c = new Tree('C');
        var d = new Tree();
        c.File(@"Program Files\Product\app.exe", MiB);
        c.File(@"Program Files\Product\scratch\payload", 21 * MiB);
        d.File(@"ProgramData\Suite\archive", 3 * MiB);
        var anchor = new LiveAnchorRecord("suite-id", AnchorKind.Win32RegistryUninstall, "Suite", null, null,
            @"C:\Program Files\Product", @"C:\Program Files\Product\app.exe");
        var spare = anchor with { DisplayName = "第二个应用", AnchorId = "second", InstallPath = null, ExecutablePath = null };
        var summaries = new[] { c.Arena.BuildReconciliation(100 * MiB, 40 * MiB, 60 * MiB), d.Arena.BuildReconciliation(200 * MiB, 50 * MiB, 150 * MiB) };
        var aggregator = new SemanticDiskAggregator(Rules());
        var first = aggregator.Aggregate("first", [c.Arena, d.Arena], [anchor, spare], summaries);
        var second = aggregator.Aggregate("second", [d.Arena, c.Arena], [spare, anchor], summaries.Reverse().ToArray());

        AssertClosed(first, c, d);
        var app = Assert.Single(first.AiUnits);
        Assert.Equal(24 * MiB, app.AllocatedBytes);
        Assert.Equal(2, app.MemberPaths.Count);
        Assert.Equal(anchor, app.MatchedAnchor);
        Assert.Equal(first.MachineSummaryBlock1a, second.MachineSummaryBlock1a);
        Assert.Contains("C: | 容量: 104857600，已用: 41943040，可用: 62914560", first.MachineSummaryBlock1a);
        Assert.Contains("第二个应用", first.MachineSummaryBlock1a);
        Assert.DoesNotContain("first", first.MachineSummaryBlock1a);
    }

    [Theory]
    [InlineData(".git")]
    [InlineData("package.json")]
    [InlineData("Cargo.toml")]
    [InlineData("pyproject.toml")]
    [InlineData("Demo.SLN")]
    public void ProjectsBelowGeneralDepthCapAreStillIndependentButNestedPackagesStayInside(string marker)
    {
        var tree = new Tree();
        const string container = @"Users\U\work\group\area";
        const string project = container + @"\nested\repo";
        tree.File(container + @"\ordinary\more\payload", 6 * MiB);
        tree.File(project + "\\" + marker, 0);
        tree.File(project + @"\packages\sub\package.json", 30);
        var result = new SemanticDiskAggregator(Rules()).Aggregate(ScanId, [tree.Arena], []);
        AssertClosed(result, tree);
        Assert.Equal(2, result.AiUnits.Count);
        var unit = Assert.Single(result.AiUnits, u => u.Domain == SemanticUnitDomain.DevEnvAndVirtualDisk);
        Assert.Equal(@"D:\" + project, unit.PrimaryPath);
        Assert.Equal(30, unit.AllocatedBytes);
        Assert.Equal(@"D:\" + container, Assert.Single(result.AiUnits, u => u.Domain == SemanticUnitDomain.UserCustomAndLargeFiles).PrimaryPath);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void MoreVolumeDomainPairsThanSlotsRetainBothZonesAndEveryLargeFile(bool adaptive)
    {
        var trees = Enumerable.Range(0, 12).Select(i => new Tree((char)('D' + i))).ToArray();
        foreach (var tree in trees)
        {
            tree.Dir(@"repo\.git");
            for (int i = 0; i < 7; i++) tree.File($@"repo\large-{i}.bin", 50 * MiB);
            tree.File(@"little\a.txt", 10);
        }
        var result = new SemanticDiskAggregator(Rules()).Aggregate(ScanId, trees.Select(t => t.Arena).ToArray(), [], maxAiUnits: 1,
            policy: adaptive ? new AdaptiveAggregationPolicy(SoftMaxUnits: 8, HardCeilingUnits: 10) : null);
        AssertClosed(result, trees);
        Assert.Equal(24, result.RawZone2And3CountBeforeCap);
        Assert.InRange(result.AiUnits.Count, 1, 10);
        Assert.Equal(12 * 7, result.AiUnits.Sum(u => u.Dossier.TopLargeFiles.Count + u.Dossier.OmittedLargeFileCount));
        Assert.Equal(12 * 7 * 50 * MiB, result.AiUnits.Sum(u => u.Dossier.TopLargeFiles.Sum(f => f.AllocatedBytes) + u.Dossier.OmittedLargeFileBytes));
        Assert.Contains(result.AiUnits, u => u.IsOverflowSummary && u.VolumeSerials.Count > 1);
    }

    [Fact]
    public void MicroSiblingsUseOneParentAndUnknownLinkCountsRemainUnknown()
    {
        var tree = new Tree();
        tree.File(@"outer\left\small\a.bin", MiB, links: 0);
        tree.File(@"outer\left\other\b.bin", 5 * MiB - 1);
        tree.File(@"outer\right\tiny\c.bin", 0);
        tree.File("stray", 0);
        var result = new SemanticDiskAggregator(Rules()).Aggregate(ScanId, [tree.Arena], []);
        AssertClosed(result, tree);
        var left = Assert.Single(result.AiUnits, u => u.PrimaryPath == @"D:\outer\left");
        Assert.Equal(SemanticUnitDomain.MicroOrphanCluster, left.Domain);
        Assert.Equal(2, left.MemberPaths.Count);
        Assert.Null(left.Dossier.ExclusiveFreeableBytes);
        Assert.Equal(2, left.Dossier.FileCount);
        Assert.Equal(4, result.AiUnits.Sum(u => u.Dossier.FileCount));
    }

    [Fact]
    public void VirtualDiskDependencyAndSpecialAliasesUseOnlyIndexedMetadata()
    {
        var tree = new Tree();
        tree.Dir(@"repo\.git");
        int slotNode = tree.File(@"repo\storage.bin", 64 * MiB, links: 3);
        tree.Link(@"repo\ext4.vhdx", slotNode);
        tree.Link(@"repo\model.gguf", slotNode);
        var edges = new DependencyEdgeExtractor(new UbuntuRegistration(), pathExistsProbe: _ => throw new InvalidOperationException("Unexpected disk probe"));
        var result = new SemanticDiskAggregator(Rules(), edges).Aggregate(ScanId, [tree.Arena], []);
        AssertClosed(result, tree);
        var unit = Assert.Single(result.AiUnits);
        Assert.Equal(1, unit.Dossier.FileCount);
        Assert.Equal(64 * MiB, unit.ExclusiveFreeableBytes);
        Assert.Single(unit.Dossier.TopLargeFiles);
        Assert.Equal(new[] { ".vhdx", ".gguf" }, unit.Dossier.SpecialExtensionFiles.Select(f => f.Extension));
        Assert.Contains(unit.RelatedEdges, e => e.Kind == DependencyEdgeKind.ConfigPointer && e.BlocksDeletion && e.TargetPath == @"D:\repo\ext4.vhdx");
    }

    private sealed class UbuntuRegistration : IWslDistroProvider
    {
        public IReadOnlyList<WslDistroRegistration> GetRegisteredDistros() => [new("Ubuntu", @"D:\repo")];
    }

    [Fact]
    public async Task RealCDriveAggregationBenchmark()
    {
        if (Environment.GetEnvironmentVariable("DASHAOHUO_RUN_REAL_C_BENCH") != "1") return;
        string driveRoot = Environment.GetEnvironmentVariable("DASHAOHUO_BENCH_DRIVE") is { Length: > 0 } envDrive
            ? envDrive
            : @"C:\";
        var timer = Stopwatch.StartNew();
        long initialAllocated = GC.GetTotalAllocatedBytes();
        var scan = await new InMemoryVolumeScanService().ScanVolumeWithArenaAsync(driveRoot);
        long scanMs = timer.ElapsedMilliseconds;
        var anchors = await new LiveAnchorCollector().CollectAnchorsAsync(CancellationToken.None);
        long anchorMs = timer.ElapsedMilliseconds - scanMs;
        var aggregator = await SemanticDiskAggregator.CreateDefaultAsync();
        long readyMs = timer.ElapsedMilliseconds;
        var v = scan.Snapshot.Reconciliation;
        var result = aggregator.Aggregate(scan.Snapshot.ScanId, [scan.Arena], anchors, [v]);
        timer.Stop();
        long aggMs = timer.ElapsedMilliseconds - readyMs;
        long totalAllocated = GC.GetTotalAllocatedBytes() - initialAllocated;
        var outlineTimer = Stopwatch.StartNew();
        var outline = DiskOutlineBuilder.BuildCompressedOutline(result);
        string outlineText = DiskOutlineBuilder.FormatCompactOutline(outline, result);
        outlineTimer.Stop();
        var z = result.Accounting;
        long totalUnknownBytes = z.Zone2AiCandidateBytes + z.Zone3MicroClusterBytes;
        var coverage = Assert.IsType<AggregationCoverageMetrics>(result.Coverage);
        var directUnits = result.AiUnits.Where(u => !u.IsOverflowSummary && u.Domain != SemanticUnitDomain.OverflowSummary).ToArray();
        var overflowUnits = result.AiUnits.Where(u => u.IsOverflowSummary || u.Domain == SemanticUnitDomain.OverflowSummary).ToArray();
        long directBytes = directUnits.Sum(u => u.AllocatedBytes);
        long overflowBytes = overflowUnits.Sum(u => u.AllocatedBytes);
        double directCoverage = totalUnknownBytes <= 0 ? 1.0 : (double)directBytes / totalUnknownBytes;
        output.WriteLine("卷 {0}，盘符 {1}，扫描模式 {2}，容量 {3}，已用 {4}，可用 {5} 字节", v.VolumeSerial, driveRoot, scan.Snapshot.TierMode, v.TotalCapacityBytes, v.TotalUsedBytes, v.FreeBytes);
        output.WriteLine("节点 {0}，物理槽位 {1}，索引 {2}，系统保留 {3}，隔离区 {4}，未索引差额 {5}，硬链接去重 {6} 字节", scan.Arena.NodeCount, scan.Arena.FileSlotCount, v.DedupedMftAllocatedBytes, v.SystemReservedBytes, scan.Arena.LegacyVaultAllocatedBytes, v.UnindexedGapBytes, v.HardlinkInflationSavedBytes);
        output.WriteLine("四区字节 {0} / {1} / {2} / {3}，合计 {4}，闭合 {5}", z.Zone0ProtectedBytes, z.Zone1KnownRuleAndActiveBytes, z.Zone2AiCandidateBytes, z.Zone3MicroClusterBytes, z.AccountedSumBytes, z.IsExactClosed);
        output.WriteLine("活动记录 {0}，失效记录 {1}，离线卡 {2}，保护项 {3}，单元 {4} → {5}，汇总输入 {6}", result.ActiveAnchors.Count, result.GhostRegistryItems.Count, result.OfflineT1Cards.Count, result.ProtectedItems.Count, result.RawZone2And3CountBeforeCap, result.AiUnits.Count, result.OverflowMergedCount);
        output.WriteLine("BENCH_AGG_METRICS: Drive={0}; Tier={1}; Nodes={2}; ScanMs={3}; AggMs={4}; TotalMs={5}; AllocBytes={6}; OfflineT1={7}; RawUnits={8}; TotalUnits={9}; DirectUnits={10}; OverflowUnits={11}; OverflowMerged={12}; UnknownBytes={13}; DirectBytes={14}; OverflowBytes={15}; DirectCoverage={16:F6}; ComputedFloor={17}; Coverage={18:F6}; OutlineNodes={19}; OutlineMs={20}; OutlineChars={21}",
            driveRoot, scan.Snapshot.TierMode, scan.Arena.NodeCount, scanMs, aggMs, timer.ElapsedMilliseconds, totalAllocated,
            result.OfflineT1Cards.Count, result.RawZone2And3CountBeforeCap, result.AiUnits.Count,
            directUnits.Length, overflowUnits.Length, result.OverflowMergedCount,
            totalUnknownBytes, directBytes, overflowBytes, directCoverage, coverage.ComputedFloorBytes, coverage.DirectCoverageRatio,
            outline.Count, outlineTimer.ElapsedMilliseconds, outlineText.Length);
        foreach (var ov in overflowUnits.Take(2))
        {
            output.WriteLine("OVERFLOW_SAMPLE ({0}, {1} bytes): {2}", ov.Domain, ov.AllocatedBytes, string.Join(" | ", ov.MemberPaths.Take(5)));
        }
        foreach (var group in result.AiUnits.GroupBy(u => u.Domain)) output.WriteLine("{0}：{1} 个，{2} 字节", group.Key, group.Count(), group.Sum(u => u.AllocatedBytes));
        output.WriteLine("扫描 {0}，应用记录 {1}，规则准备 {2}，聚合 {3}，总耗时 {4} 毫秒，本次托管分配 {5} 字节", scanMs, anchorMs, readyMs - scanMs - anchorMs, aggMs, timer.ElapsedMilliseconds, totalAllocated);
        Assert.True(z.IsExactClosed);
        Assert.Equal(scan.Arena.DedupedMftAllocatedBytes, z.AccountedSumBytes);
        Assert.InRange(result.AiUnits.Count, 0, 1200);
    }

    private static void AssertChineseCard(DecisionCardV2 card)
    {
        Assert.True(card.IsDeterministicOfflineRule);
        Assert.True(card.PassedRedTeamReview);
        Assert.False(card.IsSelectedInBasket);
        Assert.Equal(RiskTier.T1SafeRegenerable, card.Tier);
        Assert.Equal(ExecutorAction.RecycleBin, card.RecommendedAction);
        Assert.True(ReviewTargetIdentity.ValidateSelection(card.ScanId, card.TargetPaths, card.TargetPaths));
        Assert.InRange(card.Title.Length, 1, 16);
        foreach (string text in new[] { card.Title, card.DeleteConsequenceSummary, card.RecreationCostSummary })
        {
            Assert.Matches("[一-鿿]", text);
            foreach (var token in new[] { "DP1", "RulePackEvaluator", "UnifiedPathGuard", "T1SafeRegenerable" }) Assert.DoesNotContain(token, text);
        }
    }

    private static void AssertClosed(SemanticAggregationResult result, params Tree[] trees)
    {
        var z = result.Accounting;
        Assert.True(z.IsExactClosed);
        Assert.Equal(trees.Sum(t => t.Arena.DedupedMftAllocatedBytes), z.AccountedSumBytes);
        Assert.Equal(z.Zone2AiCandidateBytes, result.AiUnits.Where(u => u.Zone == DiskZoneKind.Zone2SemanticAiCandidate).Sum(u => u.AllocatedBytes));
        Assert.Equal(z.Zone3MicroClusterBytes, result.AiUnits.Where(u => u.Zone == DiskZoneKind.Zone3MicroOrphanCluster).Sum(u => u.AllocatedBytes));
        Assert.Equal(result.AiUnits.Count, result.AiUnits.Select(u => u.UnitId).Distinct().Count());
        Assert.All(result.AiUnits, u => Assert.Equal(u.AllocatedBytes, u.Dossier.AllocatedBytes));
        var coverage = Assert.IsType<AggregationCoverageMetrics>(result.Coverage);
        Assert.Equal(z.Zone2AiCandidateBytes + z.Zone3MicroClusterBytes, coverage.TotalUnknownBytes);
        Assert.Equal(result.AiUnits.Where(u => !u.IsOverflowSummary).Sum(u => u.AllocatedBytes), coverage.DirectlyReviewedBytes);
        Assert.Equal(result.AiUnits.Where(u => u.IsOverflowSummary).Sum(u => u.AllocatedBytes), coverage.OverflowBytes);
        Assert.Equal(coverage.TotalUnknownBytes, coverage.DirectlyReviewedBytes + coverage.OverflowBytes);
        Assert.Equal(coverage.TotalUnknownBytes <= 0 ? 1.0 : (double)coverage.DirectlyReviewedBytes / coverage.TotalUnknownBytes, coverage.DirectCoverageRatio);
        Assert.Equal(result.RawZone2And3CountBeforeCap, coverage.RawCandidateCount);
        Assert.Equal(result.AiUnits.Count(u => !u.IsOverflowSummary), coverage.DirectUnitCount);
        Assert.Equal(result.AiUnits.Count(u => u.IsOverflowSummary), coverage.OverflowUnitCount);
    }

    private static RulePackEvaluator Rules(params RuleDefinition[] rules) => new([new RulePackDocument("test", "1", null, rules)]);

    [Theory]
    [InlineData(".git", true)]
    [InlineData(".git", false)]
    [InlineData(".hg", true)]
    [InlineData(".svn", true)]
    [InlineData("package.json", false)]
    [InlineData("Cargo.toml", false)]
    [InlineData("pyproject.toml", false)]
    [InlineData("App.csproj", false)]
    public void RepositoryInsideAppCachePreventsBlanketOfflineApproval(string marker, bool directory)
    {
        var tree = new Tree();
        const string cache = @"Users\U\AppData\Roaming\Slack\Cache";
        tree.File(cache + @"\payload.bin", 8 * MiB);
        string repository = cache + @"\nested\repo";
        if (directory) tree.Dir(repository + "\\" + marker);
        else tree.File(repository + "\\" + marker, 20);
        tree.File(repository + @"\source.cs", 10);
        var packs = new RulePackLoader().LoadFromDirectory(RulePackLoader.ResolveDefaultRulesDirectory()!);
        var result = new SemanticDiskAggregator(new RulePackEvaluator(packs.Packs)).Aggregate(ScanId, [tree.Arena], []);
        AssertClosed(result, tree);
        Assert.Empty(result.OfflineT1Cards);
        Assert.Contains(result.AiUnits, u => u.Domain == SemanticUnitDomain.DevEnvAndVirtualDisk);
    }

    [Theory]
    [InlineData("Slack", "Cache")]
    [InlineData("Discord", "Cache")]
    [InlineData("DingTalk_133", "cache")]
    [InlineData("ComfyUI", "temp")]
    public void ProjectNamedAfterAppKeepsProjectBoundary(string app, string cache)
    {
        var tree = new Tree();
        string project = $@"Projects\{app}\{cache}";
        tree.Dir(project + @"\.git");
        tree.File(project + @"\source.bin", 8 * MiB);
        var packs = new RulePackLoader().LoadFromDirectory(RulePackLoader.ResolveDefaultRulesDirectory()!);
        var result = new SemanticDiskAggregator(new RulePackEvaluator(packs.Packs)).Aggregate(ScanId, [tree.Arena], []);
        AssertClosed(result, tree);
        Assert.Empty(result.OfflineT1Cards);
        var unit = Assert.Single(result.AiUnits);
        Assert.Equal(SemanticUnitDomain.DevEnvAndVirtualDisk, unit.Domain);
        Assert.Equal(@"D:\" + project, unit.PrimaryPath);
    }

    [Fact]
    public void VerifiedGeneratedBuildOutputAllowsDependencyManifestsButNeverNestedRepository()
    {
        var tree = new Tree();
        tree.File(@"repo\package.json", 20);
        tree.File(@"repo\node_modules\dependency\package.json", 20);
        tree.File(@"repo\node_modules\dependency\payload.bin", 8 * MiB);
        var generated = new RuleDefinition("fixture.generated", "构建缓存", "dev-build", RiskTier.T1SafeRegenerable,
            new RuleAnchors(["node_modules"], NextTo: ["package.json"]), DirectDeleteAllowed: true);
        var aggregator = new SemanticDiskAggregator(Rules(generated));
        var result = aggregator.Aggregate(ScanId, [tree.Arena], []);
        AssertClosed(result, tree);
        Assert.Equal(@"D:\repo\node_modules", Assert.Single(Assert.Single(result.OfflineT1Cards).TargetPaths));
        tree.Dir(@"repo\node_modules\dependency\.git");
        var guarded = aggregator.Aggregate(ScanId, [tree.Arena], []);
        AssertClosed(guarded, tree);
        Assert.Empty(guarded.OfflineT1Cards);
    }

    [Fact]
    public void VerifiedPortableInstallCanStillSupplyAppContext()
    {
        var tree = new Tree();
        tree.File(@"Portable\Slack\Cache\payload", 8 * MiB);
        var packs = new RulePackLoader().LoadFromDirectory(RulePackLoader.ResolveDefaultRulesDirectory()!);
        var anchor = new LiveAnchorRecord("slack", AnchorKind.Win32RegistryUninstall, "Slack", null, null, @"D:\Portable\Slack", null);
        var result = new SemanticDiskAggregator(new RulePackEvaluator(packs.Packs)).Aggregate(ScanId, [tree.Arena], [anchor]);
        AssertClosed(result, tree);
        Assert.Equal(@"D:\Portable\Slack\Cache", Assert.Single(Assert.Single(result.OfflineT1Cards).TargetPaths));
    }

    [Fact]
    public void OfflineTargetsRespectExecutionHardFenceAndPreserveAllowedTempChildren()
    {
        var tree = new Tree();
        tree.File(@"Windows\Temp\payload", MiB);
        tree.File(@"Users\U\AppData\Local\Temp\payload", 2 * MiB);
        tree.File(@"work\cache\payload", 3 * MiB);
        tree.File(@"work\cache\WindowsApps\payload", 4 * MiB);
        var rule = new RuleDefinition("temp", "临时缓存", "system", RiskTier.T1SafeRegenerable,
            new RuleAnchors(["Temp", "cache"]), DirectDeleteAllowed: true);
        var result = new SemanticDiskAggregator(Rules(rule)).Aggregate(ScanId, [tree.Arena], []);
        AssertClosed(result, tree);
        var card = Assert.Single(result.OfflineT1Cards);
        Assert.All(card.TargetPaths, path => Assert.Null(ExecutionPathFence.EvaluateStaticHardFence(path)));
        Assert.Equal(5 * MiB, card.TotalAllocatedBytes);
        Assert.Contains(@"D:\Users\U\AppData\Local\Temp\payload", card.TargetPaths);
        Assert.Contains(@"D:\work\cache\payload", card.TargetPaths);
        Assert.DoesNotContain(card.TargetPaths, path => path.StartsWith(@"D:\Windows", StringComparison.OrdinalIgnoreCase));
    }

    [Fact]
    public void IndependentTreeProtectionPreservesActiveInstallAndAllowsExplicitSafeSubdirectory()
    {
        var tree = new Tree();
        tree.File(@"Portable\ComfyUI\temp\cache.tmp", 100);
        tree.File(@"Portable\ComfyUI\models\model.gguf", 100);
        tree.File(@"Portable\ComfyUI\app.exe", 100);
        tree.File(@"Portable\unrelated.tmp", 100);
        tree.Arena.ComputeRollups();
        LiveAnchorRecord[] anchors = [new("app", default, "ComfyUI", null, null,
            @"D:\Portable\ComfyUI", @"D:\Portable\ComfyUI\app.exe")];
        Assert.True(SemanticDiskAggregator.HasIndependentTreeProtection(tree.Arena, @"D:\Portable", anchors));
        Assert.True(SemanticDiskAggregator.HasIndependentTreeProtection(tree.Arena, @"D:\Portable\ComfyUI", anchors));
        Assert.True(SemanticDiskAggregator.HasIndependentTreeProtection(tree.Arena, @"D:\Portable\ComfyUI\app.exe", anchors));
        Assert.True(SemanticDiskAggregator.HasIndependentTreeProtection(tree.Arena, @"D:\Portable\ComfyUI\models", anchors));
        Assert.False(SemanticDiskAggregator.HasIndependentTreeProtection(tree.Arena, @"D:\Portable\ComfyUI\temp", anchors));
        Assert.False(SemanticDiskAggregator.HasIndependentTreeProtection(tree.Arena, @"D:\Portable\unrelated.tmp", anchors));
    }

    [Fact]
    public void IndependentTreeProtectionHonorsCallerCancellation()
    {
        var tree = new Tree();
        tree.File(@"work\cache\safe.tmp", 100);
        tree.Arena.ComputeRollups();
        using var cts = new CancellationTokenSource();
        cts.Cancel();
        Assert.Throws<OperationCanceledException>(() => SemanticDiskAggregator.HasIndependentTreeProtection(
            tree.Arena, @"D:\work\cache", [], ct: cts.Token));
    }

    [Theory]
    [InlineData("cloud")]
    [InlineData("metadata")]
    [InlineData("reparse")]
    public void IndependentTreeProtectionInspectsHardIndexedDescendants(string kind)
    {
        var tree = new Tree();
        if (kind == "reparse") tree.Dir(@"work\cache\protected", attrs: 0x400, tag: 0xA0000003);
        else tree.File(@"work\cache\protected", 100, cloud: kind == "cloud", meta: kind == "metadata");
        tree.File(@"work\sibling.tmp", 100);
        tree.Arena.ComputeRollups();
        Assert.True(SemanticDiskAggregator.HasIndependentTreeProtection(tree.Arena, @"D:\work\cache", []));
        Assert.True(SemanticDiskAggregator.HasIndependentTreeProtection(tree.Arena, @"D:\work\cache\protected", []));
        Assert.False(SemanticDiskAggregator.HasIndependentTreeProtection(tree.Arena, @"D:\work\sibling.tmp", []));
        Assert.True(SemanticDiskAggregator.HasIndependentTreeProtection(tree.Arena, @"D:\work\not-indexed", []));
    }

    private sealed class RecordingGuard : IUnifiedPathGuard
    {
        public string Name => nameof(RecordingGuard);
        public List<string> Paths { get; } = [];
        public PathGuardVerdict Evaluate(string canonicalPath, uint fileAttributes = 0, uint reparseTag = 0, bool hasReparseAncestor = false)
        {
            Paths.Add(canonicalPath);
            return UnifiedPathGuard.Default.Evaluate(canonicalPath, fileAttributes, reparseTag, hasReparseAncestor);
        }
    }

    private sealed class Tree
    {
        public readonly ScanArena Arena;
        private readonly Dictionary<string, int> _dirs = new(StringComparer.OrdinalIgnoreCase);

        public Tree(char drive = 'D')
        {
            Arena = new ScanArena($"vol-{drive}", $"{drive}:", $@"{drive}:\");
            _dirs.Add("", Arena.AddRootNode());
        }

        public int Dir(string path, uint attrs = 0, uint tag = 0)
        {
            if (_dirs.TryGetValue(path, out int existing)) return existing;
            int parent = Dir(Path.GetDirectoryName(path) ?? "");
            int slot = Slot(true, 0, 0, 1, UnifiedPathGuard.FileAttributeDirectory | attrs, tag, false, false);
            return _dirs[path] = Arena.AddTreeLink(parent, slot, Path.GetFileName(path));
        }

        public int File(string path, long bytes, long ticks = 0, int links = 1, uint attrs = 0, bool cloud = false, bool meta = false)
        {
            int parent = Dir(Path.GetDirectoryName(path) ?? "");
            int slot = Slot(false, bytes, ticks, links, attrs, 0, cloud, meta);
            return Arena.AddTreeLink(parent, slot, Path.GetFileName(path));
        }

        public void Link(string path, int existingNode) => Arena.AddTreeLink(Dir(Path.GetDirectoryName(path) ?? ""), Arena.GetFileSlot(existingNode), Path.GetFileName(path));

        private int Slot(bool dir, long bytes, long ticks, int links, uint attrs, uint tag, bool cloud, bool meta) =>
            Arena.GetOrAddFileSlot((ulong)Arena.FileSlotCount + 20, 0, true, dir, bytes, bytes, cloud ? bytes : 0,
                ticks, ticks, attrs, tag, links, links > 0, cloud, false, meta);
    }
}
