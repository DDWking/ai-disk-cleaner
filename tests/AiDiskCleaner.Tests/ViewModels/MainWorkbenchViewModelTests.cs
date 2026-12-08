using System.IO;
using System.Threading.Channels;
using AiDiskCleaner.Core;
using AiDiskCleaner.Core.Agent;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using AiDiskCleaner.Core.Graph;
using AiDiskCleaner.Core.Llm;
using AiDiskCleaner.Core.Scan;
using AiDiskCleaner.Core.Storage;
using AiDiskCleaner.Models;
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
        Assert.Equal("本地规则已完成 1 项识别，无额外待研判目录。", harness.ViewModel.AiProgressText);
        Assert.Equal(0, harness.Analyzer.Calls);
    }

    [Fact]
    public async Task Filters_search_and_selection_counts_follow_view_model_state()
    {
        using var harness = new Harness(configured: false, cards: [Harness.MakeCard("safe", ExecutorAction.RecycleBin), Harness.MakeCard("review", ExecutorAction.RecycleBin, RiskTier.T2ReviewConfirm)]);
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
        var candidate = Harness.MakeCard("candidate", ExecutorAction.RecycleBin, RiskTier.T2ReviewConfirm);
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
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.Analyzer.Calls == 0);
        harness.ViewModel.StartAiAnalysisCommand.Execute(null);
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.Analyzer.Calls == 1);

        Assert.Empty(harness.ViewModel.FilteredItems);
        Assert.Contains("已完成", harness.ViewModel.AiProgressText);
        Assert.Null(harness.ViewModel.SelectedItem);
    }

    [Fact]
    public async Task Repeated_ai_analysis_clears_obsolete_approvals_when_second_round_retains_target()
    {
        int round = 0;
        var aiCard = Harness.MakeCard("ai-round1", ExecutorAction.RecycleBin, bytes: 80, isOfflineRule: false);
        var analyzer = new FakeAnalyzer((_, _, _, _, _) =>
        {
            round++;
            return round == 1
                ? Task.FromResult(new FastAiAnalysisResult("scan-1", [aiCard], [], [], UnifiedTokenUsage.Zero, 1, 1, 1, 0, 0))
                : Task.FromResult(new FastAiAnalysisResult("scan-1", [],
                    [new KeptTrustItem("X:\\Cache\\ai-round1.tmp", "ai-round1.tmp", 80, "第二轮保留", "AI 复核", DateTimeOffset.UtcNow)],
                    [], UnifiedTokenUsage.Zero, 1, 1, 1, 0, 0));
        });
        var offlineCard = Harness.MakeCard("offline-1", ExecutorAction.RecycleBin, bytes: 100, isOfflineRule: true);
        using var harness = new Harness(configured: true, cards: [offlineCard], analyzer: analyzer);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);

        harness.ViewModel.StartAiAnalysisCommand.Execute(null);
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.Analyzer.Calls == 1);
        Assert.Equal(["offline-1", "ai-round1"], harness.ViewModel.FilteredItems.Select(static i => i.CardId).ToArray());

        harness.ViewModel.StartAiAnalysisCommand.Execute(null);
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.Analyzer.Calls == 2);
        Assert.Equal(["offline-1"], harness.ViewModel.FilteredItems.Select(static i => i.CardId).ToArray());
        harness.ViewModel.ShowSystemProtectedInKept = true;
        Assert.Contains(harness.ViewModel.FilteredKeptItems, static kept => string.Equals(kept.CanonicalPath, "X:\\Cache\\ai-round1.tmp", StringComparison.OrdinalIgnoreCase));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task Cancel_at_background_keep_read_preserves_keeps_and_progress_after_drive_switch(bool switchDrive)
    {
        var lateKeep = new KeptTrustItem(@"X:\LateAiKeep", "旧分析结果", 80, "保留", "AI 复核", DateTimeOffset.UtcNow);
        var analyzer = new FakeAnalyzer((_, _, _, _, _) => Task.FromResult(
            Harness.EmptyAnalysis("scan-1") with { KeptItems = [lateKeep] }));
        using var harness = new Harness(configured: true, analyzer: analyzer);
        harness.SeedKeep(@"X:\ExistingKeep", "已记住");
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);

        using var connection = harness.Catalog.OpenConnection();
        using var transaction = connection.BeginTransaction();
        using var command = connection.CreateCommand();
        command.Transaction = transaction;
        command.CommandText = "UPDATE user_decisions SET note = note;";
        command.ExecuteNonQuery();

        // The synchronous analyzer leaves the blocked Keep read as the first asynchronous continuation.
        var paused = new PausedSynchronizationContext();
        var previous = SynchronizationContext.Current;
        try
        {
            SynchronizationContext.SetSynchronizationContext(paused);
            harness.ViewModel.StartAiAnalysisCommand.Execute(null);
        }
        finally { SynchronizationContext.SetSynchronizationContext(previous); }
        transaction.Rollback();

        string[] expectedKeeps;
        string expectedProgress, expectedHeadline;
        try
        {
            await paused.Continuation.Task.WaitAsync(TimeSpan.FromSeconds(5));
            Assert.True(harness.ViewModel.IsAiAnalyzing);
            harness.ViewModel.CancelAiAnalysisCommand.Execute(null);
            if (switchDrive) harness.ViewModel.SelectDriveCommand.Execute(@"Y:\");
            expectedKeeps = harness.ViewModel.FilteredKeptItems.Select(k => k.CanonicalPath).ToArray();
            expectedProgress = harness.ViewModel.AiProgressText;
            expectedHeadline = harness.ViewModel.StatusHeadline;
        }
        finally
        {
            await paused.ResumeAsync();
            await paused.Completed.Task.WaitAsync(TimeSpan.FromSeconds(5));
        }

        Assert.Equal(switchDrive ? @"Y:\" : @"X:\", harness.ViewModel.SelectedDrive?.RootPath);
        Assert.Equal(expectedKeeps, harness.ViewModel.FilteredKeptItems.Select(k => k.CanonicalPath));
        Assert.DoesNotContain(harness.ViewModel.FilteredKeptItems, k => k.CanonicalPath == lateKeep.CanonicalPath);
        Assert.Equal(expectedProgress, harness.ViewModel.AiProgressText);
        Assert.Equal(expectedHeadline, harness.ViewModel.StatusHeadline);
        Assert.False(harness.ViewModel.IsBusy);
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
        Assert.True(ReviewTargetIdentity.ValidateSelection(order.ScanId, order.ApprovedCanonicalPaths, order.SelectedSubsetPaths));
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
        Assert.False(harness.ViewModel.IsScanning);
        Assert.True(harness.ViewModel.StartScanCommand.CanExecute(null));
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy);

        Assert.Equal(0, harness.AnchorCalls);
        Assert.Contains("取消", harness.ViewModel.StatusHeadline);
        Assert.DoesNotContain("正在取消", harness.ViewModel.StatusHeadline);
        Assert.Empty(harness.ViewModel.FilteredItems);
    }

    [Fact]
    public async Task Cancel_scan_then_immediate_rescan_serializes_underlying_scan_and_succeeds()
    {
        int seq = 0;
        int active = 0;
        int maxConcurrent = 0;
        var scan1Started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var releaseScan1 = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var scan2Started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);

        using var harness = new Harness(configured: false, scanOverride: async (_, _, ct) =>
        {
            int current = Interlocked.Increment(ref active);
            int seenMax;
            do
            {
                seenMax = Volatile.Read(ref maxConcurrent);
            } while (current > seenMax && Interlocked.CompareExchange(ref maxConcurrent, current, seenMax) != seenMax);

            try
            {
                int call = Interlocked.Increment(ref seq);
                if (call == 1)
                {
                    scan1Started.TrySetResult();
                    await releaseScan1.Task.WaitAsync(TimeSpan.FromSeconds(5));
                    ct.ThrowIfCancellationRequested();
                }

                scan2Started.TrySetResult();
                ct.ThrowIfCancellationRequested();
                return Harness.MakeScan();
            }
            finally
            {
                Interlocked.Decrement(ref active);
            }
        });

        harness.ExecuteScan();
        await scan1Started.Task.WaitAsync(TimeSpan.FromSeconds(5));

        harness.ViewModel.CancelScanCommand.Execute(null);
        Assert.False(harness.ViewModel.IsScanning);
        Assert.True(harness.ViewModel.StartScanCommand.CanExecute(null));
        Assert.Equal("扫描已取消。", harness.ViewModel.StatusHeadline);

        // Immediately restart scan while the canceled scan is still unwinding on disk/arena cleanup.
        harness.ExecuteScan();
        Assert.True(harness.ViewModel.IsScanning);
        Assert.False(scan2Started.Task.IsCompleted);

        releaseScan1.TrySetResult();
        await scan2Started.Task.WaitAsync(TimeSpan.FromSeconds(5));
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ViewModel.AllCount == 1);

        Assert.Equal(2, Volatile.Read(ref seq));
        Assert.Equal(1, Volatile.Read(ref maxConcurrent));
        Assert.Single(harness.ViewModel.FilteredItems);
    }

    [Fact]
    public async Task Cancel_ai_analysis_immediately_reenables_start_ai_command()
    {
        var paused = new PausedSynchronizationContext();
        var releaseAnalyzer = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var harness = new Harness(configured: true,
            cards: [Harness.MakeCard("safe", ExecutorAction.RecycleBin)],
            analyzer: new FakeAnalyzer(async (_, _, _, _, _) =>
            {
                await releaseAnalyzer.Task.WaitAsync(TimeSpan.FromSeconds(5));
                return Harness.EmptyAnalysis("scan-1");
            }));

        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ViewModel.AllCount == 1);

        var previous = SynchronizationContext.Current;
        try
        {
            SynchronizationContext.SetSynchronizationContext(paused);
            harness.ViewModel.StartAiAnalysisCommand.Execute(null);
        }
        finally { SynchronizationContext.SetSynchronizationContext(previous); }

        try
        {
            Assert.True(harness.ViewModel.IsAiAnalyzing);
            harness.ViewModel.CancelAiAnalysisCommand.Execute(null);
            await paused.Continuation.Task.WaitAsync(TimeSpan.FromSeconds(5));
            Assert.False(harness.ViewModel.IsAiAnalyzing);
            Assert.True(harness.ViewModel.StartAiAnalysisCommand.CanExecute(null));
        }
        finally
        {
            releaseAnalyzer.TrySetResult();
            await paused.ResumeAsync();
            await paused.Completed.Task.WaitAsync(TimeSpan.FromSeconds(5));
        }
        Assert.True(harness.ViewModel.StartAiAnalysisCommand.CanExecute(null));
    }

    [Fact]
    public void Breadcrumbs_collapse_deep_paths_with_ellipsis_and_preserve_navigation()
    {
        var arena = new ScanArena("VOL-D", "X:", "X:\\");
        int current = arena.AddRootNode();
        string[] segments = ["Level1", "Level2", "VeryLongDirectoryNameBeyondLimit", "Level4", "LeafDir"];
        long slotId = 100;
        foreach (string seg in segments)
        {
            int slot = arena.GetOrAddFileSlot((ulong)slotId++, 0, true, true, 0, 0, 0, 0, 0, 0x10, 0, 1, true, false, false, false);
            current = arena.AddTreeLink(current, slot, seg);
        }
        arena.ComputeRollups();

        var browser = new DirectoryBrowserViewModel();
        browser.LoadArena(arena);
        browser.NavigateToPath(@"X:\Level1\Level2\VeryLongDirectoryNameBeyondLimit\Level4\LeafDir");

        Assert.Equal(4, browser.Breadcrumbs.Count);
        Assert.Equal("X:\\", browser.Breadcrumbs[0].Label);
        Assert.True(browser.Breadcrumbs[0].HasNext);
        Assert.False(browser.Breadcrumbs[0].IsCurrent);
        Assert.Equal("…", browser.Breadcrumbs[1].Label);
        Assert.True(browser.Breadcrumbs[1].IsEllipsis);
        Assert.Equal(@"X:\Level1\Level2\VeryLongDirectoryNameBeyondLimit", browser.Breadcrumbs[1].CanonicalPath);
        Assert.Equal("Level4", browser.Breadcrumbs[2].Label);
        Assert.Equal("LeafDir", browser.Breadcrumbs[3].Label);
        Assert.True(browser.Breadcrumbs[3].IsCurrent);
        Assert.False(browser.Breadcrumbs[3].HasNext);

        browser.NavigateToNodeCommand.Execute(browser.Breadcrumbs[1]);
        Assert.Equal(@"X:\Level1\Level2\VeryLongDirectoryNameBeyondLimit", browser.CurrentPath);
        Assert.Equal(4, browser.Breadcrumbs.Count);
        Assert.StartsWith("VeryLongDirecto", browser.Breadcrumbs[3].Label);
    }

    [Fact]
    public async Task Scanning_second_drive_evicts_first_arena_while_restoring_cards()
    {
        using var harness = new Harness(configured: false);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);
        Assert.True(harness.ViewModel.DirectoryBrowser.HasArena);

        harness.ViewModel.SelectDriveCommand.Execute("Y:\\");
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 2);

        harness.ViewModel.SelectDriveCommand.Execute("X:\\");
        Assert.Equal(1, harness.ViewModel.AllCount);
        Assert.False(harness.ViewModel.DirectoryBrowser.HasArena);
        Assert.Contains("已释放", harness.ViewModel.DirectoryBrowser.EmptyMessage);
    }

    [Fact]
    public async Task Storage_zone_ratios_are_clamped_and_leave_free_space_ratio_intact()
    {
        var result = Harness.MakeAggregation([Harness.MakeCard("safe", ExecutorAction.RecycleBin)],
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
        Assert.Equal(80, bar.SafeCleanableBytes);
        Assert.Equal(0, bar.ReviewCandidateBytes);
        Assert.Equal(320, bar.ProtectedSystemBytes);
    }

    [Fact]
    public async Task Scan_does_not_auto_start_ai_and_explicit_ai_button_runs_or_prompts_config()
    {
        var aiCard = Harness.MakeCard("ai-one", ExecutorAction.RecycleBin, RiskTier.T2ReviewConfirm);
        using var unconfigured = new Harness(configured: false, analyzer: new FakeAnalyzer((_, _, _, _, _) =>
            Task.FromResult(new FastAiAnalysisResult("scan-1", [aiCard], [], [], UnifiedTokenUsage.Zero, 1, 1, 1, 0, 0))));
        unconfigured.ExecuteScan();
        await unconfigured.WaitForAsync(() => !unconfigured.ViewModel.IsBusy && unconfigured.ScanCalls == 1);
        Assert.Equal(0, unconfigured.Analyzer.Calls);

        unconfigured.ViewModel.StartAiAnalysisCommand.Execute(null);
        Assert.Equal(0, unconfigured.Analyzer.Calls);
        Assert.True(unconfigured.ViewModel.IsAiConfigDialogOpen);

        using var configured = new Harness(configured: true, analyzer: new FakeAnalyzer((_, _, _, _, _) =>
            Task.FromResult(new FastAiAnalysisResult("scan-1", [aiCard], [], [], UnifiedTokenUsage.Zero, 1, 1, 1, 0, 0))));
        configured.ExecuteScan();
        await configured.WaitForAsync(() => !configured.ViewModel.IsBusy && configured.ScanCalls == 1);
        Assert.Equal(0, configured.Analyzer.Calls);
        Assert.Single(configured.ViewModel.FilteredItems);

        configured.ViewModel.StartAiAnalysisCommand.Execute(null);
        await configured.WaitForAsync(() => !configured.ViewModel.IsBusy && configured.Analyzer.Calls == 1);
        Assert.Equal(2, configured.ViewModel.AllCount);
        Assert.Equal(80, configured.ViewModel.StorageBar.SafeCleanableBytes);
        Assert.Equal(80, configured.ViewModel.StorageBar.ReviewCandidateBytes);
    }

    [Fact]
    public async Task Candidate_guidance_is_simple_while_tooltip_retains_coverage_and_planner_progress_updates()
    {
        var accounting = new ZoneAccountingSummary(0, 50, 995, 5, 1050);
        var dummyDossier = new FolderDossier("X:\\Work", 995, 995, 1, 0, 0, 0, [], "未知", [], [], [], 0, 0, null);
        var unit = new SemanticUnit("u1", DiskZoneKind.Zone2SemanticAiCandidate, SemanticUnitDomain.UserCustomAndLargeFiles,
            "Work", "X:\\Work", ["X:\\Work"], ["VOL-X"], 995, 995, 0, 0, EntityLifecycleStatus.StandaloneDataset, null, [], dummyDossier);
        var coverage = new AggregationCoverageMetrics(1000, 995, 5, 0.995, 5L * 1024 * 1024, 15, 12, 1);
        var agg = new SemanticAggregationResult("scan-1", accounting, [Harness.MakeCard("safe", ExecutorAction.RecycleBin)],
            [], [unit], [], [], string.Empty, 15, 3, coverage);

        string? seenPlanProgress = null;
        var analyzer = new FakeAnalyzer(async (_, _, _, writer, ct) =>
        {
            if (writer is not null)
            {
                await writer.WriteAsync(new AgentUiEvent(AgentUiEventKind.SessionStarted, "planner", "正在规划全盘分块结构…"), ct);
            }
            return Harness.EmptyAnalysis("scan-1");
        });

        using var harness = new Harness(configured: true, aggregation: agg, analyzer: analyzer);
        harness.ViewModel.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(MainWorkbenchViewModel.ActiveProgressText)
                && harness.ViewModel.ActiveProgressText.Contains("规划全盘分块结构", StringComparison.Ordinal))
            {
                seenPlanProgress = harness.ViewModel.ActiveProgressText;
            }
        };

        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);

        Assert.Equal("本地规则已完成 1 项识别；还有 1 项未知目录可点击「AI 深度分析」深度研判。", harness.ViewModel.AiProgressText);
        Assert.Contains("99.5%", harness.ViewModel.AiButtonTooltip);

        harness.ViewModel.StartAiAnalysisCommand.Execute(null);
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.Analyzer.Calls == 1);
        Assert.Equal("正在规划全盘分块结构…", seenPlanProgress);
    }

    [Fact]
    public async Task FilteredItems_sort_descending_by_size_and_tri_state_select_all_toggles_cleanly()
    {
        var small = Harness.MakeCard("a-small", ExecutorAction.RecycleBin, bytes: 100);
        var large = Harness.MakeCard("z-large", ExecutorAction.RecycleBin, bytes: 5000);
        var mid = Harness.MakeCard("m-mid", ExecutorAction.RecycleBin, bytes: 900);
        using var harness = new Harness(configured: false, cards: [small, large, mid]);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);

        Assert.Equal(["z-large", "m-mid", "a-small"], harness.ViewModel.FilteredItems.Select(i => i.CardId).ToArray());
        Assert.Equal("z-large", harness.ViewModel.SelectedItem?.CardId);
        Assert.False(harness.ViewModel.IsAllFilteredSelected);

        harness.ViewModel.FilteredItems[0].IsSelected = true;
        Assert.Null(harness.ViewModel.IsAllFilteredSelected);

        harness.ViewModel.IsAllFilteredSelected = true;
        Assert.True(harness.ViewModel.IsAllFilteredSelected);
        Assert.Equal(3, harness.ViewModel.SelectedCount);

        harness.ViewModel.ToggleSortModeCommand.Execute(null);
        Assert.Equal(["a-small", "m-mid", "z-large"], harness.ViewModel.FilteredItems.Select(i => i.CardId).ToArray());
        Assert.Equal("z-large", harness.ViewModel.SelectedItem?.CardId);

        harness.ViewModel.IsAllFilteredSelected = false;
        Assert.False(harness.ViewModel.IsAllFilteredSelected);
        Assert.Equal(0, harness.ViewModel.SelectedCount);
    }

    [Fact]
    public async Task Separate_modals_and_drive_session_caching_work_independently()
    {
        using var harness = new Harness(configured: false);

        harness.ViewModel.OpenAiConfigCommand.Execute(null);
        Assert.True(harness.ViewModel.IsAiConfigDialogOpen);
        Assert.False(harness.ViewModel.IsAppSettingsDialogOpen);

        harness.ViewModel.OpenAppSettingsCommand.Execute(null);
        Assert.True(harness.ViewModel.IsAppSettingsDialogOpen);
        Assert.False(harness.ViewModel.IsAiConfigDialogOpen);
        harness.ViewModel.CloseAppSettingsCommand.Execute(null);

        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);
        Assert.Single(harness.ViewModel.FilteredItems);

        harness.ViewModel.SelectDriveCommand.Execute("Y:\\");
        Assert.Equal("Y:\\", harness.ViewModel.SelectedDrive?.RootPath);
        Assert.Equal(1, harness.ScanCalls);
        Assert.Empty(harness.ViewModel.FilteredItems);

        harness.ViewModel.SelectDriveCommand.Execute("X:\\");
        Assert.Equal("X:\\", harness.ViewModel.SelectedDrive?.RootPath);
        Assert.Equal(1, harness.ScanCalls);
        Assert.Single(harness.ViewModel.FilteredItems);
    }

    [Fact]
    public async Task KeptItems_exceeding_display_cap_are_bounded_with_truncation_notice()
    {
        var manyProtected = Enumerable.Range(0, 350)
            .Select(i => new KeptTrustItem($"X:\\Protected\\Item_{i:D4}", $"Item {i}", 1024, "保护", "规则", DateTimeOffset.UtcNow))
            .ToArray();
        var agg = new SemanticAggregationResult("scan-1", new ZoneAccountingSummary(350 * 1024, 0, 0, 0, 350 * 1024),
            [], manyProtected, [], [], [], string.Empty, 0, 0);
        using var harness = new Harness(configured: false, aggregation: agg);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);

        Assert.Equal(350, harness.ViewModel.KeptCount);
        Assert.Empty(harness.ViewModel.FilteredKeptItems);
        harness.ViewModel.ShowSystemProtectedInKept = true;
        Assert.Equal(300, harness.ViewModel.FilteredKeptItems.Count);
        Assert.Contains("300", harness.ViewModel.KeptTruncatedNotice);
        Assert.False(harness.ViewModel.ShowKeptTruncatedNotice);

        harness.ViewModel.SetFilterCommand.Execute(CleanFilterTab.ProtectedKept);
        Assert.True(harness.ViewModel.ShowKeptTruncatedNotice);

        harness.ViewModel.SearchQuery = "Item_0349";
        Assert.Single(harness.ViewModel.FilteredKeptItems);
        Assert.Equal("手动保留 0 项 · 系统保护 350 项", harness.ViewModel.KeptTruncatedNotice);
        Assert.True(harness.ViewModel.ShowKeptTruncatedNotice);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void StartupRequiresAdminBeforeScanning(bool elevated)
    {
        using var harness = new Harness(configured: true, isElevated: elevated);
        var vm = harness.ViewModel;
        Assert.Equal(elevated, vm.IsElevated);
        Assert.Equal(!elevated, vm.IsElevationPromptOpen);
        Assert.Equal(elevated, vm.StartScanCommand.CanExecute(null));
        Assert.Equal(!elevated, vm.RestartAsAdminCommand.CanExecute(null));
        if (!elevated)
        {
            Assert.False(vm.StartAiAnalysisCommand.CanExecute(null));
            vm.StartScanCommand.Execute(null);
            vm.StartAiAnalysisCommand.Execute(null);
            Assert.Equal(0, harness.ScanCalls);
            Assert.True(vm.IsElevationPromptOpen);
        }
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void AdminRestartExitsOnlyOnSuccessAndExitAlwaysWorks(bool succeeds)
    {
        int restarts = 0, exits = 0;
        using var harness = new Harness(configured: false, isElevated: false,
            restartAsAdmin: () => { restarts++; return (succeeds, "cancelled"); },
            exitApplication: () => exits++);
        var vm = harness.ViewModel;
        vm.RestartAsAdminCommand.Execute(null);
        Assert.Equal(1, restarts);
        Assert.Equal(succeeds ? 1 : 0, exits);
        Assert.True(vm.IsElevationPromptOpen);
        Assert.False(vm.StartScanCommand.CanExecute(null));
        Assert.False(vm.StartAiAnalysisCommand.CanExecute(null));
        Assert.Null(vm.WarningBannerText);
        Assert.Equal(succeeds ? null : "cancelled", vm.ElevationErrorText);
        vm.ExitApplicationCommand.Execute(null);
        Assert.Equal(succeeds ? 2 : 1, exits);
    }

    [Theory]
    [InlineData(false, 0)]
    [InlineData(true, 0)]
    [InlineData(false, 2)]
    [InlineData(true, 2)]
    public async Task PostScanGuidanceDistinguishesOptionalAi(bool configured, int unknownCount)
    {
        var dossier = new FolderDossier(@"X:\Unknown", 100, 100, 1, 0, 0, 0, [], "", [], [], [], 0, 0, null);
        var unit = new SemanticUnit("unknown", default, default, "未知目录", dossier.PrimaryPath, [dossier.PrimaryPath],
            ["VOL-X"], 100, 100, 0, 0, default, null, [], dossier);
        var aggregation = Harness.MakeAggregation([Harness.MakeCard("safe", ExecutorAction.RecycleBin)]) with
        { AiUnits = Enumerable.Repeat(unit, unknownCount).ToArray() };
        using var harness = new Harness(configured, aggregation: aggregation);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);
        string expected = unknownCount == 0 ? "本地规则已完成 1 项识别，无额外待研判目录。"
            : configured ? "本地规则已完成 1 项识别；还有 2 项未知目录可点击「AI 深度分析」深度研判。"
            : "本地规则已完成 1 项识别；如需深入研判 2 项未知目录，请先配置 AI 模型。";
        Assert.Equal(expected, harness.ViewModel.AiProgressText);
        Assert.Equal(0, harness.Analyzer.Calls);
        Assert.DoesNotContain("$MFT", harness.ViewModel.PrivilegeDetailText);
    }

    [Fact]
    public async Task BatchProgressUsesPacksWhilePercentageUsesEntitiesAndResultsStream()
    {
        var release = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var card = Harness.MakeCard("streamed", ExecutorAction.RecycleBin, isOfflineRule: false);
        var analyzer = new FakeAnalyzer(async (_, _, _, writer, ct) =>
        {
            await writer!.WriteAsync(new(AgentUiEventKind.CardApprovedByReviewer, "session", "", card), ct);
            await writer.WriteAsync(new(AgentUiEventKind.PartitionProgress, "session", "",
                PartitionProgress: new(3, 12, 1, 4, 2)), ct);
            await release.Task.WaitAsync(ct);
            return Harness.EmptyAnalysis("scan-1") with { ApprovedCards = [card], CompletedPacks = 4 };
        });
        using var harness = new Harness(true, analyzer: analyzer);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);
        harness.ViewModel.StartAiAnalysisCommand.Execute(null);
        try
        {
            await harness.WaitForAsync(() => harness.ViewModel.ProgressPercent == 25);
            Assert.Equal("已完成 1/4 批 · 结果将实时补充", harness.ViewModel.ActiveProgressText);
            Assert.Equal(2, harness.ViewModel.AllCount);
            Assert.False(harness.ViewModel.IsProgressIndeterminate);
        }
        finally { release.TrySetResult(); }
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy);
        Assert.Equal("AI 复核完成：已完成 4 批，新增 1 项可处理结果。", harness.ViewModel.AiProgressText);
    }

    [Fact]
    public async Task EmptyManualKeptListExplainsSystemToggle()
    {
        var aggregation = Harness.MakeAggregation([]) with
        { ProtectedItems = [new(@"X:\Protected", "保护项", 100, "系统保护", "规则", DateTimeOffset.UtcNow)] };
        using var harness = new Harness(false, aggregation: aggregation);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);
        harness.ViewModel.SetFilterCommand.Execute("ProtectedKept");
        Assert.Equal("已保留 0", harness.ViewModel.KeptTabLabel);
        Assert.False(harness.ViewModel.HasItems);
        Assert.Contains("暂无手动保留", harness.ViewModel.EmptyListMessage);
        Assert.Contains("显示系统保护项", harness.ViewModel.EmptyListMessage);
        harness.ViewModel.ToggleSystemProtectedInKeptCommand.Execute(null);
        Assert.Single(harness.ViewModel.FilteredKeptItems);
        Assert.Equal("隐藏系统保护项 (1)", harness.ViewModel.SystemProtectedToggleText);
    }

    [Theory]
    [InlineData(false, false)]
    [InlineData(true, false)]
    [InlineData(false, true)]
    public async Task TreeCleanupUsesRealExecutorAndFrozenIdentityThenReconcilesTreeAndCards(bool permanent, bool directory)
    {
        string root = Directory.CreateTempSubdirectory("dsh-tree-").FullName;
        try
        {
            string cache = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            string path = Path.Combine(cache, "safe.tmp");
            File.WriteAllText(path, "fixture");
            var scan = Harness.MakeScan(root);
            var card = Harness.MakeCard("overlap", ExecutorAction.RecycleBin) with { TargetPaths = [cache] };
            var recycle = new MovingRecycleBin(Path.Combine(root, "recycled"));
            using var harness = new Harness(false, cards: [card], scanOverride: (_, _, _) => Task.FromResult(scan),
                executorFactory: store => new V4CleanupExecutor(store, recycleBinService: recycle));
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.AllCount == 1);
            if (!directory) vm.DirectoryBrowser.NavigateToPath(cache);
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children);
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.True(vm.CanRecycleDirectoryNode);
            Assert.Equal(0, vm.SelectedCount);
            vm.BypassRecycleBinPermanentDelete = true;
            await ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
            Assert.True(vm.IsConfirmDialogOpen);
            Assert.False(vm.BypassRecycleBinPermanentDelete);
            Assert.Equal("移入回收站", vm.ConfirmCleanupButtonText);
            Assert.Equal(directory ? cache : path, Assert.Single(vm.PendingConfirmSummary!.PreviewItems!).PrimaryPath);
            Assert.True(vm.ConfirmCleanupCommand.CanExecute(null));
            vm.BypassRecycleBinPermanentDelete = permanent;
            vm.ConfirmCleanupCommand.Execute(null);
            await harness.WaitForAsync(() => !vm.IsBusy && vm.LastCleanupBanner is not null);
            Assert.False(File.Exists(path));
            if (directory)
            {
                Assert.False(Directory.Exists(cache));
                Assert.Equal("fixture", File.ReadAllText(Path.Combine(root, "recycled", "safe.tmp")));
            }
            Assert.Equal(1, vm.LastCleanupBanner!.SucceededCount);
            Assert.Equal(permanent ? 0 : 1, recycle.Calls);
            Assert.Equal(permanent ? 0 : 1, vm.LastCleanupBanner.RecycledCount);
            Assert.Empty(vm.FilteredItems);
            Assert.Empty(vm.DirectoryBrowser.Children);
            Assert.Null(vm.DirectoryBrowser.SelectedNode);
            vm.DirectoryBrowser.NavigateUpCommand.Execute(null);
            Assert.Null(vm.DirectoryBrowser.SelectedNode);
            vm.DirectoryBrowser.NavigateToPath(cache);
            Assert.Empty(vm.DirectoryBrowser.Children);
            vm.SelectDriveCommand.Execute("Y:\\");
            vm.SelectDriveCommand.Execute("X:\\");
            vm.DirectoryBrowser.NavigateToPath(cache);
            Assert.Empty(vm.DirectoryBrowser.Children);
        }
        finally { Directory.Delete(root, true); }
    }

    [Theory]
    [InlineData("replaced")]
    [InlineData("missing")]
    [InlineData("protected")]
    [InlineData("kept")]
    public async Task TreeCleanupRevalidatesBeforeExecutionAndRetainsRejectedNode(string change)
    {
        string root = Directory.CreateTempSubdirectory("dsh-tree-guard-").FullName;
        try
        {
            string cache = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            string path = Path.Combine(cache, "safe.tmp");
            File.WriteAllText(path, "original");
            var scan = Harness.MakeScan(root);
            var fence = new MutableFence();
            var recycle = new MovingRecycleBin(Path.Combine(root, "recycled"));
            using var harness = new Harness(false, scanOverride: (_, _, _) => Task.FromResult(scan), pathFence: fence,
                executorFactory: store => new V4CleanupExecutor(store, fence, recycleBinService: recycle));
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.AllCount == 1);
            vm.DirectoryBrowser.NavigateToPath(cache);
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children);
            await vm.WaitForDirectoryProtectionCheckAsync();
            await ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
            Assert.True(vm.IsConfirmDialogOpen);
            if (change == "replaced")
            {
                File.Move(path, path + ".old");
                File.WriteAllText(path, "replacement");
            }
            else if (change == "missing") File.Delete(path);
            else if (change == "protected") fence.Block = true;
            else harness.SeedKeep(path, "keep");
            vm.ConfirmCleanupCommand.Execute(null);
            await harness.WaitForAsync(() => !vm.IsBusy && vm.LastCleanupBanner is not null);
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.Equal(0, recycle.Calls);
            Assert.Equal(1, vm.LastCleanupBanner!.LockedOrSkippedCount);
            Assert.Single(vm.DirectoryBrowser.Children);
            Assert.Empty(vm.DirectoryBrowser.DeletedPaths);
            await ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
            if (change != "replaced") Assert.False(vm.IsConfirmDialogOpen);
            if (change == "replaced") Assert.Equal("replacement", File.ReadAllText(path));
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public async Task TreeRequestRejectsProtectedFileAddedAfterScan()
    {
        string root = Directory.CreateTempSubdirectory("dsh-tree-live-request-").FullName;
        try
        {
            string directory = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            File.WriteAllText(Path.Combine(directory, "safe.tmp"), "safe");
            var scan = Harness.MakeScan(root);
            var aggregation = new SemanticDiskAggregator(RulePackEvaluator.Default).Aggregate("scan-1", [scan.Arena], []);
            using var harness = new Harness(false, aggregation: aggregation, scanOverride: (_, _, _) => Task.FromResult(scan));
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.DirectoryBrowser.HasArena);
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children);
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.True(vm.CanRecycleDirectoryNode);
            string model = Path.Combine(directory, "model.gguf");
            File.WriteAllText(model, "protected model");
            Assert.Null(InMemoryVolumeScanService.ResolveNodeByPath(scan.Arena, model));

            await ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();

            Assert.False(vm.IsConfirmDialogOpen);
            Assert.False(vm.CanRecycleDirectoryNode);
            Assert.Contains("实时安全规则保护", vm.DirectoryNodeRecycleHint);
            Assert.Contains("model.gguf", vm.WarningBannerText);
            Assert.Equal(0, harness.Executor.Calls);
            Assert.True(Directory.Exists(directory));
            Assert.Equal("protected model", File.ReadAllText(model));
        }
        finally { Directory.Delete(root, true); }
    }

    [Theory]
    [InlineData(false, false)]
    [InlineData(true, false)]
    [InlineData(false, true)]
    [InlineData(true, true)]
    public async Task OrdinaryTritonCardRechecksLiveProtectionAfterConfirmation(bool permanent, bool addModel)
    {
        string root = Directory.CreateTempSubdirectory("dsh-card-live-confirm-").FullName;
        try
        {
            string cache = Directory.CreateDirectory(Path.Combine(root, ".triton", "cache")).FullName;
            string safe = Path.Combine(cache, "safe.tmp"), model = Path.Combine(cache, "model.gguf");
            File.WriteAllText(safe, new string('s', 4096));
            var scan = await new InMemoryVolumeScanService().ScanVolumeWithArenaAsync(root);
            var aggregation = new SemanticDiskAggregator(RulePackEvaluator.Default).Aggregate(scan.Snapshot.ScanId, [scan.Arena], []);
            var card = Assert.Single(aggregation.OfflineT1Cards);
            Assert.Equal("ai.triton-kernel-cache", card.SourceRuleId);
            Assert.Equal(RiskTier.T1SafeRegenerable, card.Tier);
            Assert.Equal(cache, Assert.Single(card.TargetPaths), ignoreCase: true);
            var recycle = new MovingRecycleBin(Path.Combine(root, "recycled"));
            using var harness = new Harness(false, aggregation: aggregation, scanOverride: (_, _, _) => Task.FromResult(scan),
                executorFactory: store => new V4CleanupExecutor(store, new ExecutionPathFence(), recycleBinService: recycle));
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.AllCount == 1);
            Assert.Single(vm.FilteredItems).IsSelected = true;
            vm.RequestCleanupCommand.Execute(null);
            Assert.True(vm.IsConfirmDialogOpen);
            if (addModel) File.WriteAllText(model, "protected model");
            Assert.Null(InMemoryVolumeScanService.ResolveNodeByPath(scan.Arena, model));
            vm.BypassRecycleBinPermanentDelete = permanent;

            vm.ConfirmCleanupCommand.Execute(null);
            await harness.WaitForAsync(() => !vm.IsBusy && vm.LastCleanupBanner is not null);

            Assert.Equal(addModel ? 0 : 1, vm.LastCleanupBanner!.SucceededCount);
            Assert.Equal(addModel ? 1 : 0, vm.LastCleanupBanner.LockedOrSkippedCount);
            using var connection = harness.Catalog.OpenConnection();
            using var query = connection.CreateCommand();
            query.CommandText = "SELECT disposition FROM audit_log WHERE canonical_path = $path AND disposition <> 'MutationIntent'";
            query.Parameters.AddWithValue("$path", cache);
            Assert.Equal(addModel ? nameof(CleanupDisposition.SkippedProtected) : nameof(CleanupDisposition.Executed), query.ExecuteScalar());
            Assert.Equal(!addModel && !permanent ? 1 : 0, recycle.Calls);
            Assert.Equal(addModel, Directory.Exists(cache));
            if (addModel)
            {
                Assert.Equal("protected model", File.ReadAllText(model));
                Assert.Equal(new string('s', 4096), File.ReadAllText(safe));
            }
        }
        finally { Directory.Delete(root, true); }
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task TreeConfirmRejectsProtectedFileAddedAfterModalThroughRealExecutor(bool permanent)
    {
        string root = Directory.CreateTempSubdirectory("dsh-tree-live-confirm-").FullName;
        try
        {
            string directory = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            string safe = Path.Combine(directory, "safe.tmp");
            File.WriteAllText(safe, "safe");
            var scan = Harness.MakeScan(root);
            var aggregation = new SemanticDiskAggregator(RulePackEvaluator.Default).Aggregate("scan-1", [scan.Arena], []);
            var recycle = new MovingRecycleBin(Path.Combine(root, "recycled"));
            using var harness = new Harness(false, aggregation: aggregation, scanOverride: (_, _, _) => Task.FromResult(scan),
                executorFactory: store => new V4CleanupExecutor(store, new ExecutionPathFence(), recycleBinService: recycle));
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.DirectoryBrowser.HasArena);
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children);
            await vm.WaitForDirectoryProtectionCheckAsync();
            await ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
            Assert.True(vm.IsConfirmDialogOpen);
            string model = Path.Combine(directory, "model.gguf");
            File.WriteAllText(model, "protected model");
            Assert.Null(InMemoryVolumeScanService.ResolveNodeByPath(scan.Arena, model));
            vm.BypassRecycleBinPermanentDelete = permanent;

            vm.ConfirmCleanupCommand.Execute(null);
            await harness.WaitForAsync(() => !vm.IsBusy && vm.LastCleanupBanner is not null);

            Assert.Equal(0, vm.LastCleanupBanner!.SucceededCount);
            Assert.Equal(1, vm.LastCleanupBanner.LockedOrSkippedCount);
            using var connection = harness.Catalog.OpenConnection();
            using var query = connection.CreateCommand();
            query.CommandText = "SELECT disposition FROM audit_log WHERE canonical_path = $path";
            query.Parameters.AddWithValue("$path", directory);
            Assert.Equal(nameof(CleanupDisposition.SkippedProtected), query.ExecuteScalar());
            Assert.Equal(0, recycle.Calls);
            Assert.Empty(vm.DirectoryBrowser.DeletedPaths);
            Assert.True(Directory.Exists(directory));
            Assert.Equal("safe", File.ReadAllText(safe));
            Assert.Equal("protected model", File.ReadAllText(model));
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public async Task DirectoryTreeBlocksModelRuleAndItsContainingDirectory()
    {
        string root = Directory.CreateTempSubdirectory("dsh-tree-rules-").FullName;
        try
        {
            string parent = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            string model = Path.Combine(parent, "model.gguf");
            File.WriteAllText(model, "model fixture");
            var scan = Harness.MakeScan(root, "model.gguf");
            var packs = new RulePackLoader().LoadFromDirectory(RulePackLoader.ResolveDefaultRulesDirectory()!);
            var evaluator = new RulePackEvaluator(packs.Packs);
            Assert.Equal(RiskTier.T3ProtectedAsset, evaluator.Evaluate(model)!.EffectiveRiskTier);
            var aggregation = new SemanticDiskAggregator(evaluator).Aggregate("scan-1", [scan.Arena], []);
            Assert.Contains(aggregation.ProtectedItems, item => item.CanonicalPath == model);
            using var harness = new Harness(false, aggregation: aggregation, scanOverride: (_, _, _) => Task.FromResult(scan));
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.KeptCount > 0);
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children);
            await vm.WaitForDirectoryProtectionCheckAsync();
            AssertTreeProtected(vm);
            vm.DirectoryBrowser.NavigateToPath(parent);
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children);
            await vm.WaitForDirectoryProtectionCheckAsync();
            AssertTreeProtected(vm);
            Assert.Equal("model fixture", File.ReadAllText(model));
        }
        finally { Directory.Delete(root, true); }
    }

    [Theory]
    [InlineData(KeepPathScope.EntityOnly, false)]
    [InlineData(KeepPathScope.EntityOnly, true)]
    [InlineData(KeepPathScope.Subtree, false)]
    [InlineData(KeepPathScope.Subtree, true)]
    public async Task DirectoryTreeHonorsAggregationAndAiKeepScopes(KeepPathScope scope, bool fromAi)
    {
        string root = Directory.CreateTempSubdirectory("dsh-tree-scope-").FullName;
        try
        {
            string parent = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            File.WriteAllText(Path.Combine(parent, "safe.tmp"), "child");
            string sibling = Path.Combine(root, "sibling.tmp");
            File.WriteAllText(sibling, "sibling");
            var scan = Harness.MakeScan(root);
            AddIndexedFile(scan.Arena, scan.Arena.RootNodeIdx, "sibling.tmp", 99);
            var kept = new KeptTrustItem(parent, "受保护容器", 100, "范围保护", "规则", DateTimeOffset.UtcNow, scope);
            var aggregation = Harness.MakeAggregation([]) with { ProtectedItems = fromAi ? [] : [kept] };
            var analyzer = new FakeAnalyzer((_, _, _, _, _) => Task.FromResult(Harness.EmptyAnalysis("scan-1") with { KeptItems = [kept] }));
            using var harness = new Harness(true, aggregation: aggregation, analyzer: analyzer,
                scanOverride: (_, _, _) => Task.FromResult(scan));
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.DirectoryBrowser.HasArena);
            var selected = Assert.Single(vm.DirectoryBrowser.Children, n => n.CanonicalPath == parent);
            vm.DirectoryBrowser.SelectedNode = selected;
            await vm.WaitForDirectoryProtectionCheckAsync();
            if (fromAi)
            {
                await vm.WaitForDirectoryProtectionCheckAsync();
                Assert.True(vm.CanRecycleDirectoryNode);
                vm.StartAiAnalysisCommand.Execute(null);
                await harness.WaitForAsync(() => !vm.IsBusy && harness.Analyzer.Calls == 1);
                await vm.WaitForDirectoryProtectionCheckAsync();
                Assert.Same(selected, vm.DirectoryBrowser.SelectedNode);
            }
            AssertTreeProtected(vm);
            vm.DirectoryBrowser.SelectedNode = new(0, "parent", root, true, 100, "100 B", "目录", 1);
            await vm.WaitForDirectoryProtectionCheckAsync();
            AssertTreeProtected(vm);
            vm.DirectoryBrowser.NavigateToPath(parent);
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children);
            await vm.WaitForDirectoryProtectionCheckAsync();
            if (scope == KeepPathScope.Subtree) AssertTreeProtected(vm);
            else Assert.True(vm.CanRecycleDirectoryNode);
            vm.DirectoryBrowser.SelectedNode = new(99, "sibling.tmp", sibling, false, 7, "7 B", "文件", 0);
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.True(vm.CanRecycleDirectoryNode);
            await ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
            Assert.Equal(sibling, Assert.Single(vm.PendingConfirmSummary!.PreviewItems!).PrimaryPath);
            vm.CancelConfirmCommand.Execute(null);
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public async Task TreeProtectionIsRecheckedImmediatelyBeforeCreatingOrder()
    {
        string root = Directory.CreateTempSubdirectory("dsh-tree-order-race-").FullName;
        try
        {
            string cache = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            File.WriteAllText(Path.Combine(cache, "safe.tmp"), "fixture");
            var protectedItems = new List<KeptTrustItem>();
            var aggregation = Harness.MakeAggregation([]) with { ProtectedItems = protectedItems };
            var scan = Harness.MakeScan(root);
            var fence = new MutableFence();
            using var harness = new Harness(false, aggregation: aggregation, pathFence: fence,
                scanOverride: (_, _, _) => Task.FromResult(scan));
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.DirectoryBrowser.HasArena);
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children);
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.True(vm.CanRecycleDirectoryNode);
            int calls = 0;
            fence.OnEvaluate = () =>
            {
                if (++calls == 2) protectedItems.Add(new(cache, "cache", 100, "新保护", "规则", DateTimeOffset.UtcNow));
            };
            await ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
            AssertTreeProtected(vm);
            Assert.Null(vm.PendingConfirmSummary);
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public async Task RememberAndUndoKeepRefreshStillSelectedTreeNode()
    {
        string root = Directory.CreateTempSubdirectory("dsh-tree-keep-refresh-").FullName;
        try
        {
            string cache = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            string path = Path.Combine(cache, "safe.tmp");
            File.WriteAllText(path, "fixture");
            var scan = Harness.MakeScan(root);
            var card = Harness.MakeCard("keep", ExecutorAction.RecycleBin) with { TargetPaths = [path] };
            using var harness = new Harness(false, cards: [card], scanOverride: (_, _, _) => Task.FromResult(scan),
                executorFactory: store => new V4CleanupExecutor(store));
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.AllCount == 1);
            vm.DirectoryBrowser.NavigateToPath(cache);
            var node = Assert.Single(vm.DirectoryBrowser.Children);
            vm.DirectoryBrowser.SelectedNode = node;
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.True(vm.CanRecycleDirectoryNode);
            vm.FilteredItems[0].IsSelected = true;
            vm.RememberKeepSelectedCommand.Execute(null);
            await harness.WaitForAsync(() => !vm.IsBusy && vm.KeptManualCount == 1);
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.Same(node, vm.DirectoryBrowser.SelectedNode);
            Assert.False(vm.RequestRecycleDirectoryNodeCommand.CanExecute(null));
            Assert.Contains("手动保留", vm.DirectoryNodeRecycleHint);
            int notifications = 0;
            vm.RequestRecycleDirectoryNodeCommand.CanExecuteChanged += (_, _) => notifications++;
            vm.UndoKeepCommand.Execute(Assert.Single(vm.FilteredKeptItems));
            await harness.WaitForAsync(() => vm.KeptManualCount == 0);
            Assert.Same(node, vm.DirectoryBrowser.SelectedNode);
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.True(vm.CanRecycleDirectoryNode);
            Assert.True(vm.RequestRecycleDirectoryNodeCommand.CanExecute(null));
            Assert.True(notifications > 0);
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public async Task TreeConfirmationIsIsolatedFromCheckedCardsAndCancelClearsSnapshot()
    {
        string root = Directory.CreateTempSubdirectory("dsh-tree-confirm-").FullName;
        try
        {
            string cache = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            string target = Path.Combine(cache, "safe.tmp");
            string unrelated = Path.Combine(root, "checked.tmp");
            File.WriteAllText(target, "tree");
            File.WriteAllText(unrelated, "checked");
            var scan = Harness.MakeScan(root);
            var card = Harness.MakeCard("checked", ExecutorAction.RecycleBin) with
            { TargetPaths = [unrelated], ActionOptionsJson = ReviewTargetIdentity.CaptureOptions([unrelated]) };
            var recycle = new MovingRecycleBin(Path.Combine(root, "recycled"));
            using var harness = new Harness(false, cards: [card], scanOverride: (_, _, _) => Task.FromResult(scan),
                executorFactory: store => new V4CleanupExecutor(store, recycleBinService: recycle));
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.AllCount == 1);
            var checkedCard = Assert.Single(vm.FilteredItems);
            checkedCard.IsSelected = true;
            vm.DirectoryBrowser.NavigateToPath(cache);
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children);
            await vm.WaitForDirectoryProtectionCheckAsync();
            await ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
            Assert.Equal(target, Assert.Single(vm.PendingConfirmSummary!.PreviewItems!).PrimaryPath);
            vm.CancelConfirmCommand.Execute(null);
            Assert.False(vm.IsConfirmDialogOpen);
            Assert.Null(vm.PendingConfirmSummary);
            Assert.False(vm.ConfirmCleanupCommand.CanExecute(null));
            foreach (string field in new[] { "_pendingConfirmOrders", "_pendingConfirmCardIds", "_pendingConfirmScanId" })
                Assert.Null(typeof(MainWorkbenchViewModel).GetField(field,
                    System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.NonPublic)!.GetValue(vm));
            vm.ConfirmCleanupCommand.Execute(null);
            Assert.Equal(0, recycle.Calls);
            Assert.True(File.Exists(target));
            await ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
            vm.ConfirmCleanupCommand.Execute(null);
            await harness.WaitForAsync(() => !vm.IsBusy && vm.LastCleanupBanner is not null);
            Assert.Equal(1, recycle.Calls);
            Assert.False(File.Exists(target));
            Assert.Equal("checked", File.ReadAllText(unrelated));
            Assert.Same(checkedCard, Assert.Single(vm.FilteredItems));
            Assert.True(checkedCard.IsSelected);
            Assert.Equal(1, vm.SelectedCount);
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public void DeletedChildrenDoNotConsumeDirectoryDisplayLimit()
    {
        var arena = new ScanArena("VOL-X", "X:", "X:\\");
        int root = arena.AddRootNode();
        for (int i = 0; i < 201; i++)
        {
            int slot = arena.GetOrAddFileSlot((ulong)(i + 1), 0, true, false, 201 - i, 201 - i,
                0, 0, 0, 0, 0, 1, true, false, false, false);
            arena.AddTreeLink(root, slot, $"file-{i:D3}.tmp");
        }
        arena.ComputeRollups();
        var browser = new DirectoryBrowserViewModel();
        browser.LoadArena(arena);
        Assert.Equal(200, browser.Children.Count);
        string last = InMemoryVolumeScanService.GetChildren(arena, root).Last().CanonicalPath;
        browser.RemoveDeletedPaths(browser.Children.Select(n => n.CanonicalPath).ToArray());
        Assert.Equal(last, Assert.Single(browser.Children).CanonicalPath);
        Assert.Equal(string.Empty, browser.EmptyMessage);
        browser.NavigateToPath(arena.RootCanonicalPath);
        Assert.Equal(last, Assert.Single(browser.Children).CanonicalPath);
    }

    private static int AddIndexedFile(ScanArena arena, int parent, string name, ulong id, long bytes = 100)
    {
        int slot = arena.GetOrAddFileSlot(id, 0, true, false, bytes, bytes, 0, 0, 0, 0, 0, 1, true, false, false, false);
        int node = arena.AddTreeLink(parent, slot, name);
        arena.ComputeRollups();
        return node;
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task UnaggregatedRescanNeverPublishesOrAuthorizesItsArena(bool cancel)
    {
        string root = Directory.CreateTempSubdirectory("dsh-rescan-auth-").FullName;
        var release = new TaskCompletionSource<SemanticAggregationResult>(TaskCreationOptions.RunContinuationsAsynchronously);
        var entered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        try
        {
            string cache = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            File.WriteAllText(Path.Combine(cache, "safe.tmp"), "fixture");
            var first = Harness.MakeScan(root);
            var second = Harness.MakeScan(root, "model.gguf");
            int scans = 0, aggregations = 0;
            using var harness = new Harness(false, scanOverride: (_, _, _) => Task.FromResult(++scans == 1 ? first : second),
                aggregateOverride: (_, _) =>
                {
                    if (++aggregations == 1) return Task.FromResult(Harness.MakeAggregation([]));
                    entered.TrySetResult();
                    return release.Task;
                });
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && aggregations == 1);
            Assert.True(vm.DirectoryBrowser.IsShowingArena(first.Arena));
            string model = Path.Combine(cache, "model.gguf");
            File.WriteAllText(model, "protected model");
            harness.ExecuteScan();
            await entered.Task.WaitAsync(TimeSpan.FromSeconds(5));
            Assert.False(vm.DirectoryBrowser.HasArena);
            Assert.False(vm.DirectoryBrowser.IsShowingArena(second.Arena));
            var record = InMemoryVolumeScanService.ResolveNodeByPath(second.Arena, model)!;
            vm.DirectoryBrowser.SelectedNode = new((int)record.NodeId, "model.gguf", model, false, 100, "100 B", "文件", 0);
            await vm.WaitForDirectoryProtectionCheckAsync();
            if (cancel)
            {
                vm.CancelScanCommand.Execute(null);
                release.TrySetResult(Harness.MakeAggregation([]));
            }
            else release.TrySetException(new IOException("aggregation failed"));
            await harness.WaitForAsync(() => !vm.IsBusy);
            Assert.False(vm.DirectoryBrowser.HasArena);
            Assert.False(vm.CanRecycleDirectoryNode);
            Assert.Equal("当前扫描未完成，请完成扫描后再清理。", vm.DirectoryNodeRecycleHint);
            await ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
            Assert.False(vm.IsConfirmDialogOpen);
            Assert.Equal(0, harness.Executor.Calls);
            Assert.Equal("protected model", File.ReadAllText(model));
        }
        finally { release.TrySetCanceled(); Directory.Delete(root, true); }
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task UndoScannedManualKeepUsesIndependentRulesWithoutRequiringRescan(bool model)
    {
        string root = Directory.CreateTempSubdirectory("dsh-unkeep-auth-").FullName;
        try
        {
            string cache = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            string name = model ? "model.gguf" : "safe.tmp";
            string path = Path.Combine(cache, name);
            File.WriteAllText(path, "fixture");
            var scan = Harness.MakeScan(root, name);
            var aggregator = new SemanticDiskAggregator(RulePackEvaluator.Default);
            using var harness = new Harness(false, scanOverride: (_, _, _) => Task.FromResult(scan),
                aggregateOverride: (arena, keeps) => Task.FromResult(aggregator.Aggregate("scan-1", [arena], [], persistentKeepPaths: keeps)));
            harness.SeedKeep(cache, "manual");
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.KeptManualCount == 1);
            var node = Assert.Single(vm.DirectoryBrowser.Children);
            vm.DirectoryBrowser.SelectedNode = node;
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.False(vm.CanRecycleDirectoryNode);
            vm.UndoKeepCommand.Execute(Assert.Single(vm.FilteredKeptItems));
            await harness.WaitForAsync(() => vm.KeptManualCount == 0);
            Assert.Same(node, vm.DirectoryBrowser.SelectedNode);
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.Equal(!model, vm.CanRecycleDirectoryNode);
            Assert.Equal(!model, vm.RequestRecycleDirectoryNodeCommand.CanExecute(null));
            if (model) Assert.Contains("安全规则", vm.DirectoryNodeRecycleHint);
            Assert.Equal("fixture", File.ReadAllText(path));
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public async Task UndoScannedManualKeepRetainsResolvedOllamaRuleForParentAndChildren()
    {
        string root = Directory.CreateTempSubdirectory("dsh-dynamic-auth-").FullName;
        try
        {
            string models = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            const string blobName = "sha256-0123456789abcdef";
            string blob = Path.Combine(models, blobName), sibling = Path.Combine(root, "unrelated.tmp");
            File.WriteAllText(blob, "model blob");
            File.WriteAllText(sibling, "unrelated");
            var scan = Harness.MakeScan(root, blobName);
            AddIndexedFile(scan.Arena, scan.Arena.RootNodeIdx, "unrelated.tmp", 99);
            var packs = new RulePackLoader().LoadFromDirectory(RulePackLoader.ResolveDefaultRulesDirectory()!);
            Assert.True(packs.IsValid);
            var rules = new RulePackEvaluator(packs.Packs, [new("OLLAMA_MODELS", "env", models, "ollama", "fixture")]);
            var match = rules.Evaluate(models, allowDiskMarkerProbe: false);
            Assert.Equal("ai.ollama-models", match!.Rule.Id);
            Assert.Equal(RiskTier.T3ProtectedAsset, match.EffectiveRiskTier);
            Assert.False(SemanticDiskAggregator.HasIndependentTreeProtection(scan.Arena, models, []));
            var aggregator = new SemanticDiskAggregator(rules);
            using var harness = new Harness(false, scanOverride: (_, _, _) => Task.FromResult(scan),
                aggregateOverride: (arena, keeps) =>
                {
                    var aggregation = aggregator.Aggregate("scan-1", [arena], [], persistentKeepPaths: keeps);
                    Assert.Same(rules, aggregation.EffectiveRules);
                    Assert.Equal("用户保留记录", Assert.Single(aggregation.ProtectedItems, p => p.CanonicalPath == models).SourceJudge);
                    return Task.FromResult(aggregation);
                });
            harness.SeedKeep(models, "manual");
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.KeptManualCount == 1);
            vm.UndoKeepCommand.Execute(Assert.Single(vm.FilteredKeptItems));
            await harness.WaitForAsync(() => vm.KeptManualCount == 0);
            Assert.Empty(PersistentKeepPolicy.ReadPaths(harness.Catalog));
            foreach (string path in new[] { root, models, blob })
            {
                var record = InMemoryVolumeScanService.ResolveNodeByPath(scan.Arena, path)!;
                vm.DirectoryBrowser.SelectedNode = new((int)record.NodeId, Path.GetFileName(path), path,
                    path != blob, 100, "100 B", "", 0);
                await vm.WaitForDirectoryProtectionCheckAsync();
                AssertTreeProtected(vm);
            }
            vm.DirectoryBrowser.NavigateToPath(root);
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children, n => n.CanonicalPath == sibling);
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.True(vm.CanRecycleDirectoryNode);
            Assert.Equal(0, harness.Executor.Calls);
            Assert.Equal("model blob", File.ReadAllText(blob));
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public async Task AggregatedOverflowKeepProtectsUnsampledDirectoryInTree()
    {
        string fixtureRoot = Directory.CreateTempSubdirectory("dsh-overflow-auth-").FullName;
        string root = Directory.CreateDirectory(Path.Combine(fixtureRoot, "AppData", "Local")).FullName;
        try
        {
            string unrelated = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            File.WriteAllText(Path.Combine(unrelated, "safe.tmp"), "fixture");
            File.WriteAllText(Path.Combine(unrelated, "large.bin"), "fixture");
            var scan = Harness.MakeScan(root);
            int cache = (int)InMemoryVolumeScanService.ResolveNodeByPath(scan.Arena, unrelated)!.NodeId;
            AddIndexedFile(scan.Arena, cache, "large.bin", 99, 100 * 1024 * 1024);
            for (int i = 1; i <= 82; i++)
            {
                string name = $"item-{i:D2}";
                string directory = Directory.CreateDirectory(Path.Combine(root, name)).FullName;
                File.WriteAllText(Path.Combine(directory, "payload.bin"), "fixture");
                int slot = scan.Arena.GetOrAddFileSlot((ulong)(100 + i), 0, true, true, 0, 0, 0, 0, 0, 0x10, 0, 1, true, false, false, false);
                int node = scan.Arena.AddTreeLink(scan.Arena.RootNodeIdx, slot, name);
                AddIndexedFile(scan.Arena, node, "payload.bin", (ulong)(200 + i), 6 * 1024 * 1024);
            }
            var rulesWithoutTemp = new RulePackEvaluator(
                new RulePackLoader().LoadFromDirectory(RulePackLoader.ResolveDefaultRulesDirectory()!).Packs
                    .Select(pack => pack with
                    {
                        Rules = pack.Rules.Where(r => !r.Id.Equals("system.windows-temp-and-crashdumps", StringComparison.OrdinalIgnoreCase)).ToArray(),
                    }).ToArray());
            var aggregator = new SemanticDiskAggregator(rulesWithoutTemp);
            SemanticAggregationResult? captured = null;
            FastAiAnalysisResult? analysis = null;
            var wire = new System.Text.Json.JsonSerializerOptions { PropertyNamingPolicy = System.Text.Json.JsonNamingPolicy.CamelCase,
                Converters = { new System.Text.Json.Serialization.JsonStringEnumConverter() } };
            var model = new FakeLlm(request =>
            {
                var direct = Assert.Single(captured!.AiUnits, u => !u.IsOverflowSummary);
                var proposal = new BatchedAiVerdictProposal(direct.UnitId, "review", "独立目录", "可以回收。", "可以恢复。", null,
                    ExecutorAction.RecycleBin, direct.MemberPaths, ["独立测试目录。"]);
                bool explore = request.CanonicalToolsBlock0.Count > 0;
                var ids = request.AppendOnlyHistoryBlock2[0].Parts[0].Text!.Split('\n')
                    .Where(l => l.StartsWith("unitId: ", StringComparison.Ordinal)).Select(l => l[8..].TrimEnd()).ToHashSet();
                string json = explore
                    ? System.Text.Json.JsonSerializer.Serialize(new { verdicts = ids.Contains(direct.UnitId) ? new[] { proposal } : [],
                        keptUnitIds = captured.AiUnits.Where(u => u.IsOverflowSummary && ids.Contains(u.UnitId)).Select(u => u.UnitId).ToArray() }, wire)
                    : System.Text.Json.JsonSerializer.Serialize(new { verdicts = new[] { new BatchedUnitReviewVerdict(direct.UnitId, true,
                        RiskTier.T2ReviewConfirm, ExecutorAction.RecycleBin, direct.MemberPaths, "已核实。") } }, wire);
                return new(new("assistant", [explore
                    ? new(UnifiedPartKind.ToolCall, ToolCallId: "keep-overflow", ToolName: "commit_verdicts_batch", ArgumentsJson: json)
                    : new(UnifiedPartKind.Text, Text: json)]), UnifiedTokenUsage.Zero, "stop", LlmWireProtocol.OpenAiCompletions);
            });
            var realAnalyzer = new FastDiskAiAnalyzer(model);
            var analyzer = new FakeAnalyzer(async (config, aggregation, arenas, events, ct) =>
                analysis = await realAnalyzer.AnalyzeAsync(config, aggregation, arenas, events, ct));
            using var harness = new Harness(true, analyzer: analyzer, scanOverride: (_, _, _) => Task.FromResult(scan),
                aggregateOverride: (arena, keeps) => Task.FromResult(captured = aggregator.Aggregate("scan-1", [arena], [],
                    persistentKeepPaths: keeps, policy: new(SoftMaxUnits: 1, HardCeilingUnits: 2))));
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.DirectoryBrowser.HasArena);
            var overflow = Assert.Single(captured!.AiUnits, u => u.IsOverflowSummary);
            string omitted = Path.Combine(root, "item-80");
            Assert.Equal(82, overflow.CompleteMemberPaths!.Count);
            Assert.Equal(64, overflow.MemberPaths.Count);
            Assert.Equal(overflow.CompleteMemberPaths.Order(StringComparer.OrdinalIgnoreCase), overflow.CompleteMemberPaths);
            Assert.DoesNotContain(omitted, overflow.MemberPaths);
            Assert.Contains(omitted, overflow.CompleteMemberPaths);
            Assert.Contains(captured.AiUnits, u => !u.IsOverflowSummary && u.MemberPaths.Contains(unrelated));
            vm.StartAiAnalysisCommand.Execute(null);
            await harness.WaitForAsync(() => !vm.IsBusy && analysis is not null);
            Assert.Contains(omitted, analysis!.ProtectedSubtreePaths!);
            Assert.Single(analysis.ApprovedCards);
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children, n => n.CanonicalPath == omitted);
            await vm.WaitForDirectoryProtectionCheckAsync();
            AssertTreeProtected(vm);
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children, n => n.CanonicalPath == unrelated);
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.True(vm.CanRecycleDirectoryNode);
            Assert.True(vm.RequestRecycleDirectoryNodeCommand.CanExecute(null));
            Assert.Equal(0, harness.Executor.Calls);
        }
        finally { Directory.Delete(fixtureRoot, true); }
    }

    [Fact]
    public async Task AiSummaryMemberProtectionSurvivesDriveSwitchWithoutBlockingSibling()
    {
        string root = Directory.CreateTempSubdirectory("dsh-ai-member-auth-").FullName;
        try
        {
            string cache = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            string small = Path.Combine(cache, "safe.tmp"), other = Path.Combine(cache, "other.tmp"), sibling = Path.Combine(cache, "unrelated_cache.tmp");
            foreach (string path in new[] { small, other, sibling }) File.WriteAllText(path, "fixture");
            var scan = Harness.MakeScan(root);
            int parent = (int)InMemoryVolumeScanService.ResolveNodeByPath(scan.Arena, cache)!.NodeId;
            AddIndexedFile(scan.Arena, parent, "other.tmp", 99);
            AddIndexedFile(scan.Arena, parent, "unrelated_cache.tmp", 100);
            var analyzer = new FakeAnalyzer((_, _, _, _, _) => Task.FromResult(Harness.EmptyAnalysis("scan-1") with
            {
                KeptItems = [new(cache, "小文件汇总", 200, "AI 保留", "AI 复核", DateTimeOffset.UtcNow, KeepPathScope.EntityOnly)],
                ProtectedSubtreePaths = [small, other], ProtectedEntityPaths = [cache],
            }));
            using var harness = new Harness(true, analyzer: analyzer, scanOverride: (_, _, _) => Task.FromResult(scan));
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.DirectoryBrowser.HasArena);
            vm.StartAiAnalysisCommand.Execute(null);
            await harness.WaitForAsync(() => !vm.IsBusy && harness.Analyzer.Calls == 1);
            for (int pass = 0; pass < 2; pass++)
            {
                vm.DirectoryBrowser.NavigateToPath(cache);
                foreach (var node in vm.DirectoryBrowser.Children)
                {
                    vm.DirectoryBrowser.SelectedNode = node;
                    await vm.WaitForDirectoryProtectionCheckAsync();
                    Assert.Equal(node.CanonicalPath == sibling, vm.CanRecycleDirectoryNode);
                    if (node.CanonicalPath != sibling) AssertTreeProtected(vm);
                }
                vm.SelectDriveCommand.Execute("Y:\\");
                vm.SelectDriveCommand.Execute("X:\\");
            }
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.KeptCount == 0);
            vm.DirectoryBrowser.NavigateToPath(cache);
            vm.DirectoryBrowser.SelectedNode = vm.DirectoryBrowser.Children.First();
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.True(vm.CanRecycleDirectoryNode);
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public async Task NonCanonicalAnchorsAllowTreeRecycleButStillProtectTraversalInstallSubfolders()
    {
        string root = Directory.CreateTempSubdirectory("dsh-anchor-auth-").FullName;
        try
        {
            string cache = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            string safe = Path.Combine(cache, "safe.tmp");
            File.WriteAllText(safe, "safe");
            string app = Directory.CreateDirectory(Path.Combine(root, "ProtectedApp")).FullName;
            string child = Directory.CreateDirectory(Path.Combine(app, "data")).FullName;
            var scan = Harness.MakeScan(root);
            int appSlot = scan.Arena.GetOrAddFileSlot(99, 0, true, true, 0, 0, 0, 0, 0, 0x10, 0, 1, true, false, false, false);
            int appNode = scan.Arena.AddTreeLink(scan.Arena.RootNodeIdx, appSlot, "ProtectedApp");
            int childSlot = scan.Arena.GetOrAddFileSlot(100, 0, true, true, 0, 0, 0, 0, 0, 0x10, 0, 1, true, false, false, false);
            scan.Arena.AddTreeLink(appNode, childSlot, "data");
            scan.Arena.ComputeRollups();
            var aggregation = Harness.MakeAggregation([]) with
            {
                ActiveAnchors =
                [
                    new("nahimic", AnchorKind.WindowsServiceOrTask, "Nahimic", null, null,
                        @"C:\WINDOWS\system32\..\SysWOW64", @"C:\WINDOWS\system32\..\SysWOW64\NahimicSvc32.exe"),
                    new("upnp", AnchorKind.WindowsServiceOrTask, "UPnPHostConfig", null, null, null, "sc.exe"),
                    new("bth", AnchorKind.WindowsServiceOrTask, "UninstallDeviceTask", null, null, null, "BthUdTask.exe"),
                    new("app", AnchorKind.WindowsServiceOrTask, "App", null, null, Path.Combine(root, @"sub\..\ProtectedApp"), null),
                ],
            };
            using var harness = new Harness(false, aggregation: aggregation, scanOverride: (_, _, _) => Task.FromResult(scan));
            var vm = harness.ViewModel;
            harness.ExecuteScan();
            await harness.WaitForAsync(() => !vm.IsBusy && vm.DirectoryBrowser.HasArena);
            vm.DirectoryBrowser.NavigateToPath(cache);
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children);
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.True(vm.CanRecycleDirectoryNode, vm.DirectoryNodeRecycleHint);
            Assert.True(vm.RequestRecycleDirectoryNodeCommand.CanExecute(null));
            await ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
            Assert.True(vm.IsConfirmDialogOpen);
            vm.CancelConfirmCommand.Execute(null);

            vm.DirectoryBrowser.NavigateToPath(app);
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children);
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.Equal(child, vm.DirectoryBrowser.SelectedNode.CanonicalPath);
            AssertTreeProtected(vm);
            Assert.Contains("在用应用", vm.DirectoryNodeRecycleHint);
            Assert.Equal(0, harness.Executor.Calls);
            Assert.Equal("safe", File.ReadAllText(safe));
        }
        finally { Directory.Delete(root, true); }
    }

    [Theory]
    [InlineData("card", false)]
    [InlineData("card", true)]
    [InlineData("tree", false)]
    [InlineData("tree-confirm", false)]
    [InlineData("tree-confirm", true)]
    public async Task CleanupRefreshBlocksAnchorsRegisteredAfterScan(string entry, bool permanent)
    {
        string root = Directory.CreateTempSubdirectory("dsh-late-anchor-").FullName;
        try
        {
            string cache = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            string path = Path.Combine(cache, "safe.tmp");
            File.WriteAllText(path, "protected");
            var card = Harness.MakeCard("late", ExecutorAction.RecycleBin) with
            { TargetPaths = [cache], ActionOptionsJson = ReviewTargetIdentity.CaptureOptions([cache]) };
            var recycle = new MovingRecycleBin(Path.Combine(root, "recycled"));
            using var harness = new Harness(false, cards: [card], scanOverride: (_, _, _) => Task.FromResult(Harness.MakeScan(root)),
                executorFactory: store => new V4CleanupExecutor(store, recycleBinService: recycle));
            var vm = harness.ViewModel;
            await ((AsyncRelayCommand)vm.StartScanCommand).ExecuteAsync();
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children);
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.True(vm.CanRecycleDirectoryNode);
            if (entry == "tree-confirm") await ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
            harness.AnchorCollector = _ => Task.FromResult<IReadOnlyList<LiveAnchorRecord>>(
                [new("late-task", AnchorKind.WindowsServiceOrTask, "new task", null, null, cache, path)]);
            if (entry == "tree")
            {
                await ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
                Assert.False(vm.IsConfirmDialogOpen);
                Assert.Contains("保护", vm.WarningBannerText);
            }
            else
            {
                if (entry == "card")
                {
                    vm.SelectAllSafeCommand.Execute(null);
                    vm.RequestCleanupCommand.Execute(null);
                }
                Assert.True(vm.IsConfirmDialogOpen);
                vm.BypassRecycleBinPermanentDelete = permanent;
                await ((AsyncRelayCommand)vm.ConfirmCleanupCommand).ExecuteAsync();
                Assert.Equal(1, vm.LastCleanupBanner!.LockedOrSkippedCount);
                Assert.Equal(0, vm.LastCleanupBanner.SucceededCount);
            }
            Assert.Equal(0, recycle.Calls);
            Assert.Equal("protected", File.ReadAllText(path));
        }
        finally { Directory.Delete(root, true); }
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task CleanupAnchorRefreshFailureClosesConfirmationWithoutExecuting(bool tree)
    {
        string root = Directory.CreateTempSubdirectory("dsh-anchor-failure-").FullName;
        try
        {
            Directory.CreateDirectory(Path.Combine(root, "Cache"));
            using var harness = new Harness(false, scanOverride: (_, _, _) => Task.FromResult(Harness.MakeScan(root)));
            var vm = harness.ViewModel;
            await ((AsyncRelayCommand)vm.StartScanCommand).ExecuteAsync();
            harness.AnchorCollector = _ => throw new IOException("collector unavailable");
            if (tree)
            {
                vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children);
                await vm.WaitForDirectoryProtectionCheckAsync();
                await ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
            }
            else
            {
                vm.SelectAllSafeCommand.Execute(null);
                vm.RequestCleanupCommand.Execute(null);
                await ((AsyncRelayCommand)vm.ConfirmCleanupCommand).ExecuteAsync();
            }
            Assert.Equal("无法核对最新应用保护状态，请重试或重新扫描。", vm.WarningBannerText);
            Assert.Equal(0, harness.Executor.Calls);
            Assert.False(vm.IsConfirmDialogOpen);
            Assert.False(vm.IsBusy);
        }
        finally { Directory.Delete(root, true); }
    }

    [Theory]
    [InlineData("cancel")]
    [InlineData("drive")]
    [InlineData("scan")]
    [InlineData("dispose")]
    [InlineData("selection")]
    public async Task TreePreflightRunsOffCallerAndDiscardsStaleResults(string change)
    {
        string root = Directory.CreateTempSubdirectory("dsh-preflight-").FullName;
        using var release = new ManualResetEventSlim();
        var entered = new TaskCompletionSource<CancellationToken>(TaskCreationOptions.RunContinuationsAsynchronously);
        Task? pending = null;
        try
        {
            Directory.CreateDirectory(Path.Combine(root, "Cache"));
            using var harness = new Harness(false, scanOverride: (_, _, _) => Task.FromResult(Harness.MakeScan(root)));
            var vm = harness.ViewModel;
            await ((AsyncRelayCommand)vm.StartScanCommand).ExecuteAsync();
            vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children);
            await vm.WaitForDirectoryProtectionCheckAsync();
            harness.AnchorCollector = ct =>
            {
                entered.TrySetResult(ct);
                Assert.True(release.Wait(TimeSpan.FromSeconds(10)));
                return Task.FromResult<IReadOnlyList<LiveAnchorRecord>>([]);
            };
            pending = ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
            var token = await entered.Task.WaitAsync(TimeSpan.FromSeconds(5));
            Assert.False(pending.IsCompleted);
            Assert.True(vm.IsPreparingRecycle);
            Assert.True(vm.IsBusy);
            Assert.True(vm.IsProgressVisible);
            Assert.True(vm.IsProgressIndeterminate);
            Assert.Equal("正在核对目标与实时安全规则…", vm.ActiveProgressText);
            Assert.True(vm.CancelScanCommand.CanExecute(null));
            Assert.False(vm.RequestRecycleDirectoryNodeCommand.CanExecute(null));
            harness.AnchorCollector = null;
            switch (change)
            {
                case "cancel": vm.CancelScanCommand.Execute(null); break;
                case "drive": vm.SelectDriveCommand.Execute("Y:\\"); break;
                case "scan": await ((AsyncRelayCommand)vm.StartScanCommand).ExecuteAsync(); break;
                case "dispose": vm.Dispose(); break;
                case "selection": vm.DirectoryBrowser.SelectedNode = null; break;
            }
            Assert.Equal(change != "selection", token.IsCancellationRequested);
            release.Set();
            await pending.WaitAsync(TimeSpan.FromSeconds(5));
            Assert.False(vm.IsPreparingRecycle);
            Assert.False(vm.IsBusy);
            Assert.False(vm.IsConfirmDialogOpen);
            Assert.Null(vm.PendingConfirmSummary);
            Assert.Equal(0, harness.Executor.Calls);
        }
        finally
        {
            release.Set();
            if (pending is not null) await pending;
            Directory.Delete(root, true);
        }
    }

    [Fact]
    public async Task CardConfirmationMergesAndDeduplicatesScanAndFreshAnchors()
    {
        var original = new LiveAnchorRecord("original", AnchorKind.WindowsServiceOrTask, "original", null, null, @"X:\\Original", null);
        var added = original with { AnchorId = "added" };
        var aggregation = Harness.MakeAggregation([Harness.MakeCard("safe", ExecutorAction.RecycleBin)]) with { ActiveAnchors = [original] };
        using var harness = new Harness(false, aggregation: aggregation);
        var vm = harness.ViewModel;
        await ((AsyncRelayCommand)vm.StartScanCommand).ExecuteAsync();
        harness.AnchorCollector = _ => Task.FromResult<IReadOnlyList<LiveAnchorRecord>>([original, added]);
        vm.SelectAllSafeCommand.Execute(null);
        vm.RequestCleanupCommand.Execute(null);
        await ((AsyncRelayCommand)vm.ConfirmCleanupCommand).ExecuteAsync();
        Assert.Equal(new[] { original, added }, Assert.Single(harness.Executor.LastOrders).ProtectionContext!.ActiveAnchors);
    }

    [Theory]
    [InlineData("DeepSeek")]
    [InlineData("OpenAI")]
    [InlineData("Anthropic")]
    [InlineData("Gemini")]
    [InlineData("Ollama 本地")]
    public void ActivePresetTracksConfigurationAndReload(string preset)
    {
        using var harness = new Harness(false);
        var settings = harness.ViewModel.ModelSettings;
        settings.ApplyPresetCommand.Execute(preset);
        Assert.Equal(preset, settings.ActivePresetName);
        settings.SaveCommand.Execute(null);
        var changes = new List<string?>();
        settings.PropertyChanged += (_, e) => changes.Add(e.PropertyName);
        settings.ModelId = "another-model";
        Assert.Equal(preset, settings.ActivePresetName);
        Assert.Contains(nameof(settings.ActivePresetName), changes);
        settings.PreferredProtocol = (LlmWireProtocol)(-1);
        Assert.Equal("自定义", settings.ActivePresetName);
        settings.ReloadFromStore();
        Assert.Equal(preset, settings.ActivePresetName);
        settings.BaseUrl += "/";
        Assert.Equal(preset, settings.ActivePresetName);
        settings.BaseUrl = "https://custom.invalid/v1";
        Assert.Equal("自定义", settings.ActivePresetName);
        settings.ReloadFromStore();
        Assert.Equal(preset, settings.ActivePresetName);
    }

    [Theory]
    [InlineData(32.17, "32.2 GB 可用")]
    [InlineData(27.97, "28 GB 可用")]
    public void DriveFreeSpaceRoundsToNearestTenth(double gib, string expected)
    {
        var drive = new DriveOptionItem("X:\\", "test", "", 100L << 30, (long)(gib * (1L << 30)), "", 0);
        Assert.Equal(expected, drive.FreeShortText);
    }

    [Theory]
    [InlineData(100, 40, "约 60 B（含硬链接共享）")]
    [InlineData(100, 200, "约 0 B（含硬链接共享）")]
    [InlineData(100, 0, "约 100 B")]
    public void UnknownExclusiveSizeAlwaysIncludesANonNegativeNumber(long total, long shared, string expected)
    {
        var card = Harness.MakeCard("shared", ExecutorAction.RecycleBin) with
        { TotalAllocatedBytes = total, ExclusiveFreeableBytes = null, HardlinkSharedBytes = shared };
        Assert.Equal(expected, new WorkbenchItemViewModel(card).ExclusiveSizeText);
        Assert.Equal("20 B", new WorkbenchItemViewModel(card with { ExclusiveFreeableBytes = 20 }).ExclusiveSizeText);
    }

    [Fact]
    public void BreadcrumbPreservesSandboxNameAndBoundsLongSegments()
    {
        var arena = new ScanArena("VOL-X", "X:", "X:\\");
        int root = arena.AddRootNode();
        int slot = arena.GetOrAddFileSlot(2, 0, true, true, 0, 0, 0, 0, 0, 0x10, 0, 1, true, false, false, false);
        int sandbox = arena.AddTreeLink(root, slot, "_qa_recycle_sandbox");
        int child = arena.GetOrAddFileSlot(3, 0, true, true, 0, 0, 0, 0, 0, 0x10, 0, 1, true, false, false, false);
        arena.AddTreeLink(sandbox, child, new string('a', 50));
        arena.ComputeRollups();
        var browser = new DirectoryBrowserViewModel();
        browser.LoadArena(arena);
        browser.NavigateToPath(@"X:\_qa_recycle_sandbox");
        Assert.Equal("_qa_recycle_sandbox", browser.Breadcrumbs.Last().Label);
        browser.NavigateToPath(@"X:\_qa_recycle_sandbox\" + new string('a', 50));
        Assert.Equal(36, browser.Breadcrumbs.Last().Label.Length);
        Assert.EndsWith("…", browser.Breadcrumbs.Last().Label);
    }

    private static void AssertTreeProtected(MainWorkbenchViewModel vm)
    {
        Assert.False(vm.CanRecycleDirectoryNode);
        Assert.False(vm.RequestRecycleDirectoryNodeCommand.CanExecute(null));
        Assert.Contains("保护", vm.DirectoryNodeRecycleHint);
        vm.RequestRecycleDirectoryNodeCommand.Execute(null);
        Assert.False(vm.IsConfirmDialogOpen);
    }

    [Theory]
    [InlineData(false, false)]
    [InlineData(false, true)]
    [InlineData(true, false)]
    [InlineData(true, true)]
    public async Task SeparateStrictRefreshFailureNeverUsesSuccessfulPreview(bool tree, bool timeout)
    {
        string root = Directory.CreateTempSubdirectory("dsh-strict-vm-").FullName;
        try
        {
            string cache = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            string file = Path.Combine(cache, "safe.tmp");
            File.WriteAllText(file, "intact");
            using var harness = new Harness(false, scanOverride: (_, _, _) => Task.FromResult(Harness.MakeScan(root)),
                refreshAnchorsAsync: ct => LiveAnchorCollector.RunStrictChannelsAsync([("incomplete", async token =>
                {
                    if (timeout) await Task.Delay(Timeout.Infinite, token);
                    throw new IOException("strict channel failed");
                })], ct, 50));
            var vm = harness.ViewModel;
            await ((AsyncRelayCommand)vm.StartScanCommand).ExecuteAsync();
            Assert.Equal(1, harness.AnchorCalls);
            if (tree)
            {
                vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children);
                await vm.WaitForDirectoryProtectionCheckAsync();
                Assert.True(vm.CanRecycleDirectoryNode);
                await ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
            }
            else
            {
                vm.SelectAllSafeCommand.Execute(null);
                vm.RequestCleanupCommand.Execute(null);
                await ((AsyncRelayCommand)vm.ConfirmCleanupCommand).ExecuteAsync();
            }
            Assert.Equal(1, harness.AnchorCalls);
            Assert.Equal(0, harness.Executor.Calls);
            Assert.False(vm.IsConfirmDialogOpen);
            Assert.Contains("无法核对最新应用保护状态", vm.WarningBannerText);
            Assert.Equal("intact", File.ReadAllText(file));
        }
        finally { Directory.Delete(root, true); }
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task SelectionReturnsWhilePathFenceIsBlockedThenAppliesPersistentKeep(bool kept)
    {
        string root = Directory.CreateTempSubdirectory("dsh-selection-io-").FullName;
        using var release = new ManualResetEventSlim();
        var entered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        Task selection = Task.CompletedTask;
        try
        {
            string cache = Directory.CreateDirectory(Path.Combine(root, "Cache")).FullName;
            var dispatcher = new QueuedDispatcher();
            var fence = new MutableFence();
            using var harness = new Harness(false, scanOverride: (_, _, _) => Task.FromResult(Harness.MakeScan(root)),
                dispatcher: dispatcher, pathFence: fence);
            var vm = harness.ViewModel;
            await ((AsyncRelayCommand)vm.StartScanCommand).ExecuteAsync();
            dispatcher.Drain();
            if (kept) harness.SeedKeep(cache, "fixture");
            fence.OnEvaluate = () =>
            {
                entered.TrySetResult();
                Assert.True(release.Wait(TimeSpan.FromSeconds(10)), "Path fence was not released.");
            };
            try
            {
                selection = Task.Run(() => vm.DirectoryBrowser.SelectedNode = Assert.Single(vm.DirectoryBrowser.Children));
                await selection.WaitAsync(TimeSpan.FromSeconds(5));
                await entered.Task.WaitAsync(TimeSpan.FromSeconds(5));
                Assert.False(vm.CanRecycleDirectoryNode);
                Assert.Equal("正在核对目录保护状态…", vm.DirectoryNodeRecycleHint);
                Assert.False(vm.WaitForDirectoryProtectionCheckAsync().IsCompleted);
            }
            finally { release.Set(); }
            await dispatcher.WaitForPostAsync();
            dispatcher.Drain();
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.Equal(!kept, vm.CanRecycleDirectoryNode);
            if (kept) Assert.Contains("手动保留", vm.DirectoryNodeRecycleHint);
        }
        finally
        {
            release.Set();
            await selection;
            Directory.Delete(root, true);
        }
    }

    [Fact]
    public async Task RapidSelectionChangesKeepDispatcherResponsiveAndIgnoreQueuedOldResults()
    {
        string root = Directory.CreateTempSubdirectory("dsh-selection-").FullName;
        try
        {
            Directory.CreateDirectory(Path.Combine(root, "Cache"));
            var dispatcher = new QueuedDispatcher();
            using var harness = new Harness(false, scanOverride: (_, _, _) => Task.FromResult(Harness.MakeScan(root)), dispatcher: dispatcher);
            var vm = harness.ViewModel;
            await ((AsyncRelayCommand)vm.StartScanCommand).ExecuteAsync();
            dispatcher.Drain();
            var node = Assert.Single(vm.DirectoryBrowser.Children);
            for (int i = 0; i < 10; i++)
            {
                vm.DirectoryBrowser.SelectedNode = node;
                Assert.False(vm.CanRecycleDirectoryNode);
                Assert.Equal("正在核对目录保护状态…", vm.DirectoryNodeRecycleHint);
                var pending = vm.WaitForDirectoryProtectionCheckAsync();
                if (i % 2 == 0) await dispatcher.WaitForPostAsync();
                vm.DirectoryBrowser.SelectedNode = null;
                await pending.WaitAsync(TimeSpan.FromSeconds(5));
                dispatcher.Drain();
                Assert.False(vm.CanRecycleDirectoryNode);
                Assert.Equal("选择一个文件或目录以查看操作。", vm.DirectoryNodeRecycleHint);
            }
            vm.DirectoryBrowser.SelectedNode = node;
            await dispatcher.WaitForPostAsync();
            dispatcher.Drain();
            await vm.WaitForDirectoryProtectionCheckAsync();
            Assert.True(vm.CanRecycleDirectoryNode);
        }
        finally { Directory.Delete(root, true); }
    }

    private sealed class QueuedDispatcher : IUiDispatcher
    {
        private readonly System.Collections.Concurrent.ConcurrentQueue<Action> _actions = new();
        public void Invoke(Action action) => _actions.Enqueue(action);
        public async Task WaitForPostAsync()
        {
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
            while (_actions.IsEmpty) await Task.Delay(1, timeout.Token);
        }
        public void Drain() { while (_actions.TryDequeue(out var action)) action(); }
    }

    private sealed class MutableFence : IExecutionPathFence
    {
        private readonly ExecutionPathFence _inner = new();
        public bool Block { get; set; }
        public Action? OnEvaluate { get; set; }
        public PathFenceResult Evaluate(string path, ExecutorAction action)
        {
            OnEvaluate?.Invoke();
            return Block ? PathFenceResult.Block(path, "test protection") : _inner.Evaluate(path, action);
        }
        public PathFenceResult CheckAncestorsOnly(string path) => _inner.CheckAncestorsOnly(path);
        public PathFenceResult CheckProtectedDescendants(string path, ExecutorAction action, CancellationToken ct = default) => _inner.CheckProtectedDescendants(path, action, ct);
        public string? GetProtectedDescendantReason(string path, uint attributes, uint tag) => _inner.GetProtectedDescendantReason(path, attributes, tag);
    }

    private sealed class MovingRecycleBin(string destination) : IRecycleBinService
    {
        public int Calls { get; private set; }
        public void SendToRecycleBin(string path, Action<string>? preDeleteVerify = null)
        {
            preDeleteVerify!(path);
            if (Directory.Exists(path)) Directory.Move(path, destination);
            else File.Move(path, destination);
            Calls++;
        }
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
            SemanticAggregationResult? aggregation = null, bool blockScan = false, bool isElevated = true,
            Func<(bool Ok, string? Error)>? restartAsAdmin = null,
            Func<string, IProgress<string>?, CancellationToken, Task<InMemoryVolumeScanResult>>? scanOverride = null,
            Action? openRecycleBin = null, Action? exitApplication = null,
            Func<SqliteCatalogStore, IV4CleanupExecutor>? executorFactory = null,
            IExecutionPathFence? pathFence = null,
            Func<ScanArena, IReadOnlySet<string>, Task<SemanticAggregationResult>>? aggregateOverride = null,
            Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>>? refreshAnchorsAsync = null,
            IUiDispatcher? dispatcher = null)
        {
            Catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
            Catalog.InitializeSchema();
            var modelStore = new V4ModelConfigStore(Path.Combine(_root, "model"));
            if (configured) Assert.True(modelStore.Save(new SingleModelConfig("https://offline.invalid", "", "offline-model"), out _));
            Analyzer = analyzer ?? new FakeAnalyzer((_, _, _, _, _) => Task.FromResult(EmptyAnalysis("scan-1")));
            Executor = new FakeExecutor();
            _aggregation = aggregation ?? MakeAggregation(cards ?? [MakeCard("safe", ExecutorAction.RecycleBin)]);
            _scanResult = MakeScan();
            _blockScan = blockScan;
            _scan = scanOverride ?? ScanAsync;
            ViewModel = new MainWorkbenchViewModel(_scan, CollectAnchorsAsync,
                (scanId, arenas, _, _, keeps, _) => aggregateOverride?.Invoke(arenas[0], keeps) ?? Task.FromResult(_aggregation with { ScanId = scanId }),
                Analyzer, executorFactory?.Invoke(Catalog) ?? Executor, Catalog, modelStore, new FakeLlm(), dispatcher ?? new FakeDispatcher(),
                () =>
                [
                    new DriveOptionItem("X:\\", "测试磁盘", "测试", 1000, 600, "", 0.4),
                    new DriveOptionItem("Y:\\", "第二磁盘", "数据", 2000, 1500, "", 0.25),
                ],
                _ => { }, _ => new RevealResult(RevealKind.OpenedDirectory, "", ""), () => false, _ => { },
                () => isElevated, restartAsAdmin,
                openRecycleBin: openRecycleBin ?? (() => { }), exitApplication: exitApplication ?? (() => { }), pathFence: pathFence,
                refreshAnchorsAsync: refreshAnchorsAsync);
        }

        public MainWorkbenchViewModel ViewModel { get; }
        public SqliteCatalogStore Catalog { get; }
        public FakeAnalyzer Analyzer { get; }
        public FakeExecutor Executor { get; }
        public int ScanCalls => Volatile.Read(ref _scanCalls);
        public int AnchorCalls => Volatile.Read(ref _anchorCalls);
        public Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>>? AnchorCollector { get; set; }
        public TaskCompletionSource ScanStarted { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public void Dispose()
        {
            var pendingCheck = ViewModel.WaitForDirectoryProtectionCheckAsync();
            ViewModel.Dispose();
            try { pendingCheck.Wait(TimeSpan.FromSeconds(2)); } catch { }
            for (int attempt = 0; attempt < 6; attempt++)
            {
                SqliteCatalogStore.ClearConnectionPools();
                try
                {
                    Directory.Delete(_root, recursive: true);
                    return;
                }
                catch (DirectoryNotFoundException)
                {
                    return;
                }
                catch (IOException) when (attempt < 5)
                {
                    Thread.Sleep(30 * (attempt + 1));
                }
            }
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
            return AnchorCollector?.Invoke(ct) ?? Task.FromResult<IReadOnlyList<LiveAnchorRecord>>([]);
        }

        public static SemanticAggregationResult MakeAggregation(IReadOnlyList<DecisionCardV2> cards,
            ZoneAccountingSummary? accounting = null)
            => new("scan-1", accounting ?? new ZoneAccountingSummary(0, 50, 30, 20, 100), cards, [], [], [], [], "", 0, 0);

        public static DecisionCardV2 MakeCard(string id, ExecutorAction action, RiskTier tier = RiskTier.T1SafeRegenerable,
            long bytes = 80, bool isOfflineRule = true)
        {
            string path = $"X:\\Cache\\{id}.tmp";
            var options = "{\"identity\":\"test\"}";
            return new DecisionCardV2(id, "scan-1", id, id, "测试项目", tier, [path], bytes, bytes,
                0, bytes, 0, 0,
                EntityLifecycleStatus.OrphanLeftover, ["合成证据"], [], "删除后可重新生成。", "可再次下载。", null,
                action, [new DecisionCardActionOption(action, "处理", true, bytes, 0, "")], false, isOfflineRule,
                "test-rule", true,
                "已核对。", options);
        }

        public static InMemoryVolumeScanResult MakeScan(string rootPath = "X:\\", string fileName = "safe.tmp")
        {
            var arena = new ScanArena("VOL-X", Path.GetPathRoot(rootPath)!, rootPath);
            int root = arena.AddRootNode();
            int directorySlot = arena.GetOrAddFileSlot(10, 0, true, true, 100, 0, 0, 0, 0, 0x10, 0, 1, true, false, false, false);
            int directory = arena.AddTreeLink(root, directorySlot, "Cache");
            int fileSlot = arena.GetOrAddFileSlot(11, 0, true, false, 100, 100, 0, 0, 0, 0, 0, 1, true, false, false, false);
            arena.AddTreeLink(directory, fileSlot, fileName);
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

    private sealed class PausedSynchronizationContext : SynchronizationContext
    {
        private bool _resumed;
        public TaskCompletionSource<(SendOrPostCallback Callback, object? State)> Continuation { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public TaskCompletionSource Completed { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public override void Post(SendOrPostCallback callback, object? state)
        {
            if (_resumed) callback(state);
            else Continuation.SetResult((callback, state));
        }
        public override void OperationCompleted() => Completed.TrySetResult();
        public async Task ResumeAsync()
        {
            var continuation = await Continuation.Task.WaitAsync(TimeSpan.FromSeconds(5));
            _resumed = true;
            continuation.Callback(continuation.State);
        }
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


    private sealed class FakeLlm(Func<UnifiedLlmRequest, UnifiedLlmResponse>? answer = null) : IUnifiedLlmClient
    {
        public string Name => "fake";
        public string DisplayName => Name;
        public Task<bool> ProbeConnectivityAsync(CancellationToken ct) => Task.FromResult(true);
        public Task<GatewayProbeResult> ProbeSingleModelAsync(SingleModelConfig config, CancellationToken ct)
            => Task.FromResult(new GatewayProbeResult(true, LlmWireProtocol.OpenAiCompletions, false, false, 1, ""));
        public Task<UnifiedLlmResponse> CompleteAsync(SingleModelConfig config, UnifiedLlmRequest request, CancellationToken ct)
            => Task.FromResult(answer?.Invoke(request) ?? throw new NotSupportedException());
    }

    private sealed class TimedProbeLlm(int latencyMs) : IUnifiedLlmClient
    {
        public string Name => "timed";
        public string DisplayName => Name;
        public Task<bool> ProbeConnectivityAsync(CancellationToken ct) => Task.FromResult(true);
        public Task<GatewayProbeResult> ProbeSingleModelAsync(SingleModelConfig config, CancellationToken ct)
            => Task.FromResult(new GatewayProbeResult(true, LlmWireProtocol.OpenAiCompletions, true, true, latencyMs, ""));
        public Task<UnifiedLlmResponse> CompleteAsync(SingleModelConfig config, UnifiedLlmRequest request, CancellationToken ct)
            => throw new NotSupportedException();
    }

    [Fact]
    public async Task RequestCleanup_populates_full_preview_items_paths_and_breakdown()
    {
        var safeCard = Harness.MakeCard("safe-1", ExecutorAction.RecycleBin, RiskTier.T1SafeRegenerable, 1024);
        var reviewCard = Harness.MakeCard("rev-1", ExecutorAction.RecycleBin, RiskTier.T2ReviewConfirm, 2048);
        using var harness = new Harness(configured: false, cards: [safeCard, reviewCard]);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ViewModel.AllCount == 2);

        foreach (var item in harness.ViewModel.FilteredItems) item.IsSelected = true;
        harness.ViewModel.RequestCleanupCommand.Execute(null);

        Assert.True(harness.ViewModel.IsConfirmDialogOpen);
        Assert.NotNull(harness.ViewModel.PendingConfirmSummary);
        var summary = harness.ViewModel.PendingConfirmSummary!;
        Assert.Equal(2, summary.TotalCount);
        Assert.Equal(1, summary.SafeCount);
        Assert.Equal(1, summary.ReviewCount);
        Assert.Equal(1024, summary.SafeBytes);
        Assert.Equal(2048, summary.ReviewBytes);
        Assert.Contains("1", summary.SafeBreakdownText);
        Assert.Contains("1", summary.ReviewBreakdownText);
        Assert.NotNull(summary.PreviewItems);
        Assert.Equal(2, summary.PreviewItems!.Count);
        Assert.Contains(summary.PreviewItems, i => i.Title == "safe-1" && i.IsSafeClean && i.PrimaryPath.Contains("safe-1.tmp"));
        Assert.Contains(summary.PreviewItems, i => i.Title == "rev-1" && !i.IsSafeClean && i.PrimaryPath.Contains("rev-1.tmp"));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task EveryConfirmationResetsPermanentDeleteAndDispatchesOnlyExplicitChoice(bool permanent)
    {
        int opens = 0;
        using var harness = new Harness(configured: false, openRecycleBin: () => opens++);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 1);
        var vm = harness.ViewModel;
        var notifications = new List<string?>();
        vm.PropertyChanged += (_, e) => notifications.Add(e.PropertyName);
        Assert.False(vm.BypassRecycleBinPermanentDelete);
        vm.SelectAllSafeCommand.Execute(null);
        vm.BypassRecycleBinPermanentDelete = true;
        vm.RequestCleanupCommand.Execute(null);
        Assert.False(vm.BypassRecycleBinPermanentDelete);
        Assert.Equal("移入回收站", vm.ConfirmCleanupButtonText);
        Assert.Contains("可随时在回收站中还原", vm.ConfirmDestinationText);
        Assert.Contains(nameof(vm.ConfirmDestinationText), notifications);
        vm.BypassRecycleBinPermanentDelete = true;
        vm.CancelConfirmCommand.Execute(null);
        vm.RequestCleanupCommand.Execute(null);
        Assert.False(vm.BypassRecycleBinPermanentDelete);
        notifications.Clear();
        vm.BypassRecycleBinPermanentDelete = permanent;
        Assert.Equal(permanent ? "确认永久删除" : "移入回收站", vm.ConfirmCleanupButtonText);
        if (permanent)
        {
            Assert.Contains(nameof(vm.ConfirmCleanupButtonText), notifications);
            Assert.Contains(nameof(vm.ConfirmDestinationText), notifications);
            Assert.Contains("将永久删除", vm.ConfirmDestinationText);
            Assert.DoesNotContain("可随时在回收站中还原", vm.ConfirmDestinationText);
        }
        else Assert.Contains("可随时在回收站中还原", vm.ConfirmDestinationText);
        harness.Executor.ReportFactory = orders => Harness.Report(orders, CleanupDisposition.Executed);
        Harness.Execute(vm.ConfirmCleanupCommand);
        await harness.WaitForAsync(() => !vm.IsBusy && harness.Executor.Calls == 1);
        var order = Assert.Single(harness.Executor.LastOrders);
        Assert.Equal(permanent ? ExecutorAction.DirectDelete : ExecutorAction.RecycleBin, order.Action);
        Assert.True(ReviewTargetIdentity.ValidateSelection(order.ScanId, order.ApprovedCanonicalPaths, order.SelectedSubsetPaths));
        Assert.Equal(permanent ? 0 : 1, vm.LastCleanupBanner!.RecycledCount);
        vm.OpenRecycleBinCommand.Execute(null);
        Assert.Equal(1, opens);
    }

    [Fact]
    public async Task Kept_tab_supports_sub_filters_size_sort_and_inspector_selection()
    {
        var keptSmall = new KeptTrustItem(@"X:\Small\z.txt", "小文件", 512, "系统保留", "规则引擎", DateTimeOffset.UtcNow);
        var keptLarge = new KeptTrustItem(@"X:\Large\a.dat", "大文件", 4096, "系统保留", "规则引擎", DateTimeOffset.UtcNow);
        var agg = new SemanticAggregationResult(
            "scan-1",
            new ZoneAccountingSummary(0, 0, 0, 4608, 4608),
            [],
            [keptSmall, keptLarge],
            [],
            [],
            [],
            "",
            0,
            0);

        using var harness = new Harness(configured: false, aggregation: agg);
        harness.SeedKeep(@"X:\Manual\keep.txt", "手工保留");
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ViewModel.KeptCount == 3);

        harness.ViewModel.SetFilterCommand.Execute("ProtectedKept");
        Assert.True(harness.ViewModel.IsKeptTabActive);
        Assert.True(harness.ViewModel.IsKeptDetailsVisible);
        Assert.False(harness.ViewModel.IsCleanDetailsVisible);
        Assert.Equal(1, harness.ViewModel.KeptManualCount);
        Assert.Equal(2, harness.ViewModel.KeptSystemCount);
        Assert.Equal("已保留 1", harness.ViewModel.KeptTabLabel);
        Assert.False(harness.ViewModel.ShowSystemProtectedInKept);
        Assert.Single(harness.ViewModel.FilteredKeptItems);
        harness.ViewModel.ToggleSystemProtectedInKeptCommand.Execute(null);
        Assert.True(harness.ViewModel.ShowSystemProtectedInKept);
        Assert.Equal(3, harness.ViewModel.FilteredKeptItems.Count);
        Assert.Equal(@"X:\Manual\keep.txt", harness.ViewModel.FilteredKeptItems[0].CanonicalPath);
        Assert.Equal(@"X:\Large\a.dat", harness.ViewModel.FilteredKeptItems[1].CanonicalPath);
        Assert.Equal(@"X:\Small\z.txt", harness.ViewModel.FilteredKeptItems[2].CanonicalPath);
        Assert.NotNull(harness.ViewModel.SelectedKeptItem);

        harness.ViewModel.SetKeptSubFilterCommand.Execute("UserManual");
        Assert.Single(harness.ViewModel.FilteredKeptItems);
        harness.ViewModel.SetKeptSubFilterCommand.Execute("SystemProtected");
        Assert.Equal(2, harness.ViewModel.FilteredKeptItems.Count);
        harness.ViewModel.SetKeptSubFilterCommand.Execute("All");
        Assert.Equal(3, harness.ViewModel.FilteredKeptItems.Count);
        harness.ViewModel.SelectDriveCommand.Execute("Y:\\");
        Assert.Equal(KeptSubFilter.UserManual, harness.ViewModel.KeptFilterMode);
        harness.ViewModel.SelectDriveCommand.Execute("X:\\");
        Assert.True(harness.ViewModel.ShowSystemProtectedInKept);
        harness.ExecuteScan();
        await harness.WaitForAsync(() => !harness.ViewModel.IsBusy && harness.ScanCalls == 2);
        Assert.False(harness.ViewModel.ShowSystemProtectedInKept);
    }

    [Fact]
    public async Task Ui_formatting_deduplication_and_a11y_summaries_match_contracts()
    {
        Assert.Equal("2.0 GB", AppUninstallItem.FormatFootprint(2L * 1024 * 1024 * 1024));

        string tmpDir = Directory.CreateTempSubdirectory("AiDiskCleaner_ModelFmt_").FullName;
        try
        {
            var store = new V4ModelConfigStore(tmpDir);
            var vm = new ModelSettingsViewModel(store, new TimedProbeLlm(1540), new FakeDispatcher())
            {
                BaseUrl = "https://api.example.com/v1",
                ModelId = "test-model",
            };
            vm.TestConnectionCommand.Execute(null);
            for (int i = 0; i < 50 && vm.IsTesting; i++) await Task.Delay(10);
            Assert.True(vm.HasTestSuccess);
            Assert.False(vm.HasTestFailure);
            Assert.Contains("1.5 s", vm.TestStatusText);
        }
        finally
        {
            if (Directory.Exists(tmpDir)) Directory.Delete(tmpDir, recursive: true);
        }

        var raw = new DecisionCardV2(
            "id-1", "scan-1", "id-1", "卡片标题", "副标题",
            RiskTier.T2ReviewConfirm, [@"X:\Cache\a.bin"], 4096, 4096, 0, 4096, 0, 0,
            EntityLifecycleStatus.OrphanLeftover,
            ["删除后可重新生成", "来自缓存目录", "来自缓存目录"],
            [], "删除后可重新生成。", "重新登录恢复。", null,
            ExecutorAction.RecycleBin,
            [new DecisionCardActionOption(ExecutorAction.RecycleBin, "移入回收站", true, 0, 4096, "")],
            false, false, "ai", true, "符合复核标准。", "{}");
        var item = new WorkbenchItemViewModel(raw);
        Assert.False(item.HasDistinctReviewerNote);
        Assert.Equal(["来自缓存目录"], item.DistinctEvidenceBullets);
        Assert.Equal("卡片标题 待确认 4 KB", item.ToString());
    }
}
