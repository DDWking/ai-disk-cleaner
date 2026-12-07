using System.IO;
using System.Reflection;
using System.Threading.Channels;
using System.Windows;
using AiDiskCleaner.Core;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Scan;
using AiDiskCleaner.Core.Storage;
using AiDiskCleaner.Services;
using AiDiskCleaner.ViewModels;
using UninstallTools;
using UninstallTools.Junk.Confidence;
using UninstallTools.Junk.Containers;
using Xunit;

namespace AiDiskCleaner.Tests.ViewModels;

public sealed class UiSafetyAndLifecycleTests
{
    [Fact]
    public async Task RequestCleanup_selection_change_invalidates_pending_confirm_and_normal_confirm_executes_frozen_snapshot()
    {
        using var harness = new WorkbenchHarness(configured: false);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ViewModel.AllCount == 1);

        var card = Assert.Single(harness.ViewModel.FilteredItems);
        card.IsSelected = true;
        harness.ViewModel.RequestCleanupCommand.Execute(null);
        Assert.True(harness.ViewModel.IsConfirmDialogOpen);
        Assert.NotNull(harness.ViewModel.PendingConfirmSummary);

        // Mutating selection invalidates the pending confirmation so a stale confirm cannot execute.
        card.IsSelected = false;
        Assert.False(harness.ViewModel.IsConfirmDialogOpen);
        Assert.Null(harness.ViewModel.PendingConfirmSummary);
        harness.ViewModel.ConfirmCleanupCommand.Execute(null);
        Assert.Equal(0, harness.Executor.Calls);

        // Selecting and confirming cleanly executes the frozen order snapshot and clears dialog state.
        card.IsSelected = true;
        harness.ViewModel.RequestCleanupCommand.Execute(null);
        Assert.True(harness.ViewModel.IsConfirmDialogOpen);
        harness.ViewModel.ConfirmCleanupCommand.Execute(null);
        await harness.WaitForAsync(() => !harness.ViewModel.IsExecutingCleanup && harness.Executor.Calls == 1);

        Assert.False(harness.ViewModel.IsConfirmDialogOpen);
        Assert.Null(harness.ViewModel.PendingConfirmSummary);
        Assert.Equal(0, harness.ViewModel.AllCount);
        Assert.Single(harness.Executor.LastOrders);
    }

    [Fact]
    public async Task CancelScan_during_ai_analysis_removes_streamed_ai_cards_and_keeps_offline_cards()
    {
        var aiCardDelivered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var analyzerStarted = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var aiCard = WorkbenchHarness.MakeCard("ai-streamed", ExecutorAction.RecycleBin, isDeterministicOfflineRule: false);

        using var harness = new WorkbenchHarness(
            configured: true,
            analyzeOverride: async (_, _, _, writer, ct) =>
            {
                analyzerStarted.TrySetResult();
                if (writer is not null)
                {
                    await writer.WriteAsync(new AgentUiEvent(
                        AgentUiEventKind.CardApprovedByReviewer,
                        "session-1",
                        "已复核",
                        Card: aiCard), ct);
                }
                aiCardDelivered.TrySetResult();
                await Task.Delay(Timeout.Infinite, ct);
                return WorkbenchHarness.EmptyAnalysis("scan-1");
            });

        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ViewModel.AllCount == 1);

        harness.ViewModel.StartAiAnalysisCommand.Execute(null);
        await analyzerStarted.Task.WaitAsync(TimeSpan.FromSeconds(5));
        await aiCardDelivered.Task.WaitAsync(TimeSpan.FromSeconds(5));
        await harness.WaitForAsync(() => harness.ViewModel.AllCount == 2);

        harness.ViewModel.CancelAiAnalysisCommand.Execute(null);
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy);

        var remaining = Assert.Single(harness.ViewModel.FilteredItems);
        Assert.Equal("safe", remaining.CardId);
    }

    [Fact]
    public async Task SwitchPrimaryTab_refreshes_filtered_items_and_rescan_resets_scan_derived_keeps()
    {
        var firstProtected = new List<KeptTrustItem>
        {
            new("X:\\Protected\\FirstScan", "保护目录", 1024, "受规则保护", "规则引擎", DateTimeOffset.UtcNow),
        };
        int aggregateCount = 0;
        using var harness = new WorkbenchHarness(
            configured: false,
            aggregateOverride: (scanId, _, _, _, _, _) =>
            {
                aggregateCount++;
                IReadOnlyList<KeptTrustItem> protectedItems = aggregateCount == 1 ? firstProtected : [];
                return Task.FromResult(new SemanticAggregationResult(
                    scanId,
                    new ZoneAccountingSummary(1024, 50, 30, 20, 1124),
                    [WorkbenchHarness.MakeCard("safe", ExecutorAction.RecycleBin)],
                    protectedItems,
                    [],
                    [],
                    [],
                    string.Empty,
                    0,
                    0));
            });

        harness.SeedKeep(@"X:\Persistent\UserKeep", "用户手工保留");
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ViewModel.AllCount == 1);

        Assert.Single(harness.ViewModel.FilteredItems);
        Assert.Equal(2, harness.ViewModel.KeptCount);

        harness.ViewModel.SwitchPrimaryTab(PrimaryViewTab.AppUninstall);
        Assert.Empty(harness.ViewModel.FilteredItems);

        harness.ViewModel.SwitchPrimaryTab(PrimaryViewTab.DiskClean);
        Assert.Single(harness.ViewModel.FilteredItems);

        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && aggregateCount == 2);

        var kept = Assert.Single(harness.ViewModel.FilteredKeptItems);
        Assert.Equal(@"X:\Persistent\UserKeep", kept.CanonicalPath);
    }


    [Theory]
    [InlineData("DeepSeek", "https://api.deepseek.com/v1", LlmWireProtocol.OpenAiCompletions, "deepseek-chat")]
    [InlineData("OpenAI", "https://api.openai.com/v1", LlmWireProtocol.OpenAiResponses, "gpt-4o-mini")]
    [InlineData("Anthropic", "https://api.anthropic.com/v1", LlmWireProtocol.AnthropicMessages, "claude-sonnet-4-5")]
    [InlineData("Gemini", "https://generativelanguage.googleapis.com/v1beta", LlmWireProtocol.GeminiGenerateContent, "gemini-2.5-flash")]
    [InlineData("Ollama 本地", "http://localhost:11434/v1", LlmWireProtocol.OpenAiCompletions, "qwen2.5:7b")]
    [InlineData("自定义", "https://custom.example/v1", LlmWireProtocol.AnthropicMessages, "custom-model")]
    public void ProviderPresetsPreserveExistingKeyAndLeaveCustomFieldsEditable(string preset, string url, LlmWireProtocol protocol, string model)
    {
        using var dir = new TempDir();
        var store = new V4ModelConfigStore(dir.Path);
        var config = new SingleModelConfig("https://custom.example/v1", "existing-credential", "custom-model", LlmWireProtocol.AnthropicMessages);
        Assert.True(store.Save(config, out _));
        var settings = new ModelSettingsViewModel(store,
            new BlockingProbeLlm(_ => throw new InvalidOperationException("Presets must not make requests")), new ImmediateDispatcher());
        settings.ApplyPresetCommand.Execute(preset);
        Assert.Equal(url, settings.BaseUrl);
        Assert.Equal(protocol, settings.PreferredProtocol);
        Assert.Equal(model, settings.ModelId);
        Assert.Equal(config.ApiKey, settings.ApiKey);
        Assert.Equal(4, settings.ProtocolOptions.Count);
        settings.SaveCommand.Execute(null);
        Assert.Equal(config with { BaseUrl = url, PreferredProtocol = protocol, ModelId = model }, store.Load());
        settings.BaseUrl = config.BaseUrl;
        settings.PreferredProtocol = config.PreferredProtocol;
        settings.ModelId = config.ModelId;
        Assert.Equal(config.BaseUrl, settings.BaseUrl);
    }

    [Theory]
    [InlineData("success", false)]
    [InlineData("cancel", false)]
    [InlineData("error", false)]
    [InlineData("success", true)]
    [InlineData("cancel", true)]
    [InlineData("error", true)]
    public async Task PresetSwitchInvalidatesLateProbeAndDoesNotClearNewProbeState(string completion, bool startNewTest)
    {
        using var dir = new TempDir();
        var first = new TaskCompletionSource<GatewayProbeResult>(TaskCreationOptions.RunContinuationsAsynchronously);
        var second = new TaskCompletionSource<GatewayProbeResult>(TaskCreationOptions.RunContinuationsAsynchronously);
        CancellationToken firstToken = default;
        int calls = 0;
        var settings = new ModelSettingsViewModel(new V4ModelConfigStore(dir.Path), new BlockingProbeLlm(ct =>
        {
            if (++calls == 1) { firstToken = ct; return first.Task; }
            return second.Task;
        }), new ImmediateDispatcher());
        Task StartTest() => (Task)typeof(ModelSettingsViewModel).GetMethod("TestConnectionAsync", BindingFlags.Instance | BindingFlags.NonPublic)!.Invoke(settings, null)!;
        settings.ApplyPresetCommand.Execute("DeepSeek");
        Task oldTest = StartTest();
        Assert.True(settings.IsTesting);
        settings.ApplyPresetCommand.Execute("OpenAI");
        Assert.True(firstToken.IsCancellationRequested);
        Assert.Null(settings.TestStatusText);
        Assert.Null(settings.LastTestSucceeded);
        Assert.False(settings.IsTesting);
        Assert.True(settings.TestConnectionCommand.CanExecute(null));
        Task? newTest = startNewTest ? StartTest() : null;
        string? currentStatus = settings.TestStatusText;
        if (completion == "success") first.SetResult(new(true, LlmWireProtocol.OpenAiCompletions, false, false, 1, ""));
        else if (completion == "cancel") first.SetCanceled();
        else first.SetException(new IOException("late failure"));
        await oldTest.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.Equal(startNewTest, settings.IsTesting);
        Assert.Equal(currentStatus, settings.TestStatusText);
        Assert.Null(settings.LastTestSucceeded);
        Assert.Equal("gpt-4o-mini", settings.ModelId);
        if (newTest is not null)
        {
            second.SetResult(new(true, LlmWireProtocol.OpenAiResponses, false, false, 2, ""));
            await newTest.WaitAsync(TimeSpan.FromSeconds(5));
            Assert.False(settings.IsTesting);
            Assert.True(settings.LastTestSucceeded);
            Assert.Contains("OpenAI Responses", settings.TestStatusText);
        }
    }

    [Fact]
    public async Task ModelSettings_Save_preserves_hidden_fields_and_CancelPendingTest_cancels_probe()
    {
        using var dir = new TempDir();
        var store = new V4ModelConfigStore(dir.Path);
        var seeded = new SingleModelConfig(
            "https://example.invalid/v1",
            "sk-secret-key",
            "initial-model",
            LlmWireProtocol.AnthropicMessages,
            ContextWindowTokens: 200_000,
            MaxOutputTokens: 16_384,
            EnableThinking: false,
            ReasoningEffort: "high");
        Assert.True(store.Save(seeded, out _));

        var probeStarted = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        bool observedCancel = false;
        var llm = new BlockingProbeLlm(async ct =>
        {
            probeStarted.TrySetResult();
            try { await Task.Delay(Timeout.Infinite, ct); }
            catch (OperationCanceledException)
            {
                observedCancel = true;
                throw;
            }
            return new GatewayProbeResult(false, LlmWireProtocol.OpenAiCompletions, false, false, 0, "");
        });

        var settings = new ModelSettingsViewModel(store, llm, new ImmediateDispatcher());
        settings.ModelId = "updated-model";
        settings.SaveCommand.Execute(null);

        var reloaded = store.Load();
        Assert.Equal("updated-model", reloaded.ModelId);
        Assert.Equal(200_000, reloaded.ContextWindowTokens);
        Assert.Equal(16_384, reloaded.MaxOutputTokens);
        Assert.False(reloaded.EnableThinking);
        Assert.Equal("high", reloaded.ReasoningEffort);

        settings.TestConnectionCommand.Execute(null);
        await probeStarted.Task.WaitAsync(TimeSpan.FromSeconds(5));
        settings.CancelPendingTest();

        var deadline = DateTime.UtcNow.AddSeconds(5);
        while ((settings.IsTesting || !observedCancel) && DateTime.UtcNow < deadline)
        {
            await Task.Delay(10);
        }
        Assert.True(observedCancel);
        Assert.False(settings.IsTesting);
    }

    [Fact]
    public void BcuUninstallService_WrapJunk_defaults_unselected_and_DeleteLeftoversDetailed_removes_only_succeeded()
    {
        var deletedNames = new List<string>();
        var okJunk = BcuUninstallService.WrapJunk(new FakeJunkResult(
            @"C:\Temp\leftover-ok",
            rawConfidence: 5,
            onDelete: () => deletedNames.Add("ok")));
        var failJunk = BcuUninstallService.WrapJunk(new FakeJunkResult(
            @"C:\Temp\leftover-fail",
            rawConfidence: 5,
            onDelete: () => throw new UnauthorizedAccessException("locked")));

        Assert.True(okJunk.Safe);
        Assert.False(okJunk.Selected);
        Assert.True(failJunk.Safe);
        Assert.False(failJunk.Selected);

        okJunk.Selected = true;
        failJunk.Selected = true;

        var (ok, fail, succeeded) = BcuUninstallService.DeleteLeftoversDetailed([okJunk, failJunk]);
        Assert.Equal(1, ok);
        Assert.Equal(1, fail);
        Assert.Single(deletedNames);
        var only = Assert.Single(succeeded);
        Assert.Same(okJunk, only);
    }

    [Fact]
    public void Compiled_baml_resources_and_startup_crash_gate_invariants_hold()
    {
        using var cfg = new TempDir();
        MainWindowVisualSmokeTests.StaWpfHost.Invoke(_ =>
        {
            Assert.True(ResourceExists("/AiDiskCleaner;component/mainwindow.xaml"));
            Assert.True(ResourceExists("/AiDiskCleaner;component/app.xaml"));

            var notices = new List<string>();
            try
            {
                App.NoticeHookForTest = (ex, fatal) =>
                    notices.Add($"{(fatal ? "fatal" : "runtime")}:{ex.GetType().Name}:{ex.Message}");

                App.ResetCrashStateForTest();
                CrashFirstRecord.ResetForTest(cfg.Path);

                var outcome = App.HandleCrashForTest(new InvalidOperationException("startup-boom-123"), uiReady: false);
                Assert.Equal(App.CrashOutcome.FatalStartup, outcome);
                Assert.Single(notices);
                Assert.Contains("fatal:InvalidOperationException:startup-boom-123", notices[0], StringComparison.Ordinal);
                Assert.Equal(1, CrashFirstRecord.SaveCount);
                Assert.True(File.Exists(CrashFirstRecord.FilePath));
                Assert.Contains("startup-boom-123", File.ReadAllText(CrashFirstRecord.FilePath), StringComparison.Ordinal);

                int suppressed = 0;
                for (int i = 0; i < 50; i++)
                {
                    if (App.HandleCrashForTest(new NullReferenceException("storm"), uiReady: false) == App.CrashOutcome.Suppressed)
                        suppressed++;
                }
                Assert.Equal(50, suppressed);
                Assert.Single(notices);
                Assert.Equal(1, CrashFirstRecord.SaveCount);
                Assert.Contains("startup-boom-123", File.ReadAllText(CrashFirstRecord.FilePath), StringComparison.Ordinal);

                App.ResetCrashStateForTest();
                Assert.Equal(App.CrashOutcome.None, App.HandleCrashForTest(null, uiReady: false));

                App.NoticeHookForTest = (_, _) => throw new InvalidOperationException("notice failed");
                Assert.Equal(App.CrashOutcome.FatalStartup,
                    App.HandleCrashForTest(new InvalidOperationException("notice-throws"), uiReady: false));

                App.ResetCrashStateForTest();
                CrashFirstRecord.ResetForTest(@"\\?\Z:\definitely-not-writable\dashao");
                Assert.Equal(App.CrashOutcome.FatalStartup,
                    App.HandleCrashForTest(new InvalidOperationException("unwritable-log"), uiReady: false));
                Assert.False(File.Exists(@"\\?\Z:\definitely-not-writable\dashao\first-crash.log"));
            }
            finally
            {
                App.NoticeHookForTest = null;
                App.ResetCrashStateForTest();
                CrashFirstRecord.ResetForTest(null);
            }
        });
    }

    private static bool ResourceExists(string uri)
    {
        var streamInfo = Application.GetResourceStream(new Uri(uri, UriKind.Relative));
        if (streamInfo?.Stream is null) return false;
        streamInfo.Stream.Dispose();
        return true;
    }

    private sealed class TempDir : IDisposable
    {
        public string Path { get; } = Directory.CreateTempSubdirectory("AiDiskCleaner_UiSafety_").FullName;
        public void Dispose()
        {
            try { Directory.Delete(Path, recursive: true); } catch { }
        }
    }

    private sealed class ImmediateDispatcher : IUiDispatcher
    {
        public void Invoke(Action action) => action();
    }

    private sealed class FakeJunkResult : JunkResultBase
    {
        private readonly string _displayName;
        private readonly Action _onDelete;

        public FakeJunkResult(string displayName, int rawConfidence, Action onDelete)
            : base(new ApplicationUninstallerEntry { DisplayName = "FakeApp" }, null!, BuildConfidence(rawConfidence))
        {
            _displayName = displayName;
            _onDelete = onDelete;
        }

        public override void Backup(string backupDirectory) { }
        public override void Delete() => _onDelete();
        public override void Open() { }
        public override string GetDisplayName() => _displayName;

        private static ConfidenceCollection BuildConfidence(int value)
        {
            var collection = (ConfidenceCollection)Activator.CreateInstance(typeof(ConfidenceCollection), nonPublic: true)!;
            var add = typeof(ConfidenceCollection).GetMethod(
                "Add",
                BindingFlags.Instance | BindingFlags.NonPublic,
                null,
                [typeof(int)],
                null)!;
            add.Invoke(collection, [value]);
            return collection;
        }
    }


    private sealed class BlockingProbeLlm(Func<CancellationToken, Task<GatewayProbeResult>> probe) : IUnifiedLlmClient
    {
        public string Name => "blocking-probe";
        public string DisplayName => Name;
        public Task<bool> ProbeConnectivityAsync(CancellationToken ct) => Task.FromResult(true);
        public Task<GatewayProbeResult> ProbeSingleModelAsync(SingleModelConfig config, CancellationToken ct) => probe(ct);
        public Task<UnifiedLlmResponse> CompleteAsync(SingleModelConfig config, UnifiedLlmRequest request, CancellationToken ct)
            => throw new NotSupportedException();
    }

    private sealed class WorkbenchHarness : IDisposable
    {
        private readonly string _root = Directory.CreateTempSubdirectory("AiDiskCleaner_UiLifecycle_").FullName;

        public WorkbenchHarness(
            bool configured,
            Func<SingleModelConfig, SemanticAggregationResult, IReadOnlyDictionary<string, ScanArena>, ChannelWriter<AgentUiEvent>?, CancellationToken, Task<FastAiAnalysisResult>>? analyzeOverride = null,
            Func<string, IReadOnlyList<ScanArena>, IReadOnlyList<LiveAnchorRecord>, IReadOnlyList<VolumeReconciliation>, IReadOnlyCollection<string>, CancellationToken, Task<SemanticAggregationResult>>? aggregateOverride = null)
        {
            Catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
            Catalog.InitializeSchema();
            var modelStore = new V4ModelConfigStore(Path.Combine(_root, "model"));
            if (configured)
            {
                Assert.True(modelStore.Save(new SingleModelConfig("https://offline.invalid", "", "offline-model"), out _));
            }
            Analyzer = new FakeAnalyzer(analyzeOverride ?? ((_, _, _, _, _) => Task.FromResult(EmptyAnalysis("scan-1"))));
            Executor = new FakeExecutor();
            var aggregate = aggregateOverride ?? ((scanId, _, _, _, _, _) => Task.FromResult(new SemanticAggregationResult(
                scanId,
                new ZoneAccountingSummary(0, 50, 30, 20, 100),
                [MakeCard("safe", ExecutorAction.RecycleBin)],
                [],
                [],
                [],
                [],
                string.Empty,
                0,
                0)));

            ViewModel = new MainWorkbenchViewModel(
                (_, _, ct) => { ct.ThrowIfCancellationRequested(); return Task.FromResult(MakeScan()); },
                ct => { ct.ThrowIfCancellationRequested(); return Task.FromResult<IReadOnlyList<LiveAnchorRecord>>([]); },
                aggregate,
                Analyzer,
                Executor,
                Catalog,
                modelStore,
                new BlockingProbeLlm(_ => Task.FromResult(new GatewayProbeResult(true, LlmWireProtocol.OpenAiCompletions, false, false, 1, ""))),
                new ImmediateDispatcher(),
                () => [new DriveOptionItem("X:\\", "测试磁盘", "测试", 1000, 600, "", 0.4)],
                _ => { },
                _ => new RevealResult(RevealKind.OpenedDirectory, "", ""),
                () => false,
                _ => { }, isElevatedProvider: () => true, exitApplication: () => { });
        }

        public MainWorkbenchViewModel ViewModel { get; }
        public SqliteCatalogStore Catalog { get; }
        public FakeAnalyzer Analyzer { get; }
        public FakeExecutor Executor { get; }

        public void ExecuteScan() => ViewModel.StartScanCommand.Execute(null);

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

        public static DecisionCardV2 MakeCard(string id, ExecutorAction action, bool isDeterministicOfflineRule = true)
        {
            string path = $"X:\\Cache\\{id}.tmp";
            const string options = "{\"identity\":\"test\"}";
            return new DecisionCardV2(
                id, "scan-1", id, id, "测试项目", RiskTier.T1SafeRegenerable, [path], 100, 80, 80, 0, 0, 0,
                EntityLifecycleStatus.OrphanLeftover, ["合成证据"], [], "删除后可重新生成。", "可再次下载。", null,
                action, [new DecisionCardActionOption(action, "处理", true, 80, 0, "")],
                false, isDeterministicOfflineRule, isDeterministicOfflineRule ? "test-rule" : null,
                true, "已核对。", options);
        }

        public static FastAiAnalysisResult EmptyAnalysis(string scanId)
            => new(scanId, [], [], [], UnifiedTokenUsage.Zero, 1, 1, 1, 0, 0);

        private static InMemoryVolumeScanResult MakeScan()
        {
            var arena = new ScanArena("VOL-X", "X:", "X:\\");
            int root = arena.AddRootNode();
            int dirSlot = arena.GetOrAddFileSlot(10, 0, true, true, 100, 0, 0, 0, 0, 0x10, 0, 1, true, false, false, false);
            int dir = arena.AddTreeLink(root, dirSlot, "Cache");
            int fileSlot = arena.GetOrAddFileSlot(11, 0, true, false, 100, 100, 0, 0, 0, 0, 0, 1, true, false, false, false);
            arena.AddTreeLink(dir, fileSlot, "safe.tmp");
            arena.ComputeRollups();
            var rec = new VolumeReconciliation("VOL-X", "X:", 1000, 400, 600, 100, 0, 0);
            var snap = new VolumeScanSnapshot("scan-1", rec, "NTFS", ScanTierMode.NtQueryDirectoryFallback,
                0, 0, DateTimeOffset.UtcNow, arena.BuildRootAndTopNodes(static index => index, 8), []) { HasCompleteNodeIndex = true };
            return new InMemoryVolumeScanResult(snap, arena);
        }

        public void Dispose()
        {
            ViewModel.Dispose();
            SqliteCatalogStore.ClearConnectionPools();
            try { Directory.Delete(_root, recursive: true); } catch { }
        }
    }

    public sealed class FakeAnalyzer(
        Func<SingleModelConfig, SemanticAggregationResult, IReadOnlyDictionary<string, ScanArena>, ChannelWriter<AgentUiEvent>?, CancellationToken, Task<FastAiAnalysisResult>> analyze)
        : IFastDiskAiAnalyzer
    {
        public string Name => "fake";
        public Task<FastAiAnalysisResult> AnalyzeAsync(SingleModelConfig modelConfig, SemanticAggregationResult aggregation,
            IReadOnlyDictionary<string, ScanArena> liveArenas, ChannelWriter<AgentUiEvent>? uiEvents, CancellationToken ct)
            => analyze(modelConfig, aggregation, liveArenas, uiEvents, ct);
    }

    public sealed class FakeExecutor : IV4CleanupExecutor
    {
        public string Name => "fake";
        public int Calls { get; private set; }
        public IReadOnlyList<SignedCleanupOrder> LastOrders { get; private set; } = [];
        public bool SupportsAction(ExecutorAction action) => true;

        public Task<CleanupBatchReport> ExecuteOrdersAsync(IReadOnlyList<SignedCleanupOrder> orders, bool dryRunOnly,
            IProgress<string>? progress, CancellationToken ct)
        {
            Calls++;
            LastOrders = orders;
            var outcomes = orders.SelectMany(order => order.SelectedSubsetPaths.Select(path =>
                new CleanupItemOutcome(path, order.Action, CleanupDisposition.Executed, order.EstimatedBytes, "", null))).ToArray();
            return Task.FromResult(new CleanupBatchReport("txn-ui", orders.FirstOrDefault()?.ScanId ?? "scan-1",
                0, 0, 0, 0, outcomes, DateTimeOffset.UtcNow));
        }
    }
}
