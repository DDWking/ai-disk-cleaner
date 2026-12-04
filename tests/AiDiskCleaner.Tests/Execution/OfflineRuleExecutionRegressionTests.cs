using System.IO;
using System.Text.Json;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using AiDiskCleaner.Core.Graph;
using AiDiskCleaner.Core.Scan;
using AiDiskCleaner.Core.Storage;
using AiDiskCleaner.Services;
using Xunit;

namespace AiDiskCleaner.Tests.Execution;

public sealed class OfflineRuleExecutionRegressionTests : IDisposable
{
    private readonly string _root = Directory.CreateTempSubdirectory("AiDiskCleaner_OfflineRule_").FullName;

    public void Dispose()
    {
        SqliteCatalogStore.ClearConnectionPools();
        if (Directory.Exists(_root)) Directory.Delete(_root, recursive: true);
    }

    [Fact]
    public async Task RealOfflineCacheCardsCarryReviewedIdentitiesAndDeleteTheirTargets()
    {
        string scanRoot = Directory.CreateDirectory(Path.Combine(_root, "scan")).FullName;
        var cacheFiles = new List<string>();
        foreach (string branch in new[] { "first", "second" })
        {
            string cache = Directory.CreateDirectory(Path.Combine(scanRoot, branch, "AppData", "Local", "pip", "Cache")).FullName;
            string file = Path.Combine(cache, "pkg.whl");
            File.WriteAllBytes(file, new byte[4096]);
            cacheFiles.Add(file);
        }
        string dependency = Path.Combine(Directory.CreateDirectory(Path.Combine(scanRoot, "node_modules", "pkg")).FullName, "index.js");
        File.WriteAllBytes(dependency, new byte[4096]);
        var catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        var scan = await new InMemoryVolumeScanService(catalog).ScanVolumeWithArenaAsync(scanRoot);
        var aggregator = await SemanticDiskAggregator.CreateDefaultAsync();
        var aggregation = aggregator.Aggregate(scan.Snapshot.ScanId, [scan.Arena], [], [scan.Snapshot.Reconciliation]);

        var card = Assert.Single(aggregation.OfflineT1Cards, c => c.SourceRuleId == "dev.pip-cache");
        Assert.True(card.IsDeterministicOfflineRule);
        Assert.Equal(RiskTier.T1SafeRegenerable, card.Tier);
        Assert.Equal(ExecutorAction.DirectDelete, card.RecommendedAction);
        Assert.Equal(2, card.TargetPaths.Count);
        Assert.All(card.TargetPaths, path => Assert.StartsWith(scanRoot + Path.DirectorySeparatorChar, path));
        using (var options = JsonDocument.Parse(card.ActionOptionsJson))
            Assert.Equal(card.TargetPaths.Count, options.RootElement.GetProperty("reviewedTargets").EnumerateObject().Count());
        Assert.All(card.TargetPaths, path => Assert.True(ReviewTargetIdentity.VerifyTarget(card.ActionOptionsJson, path)));
        Assert.True(ReviewSignatureCodec.Verify(card.ReviewSignature, card.ScanId, card.RecommendedAction,
            card.TargetPaths, actionOptionsJson: card.ActionOptionsJson));

        var order = new SignedCleanupOrder("offline-rule", card.ScanId, card.CardId, card.RecommendedAction,
            card.TargetPaths, card.TargetPaths, null, card.ActionOptionsJson, card.ReviewSignature!, card.TotalAllocatedBytes);
        var vault = new QuarantineVaultService(catalog, vaultRootOverride: Path.Combine(_root, "vault"));
        var progress = new RecordingProgress();
        var report = await new V4CleanupExecutor(catalog, vault).ExecuteOrdersAsync([order], false, progress, default);

        Assert.Equal(card.TargetPaths.Count, report.ItemOutcomes.Count);
        Assert.All(report.ItemOutcomes, item => Assert.Equal(CleanupDisposition.Executed, item.Disposition));
        Assert.All(cacheFiles, file => Assert.False(File.Exists(file)));
        Assert.True(File.Exists(dependency));
        Assert.Equal(card.TargetPaths.Select((path, i) => $"正在清理 ({i + 1}/2)：{Path.GetFileName(path)}…"),
            progress.Messages.Where(message => message.StartsWith("正在清理 (", StringComparison.Ordinal)));
        // AppLog is shared across parallel tests; never truncate or delete it.
        Assert.True(File.Exists(AppLog.LogPath));
    }

    [Fact]
    public void FullySharedOfflineCacheEmitsNoZeroReclaimableCard()
    {
        var arena = new ScanArena("offline-shared", "D:", @"D:\OfflineRuleFixture\cache");
        int root = arena.AddRootNode();
        int slot = arena.GetOrAddFileSlot(20, 0, true, false, 4096, 4096, 0, 0, 0, 0, 0, 2, true, false, false, false);
        arena.AddTreeLink(root, slot, "pkg.whl");
        var rule = new RuleDefinition("test.shared-cache", "共享缓存", "dev-cache", RiskTier.T1SafeRegenerable,
            new RuleAnchors(PathSegments: ["cache"]), DirectDeleteAllowed: true);
        var aggregator = new SemanticDiskAggregator(new RulePackEvaluator([new RulePackDocument("test", "1", null, [rule])]));

        var result = aggregator.Aggregate("shared-scan", [arena], []);

        Assert.Equal(4096, arena.GetRollupHardlinkSharedBytes(root));
        Assert.Equal(0L, arena.GetRollupExclusiveFreeableBytes(root));
        Assert.Equal(4096, result.Accounting.Zone1KnownRuleAndActiveBytes);
        Assert.True(result.Accounting.IsExactClosed);
        Assert.Empty(result.OfflineT1Cards);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task MissingOrReplacedReviewedIdentityStaysProtectedWithSpecificDiagnostics(bool replaceTarget)
    {
        string target = Path.Combine(_root, "cache.bin");
        File.WriteAllText(target, "retain");
        string options = replaceTarget ? ReviewTargetIdentity.CaptureOptions([target]) : "{}";
        if (replaceTarget)
        {
            File.Move(target, target + ".original");
            File.WriteAllText(target, "replacement");
        }
        var catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        var vault = new QuarantineVaultService(catalog, vaultRootOverride: Path.Combine(_root, "vault"));
        var order = new SignedCleanupOrder("identity", "identity-scan", "identity-card", ExecutorAction.DirectDelete,
            [target], [target], null, options,
            ReviewSignatureCodec.Compute("identity-scan", ExecutorAction.DirectDelete, [target], actionOptionsJson: options), 0);

        var report = await new V4CleanupExecutor(catalog, vault).ExecuteOrdersAsync([order], false, null, default);

        var outcome = Assert.Single(report.ItemOutcomes);
        Assert.Equal(CleanupDisposition.SkippedProtected, outcome.Disposition);
        Assert.Contains("blocked (target identity missing or changed since review)", outcome.DetailMessage);
        Assert.Equal(replaceTarget ? "replacement" : "retain", File.ReadAllText(target));
    }

    private sealed class RecordingProgress : IProgress<string>
    {
        public List<string> Messages { get; } = [];
        public void Report(string value) => Messages.Add(value);
    }
}
