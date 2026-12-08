using System.IO;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using AiDiskCleaner.Core.Graph;
using AiDiskCleaner.Core.Storage;
using AiDiskCleaner.Core.Scan;
using Xunit;

namespace AiDiskCleaner.Tests.Execution;

public sealed class LiveTreeProtectionTests : IDisposable
{
    private readonly string _root = Directory.CreateTempSubdirectory("dsh-live-protection-").FullName;

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task IncompleteStrictRefreshRejectsEveryOrderWithoutMutation(bool timeout)
    {
        string path = Path.Combine(_root, "strict.tmp");
        File.WriteAllText(path, "intact");
        var recycle = new CallbackRecycle(() => { });
        var executor = new V4CleanupExecutor(new SqliteCatalogStore(Path.Combine(_root, "catalog.db")),
            recycleBinService: recycle, refreshAnchorsAsync: ct => LiveAnchorCollector.RunStrictChannelsAsync(
                [("fault", async token =>
                {
                    if (timeout) await Task.Delay(Timeout.Infinite, token);
                    throw new IOException("channel failed");
                })], ct, 50));
        var report = await executor.ExecuteOrdersAsync(
            [Order(path, false, RulePackEvaluator.Default), Order(path, true, RulePackEvaluator.Default)], false, null, default);
        Assert.Equal(2, report.ItemOutcomes.Count);
        Assert.All(report.ItemOutcomes, outcome => Assert.Equal(CleanupDisposition.SkippedProtected, outcome.Disposition));
        Assert.Equal(0, recycle.Attempts);
        Assert.Equal("intact", File.ReadAllText(path));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task BatchRefreshProtectsNewAndOriginalAnchorsOnce(bool permanent)
    {
        string original = Directory.CreateDirectory(Path.Combine(_root, "original")).FullName;
        string added = Directory.CreateDirectory(Path.Combine(_root, "added")).FullName;
        File.WriteAllText(Path.Combine(original, "app.exe"), "original");
        File.WriteAllText(Path.Combine(added, "task.exe"), "added");
        var originalAnchor = new LiveAnchorRecord("old", AnchorKind.WindowsServiceOrTask, "old", null, null, original, null);
        var freshAnchor = new LiveAnchorRecord("new", AnchorKind.WindowsServiceOrTask, "new", null, null, added, null);
        var rules = RulePackEvaluator.Default;
        var orders = new[] { Order(original, permanent, rules) with { ProtectionContext = new(rules, [originalAnchor]) }, Order(added, permanent, rules) };
        var recycle = new CallbackRecycle(() => { });
        int calls = 0;
        var executor = new V4CleanupExecutor(new SqliteCatalogStore(Path.Combine(_root, "catalog.db")),
            recycleBinService: recycle, refreshAnchorsAsync: _ =>
            {
                calls++;
                return Task.FromResult<IReadOnlyList<LiveAnchorRecord>>([freshAnchor]);
            });

        var report = await executor.ExecuteOrdersAsync(orders, false, null, default);

        Assert.Equal(1, calls);
        Assert.Equal(2, report.ItemOutcomes.Count);
        Assert.All(report.ItemOutcomes, item => Assert.Equal(CleanupDisposition.SkippedProtected, item.Disposition));
        Assert.Equal(0, recycle.Attempts);
        Assert.True(Directory.Exists(original));
        Assert.True(Directory.Exists(added));
        Assert.Empty(orders[1].ProtectionContext!.ActiveAnchors);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task FailedOrCanceledAnchorRefreshNeverMutatesBatch(bool cancel)
    {
        string path = Path.Combine(_root, "safe.tmp");
        File.WriteAllText(path, "safe");
        var recycle = new CallbackRecycle(() => { });
        var executor = new V4CleanupExecutor(new SqliteCatalogStore(Path.Combine(_root, "catalog.db")),
            recycleBinService: recycle, refreshAnchorsAsync: _ => throw (cancel
                ? new OperationCanceledException() : new IOException("collector unavailable")));
        var orders = new[] { Order(path, false, RulePackEvaluator.Default), Order(path, true, RulePackEvaluator.Default) };

        if (cancel)
            await Assert.ThrowsAsync<OperationCanceledException>(() => executor.ExecuteOrdersAsync(orders, false, null, default));
        else
        {
            var report = await executor.ExecuteOrdersAsync(orders, false, null, default);
            Assert.Equal(2, report.ItemOutcomes.Count);
            Assert.All(report.ItemOutcomes, item => Assert.Equal(CleanupDisposition.SkippedProtected, item.Disposition));
        }
        Assert.Equal(0, recycle.Attempts);
        Assert.Equal("safe", File.ReadAllText(path));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task NonCanonicalAnchorsAllowUnrelatedRecycleButStillProtectCanonicalTargets(bool installRoot)
    {
        string app = Directory.CreateDirectory(Path.Combine(_root, "Bar")).FullName;
        string target = Path.Combine(app, installRoot ? "data.tmp" : "app.exe");
        string safe = Path.Combine(_root, "unrelated.tmp");
        File.WriteAllText(target, "protected");
        File.WriteAllText(safe, "safe");
        LiveAnchorRecord[] anchors =
        [
            new("nahimic", AnchorKind.WindowsServiceOrTask, "Nahimic", null, null,
                @"C:\WINDOWS\system32\..\SysWOW64", @"C:\WINDOWS\system32\..\SysWOW64\NahimicSvc32.exe"),
            new("upnp", AnchorKind.WindowsServiceOrTask, "UPnPHostConfig", null, null, null, "sc.exe"),
            new("bth", AnchorKind.WindowsServiceOrTask, "UninstallDeviceTask", null, null, null, "BthUdTask.exe"),
            new("app", AnchorKind.WindowsServiceOrTask, "App", null, null,
                installRoot ? Path.Combine(_root, @"Foo\..\Bar") : null, Path.Combine(_root, @"Foo\..\Bar\app.exe")),
        ];
        var context = new CleanupProtectionContext(RulePackEvaluator.Default, anchors);
        var catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        catalog.InitializeSchema();
        var fence = new LiveTreeProtectionFence(new ExecutionPathFence(), context, catalog);
        Assert.True(fence.CheckProtectedDescendants(safe, ExecutorAction.RecycleBin).IsAllowed);
        var blocked = fence.CheckProtectedDescendants(target, ExecutorAction.RecycleBin);
        Assert.False(blocked.IsAllowed);
        Assert.Contains("在用应用", blocked.Reason);

        var recycle = new CallbackRecycle(() => { });
        var executor = new V4CleanupExecutor(catalog, recycleBinService: recycle);
        var blockedReport = await executor.ExecuteOrdersAsync(
            [Order(target, false, RulePackEvaluator.Default) with { ProtectionContext = context }], false, null, default);
        Assert.Equal(CleanupDisposition.SkippedProtected, Assert.Single(blockedReport.ItemOutcomes).Disposition);
        Assert.Equal(0, recycle.Attempts);
        var safeReport = await executor.ExecuteOrdersAsync(
            [Order(safe, false, RulePackEvaluator.Default) with { ProtectionContext = context }], false, null, default);
        Assert.Equal(CleanupDisposition.Executed, Assert.Single(safeReport.ItemOutcomes).Disposition);
        Assert.Equal(1, recycle.Completed);
        Assert.False(File.Exists(safe));
        Assert.Equal("protected", File.ReadAllText(target));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task ProtectionAddedAtFinalMutationBoundaryIsRejected(bool permanent)
    {
        string target = Directory.CreateDirectory(Path.Combine(_root, "target")).FullName;
        string safe = Path.Combine(target, "safe.tmp"), model = Path.Combine(target, "model.gguf");
        File.WriteAllText(safe, "safe");
        var catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        var order = Order(target, permanent, RulePackEvaluator.Default);
        var recycle = new CallbackRecycle(() => File.WriteAllText(model, "model"));
        var locks = new CallbackLocks(() => { if (permanent) File.WriteAllText(model, "model"); });
        var executor = new V4CleanupExecutor(catalog, new ExecutionPathFence(), locks, recycle);

        var report = await executor.ExecuteOrdersAsync([order], false, null, default);

        Assert.Equal(CleanupDisposition.SkippedProtected, Assert.Single(report.ItemOutcomes).Disposition);
        Assert.Equal(permanent ? 0 : 1, recycle.Attempts);
        Assert.Equal(0, recycle.Completed);
        Assert.Equal(1, locks.Calls);
        Assert.Equal("model", File.ReadAllText(model));
        Assert.Equal("safe", File.ReadAllText(safe));
        Assert.True(Directory.Exists(target));
    }

    [Theory]
    [InlineData("dynamic")]
    [InlineData("sibling-marker")]
    [InlineData("child-marker")]
    [InlineData("anchor")]
    [InlineData("reparse")]
    public async Task LiveMetadataEnforcesResolvedRulesMarkersAnchorsAndNoReparse(string kind)
    {
        string target = Directory.CreateDirectory(Path.Combine(_root, "target")).FullName;
        string asset = Directory.CreateDirectory(Path.Combine(target, "asset")).FullName;
        string blob = Path.Combine(asset, "sha256-0123456789");
        File.WriteAllText(blob, "model");
        RulePackEvaluator rules = RulePackEvaluator.Default;
        LiveAnchorRecord[] anchors = [];
        if (kind == "dynamic")
        {
            var packs = new RulePackLoader().LoadFromDirectory(RulePackLoader.ResolveDefaultRulesDirectory()!);
            rules = new(packs.Packs, [new("OLLAMA_MODELS", "env", asset, "ollama", "fixture")]);
        }
        else if (kind.EndsWith("marker", StringComparison.Ordinal))
        {
            File.WriteAllText(Path.Combine(kind == "sibling-marker" ? target : asset, "protected.marker"), "marker");
            rules = new([new("test", "1", null, [new("test.asset", "资产", "test", RiskTier.T3ProtectedAsset,
                new(PathSegments: ["asset"], NextTo: kind == "sibling-marker" ? ["protected.marker"] : null,
                    Contains: kind == "child-marker" ? ["protected.marker"] : null))])]);
        }
        else if (kind == "anchor")
            anchors = [new("live", AnchorKind.RunningProcess, "应用", null, null, asset, Path.Combine(asset, "app.exe"), IsRunning: true)];
        else
            Directory.CreateSymbolicLink(Path.Combine(target, "link"), asset);
        var catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        var order = Order(target, true, rules) with { ProtectionContext = new(rules, anchors) };
        var report = await new V4CleanupExecutor(catalog).ExecuteOrdersAsync([order], false, null, default);

        Assert.Equal(CleanupDisposition.SkippedProtected, Assert.Single(report.ItemOutcomes).Disposition);
        Assert.Equal("model", File.ReadAllText(blob));
        Assert.True(Directory.Exists(target));
    }

    [Fact]
    public async Task RecycleCallbackRereadsLivePersistentKeep()
    {
        string target = Directory.CreateDirectory(Path.Combine(_root, "target")).FullName;
        string safe = Path.Combine(target, "safe.tmp");
        File.WriteAllText(safe, "safe");
        var catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        var recycle = new CallbackRecycle(() =>
        {
            using var connection = catalog.OpenConnection();
            using var command = connection.CreateCommand();
            command.CommandText = "INSERT INTO user_decisions(path_hash, canonical_path, decision, note, fingerprint, updated_at_utc) VALUES('late-keep', $path, 'Keep', 'late', '', $time)";
            command.Parameters.AddWithValue("$path", safe);
            command.Parameters.AddWithValue("$time", DateTimeOffset.UtcNow.ToString("O"));
            command.ExecuteNonQuery();
        });
        var executor = new V4CleanupExecutor(catalog, recycleBinService: recycle);
        var report = await executor.ExecuteOrdersAsync([Order(target, false, RulePackEvaluator.Default)], false, null, default);

        Assert.Equal(CleanupDisposition.SkippedProtected, Assert.Single(report.ItemOutcomes).Disposition);
        Assert.Equal(1, recycle.Attempts);
        Assert.Equal(0, recycle.Completed);
        Assert.Equal("safe", File.ReadAllText(safe));
        Assert.True(Directory.Exists(target));
    }

    [Fact]
    public void RetainedDeletionRejectsModelCreatedDuringChildDeletion()
    {
        string target = Directory.CreateDirectory(Path.Combine(_root, "target")).FullName;
        string safe = Path.Combine(target, "safe.tmp"), model = Path.Combine(target, "model.gguf");
        File.WriteAllText(safe, "safe");
        var catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        catalog.InitializeSchema();
        var inner = new CallbackFence(path =>
        {
            if (path == safe) File.WriteAllText(model, "late model");
        });
        var fence = new LiveTreeProtectionFence(inner, new(RulePackEvaluator.Default, []), catalog);
        using var retained = RetainedPathHandle.Open(target, deleteAccess: true);

        Assert.Throws<UnauthorizedAccessException>(() => SafeFileOperations.DeleteRetained(retained, default, fence));

        Assert.Equal("late model", File.ReadAllText(model));
        Assert.True(Directory.Exists(target));
    }

    [Fact]
    public void LiveTraversalPinsDirectoriesAndRejectsLateReplacementWithoutPreliminaryWalk()
    {
        string target = Directory.CreateDirectory(Path.Combine(_root, "target")).FullName;
        string child = Directory.CreateDirectory(Path.Combine(target, "child")).FullName;
        string outside = Directory.CreateDirectory(Path.Combine(_root, "outside")).FullName;
        string sentinel = Path.Combine(outside, "safe.tmp");
        File.WriteAllText(sentinel, "outside");
        var catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        catalog.InitializeSchema();
        bool attemptedReplacement = false;
        var inner = new CallbackFence(path =>
        {
            Assert.DoesNotContain("safe.tmp", path);
            if (path != target || attemptedReplacement) return;
            Assert.Throws<IOException>(() => Directory.Move(target, Path.Combine(_root, "moved-root")));
            attemptedReplacement = true;
            Directory.Move(child, Path.Combine(target, "old-child"));
            Directory.CreateSymbolicLink(child, outside);
        }, rejectPreliminaryWalk: true);
        var fence = new LiveTreeProtectionFence(inner, new(RulePackEvaluator.Default, []), catalog);

        var result = fence.CheckProtectedDescendants(target, ExecutorAction.RecycleBin);

        Assert.True(attemptedReplacement, result.Reason);
        Assert.False(result.IsAllowed);
        Assert.Equal("outside", File.ReadAllText(sentinel));
    }

    [Theory]
    [InlineData(64)]
    [InlineData(2048)]
    public void FlatDeletionSharesSiblingEnumerationAndKeepIndex(int fileCount)
    {
        string target = Directory.CreateDirectory(Path.Combine(_root, "target")).FullName;
        for (int i = 0; i < fileCount; i++) File.WriteAllText(Path.Combine(target, $"file-{i:D5}.tmp"), "safe");
        var catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        catalog.InitializeSchema();
        var fence = new LiveTreeProtectionFence(new ExecutionPathFence(), new(RulePackEvaluator.Default, []), catalog);

        SafeFileOperations.SafeDeleteNoReparse(target, default, pathFence: fence, reviewOptions: ReviewTargetIdentity.CaptureOptions([target]));

        Assert.False(Directory.Exists(target));
        Assert.Equal(1, fence.KeepReadCount);
        int pathDepth = target.Split(Path.DirectorySeparatorChar).Length;
        Assert.InRange(fence.DirectoryEnumerationCount, 1, 2 * pathDepth + 3);
    }

    [Fact]
    public void WideCacheSubtreeDeletionCachesAncestorRulesWithoutQuadraticReevaluation()
    {
        string target = Directory.CreateDirectory(Path.Combine(_root, ".triton", "cache")).FullName;
        for (int i = 0; i < 64; i++)
        {
            string childDir = Directory.CreateDirectory(Path.Combine(target, $"h{i:D4}")).FullName;
            File.WriteAllText(Path.Combine(childDir, "kernel.bin"), "safe");
        }
        var catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        catalog.InitializeSchema();
        var fence = new LiveTreeProtectionFence(new ExecutionPathFence(), new(RulePackEvaluator.Default, []), catalog);

        SafeFileOperations.SafeDeleteNoReparse(target, default, pathFence: fence, reviewOptions: ReviewTargetIdentity.CaptureOptions([target]));

        Assert.False(Directory.Exists(target));
        Assert.Equal(1, fence.KeepReadCount);
        int pathDepth = target.Split(Path.DirectorySeparatorChar).Length;
        Assert.InRange(fence.AncestorRuleEvaluationCount, 1, 2 * pathDepth + 4);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void RetainedDeletionUsesSharedSiblingMarkers(bool protectedFile)
    {
        string parent = Directory.CreateDirectory(Path.Combine(_root, "project")).FullName;
        string target = Directory.CreateDirectory(Path.Combine(parent, "node_modules")).FullName;
        File.WriteAllText(Path.Combine(parent, "package.json"), "{}");
        string payload = Path.Combine(target, "payload.tmp");
        File.WriteAllText(payload, "payload");
        var catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        catalog.InitializeSchema();
        var rules = protectedFile
            ? new RulePackEvaluator([new("test", "1", null, [new("protected-marker", "资产", "test", RiskTier.T3ProtectedAsset,
                new(PathSegments: ["payload.tmp"], NextTo: ["protected.marker"]))])])
            : DefaultRulesWithoutWindowsTemp();
        if (protectedFile) File.WriteAllText(Path.Combine(target, "protected.marker"), "marker");
        else Assert.Equal(RiskTier.T2ReviewConfirm, rules.Evaluate(target, ["package.json", "node_modules"])!.EffectiveRiskTier);
        var fence = new LiveTreeProtectionFence(new ExecutionPathFence(), new(rules, []), catalog);
        using var retained = RetainedPathHandle.Open(target, deleteAccess: true);

        if (protectedFile)
        {
            Assert.Throws<UnauthorizedAccessException>(() => SafeFileOperations.DeleteRetained(retained, default, fence));
            Assert.Equal("payload", File.ReadAllText(payload));
        }
        else
        {
            SafeFileOperations.DeleteRetained(retained, default, fence);
            Assert.False(File.Exists(payload));
        }
        Assert.Equal(1, fence.KeepReadCount);
    }

    [Fact]
    public async Task EntityOnlyRuleAllowsSafeSubtreeWithRealPermanentDeletion()
    {
        string app = Directory.CreateDirectory(Path.Combine(_root, "app")).FullName;
        string cache = Directory.CreateDirectory(Path.Combine(app, "cache")).FullName;
        string asset = Path.Combine(app, "model.gguf");
        File.WriteAllText(asset, "model");
        File.WriteAllText(Path.Combine(cache, "safe.tmp"), "safe");
        var rules = new RulePackEvaluator([new("test", "1", null, [new("test.app", "应用", "test", RiskTier.T3ProtectedAsset,
            new(PathSegments: ["app"]), SafeSubs: ["cache"], ProtectSubs: ["*.gguf"], DirectDeleteAllowed: true)])]);
        var catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        var report = await new V4CleanupExecutor(catalog).ExecuteOrdersAsync([Order(cache, true, rules)], false, null, default);

        Assert.Equal(CleanupDisposition.Executed, Assert.Single(report.ItemOutcomes).Disposition);
        Assert.False(Directory.Exists(cache));
        Assert.Equal("model", File.ReadAllText(asset));
    }

    [Fact]
    public void ActiveInstallUnderAppDataLocalTempIsNotBypassedByTempRule()
    {
        string tempRoot = Directory.CreateDirectory(Path.Combine(_root, "AppData", "Local", "Temp")).FullName;
        string activeApp = Directory.CreateDirectory(Path.Combine(tempRoot, "ActiveApp")).FullName;
        string activeDataTmp = Path.Combine(activeApp, "data.tmp");
        File.WriteAllText(activeDataTmp, "live-app-data");

        string steamRoot = Directory.CreateDirectory(Path.Combine(_root, "Steam")).FullName;
        string shaderDir = Directory.CreateDirectory(Path.Combine(steamRoot, "steamapps", "shadercache")).FullName;
        string steamShaderBin = Path.Combine(shaderDir, "shader.bin");
        File.WriteAllText(steamShaderBin, "shader-cache");

        LiveAnchorRecord[] anchors =
        [
            new("active-temp-app", AnchorKind.Win32RegistryUninstall, "ActiveApp", null, null, activeApp, null),
            new("steam", AnchorKind.Win32RegistryUninstall, "Steam", null, null, steamRoot, null),
        ];

        var catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        catalog.InitializeSchema();
        var fence = new LiveTreeProtectionFence(new ExecutionPathFence(), new(RulePackEvaluator.Default, anchors), catalog);

        var blocked = fence.CheckProtectedDescendants(activeDataTmp, ExecutorAction.RecycleBin);
        Assert.False(blocked.IsAllowed);
        Assert.Contains("在用应用", blocked.Reason);

        var allowed = fence.CheckProtectedDescendants(steamShaderBin, ExecutorAction.RecycleBin);
        Assert.True(allowed.IsAllowed, allowed.Reason);

        var arena = new ScanArena("VOL-X", Path.GetPathRoot(_root)!, _root);
        int rootNode = arena.AddRootNode();
        int appData = AddArenaDir(arena, rootNode, 10, "AppData");
        int local = AddArenaDir(arena, appData, 11, "Local");
        int temp = AddArenaDir(arena, local, 12, "Temp");
        int activeNode = AddArenaDir(arena, temp, 13, "ActiveApp");
        int activeFile = arena.GetOrAddFileSlot(14, 0, true, false, 4096, 4096, 0, 0, 0, 0, 0, 1, true, false, false, false);
        arena.AddTreeLink(activeNode, activeFile, "data.tmp");
        int steamNode = AddArenaDir(arena, rootNode, 20, "Steam");
        int steamApps = AddArenaDir(arena, steamNode, 21, "steamapps");
        int shaderNode = AddArenaDir(arena, steamApps, 22, "shadercache");
        int shaderFile = arena.GetOrAddFileSlot(23, 0, true, false, 4096, 4096, 0, 0, 0, 0, 0, 1, true, false, false, false);
        arena.AddTreeLink(shaderNode, shaderFile, "shader.bin");
        arena.ComputeRollups();

        Assert.True(SemanticDiskAggregator.HasIndependentTreeProtection(arena, activeDataTmp, anchors, RulePackEvaluator.Default));
        Assert.False(SemanticDiskAggregator.HasIndependentTreeProtection(arena, steamShaderBin, anchors, RulePackEvaluator.Default));

        var aggregation = new SemanticDiskAggregator(RulePackEvaluator.Default).Aggregate("scan-temp-active", [arena], anchors);
        Assert.DoesNotContain(aggregation.OfflineT1Cards, card =>
            card.Tier == RiskTier.T1SafeRegenerable &&
            card.TargetPaths.Any(p =>
                p.StartsWith(activeApp, StringComparison.OrdinalIgnoreCase) ||
                activeApp.StartsWith(p.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase) ||
                string.Equals(p, activeDataTmp, StringComparison.OrdinalIgnoreCase)));
    }

    private static int AddArenaDir(ScanArena arena, int parentIndex, ulong frn, string name)
    {
        int slot = arena.GetOrAddFileSlot(frn, 0, true, true, 0, 0, 0, 0, 0, 0x10, 0, 1, true, false, false, false);
        return arena.AddTreeLink(parentIndex, slot, name);
    }

    private static RulePackEvaluator DefaultRulesWithoutWindowsTemp()
    {
        var packs = new RulePackLoader().LoadFromDirectory(RulePackLoader.ResolveDefaultRulesDirectory()!).Packs
            .Select(pack => pack with
            {
                Rules = pack.Rules.Where(r => !r.Id.Equals("system.windows-temp-and-crashdumps", StringComparison.OrdinalIgnoreCase)).ToArray(),
            }).ToArray();
        return new RulePackEvaluator(packs);
    }

    private static SignedCleanupOrder Order(string path, bool permanent, RulePackEvaluator rules) =>
        new("order", "scan", "tree", permanent ? ExecutorAction.DirectDelete : ExecutorAction.RecycleBin,
            [path], [path], ReviewTargetIdentity.CaptureOptions([path]), 4) { ProtectionContext = new(rules, []) };

    private sealed class CallbackLocks(Action callback) : ILockDetector
    {
        public int Calls { get; private set; }
        public LockCheckResult CheckLocks(string canonicalPath, CancellationToken ct = default)
        {
            Calls++;
            callback();
            return LockCheckResult.Unlocked;
        }
    }

    private sealed class CallbackFence(Action<string> callback, bool rejectPreliminaryWalk = false) : IExecutionPathFence
    {
        private readonly ExecutionPathFence _inner = new();
        public PathFenceResult Evaluate(string path, ExecutorAction action) => _inner.Evaluate(path, action);
        public PathFenceResult CheckAncestorsOnly(string path) => _inner.CheckAncestorsOnly(path);
        public PathFenceResult CheckProtectedDescendants(string path, ExecutorAction action, CancellationToken ct = default) =>
            rejectPreliminaryWalk ? throw new InvalidOperationException("Unpinned traversal must not run.") : _inner.CheckProtectedDescendants(path, action, ct);
        public string? GetProtectedDescendantReason(string path, uint attributes, uint tag)
        {
            callback(path);
            return _inner.GetProtectedDescendantReason(path, attributes, tag);
        }
    }

    private sealed class CallbackRecycle(Action callback) : IRecycleBinService
    {
        public int Attempts { get; private set; }
        public int Completed { get; private set; }
        public void SendToRecycleBin(string canonicalPath, Action<string>? preDeleteVerify = null)
        {
            Attempts++;
            callback();
            preDeleteVerify!(canonicalPath);
            Completed++;
            if (Directory.Exists(canonicalPath)) Directory.Delete(canonicalPath, true);
            else File.Delete(canonicalPath);
        }
    }

    public void Dispose()
    {
        SqliteCatalogStore.ClearConnectionPools();
        Directory.Delete(_root, true);
    }
}
