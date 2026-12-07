using System.IO;
using System.Threading.Channels;
using AiDiskCleaner.Core;
using AiDiskCleaner.Core.Contracts;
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
        Assert.Contains("未配置模型", harness.ViewModel.AiProgressText);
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
    public async Task Candidate_headline_reflects_adaptive_coverage_and_planner_progress_updates()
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

        Assert.Contains("另有 12 个候选单元（覆盖 99.5% 未知占用）", harness.ViewModel.AiProgressText);
        Assert.Contains("3 个零散小项共 5 B", harness.ViewModel.AiProgressText);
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
        Assert.Equal(300, harness.ViewModel.FilteredKeptItems.Count);
        Assert.Contains("300", harness.ViewModel.KeptTruncatedNotice);
        Assert.False(harness.ViewModel.ShowKeptTruncatedNotice);

        harness.ViewModel.SetFilterCommand.Execute(CleanFilterTab.ProtectedKept);
        Assert.True(harness.ViewModel.ShowKeptTruncatedNotice);

        harness.ViewModel.SearchQuery = "Item_0349";
        Assert.Single(harness.ViewModel.FilteredKeptItems);
        Assert.Null(harness.ViewModel.KeptTruncatedNotice);
        Assert.False(harness.ViewModel.ShowKeptTruncatedNotice);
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
            Action? openRecycleBin = null, Action? exitApplication = null)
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
                (scanId, _, _, _, _, _) => Task.FromResult(_aggregation with { ScanId = scanId }),
                Analyzer, Executor, Catalog, modelStore, new FakeLlm(), new FakeDispatcher(),
                () =>
                [
                    new DriveOptionItem("X:\\", "测试磁盘", "测试", 1000, 600, "", 0.4),
                    new DriveOptionItem("Y:\\", "第二磁盘", "数据", 2000, 1500, "", 0.25),
                ],
                _ => { }, _ => new RevealResult(RevealKind.OpenedDirectory, "", ""), () => false, _ => { },
                () => isElevated, restartAsAdmin,
                openRecycleBin: openRecycleBin ?? (() => { }), exitApplication: exitApplication ?? (() => { }));
        }

        public MainWorkbenchViewModel ViewModel { get; }
        public SqliteCatalogStore Catalog { get; }
        public FakeAnalyzer Analyzer { get; }
        public FakeExecutor Executor { get; }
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

        public static InMemoryVolumeScanResult MakeScan()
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
