using System.Globalization;
using System.IO;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Graph;
using AiDiskCleaner.Core.Scan;
using Xunit;

namespace AiDiskCleaner.Tests.Graph;

public sealed class DiskOutlineAndPartitionPlanTests
{
    private const long MiB = 1024L * 1024;

    [Fact]
    public void OutlinePrioritizesDirectBytesDeterministicallyAndFitsThePromptWindow()
    {
        var units = Enumerable.Range(0, 500).Select(i => Unit("unit_" + i.ToString("D24"), 500 - i / 2) with
        {
            PrimaryPath = @"D:\data\" + new string('长', 300), DisplayName = new string('名', 100),
            MatchedAnchor = new("app", AnchorKind.Win32RegistryUninstall, new string('应', 100), null, null, null, null),
        }).ToArray();
        var overflow = Unit("overflow", long.MaxValue / 2) with { IsOverflowSummary = true };
        var aggregation = Aggregation(units.Append(overflow).Reverse().ToArray());
        var nodes = DiskOutlineBuilder.BuildCompressedOutline(aggregation);

        Assert.Equal(240, nodes.Count);
        Assert.Equal(units.Take(240).Select(u => u.UnitId), nodes.Select(n => n.NodeId));
        Assert.Equal(nodes, DiskOutlineBuilder.BuildCompressedOutline(aggregation with { AiUnits = aggregation.AiUnits.Reverse().ToArray() }));
        string compact = DiskOutlineBuilder.FormatCompactOutline(nodes, aggregation);
        Assert.True(compact.Length < 24_000, $"Outline has {compact.Length} characters.");
        Assert.Equal(nodes.Count + 2, compact.Split('\n', StringSplitOptions.RemoveEmptyEntries).Length);
        Assert.All(nodes, n => Assert.Contains(n.NodeId, compact));
    }

    [Theory]
    [InlineData(-1, 10)]
    [InlineData(0, 10)]
    [InlineData(10, 10)]
    [InlineData(240, 240)]
    [InlineData(1000, 400)]
    public void OutlineClampsRequestedCapacity(int requested, int expected)
    {
        var aggregation = Aggregation(Enumerable.Range(0, 500).Select(i => Unit($"u{i}")).ToArray());
        Assert.Equal(expected, DiskOutlineBuilder.BuildCompressedOutline(aggregation, requested).Count);
    }

    [Fact]
    public void OutlineUsesCoverageExtensionsAnchorsAndExpansionEligibility()
    {
        var unit = Unit("direct", 25);
        unit = unit with { Dossier = unit.Dossier with { TopExtensions = [(".txt", .1), (".bin", .5), (".cs", .3), (".log", .05)] } };
        var aggregation = Aggregation(unit, unit with { UnitId = "dev", Domain = SemanticUnitDomain.DevEnvAndVirtualDisk },
            unit with { UnitId = "orphan", Domain = SemanticUnitDomain.AppDataOrphan },
            unit with { UnitId = "micro", Domain = SemanticUnitDomain.MicroOrphanCluster },
            unit with { UnitId = "overflow-domain", Domain = SemanticUnitDomain.OverflowSummary },
            unit with { UnitId = "overflow-flag", IsOverflowSummary = true },
            unit with { UnitId = "leaf", Dossier = unit.Dossier with { DirCount = 0 } });
        aggregation = aggregation with { Coverage = new(100, 25, 75, .25, 0, 7, 5, 2) };
        var nodes = DiskOutlineBuilder.BuildCompressedOutline(aggregation).ToDictionary(n => n.NodeId);
        Assert.All(nodes.Values, n => Assert.Equal(.25, n.UnknownByteShare));
        Assert.StartsWith(".bin:", nodes["direct"].TopExtSummary);
        Assert.DoesNotContain(".log", nodes["direct"].TopExtSummary);
        Assert.Equal("未知", nodes["direct"].AnchorTag);
        Assert.Equal("开发工程", nodes["dev"].AnchorTag);
        Assert.Equal("应用残留", nodes["orphan"].AnchorTag);
        Assert.True(nodes["direct"].CanExpand);
        foreach (string id in new[] { "micro", "overflow-domain", "overflow-flag", "leaf" }) Assert.False(nodes[id].CanExpand);
        Assert.All(DiskOutlineBuilder.BuildCompressedOutline(aggregation with { Coverage = aggregation.Coverage with { TotalUnknownBytes = 0 } }),
            n => Assert.Equal(0d, n.UnknownByteShare));
        Assert.Empty(DiskOutlineBuilder.BuildCompressedOutline(Aggregation()));
    }

    [Fact]
    public void OutlineFormattingIsSingleLineAndCultureIndependent()
    {
        var aggregation = Aggregation(Unit("unit", 1_234_567));
        var node = new DiskOutlineNode("unit", "D:\\data\\a\nb", "display", 1_234_567, .125, 10, 2, ".bin\n.bin", "a\r\nb", true);
        var previous = CultureInfo.CurrentCulture;
        try
        {
            CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("fr-FR");
            string french = DiskOutlineBuilder.FormatCompactOutline([node], aggregation);
            CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("en-US");
            Assert.Equal(french, DiskOutlineBuilder.FormatCompactOutline([node], aggregation));
            Assert.Equal(3, french.Split('\n', StringSplitOptions.RemoveEmptyEntries).Length);
        }
        finally { CultureInfo.CurrentCulture = previous; }
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void DeterministicFallbackAndEmptyPlanReturnTheBaseline(bool fallback)
    {
        var aggregation = Aggregation(Unit("a"), Unit("b"));
        var plan = new DiskPartitionPlan(fallback ? [new PartitionDirective("a", PartitionDirectiveKind.SkipKeep, null, null)] : [], UnifiedTokenUsage.Zero, fallback);
        var applied = DiskOutlineBuilder.ApplyPartitionPlan(aggregation, new Dictionary<string, ScanArena>(), plan, maxTotalUnits: 0);
        Assert.Same(aggregation.AiUnits, applied.Units);
        Assert.Empty(applied.PlannerKeptItems);
        Assert.Empty(applied.PlannerKeepOverlapPaths);
        Assert.Equal(0, applied.SkippedUnitCount);
        Assert.Equal(0, applied.ExpandedDirectoryCount);
    }

    [Fact]
    public void PlannerKeepExportsCompleteMembershipWithoutProtectingSibling()
    {
        var unit = Unit("a") with { CompleteMemberPaths = [@"D:\data\a", @"D:\data\omitted"] };
        var result = Apply(Aggregation(unit), new PartitionDirective(unit.UnitId, PartitionDirectiveKind.SkipKeep, null, null));
        Assert.Empty(result.Units);
        Assert.Equal(unit.CompleteMemberPaths, result.PlannerKeepOverlapPaths);
        Assert.DoesNotContain(@"D:\data\sibling", result.PlannerKeepOverlapPaths);
    }

    [Fact]
    public void UnknownInvalidAndDuplicateDirectivesCannotDropOmittedUnits()
    {
        var units = new[] { Unit("a"), Unit("b"), Unit("omitted") };
        var applied = Apply(Aggregation(units),
            new PartitionDirective("missing", PartitionDirectiveKind.SkipKeep, null, null),
            new PartitionDirective("a", (PartitionDirectiveKind)999, null, null),
            new PartitionDirective("a", PartitionDirectiveKind.GroupBatch, " \r\n<> ", null),
            new PartitionDirective("a", PartitionDirectiveKind.SkipKeep, null, null),
            new PartitionDirective("a", PartitionDirectiveKind.GroupBatch, "ignored", null),
            new PartitionDirective("b", PartitionDirectiveKind.InspectUnit, null, null),
            new PartitionDirective("b", PartitionDirectiveKind.SkipKeep, null, null));
        Assert.Equal(units.Skip(1), applied.Units);
        Assert.Equal(1, applied.SkippedUnitCount);
        Assert.Single(applied.PlannerKeptItems);
    }

    [Theory]
    [InlineData(@"relative\path")]
    [InlineData(@"D:relative")]
    [InlineData(@"D:\data\..\Windows")]
    [InlineData(@"D:\data\.\child")]
    [InlineData(@"D:\data\file:stream")]
    [InlineData(@"D:\data\wild*")]
    [InlineData(@"D:\data\bad|name")]
    [InlineData(@"D:\data\.ssh.\key")]
    [InlineData(@"D:\")]
    [InlineData(@"D:\Windows\Temp\child")]
    [InlineData(@"D:\work\.aws\credentials")]
    [InlineData(@"D:\work\cookies")]
    [InlineData(@"D:\ProgramData\Package Cache\pkg")]
    [InlineData(@"D:\Users\U\AppData\Local\Temp")]
    [InlineData(@"\\server\share\dir")]
    [InlineData("")]
    public void InvalidOrHardFencedPathsIgnoreEveryDirective(string path)
    {
        foreach (var kind in Enum.GetValues<PartitionDirectiveKind>())
        {
            var unit = Unit("a") with { PrimaryPath = path, MemberPaths = [path] };
            AssertUnchanged(unit, Apply(Aggregation(unit), new PartitionDirective("a", kind, "tag", null)));
            var mixed = Unit("a") with { MemberPaths = [@"D:\data\safe", path] };
            AssertUnchanged(mixed, Apply(Aggregation(mixed), new PartitionDirective("a", kind, "tag", null)));
        }
    }

    [Theory]
    [InlineData(DiskZoneKind.Zone0SystemHardProtected)]
    [InlineData(DiskZoneKind.Zone1DeterministicKnown)]
    public void ZoneZeroAndOneNeverReceivePlannerChanges(DiskZoneKind zone)
    {
        var unit = Unit("a") with { Zone = zone };
        foreach (var kind in Enum.GetValues<PartitionDirectiveKind>())
            AssertUnchanged(unit, Apply(Aggregation(unit), new PartitionDirective("a", kind, "tag", null)));
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void OverflowUnitsAreNeverDirectiveTargets(bool flag)
    {
        var unit = Unit("a") with { IsOverflowSummary = flag, Domain = flag ? SemanticUnitDomain.UserCustomAndLargeFiles : SemanticUnitDomain.OverflowSummary };
        foreach (var kind in Enum.GetValues<PartitionDirectiveKind>())
            AssertUnchanged(unit, Apply(Aggregation(unit), new PartitionDirective("a", kind, "tag", null)));
    }

    [Fact]
    public void SkipKeepEmitsCanonicalSubtreeMembersWithoutDuplicateByteClaims()
    {
        var unit = Unit("keep") with { MemberPaths = [@"d:/data/a/", @"D:\data\b"] };
        var omitted = Unit("omitted");
        var applied = Apply(Aggregation(unit, omitted), new PartitionDirective("keep", PartitionDirectiveKind.SkipKeep, null, "  "));
        Assert.Same(omitted, Assert.Single(applied.Units));
        Assert.Equal(new[] { @"D:\data\a", @"D:\data\b" }, applied.PlannerKeepOverlapPaths);
        Assert.Equal(2, applied.PlannerKeptItems.Count);
        Assert.All(applied.PlannerKeptItems, k =>
        {
            Assert.Equal(KeepPathScope.Subtree, k.Scope);
            Assert.Equal("全局分块规划已标记为保留。", k.ReasonProtected);
            Assert.Equal(0, k.AllocatedBytes);
            Assert.Contains(k.CanonicalPath, applied.PlannerKeepOverlapPaths);
        });
        Assert.Equal(1, applied.SkippedUnitCount);
    }

    [Theory]
    [InlineData(17, false)]
    [InlineData(2, true)]
    public void LargeOrMicroKeepsHaveEntityOnlySummaryAndAllOverlapPaths(int members, bool micro)
    {
        var unit = Unit("a") with
        {
            Domain = micro ? SemanticUnitDomain.MicroOrphanCluster : SemanticUnitDomain.AppDataOrphan,
            MemberPaths = Enumerable.Range(0, members).Select(i => $@"D:\data\member-{i}").ToArray(),
        };
        var applied = Apply(Aggregation(unit), new PartitionDirective("a", PartitionDirectiveKind.SkipKeep, null, "  项目仍在使用。  "));
        Assert.Empty(applied.Units);
        var keep = Assert.Single(applied.PlannerKeptItems);
        Assert.Equal(KeepPathScope.EntityOnly, keep.Scope);
        Assert.Equal(unit.PrimaryPath, keep.CanonicalPath);
        Assert.Equal(unit.AllocatedBytes, keep.AllocatedBytes);
        Assert.Equal("项目仍在使用。", keep.ReasonProtected);
        Assert.Equal(members, applied.PlannerKeepOverlapPaths.Count);
    }

    [Fact]
    public void GroupBatchSanitizesAndBoundsTagsWithoutChangingTheUnit()
    {
        var unit = Unit("a");
        string dirty = "  开发<>\r\n_批次-" + new string('x', 50) + "  ";
        var result = Assert.Single(Apply(Aggregation(unit), new PartitionDirective("a", PartitionDirectiveKind.GroupBatch, dirty, null)).Units);
        Assert.Equal("开发_批次-" + new string('x', 26), result.PlannerBatchTag);
        Assert.NotNull(result.PlannerBatchTag);
        Assert.Equal(32, result.PlannerBatchTag.Length);
        Assert.Equal(unit, result with { PlannerBatchTag = null });
        AssertUnchanged(unit, Apply(Aggregation(unit), new PartitionDirective("a", PartitionDirectiveKind.GroupBatch, "\t<>", null)));
    }

    [Theory]
    [InlineData(PartitionDirectiveKind.SkipKeep)]
    [InlineData(PartitionDirectiveKind.ExpandSubtree)]
    public void ProtectedOfflineAndCallerPathsFenceBothAncestorsAndDescendants(PartitionDirectiveKind kind)
    {
        var tree = SplitTree();
        var unit = tree.Unit("a", "data");
        foreach (string blocked in new[] { @"D:\data", @"D:\data\left", @"d:/data/right/payload.bin/", @"D:\" })
        {
            var aggregation = Aggregation(unit);
            AssertUnchanged(unit, ApplyTree(tree, aggregation, kind, blocked: new HashSet<string> { blocked }));
            AssertUnchanged(unit, ApplyTree(tree, aggregation with { ProtectedItems = [Keep(blocked)] }, kind));
            AssertUnchanged(unit, ApplyTree(tree, aggregation with { OfflineT1Cards = [Card(blocked)] }, kind));
        }
        var sibling = ApplyTree(tree, Aggregation(unit), kind, blocked: new HashSet<string> { @"D:\data-neighbor" });
        Assert.Equal(kind == PartitionDirectiveKind.SkipKeep ? 1 : 0, sibling.SkippedUnitCount);
        Assert.Equal(kind == PartitionDirectiveKind.ExpandSubtree ? 1 : 0, sibling.ExpandedDirectoryCount);
    }

    [Fact]
    public void EntityOnlyProtectionDoesNotBecomeRecursiveProtection()
    {
        var unit = Unit("a") with { PrimaryPath = @"D:\data\child", MemberPaths = [@"D:\data\child"] };
        var aggregation = Aggregation(unit) with { ProtectedItems = [Keep(@"D:\data") with { Scope = KeepPathScope.EntityOnly }] };
        Assert.Equal(1, Apply(aggregation, new PartitionDirective("a", PartitionDirectiveKind.SkipKeep, null, null)).SkippedUnitCount);
        AssertUnchanged(unit, Apply(aggregation with { ProtectedItems = [Keep(@"D:\data\child\nested") with { Scope = KeepPathScope.EntityOnly }] },
            new PartitionDirective("a", PartitionDirectiveKind.SkipKeep, null, null)));
    }

    [Theory]
    [InlineData("secret")]
    [InlineData("reparse")]
    [InlineData("cloud")]
    [InlineData("meta")]
    [InlineData("quarantine")]
    public void MixedUnsafeDescendantsDeclineExpansionAndSkipKeep(string kind)
    {
        var tree = SplitTree();
        if (kind == "secret") tree.File(@"data\nested\.aws\credentials", MiB);
        if (kind == "reparse") tree.Dir(@"data\mount", UnifiedPathGuard.FileAttributeReparsePoint, 0xA0000003);
        if (kind == "cloud") tree.File(@"data\cloud.bin", MiB, cloud: true);
        if (kind == "meta") tree.File(@"data\meta.bin", MiB, meta: true);
        if (kind == "quarantine") tree.Dir(@"data\.AiDiskCleaner.Quarantine");
        var unit = tree.Unit("a", "data");
        foreach (var directive in new[] { PartitionDirectiveKind.SkipKeep, PartitionDirectiveKind.ExpandSubtree })
            AssertUnchanged(unit, ApplyTree(tree, Aggregation(unit), directive));
    }

    [Fact]
    public void ReparseAncestorCannotBeBypassedByAnEligibleLookingMember()
    {
        var tree = new Tree();
        tree.Dir("mount", UnifiedPathGuard.FileAttributeReparsePoint, 0xA0000003);
        tree.File(@"mount\data\left\payload", MiB);
        tree.File(@"mount\data\right\payload", MiB);
        var unit = tree.Unit("a", @"mount\data");
        AssertUnchanged(unit, ApplyTree(tree, Aggregation(unit), PartitionDirectiveKind.ExpandSubtree));
        AssertUnchanged(unit, ApplyTree(tree, Aggregation(unit), PartitionDirectiveKind.SkipKeep));
    }

    [Fact]
    public void ExpansionConservesBytesAndBuildsAccurateDisjointDossiers()
    {
        var tree = new Tree();
        int large = tree.File(@"data\left\large.bin", 60 * MiB, ticks: 100, links: 2);
        tree.Link(@"data\left\large-copy.bin", large);
        tree.File(@"data\left\model.gguf", MiB, ticks: 300);
        tree.File(@"data\right\source.cs", 10 * MiB, ticks: 200);
        tree.File(@"data\loose.txt", MiB, ticks: 400);
        tree.File(@"data\loose.log", MiB, ticks: 500);
        var unit = tree.Unit("a", "data");
        var edge = new DependencyEdgeRecord(1, unit.UnitId, null, @"D:\data", DependencyEdgeKind.LiveProcessOrLock, "仍被使用", true);
        unit = unit with { RelatedEdges = [edge] };
        var applied = ApplyTree(tree, Aggregation(unit), PartitionDirectiveKind.ExpandSubtree, batchTag: "  开发  ");

        Assert.Equal(1, applied.ExpandedDirectoryCount);
        Assert.Equal(3, applied.Units.Count);
        AssertConserved(unit, applied.Units);
        Assert.All(applied.Units, child =>
        {
            Assert.StartsWith("unit_exp_", child.UnitId);
            Assert.Equal("开发", child.PlannerBatchTag);
            Assert.Equal(child.AllocatedBytes, child.ExclusiveFreeableBytes);
            Assert.Equal(child.ExclusiveFreeableBytes, child.Dossier.ExclusiveFreeableBytes);
            Assert.Equal(child.PrimaryPath, child.Dossier.PrimaryPath);
            Assert.Equal(child.UnitId, Assert.Single(child.RelatedEdges).SourceEntityId);
            Assert.True(Assert.Single(child.RelatedEdges).BlocksDeletion);
        });
        var left = Assert.Single(applied.Units, u => u.PrimaryPath == @"D:\data\left");
        Assert.Equal(2, left.Dossier.FileCount);
        Assert.Equal(0, left.Dossier.DirCount);
        Assert.Equal(100L, left.Dossier.OldestMtimeUtcTicks);
        Assert.Equal(300L, left.Dossier.NewestMtimeUtcTicks);
        Assert.Equal(".bin", left.Dossier.TopExtensions[0].Extension);
        Assert.Equal(60d / 61, left.Dossier.TopExtensions[0].ByteShare, 8);
        Assert.Single(left.Dossier.TopLargeFiles);
        Assert.Equal(".gguf", Assert.Single(left.Dossier.SpecialExtensionFiles).Extension);
        var loose = Assert.Single(applied.Units, u => u.MemberPaths.Count == 2);
        Assert.Equal(2, loose.Dossier.FileCount);
        Assert.Equal(2 * MiB, loose.AllocatedBytes);
        Assert.Equal(applied.Units.Select(u => u.UnitId), ApplyTree(tree, Aggregation(unit), PartitionDirectiveKind.ExpandSubtree).Units.Select(u => u.UnitId));
    }

    [Fact]
    public void DominantDirectoryExpandsOneMoreLevelWithoutLosingItsSiblings()
    {
        var tree = new Tree();
        tree.File(@"data\dominant\a\payload", 40 * MiB);
        tree.File(@"data\dominant\b\payload", 40 * MiB);
        tree.File(@"data\sibling\payload", 10 * MiB);
        tree.File(@"data\loose.bin", 10 * MiB);
        var unit = tree.Unit("a", "data");
        var applied = ApplyTree(tree, Aggregation(unit), PartitionDirectiveKind.ExpandSubtree);
        Assert.Equal(4, applied.Units.Count);
        AssertConserved(unit, applied.Units);
        Assert.Contains(applied.Units, u => u.PrimaryPath == @"D:\data\dominant\a");
        Assert.Contains(applied.Units, u => u.PrimaryPath == @"D:\data\dominant\b");
        Assert.Contains(applied.Units, u => u.PrimaryPath == @"D:\data\sibling");
        Assert.Contains(applied.Units.SelectMany(u => u.MemberPaths), p => p == @"D:\data\loose.bin");
    }

    [Fact]
    public void ExpansionUsesOnlyEligibleMembersInsteadOfTheWholePrimaryContainer()
    {
        var tree = SplitTree();
        tree.File(@"data\unowned\payload", 3 * MiB);
        var unit = tree.Unit("a", "data") with { MemberPaths = [@"D:\data\left", @"D:\data\right"], AllocatedBytes = 20 * MiB };
        // Give each member a child directory so both are actionable directory splits.
        tree.File(@"data\left\nested\a", MiB);
        tree.File(@"data\right\nested\b", MiB);
        unit = unit with { AllocatedBytes = 22 * MiB };
        var applied = ApplyTree(tree, Aggregation(unit), PartitionDirectiveKind.ExpandSubtree);
        Assert.Equal(1, applied.ExpandedDirectoryCount);
        AssertConserved(unit, applied.Units);
        Assert.DoesNotContain(applied.Units.SelectMany(u => u.MemberPaths), p => p.Contains("unowned", StringComparison.Ordinal));
    }

    [Fact]
    public void AggregatorOutputExpandsWithoutResurrectingProtectedMembers()
    {
        var tree = SplitTree();
        tree.Dir(@"data\.git");
        var aggregator = new SemanticDiskAggregator(new RulePackEvaluator([]));
        var aggregation = aggregator.Aggregate("outline-integration", [tree.Arena], []);
        var parent = Assert.Single(aggregation.AiUnits);
        var arenas = new Dictionary<string, ScanArena> { [tree.Arena.VolumeSerial] = tree.Arena };
        var plan = Plan(new PartitionDirective(parent.UnitId, PartitionDirectiveKind.ExpandSubtree, null, null));
        var applied = DiskOutlineBuilder.ApplyPartitionPlan(aggregation, arenas, plan);
        Assert.Equal(1, applied.ExpandedDirectoryCount);
        AssertConserved(parent, applied.Units);

        tree.File(@"data\.aws\credentials", MiB);
        var mixed = aggregator.Aggregate("outline-integration", [tree.Arena], []);
        Assert.Contains(mixed.ProtectedItems, k => k.CanonicalPath == @"D:\data\.aws");
        AssertUnchanged(Assert.Single(mixed.AiUnits), DiskOutlineBuilder.ApplyPartitionPlan(mixed, arenas, plan));
    }

    [Fact]
    public void HardlinksAcrossChildrenDeclineWhileInternalAndExternalLinksKeepAccurateAccounting()
    {
        var tree = SplitTree();
        int link = tree.File(@"data\left\shared.bin", 3 * MiB, links: 2);
        tree.Link(@"data\right\shared.bin", link);
        var unit = tree.Unit("a", "data");
        AssertUnchanged(unit, ApplyTree(tree, Aggregation(unit), PartitionDirectiveKind.ExpandSubtree));

        var external = SplitTree();
        int outside = external.File(@"data\left\linked.bin", 3 * MiB, links: 2);
        external.Link(@"outside\alias.bin", outside);
        var externalUnit = external.Unit("a", "data");
        var applied = ApplyTree(external, Aggregation(externalUnit), PartitionDirectiveKind.ExpandSubtree);
        AssertConserved(externalUnit, applied.Units);
        var left = Assert.Single(applied.Units, u => u.PrimaryPath == @"D:\data\left");
        Assert.Equal(3 * MiB, left.HardlinkSharedBytes);
        Assert.Equal(10 * MiB, left.ExclusiveFreeableBytes);
    }

    [Fact]
    public void UnknownLinkCountsAndOmittedLargeFilesRemainAccurate()
    {
        var tree = new Tree();
        for (int i = 0; i < 7; i++) tree.File($@"data\left\large-{i}.bin", 50 * MiB, links: i == 0 ? 0 : 1);
        tree.File(@"data\right\payload", 100 * MiB);
        var unit = tree.Unit("a", "data");
        var applied = ApplyTree(tree, Aggregation(unit), PartitionDirectiveKind.ExpandSubtree);
        AssertConserved(unit, applied.Units);
        var left = Assert.Single(applied.Units, u => u.PrimaryPath == @"D:\data\left");
        Assert.Null(left.ExclusiveFreeableBytes);
        Assert.Equal(7, left.Dossier.FileCount);
        Assert.Equal(5, left.Dossier.TopLargeFiles.Count);
        Assert.Equal(2, left.Dossier.OmittedLargeFileCount);
        Assert.Equal(100 * MiB, left.Dossier.OmittedLargeFileBytes);
        Assert.Equal(".bin 2 个", left.Dossier.OmittedLargeFileByExtSummary);
    }

    [Theory]
    [InlineData("missing-arena")]
    [InlineData("missing-path")]
    [InlineData("wrong-volume")]
    [InlineData("multiple-volumes")]
    [InlineData("multiple-drives")]
    [InlineData("overlapping-members")]
    [InlineData("byte-drift")]
    public void UnprovableExpansionsLeaveTheOriginalUntouched(string problem)
    {
        var tree = SplitTree();
        var unit = tree.Unit("a", "data");
        var arenas = new Dictionary<string, ScanArena> { [tree.Arena.VolumeSerial] = tree.Arena };
        if (problem == "missing-arena") arenas.Clear();
        if (problem == "missing-path") unit = unit with { MemberPaths = [@"D:\data\missing"] };
        if (problem == "wrong-volume") unit = unit with { VolumeSerials = ["wrong"] };
        if (problem == "multiple-volumes") unit = unit with { VolumeSerials = ["vol-D", "vol-E"] };
        if (problem == "multiple-drives") unit = unit with { MemberPaths = [@"D:\data", @"E:\data"] };
        if (problem == "overlapping-members") unit = unit with { MemberPaths = [@"D:\data", @"D:\data\left"] };
        if (problem == "byte-drift") unit = unit with { AllocatedBytes = unit.AllocatedBytes - 1 };
        AssertUnchanged(unit, DiskOutlineBuilder.ApplyPartitionPlan(Aggregation(unit), arenas, Plan(new PartitionDirective("a", PartitionDirectiveKind.ExpandSubtree, null, null))));
    }

    [Fact]
    public void FewerThanTwoActionableSplitsAndMicroUnitsRemainIntact()
    {
        var tree = new Tree();
        tree.File(@"data\only\payload", MiB);
        tree.Dir(@"data\empty");
        var unit = tree.Unit("a", "data");
        AssertUnchanged(unit, ApplyTree(tree, Aggregation(unit), PartitionDirectiveKind.ExpandSubtree));
        var microTree = SplitTree();
        var micro = microTree.Unit("a", "data") with { Domain = SemanticUnitDomain.MicroOrphanCluster };
        AssertUnchanged(micro, ApplyTree(microTree, Aggregation(micro), PartitionDirectiveKind.ExpandSubtree));
    }

    [Theory]
    [InlineData(0, 1200, 0)]
    [InlineData(1, 1200, 1)]
    [InlineData(24, 3, 0)]
    [InlineData(24, 4, 1)]
    [InlineData(24, 5, 2)]
    [InlineData(24, 1, 0)]
    public void ExpansionCapsReserveSpaceForEveryOmittedOriginal(int maxExpansions, int maxUnits, int expected)
    {
        var tree = SplitTree();
        tree.File(@"second\left\payload", MiB);
        tree.File(@"second\right\payload", MiB);
        var first = tree.Unit("a", "data");
        var second = tree.Unit("b", "second");
        var omitted = Unit("omitted");
        var result = DiskOutlineBuilder.ApplyPartitionPlan(Aggregation(first, second, omitted),
            new Dictionary<string, ScanArena> { [tree.Arena.VolumeSerial] = tree.Arena },
            Plan(new PartitionDirective("a", PartitionDirectiveKind.ExpandSubtree, null, null), new PartitionDirective("b", PartitionDirectiveKind.ExpandSubtree, null, null)),
            maxTotalUnits: maxUnits, maxExpansions: maxExpansions);
        Assert.Equal(expected, result.ExpandedDirectoryCount);
        Assert.Contains(omitted, result.Units);
        Assert.Equal(3 + expected, result.Units.Count);
        Assert.Equal(first.AllocatedBytes + second.AllocatedBytes + omitted.AllocatedBytes, result.Units.Sum(u => u.AllocatedBytes));
    }

    private static SemanticUnit Unit(string id, long bytes = 10 * MiB)
    {
        string path = @"D:\data\" + id;
        var dossier = new FolderDossier(path, bytes, bytes, 2, 2, 0, 0, [], "未发现关联的活动应用", [], [], [], 0, 0, null);
        return new(id, DiskZoneKind.Zone2SemanticAiCandidate, SemanticUnitDomain.UserCustomAndLargeFiles,
            id, path, [path], ["vol-D"], bytes, bytes, 0, 0, EntityLifecycleStatus.StandaloneDataset, null, [], dossier);
    }

    private static SemanticAggregationResult Aggregation(params SemanticUnit[] units)
    {
        long bytes = units.Sum(u => u.AllocatedBytes);
        return new("outline-test", new(0, 0, bytes, 0, bytes), [], [], units, [], [], "", units.Length, 0);
    }

    private static DiskPartitionPlan Plan(params PartitionDirective[] directives) => new(directives, UnifiedTokenUsage.Zero, false);
    private static AppliedPartitionPlanResult Apply(SemanticAggregationResult aggregation, params PartitionDirective[] directives) =>
        DiskOutlineBuilder.ApplyPartitionPlan(aggregation, new Dictionary<string, ScanArena>(), Plan(directives));

    private static AppliedPartitionPlanResult ApplyTree(Tree tree, SemanticAggregationResult aggregation, PartitionDirectiveKind kind,
        IReadOnlySet<string>? blocked = null, string? batchTag = null) => DiskOutlineBuilder.ApplyPartitionPlan(aggregation,
            new Dictionary<string, ScanArena> { [tree.Arena.VolumeSerial] = tree.Arena }, Plan(new PartitionDirective("a", kind, batchTag, null)), blocked);

    private static KeptTrustItem Keep(string path) => new(path, "保留", 0, "受保护", "测试", DateTimeOffset.UnixEpoch);

    private static DecisionCardV2 Card(string path) => new("offline", "scan", "entity", "缓存", "", RiskTier.T1SafeRegenerable,
        [path], 0, 0, 0, 0, 0, 0, EntityLifecycleStatus.StandaloneDataset, [], [], "", "", null,
        ExecutorAction.RecycleBin, [], false, true, "test-rule", true);

    private static void AssertUnchanged(SemanticUnit original, AppliedPartitionPlanResult result)
    {
        Assert.Same(original, Assert.Single(result.Units));
        Assert.Empty(result.PlannerKeptItems);
        Assert.Empty(result.PlannerKeepOverlapPaths);
        Assert.Equal(0, result.SkippedUnitCount);
        Assert.Equal(0, result.ExpandedDirectoryCount);
    }

    private static void AssertConserved(SemanticUnit original, IReadOnlyList<SemanticUnit> children)
    {
        Assert.Equal(original.AllocatedBytes, children.Sum(u => u.AllocatedBytes));
        Assert.Equal(children.Count, children.Select(u => u.UnitId).Distinct().Count());
        Assert.All(children, child => Assert.Equal(child.AllocatedBytes, child.Dossier.AllocatedBytes));
        var paths = children.SelectMany(u => u.MemberPaths).ToArray();
        for (int i = 0; i < paths.Length; i++)
            for (int j = 0; j < paths.Length; j++)
                if (i != j) Assert.False(ReviewTargetIdentity.IsStrictOrEqualPathSubset([paths[i]], [paths[j]]), $"Overlapping members: {paths[i]}, {paths[j]}");
    }

    private static Tree SplitTree()
    {
        var tree = new Tree();
        tree.File(@"data\left\payload.bin", 10 * MiB);
        tree.File(@"data\right\payload.bin", 10 * MiB);
        return tree;
    }

    private sealed class Tree
    {
        public ScanArena Arena { get; } = new("vol-D", "D:", @"D:\");
        private readonly Dictionary<string, int> _dirs = new(StringComparer.OrdinalIgnoreCase);

        public Tree() => _dirs.Add("", Arena.AddRootNode());

        public int Dir(string path, uint attrs = 0, uint tag = 0)
        {
            if (_dirs.TryGetValue(path, out int existing)) return existing;
            int parent = Dir(Path.GetDirectoryName(path) ?? "");
            int slot = Slot(true, 0, 0, 1, UnifiedPathGuard.FileAttributeDirectory | attrs, tag, false, false);
            return _dirs[path] = Arena.AddTreeLink(parent, slot, Path.GetFileName(path));
        }

        public int File(string path, long bytes, long ticks = 0, int links = 1, bool cloud = false, bool meta = false)
        {
            int parent = Dir(Path.GetDirectoryName(path) ?? "");
            int slot = Slot(false, bytes, ticks, links, 0, 0, cloud, meta);
            return Arena.AddTreeLink(parent, slot, Path.GetFileName(path));
        }

        public void Link(string path, int existing) => Arena.AddTreeLink(Dir(Path.GetDirectoryName(path) ?? ""), Arena.GetFileSlot(existing), Path.GetFileName(path));

        public SemanticUnit Unit(string id, string path)
        {
            int node = _dirs[path];
            long bytes = Arena.GetRollupAllocatedBytes(node);
            string canonical = Arena.GetCanonicalPath(node);
            var unit = DiskOutlineAndPartitionPlanTests.Unit(id, bytes);
            return unit with
            {
                PrimaryPath = canonical, MemberPaths = [canonical], ExclusiveFreeableBytes = Arena.GetRollupExclusiveFreeableBytes(node),
                Dossier = unit.Dossier with { PrimaryPath = canonical, DirCount = Arena.GetRollupDirCount(node), FileCount = Arena.GetRollupFileCount(node) },
            };
        }

        private int Slot(bool dir, long bytes, long ticks, int links, uint attrs, uint tag, bool cloud, bool meta) =>
            Arena.GetOrAddFileSlot((ulong)Arena.FileSlotCount + 20, 0, true, dir, bytes, bytes, cloud ? bytes : 0,
                ticks, ticks, attrs, tag, links, links > 0, cloud, false, meta);
    }
}
