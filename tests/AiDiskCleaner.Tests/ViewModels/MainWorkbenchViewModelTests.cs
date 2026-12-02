using System.IO;
using System.Threading.Channels;
using AiDiskCleaner.Core;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Scan;
using AiDiskCleaner.Core.Storage;
using AiDiskCleaner.Services;
using AiDiskCleaner.ViewModels;
using Xunit;

namespace AiDiskCleaner.Tests.ViewModels;

public sealed class MainWorkbenchViewModelTests
{
    [Fact]
    public async Task Offline_scan_populates_unselected_cards_and_memory_tree_without_model()
    {
        using var harness = new Harness(configured: false);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);

        var item = Assert.Single(harness.ViewModel.FilteredItems);
        Assert.False(item.IsSelected);
        Assert.Single(harness.ViewModel.DirectoryBrowser.Children);
        Assert.Equal("X:\\", harness.ViewModel.DirectoryBrowser.CurrentPath);
        Assert.Contains("未配置模型", harness.ViewModel.AiProgressText);
        Assert.Equal(0, harness.Analyzer.Calls);
    }

    [Fact]
    public async Task Filters_search_and_selection_counts_follow_view_model_state()
    {
        using var harness = new Harness(configured: false, cards: [Harness.MakeCard("safe", ExecutorAction.DirectDelete), Harness.MakeCard("review", ExecutorAction.QuarantineVault, RiskTier.T2ReviewConfirm)]);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);

        harness.ViewModel.SetFilterCommand.Execute(CleanFilterTab.SafeClean);
        Assert.Equal("safe", Assert.Single(harness.ViewModel.FilteredItems).CardId);
        harness.ViewModel.SearchQuery = "review";
        Assert.Empty(harness.ViewModel.FilteredItems);
        harness.ViewModel.SetFilterCommand.Execute(CleanFilterTab.All);
        harness.ViewModel.SearchQuery = string.Empty;
        harness.ViewModel.SelectAllSafeCommand.Execute(null);
        Assert.Equal(1, harness.ViewModel.SelectedCount);
        Assert.True(harness.ViewModel.CanExecuteCleanup);
        harness.ViewModel.ClearSelectionCommand.Execute(null);
        Assert.Equal(0, harness.ViewModel.SelectedCount);
    }

    [Fact]
    public async Task Analyzer_stream_adds_approved_card_and_removes_revoked_card()
    {
        var candidate = Harness.MakeCard("candidate", ExecutorAction.QuarantineVault, RiskTier.T2ReviewConfirm);
        var analyzer = new FakeAnalyzer(async (_, _, _, writer, ct) =>
        {
            await writer!.WriteAsync(new AgentUiEvent(AgentUiEventKind.CardApprovedByReviewer, "session", "已复核", candidate), ct);
            await writer.WriteAsync(new AgentUiEvent(AgentUiEventKind.PartitionProgress, "session", "进度",
                PartitionProgress: new AgentPartitionProgress(1, 1, 1, 1, 1)), ct);
            await writer.WriteAsync(new AgentUiEvent(AgentUiEventKind.CardRevoked, "session", "已撤回", candidate), ct);
            return Harness.EmptyAnalysis("scan-1");
        });
        using var harness = new Harness(configured: true, cards: [], analyzer: analyzer);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.Analyzer.Calls == 1);

        Assert.Empty(harness.ViewModel.FilteredItems);
        Assert.Contains("已完成", harness.ViewModel.AiProgressText);
        Assert.Null(harness.ViewModel.SelectedItem);
    }

    [Fact]
    public async Task Remember_keep_sends_signed_keep_order_and_moves_target_to_kept_list()
    {
        using var harness = new Harness(configured: false);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);
        harness.ViewModel.SelectAllSafeCommand.Execute(null);
        harness.Executor.ReportFactory = orders => Harness.Report(orders, CleanupDisposition.Executed);
        Harness.Execute(harness.ViewModel.RememberKeepSelectedCommand);
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.Executor.Calls == 1);

        var order = Assert.Single(harness.Executor.LastOrders);
        Assert.Equal(ExecutorAction.SkipAndRememberKeep, order.Action);
        Assert.Equal("{}", order.ActionOptionsJson);
        Assert.Equal(ReviewSignatureCodec.Compute(order.ScanId, ExecutorAction.SkipAndRememberKeep,
            order.SelectedSubsetPaths, actionOptionsJson: "{}"), order.ReviewSignature);
        Assert.Empty(harness.ViewModel.FilteredItems);
        var kept = Assert.Single(harness.ViewModel.FilteredKeptItems);
        Assert.True(kept.IsUserPersistedKeep);
    }

    [Fact]
    public async Task Undo_keep_deletes_sqlite_decision_and_removes_kept_row()
    {
        using var harness = new Harness(configured: false);
        harness.SeedKeep("X:\\Cache", "已记住");
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);
        var kept = Assert.Single(harness.ViewModel.FilteredKeptItems);
        harness.ViewModel.UndoKeepCommand.Execute(kept);

        Assert.Empty(harness.ViewModel.FilteredKeptItems);
        using var connection = harness.Catalog.OpenConnection();
        using var command = connection.CreateCommand();
        command.CommandText = "SELECT COUNT(*) FROM user_decisions WHERE decision = 'Keep';";
        Assert.Equal(0L, (long)command.ExecuteScalar()!);
    }

    [Fact]
    public async Task Confirm_cleanup_preserves_review_lock_and_surfaces_locked_processes()
    {
        using var harness = new Harness(configured: false);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);
        var item = Assert.Single(harness.ViewModel.FilteredItems);
        item.IsSelected = true;
        harness.ViewModel.RequestCleanupCommand.Execute(null);
        harness.Executor.ReportFactory = orders => Harness.Report(orders, CleanupDisposition.SkippedLocked,
            lockingProcesses: ["editor.exe"]);
        Harness.Execute(harness.ViewModel.ConfirmCleanupCommand);
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.Executor.Calls == 1);

        var order = Assert.Single(harness.Executor.LastOrders);
        Assert.Equal(item.Card.ReviewSignature, order.ReviewSignature);
        Assert.Equal(item.Card.ActionOptionsJson, order.ActionOptionsJson);
        Assert.Equal(item.Card.TargetPaths, order.ApprovedCanonicalPaths);
        Assert.Equal(item.Card.TargetPaths, order.SelectedSubsetPaths);
        Assert.Equal(1, harness.ViewModel.LastCleanupBanner?.LockedOrSkippedCount);
        Assert.Contains("editor.exe", Assert.Single(harness.ViewModel.LastCleanupBanner!.DetailLines));
        Assert.Single(harness.ViewModel.FilteredItems);
    }

    [Fact]
    public async Task Cancel_scan_invalidates_late_completion_and_clears_busy_state()
    {
        using var harness = new Harness(configured: false, blockScan: true);
        harness.ExecuteScan();
        await harness.ScanStarted.Task.WaitAsync(TimeSpan.FromSeconds(3));
        harness.ViewModel.CancelScanCommand.Execute(null);
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy);

        Assert.Equal(0, harness.AnchorCalls);
        Assert.Contains("取消", harness.ViewModel.StatusHeadline);
        Assert.Empty(harness.ViewModel.FilteredItems);
    }

    [Fact]
    public async Task Storage_zone_ratios_are_clamped_and_leave_free_space_ratio_intact()
    {
        var result = Harness.MakeAggregation([Harness.MakeCard("safe", ExecutorAction.DirectDelete)],
            new ZoneAccountingSummary(900, 900, 900, 900, 100));
        using var harness = new Harness(configured: false, aggregation: result);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);

        var bar = harness.ViewModel.StorageBar;
        Assert.Equal(0.6, bar.FreeRatio, 3);
        Assert.InRange(bar.SafeRatio, 0, 1);
        Assert.InRange(bar.ReviewRatio, 0, 1);
        Assert.InRange(bar.ProtectedRatio, 0, 1);
        Assert.True(bar.SafeRatio + bar.ReviewRatio + bar.ProtectedRatio + bar.FreeRatio <= 1.000001);
    }

    private sealed class Harness : IDisposable
    {
        private readonly string _root = Directory.CreateTempSubdirectory("AiDiskCleaner_Workbench_").FullName;
        private readonly Func<string, IProgress<string>?, CancellationToken, Task<InMemoryVolumeScanResult>> _scan;
        private readonly InMemoryVolumeScanResult _scanResult;
        private readonly SemanticAggregationResult _aggregation;
        private readonly bool _blockScan;
        private int _scanCalls;
        private int _anchorCalls;

        public Harness(bool configured, IReadOnlyList<DecisionCardV2>? cards = null, FakeAnalyzer? analyzer = null,
            SemanticAggregationResult? aggregation = null, bool blockScan = false)
        {
            Catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
            Catalog.InitializeSchema();
            var modelStore = new V4ModelConfigStore(Path.Combine(_root, "model"));
            if (configured) Assert.True(modelStore.Save(new SingleModelConfig("https://offline.invalid", "", "offline-model"), out _));
            Analyzer = analyzer ?? new FakeAnalyzer((_, _, _, _, _) => Task.FromResult(EmptyAnalysis("scan-1")));
            Executor = new FakeExecutor();
            Vault = new FakeVault();
            _aggregation = aggregation ?? MakeAggregation(cards ?? [MakeCard("safe", ExecutorAction.DirectDelete)]);
            _scanResult = MakeScan();
            _blockScan = blockScan;
            _scan = ScanAsync;
            ViewModel = new MainWorkbenchViewModel(_scan, CollectAnchorsAsync,
                (scanId, _, _, _, _, _) => Task.FromResult(_aggregation with { ScanId = scanId }),
                Analyzer, Executor, Vault, Catalog, modelStore, new FakeLlm(), new FakeDispatcher(),
                () => [new DriveOptionItem("X:\\", "测试磁盘", "测试", 1000, 600, "", 0.4)],
                _ => { }, _ => new RevealResult(RevealKind.OpenedDirectory, "", ""), () => false, _ => { });
        }

        public MainWorkbenchViewModel ViewModel { get; }
        public SqliteCatalogStore Catalog { get; }
        public FakeAnalyzer Analyzer { get; }
        public FakeExecutor Executor { get; }
        public FakeVault Vault { get; }
        public int ScanCalls => Volatile.Read(ref _scanCalls);
        public int AnchorCalls => Volatile.Read(ref _anchorCalls);
        public TaskCompletionSource ScanStarted { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public void Dispose()
        {
            SqliteCatalogStore.ClearConnectionPools();
            try { Directory.Delete(_root, recursive: true); } catch (DirectoryNotFoundException) { }
        }

        public void ExecuteScan() => ViewModel.StartScanCommand.Execute(null);
        public static void Execute(System.Windows.Input.ICommand command) => command.Execute(null);

        public async Task WaitForAsync(Func<bool> condition)
        {
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
            while (!condition()) await Task.Delay(10, timeout.Token);
        }

        public void SeedKeep(string path, string note)
        {
            using var connection = Catalog.OpenConnection();
            using var command = connection.CreateCommand();
            command.CommandText = "INSERT INTO user_decisions(path_hash, canonical_path, decision, note, fingerprint, updated_at_utc) VALUES($hash, $path, 'Keep', $note, NULL, $now);";
            command.Parameters.AddWithValue("$hash", Guid.NewGuid().ToString("N"));
            command.Parameters.AddWithValue("$path", path);
            command.Parameters.AddWithValue("$note", note);
            command.Parameters.AddWithValue("$now", DateTimeOffset.UtcNow.ToString("O"));
            command.ExecuteNonQuery();
        }

        private async Task<InMemoryVolumeScanResult> ScanAsync(string _, IProgress<string>? progress, CancellationToken ct)
        {
            Interlocked.Increment(ref _scanCalls);
            ScanStarted.TrySetResult();
            progress?.Report("正在扫描测试磁盘…");
            if (_blockScan) await Task.Delay(Timeout.Infinite, ct);
            ct.ThrowIfCancellationRequested();
            return _scanResult;
        }

        private Task<IReadOnlyList<LiveAnchorRecord>> CollectAnchorsAsync(CancellationToken ct)
        {
            Interlocked.Increment(ref _anchorCalls);
            ct.ThrowIfCancellationRequested();
            return Task.FromResult<IReadOnlyList<LiveAnchorRecord>>([]);
        }

        public static SemanticAggregationResult MakeAggregation(IReadOnlyList<DecisionCardV2> cards,
            ZoneAccountingSummary? accounting = null)
            => new("scan-1", accounting ?? new ZoneAccountingSummary(0, 50, 30, 20, 100), cards, [], [], [], [], "", 0, 0);

        public static DecisionCardV2 MakeCard(string id, ExecutorAction action, RiskTier tier = RiskTier.T1SafeRegenerable)
        {
            string path = $"X:\\Cache\\{id}.tmp";
            var options = "{\"identity\":\"test\"}";
            return new DecisionCardV2(id, "scan-1", id, id, "测试项目", tier, [path], 100, 80, 80, 0, 0, 0,
                EntityLifecycleStatus.OrphanLeftover, ["合成证据"], [], "删除后可重新生成。", "可再次下载。", null,
                action, [new DecisionCardActionOption(action, "处理", true, 80, 0, null, "")], true, true,
                "test-rule", ReviewSignatureCodec.Compute("scan-1", action, [path], actionOptionsJson: options), true,
                "已核对。", options);
        }

        private static InMemoryVolumeScanResult MakeScan()
        {
            var arena = new ScanArena("VOL-X", "X:", "X:\\");
            int root = arena.AddRootNode();
            int directorySlot = arena.GetOrAddFileSlot(10, 0, true, true, 100, 0, 0, 0, 0, 0x10, 0, 1, true, false, false, false);
            int directory = arena.AddTreeLink(root, directorySlot, "Cache");
            int fileSlot = arena.GetOrAddFileSlot(11, 0, true, false, 100, 100, 0, 0, 0, 0, 0, 1, true, false, false, false);
            arena.AddTreeLink(directory, fileSlot, "safe.tmp");
            arena.ComputeRollups();
            var reconciliation = new VolumeReconciliation("VOL-X", "X:", 1000, 400, 600, 100, 0, 0);
            var snapshot = new VolumeScanSnapshot("scan-1", reconciliation, "NTFS", ScanTierMode.NtQueryDirectoryFallback,
                0, 0, DateTimeOffset.UtcNow, arena.BuildRootAndTopNodes(static index => index, 8), []) { HasCompleteNodeIndex = true };
            return new InMemoryVolumeScanResult(snapshot, arena);
        }

        public static FastAiAnalysisResult EmptyAnalysis(string scanId)
            => new(scanId, [], [], [], UnifiedTokenUsage.Zero, 1, 1, 1, 0, 0);

        public static CleanupBatchReport Report(IReadOnlyList<SignedCleanupOrder> orders, CleanupDisposition disposition,
            IReadOnlyList<string>? lockingProcesses = null)
            => new("txn-test", orders.FirstOrDefault()?.ScanId ?? "scan-1", 0, 0, 0, 0,
                orders.SelectMany(order => order.SelectedSubsetPaths.Select(path => new CleanupItemOutcome(path, order.Action,
                    disposition, order.EstimatedBytes, "", lockingProcesses))).ToArray(), DateTimeOffset.UtcNow);
    }

    private sealed class FakeDispatcher : IUiDispatcher { public void Invoke(Action action) => action(); }

    private sealed class FakeAnalyzer(Func<SingleModelConfig, SemanticAggregationResult, IReadOnlyDictionary<string, ScanArena>,
        ChannelWriter<AgentUiEvent>?, CancellationToken, Task<FastAiAnalysisResult>> analyze) : IFastDiskAiAnalyzer
    {
        public int Calls { get; private set; }
        public string Name => "fake";
        public Task<FastAiAnalysisResult> AnalyzeAsync(SingleModelConfig modelConfig, SemanticAggregationResult aggregation,
            IReadOnlyDictionary<string, ScanArena> liveArenas, ChannelWriter<AgentUiEvent>? uiEvents, CancellationToken ct)
        {
            Calls++;
            return analyze(modelConfig, aggregation, liveArenas, uiEvents, ct);
        }
    }

    private sealed class FakeExecutor : IV4CleanupExecutor
    {
        public string Name => "fake";
        public int Calls { get; private set; }
        public IReadOnlyList<SignedCleanupOrder> LastOrders { get; private set; } = [];
        public Func<IReadOnlyList<SignedCleanupOrder>, CleanupBatchReport>? ReportFactory { get; set; }
        public bool SupportsAction(ExecutorAction action) => true;
        public Task<CleanupBatchReport> ExecuteOrdersAsync(IReadOnlyList<SignedCleanupOrder> orders, bool dryRunOnly,
            IProgress<string>? progress, CancellationToken ct)
        {
            Calls++;
            LastOrders = orders;
            return Task.FromResult(ReportFactory?.Invoke(orders) ?? Harness.Report(orders, CleanupDisposition.Executed));
        }
    }

    private sealed class FakeVault : IQuarantineVaultService
    {
        public string Name => "fake";
        public Task<QuarantineEntryRecord> MoveToQuarantineAsync(string originalPath, string transactionId, ExecutorAction originAction, string reviewSignature, CancellationToken ct)
            => throw new NotSupportedException();
        public Task<bool> RestoreFromQuarantineAsync(string transactionId, string itemHash, CancellationToken ct) => Task.FromResult(true);
        public Task<long> PurgeExpiredOrSelectedAsync(IReadOnlyList<(string TransactionId, string ItemHash)>? targets, bool purgeAllExpired, CancellationToken ct)
            => Task.FromResult(0L);
        public Task<IReadOnlyList<QuarantineEntryRecord>> ListActiveEntriesAsync(string? driveLetter, CancellationToken ct)
            => Task.FromResult<IReadOnlyList<QuarantineEntryRecord>>([]);
        public Task<long> GetPendingQuarantineBytesAsync(string driveLetter, CancellationToken ct) => Task.FromResult(0L);
    }

    private sealed class FakeLlm : IUnifiedLlmClient
    {
        public string Name => "fake";
        public string DisplayName => Name;
        public Task<bool> ProbeConnectivityAsync(CancellationToken ct) => Task.FromResult(true);
        public Task<GatewayProbeResult> ProbeSingleModelAsync(SingleModelConfig config, CancellationToken ct)
            => Task.FromResult(new GatewayProbeResult(true, LlmWireProtocol.OpenAiCompletions, false, false, 1, ""));
        public Task<UnifiedLlmResponse> CompleteAsync(SingleModelConfig config, UnifiedLlmRequest request, CancellationToken ct)
            => throw new NotSupportedException();
    }
}
