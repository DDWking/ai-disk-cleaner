using System.Collections.Generic;
using System.Threading;
using System.Windows;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;

namespace AiDiskCleaner;

/// <summary>
/// 「文件夹整理」页的手动删除入口（后端 partial）。
///
/// 与页面其余部分的分工：
/// <list type="bullet">
/// <item><see cref="OrganizeNode.IsChecked"/> 是**用户手动**勾选，AI 永远不写；</item>
/// <item>这里只负责把勾选交给 <see cref="FolderDeleteService"/>：预览 → 明确确认 → 执行；</item>
/// <item>确认框取消 = 什么都没发生（零后端调用）；执行中取消 = 停掉后续项，已处理项保留真实结果；</item>
/// <item>删除一律走「必须进回收站」的操作，回收站不可用就拒绝，**没有永久删除路径**。</item>
/// </list>
/// 界面元素名不在这里出现：XAML 只需把底部栏绑定到 <see cref="FolderDelete"/> 并接上这几个 Click。
/// </summary>
public partial class MainWindow
{
    private readonly FolderDeleteService _folderDeleteService = new();
    private CancellationTokenSource? _folderDeleteCts;
    private bool _closeWhenIdle;

    /// <summary>「文件夹整理」底部操作栏的视图模型（XAML 绑定它，不直接碰服务）。</summary>
    public FolderDeleteBar FolderDelete { get; } = new();

    // ==================== 勾选 ====================

    /// <summary>
    /// 行内复选框：TwoWay 已经把 <see cref="OrganizeNode.IsChecked"/> 写好了，
    /// 这里只刷新底部栏，不再 Toggle，避免点一下勾上又立刻取消。
    /// </summary>
    private void OrganizeSelect_Click(object sender, RoutedEventArgs e)
    {
        if (FolderDelete.IsBusy) return;
        RefreshFolderDeleteBar();
        RefreshOrganizeItemDetail();
        SaveActiveDriveToCache();
    }

    /// <summary>把整理对象投影成选择/去重逻辑需要的最小结构。</summary>
    private static List<FolderPick> PicksOf(IEnumerable<OrganizeNode> nodes)
    {
        var picks = new List<FolderPick>();
        foreach (var n in nodes)
            if (n.IsChecked && AdviceFor(n) != FolderColorTone.Red)
                picks.Add(new FolderPick(true, n.FullPath, n.Name, n.Size, n.Dir.IsDirectory));
        return picks;
    }

    // ==================== 预览 → 确认 → 执行 ====================

    private async void FolderDeletePreview_Click(object sender, RoutedEventArgs e)
    {
        if (OrganizeGrid == null || _scanning || _loadingDrive || _agentBusy) return;
        if (FolderDelete.IsBusy)
        {
            FolderDelete.SetNote(FolderDeleteText.Busy);
            return;
        }

        SyncKeepStateToOrganizeNodes();
        UpdateProtectedParents();
        var selection = FolderSelectionService.Build(PicksOf(_organizeAll));
        FolderDelete.Refresh(selection.SelectedCount, selection.KeptCount, selection.NestedCount, selection.TotalBytes);
        if (selection.IsEmpty)
        {
            FolderDelete.SetNote(FolderDeleteText.NothingSelected);
            return;
        }

        using var cts = BeginFolderWork("正在核对所选项目…", selection.KeptCount);
        FolderDeletePreview? preview = null;
        try
        {
            preview = await OnShellThread(() => _folderDeleteService.Preview(selection.Targets,
                selection.SelectedCount, selection.NestedCount, cts.Token));
        }
        catch (OperationCanceledException) when (cts.IsCancellationRequested) { }
        catch (Exception ex)
        {
            AppLog.Record("Organize", ex, "folder delete preview");
            ShowAlert("无法生成清理预览", "未能核对所选项目，请重新扫描后再试。");
        }
        finally { EndFolderWork(null); }
        if (preview != null && !cts.IsCancellationRequested && IsLoaded) ShowFolderPreview(preview);
    }

    private void ShowFolderPreview(FolderDeletePreview preview)
    {
        // The list and the confirmed operation use the very same preflight results.
        AskConfirm("清理预览", "", () => RunFolderDeleteConfirmed(preview),
            preview.Items.Where(x => x.CanDelete).Select(x => x.Path));
        AlertBody.Visibility = Visibility.Collapsed;
        DialogCard.Width = 630;
        FolderPreviewBody.Visibility = Visibility.Visible;
        PreviewCapacity.Text = FileEntry.FormatSize(preview.DeletableBytes);
        PreviewCount.Text = preview.HasAnything ? $"将移入回收站 {preview.DeletableCount:N0} 项" : "没有可移入回收站的项目";
        var parts = new List<string> { $"已选 {preview.SelectedCount:N0} 项" };
        if (preview.SensitiveCount > 0) parts.Add($"其中 {preview.SensitiveCount:N0} 项为敏感位置，请核对");
        if (preview.NestedCount > 0) parts.Add($"合并 {preview.NestedCount:N0} 个子项");
        int skipped = preview.Items.Count - preview.DeletableCount;
        if (skipped > 0) parts.Add($"跳过 {skipped:N0} 项");
        PreviewBreakdown.Text = string.Join("  ·  ", parts);
        var items = preview.Items.OrderBy(x => x.State == FolderDeleteItemState.NeedsConfirm ? 0 : x.CanDelete ? 1 : 2)
            .ThenByDescending(x => x.Size).ToList();
        FolderPreviewList.ItemsSource = items;
        if (items.Count > 0) FolderPreviewList.ScrollIntoView(items[0]);
        ConfirmYesBtn.Content = preview.HasAnything ? $"移入回收站（{preview.DeletableCount:N0}）" : "移入回收站";
        ConfirmYesBtn.IsEnabled = preview.HasAnything;
        if (!preview.HasAnything) _confirmYes = null;
        ConfirmNoBtn.Content = preview.HasAnything ? "取消" : "关闭";
        ConfirmNoBtn.Focus();
    }

    private void DetailToggleCheck_Click(object sender, RoutedEventArgs e)
    {
        if (FolderDelete.IsBusy || _detailTargetNode == null) return;
        if (AdviceFor(_detailTargetNode) == FolderColorTone.Red) return;
        _detailTargetNode.IsChecked = !_detailTargetNode.IsChecked;
        RefreshFolderDeleteBar();
        SaveActiveDriveToCache();
        RefreshOrganizeItemDetail();
    }

    private static Task<T> OnShellThread<T>(Func<T> work)
    {
        var completion = new TaskCompletionSource<T>(TaskCreationOptions.RunContinuationsAsynchronously);
        var thread = new Thread(() =>
        {
            try { completion.TrySetResult(work()); }
            catch (OperationCanceledException ex) { completion.TrySetCanceled(ex.CancellationToken); }
            catch (Exception ex) { completion.TrySetException(ex); }
        }) { IsBackground = true, Name = "Recycle Bin" };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        return completion.Task;
    }

    private CancellationTokenSource BeginFolderWork(string label, int count)
    {
        _folderDeleteCts = new CancellationTokenSource();
        FolderDelete.Begin(count);
        DriveStrip.IsEnabled = SettingsButton.IsEnabled = WhitelistButton.IsEnabled = false;
        SelectListed.IsEnabled = false;
        SelectionPanel.Visibility = TreePreview.Visibility = Visibility.Collapsed;
        DeleteProgressPanel.Visibility = Visibility.Visible;
        DeleteStage.Text = label;
        DeleteStage.ToolTip = null;
        DeleteCount.Text = $"0 / {count:N0}";
        DeleteGauge.IsIndeterminate = true;
        UpdateStopButton();
        UpdateAiReportButton();
        return _folderDeleteCts;
    }

    private void EndFolderWork(FolderDeleteResult? result)
    {
        _folderDeleteCts = null;
        if (result == null) FolderDelete.ResetWork();
        else FolderDelete.Finish(result);
        DriveStrip.IsEnabled = SettingsButton.IsEnabled = WhitelistButton.IsEnabled = true;
        DeleteGauge.IsIndeterminate = false;
        DeleteProgressPanel.Visibility = Visibility.Collapsed;
        SelectionPanel.Visibility = TreePreview.Visibility = Visibility.Visible;
        UpdateStopButton();
        UpdateAiReportButton();
        RefreshFolderDeleteBar();
        RefreshOrganizeItemDetail();
        if (_closeWhenIdle) Close();
    }

    protected override void OnClosing(System.ComponentModel.CancelEventArgs e)
    {
        base.OnClosing(e);
        if (!FolderDelete.IsBusy) return;
        e.Cancel = true;
        _closeWhenIdle = true;
        CancelFolderWork();
    }

    private sealed record ProgressUpdate(string Path, int Done, int Count, double? Percent);

    private async void RunFolderDeleteConfirmed(FolderDeletePreview preview)
    {
        if (FolderDelete.IsBusy || _scanning || _loadingDrive || _agentBusy) return;
        using var cts = BeginFolderWork("正在移入回收站…", preview.Items.Count);
        ShowFeedback(Loc.IsEn ? "Moving to Recycle Bin" : "正在移入回收站");
        // Only paint the latest Shell update. A large batch may report thousands of files per second.
        var pending = new ProgressUpdate("", 0, preview.Items.Count, null);
        var painted = pending;
        void Report(string path, int done, int count, double? percent) =>
            Volatile.Write(ref pending, new ProgressUpdate(path, done, count, percent));
        var timer = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(90) };
        timer.Tick += (_, _) =>
        {
            var next = Volatile.Read(ref pending);
            if (next == painted || cts.IsCancellationRequested) return;
            painted = next;
            FolderDelete.Report(next.Done, next.Count);
            DeleteStage.Text = $"移入回收站  ·  {System.IO.Path.GetFileName(next.Path)}";
            DeleteStage.ToolTip = next.Path;
            DeleteCount.Text = (next.Percent.HasValue ? $"当前项 {next.Percent:0}%    " : "") + $"已处理 {next.Done:N0} / {next.Count:N0}";
            DeleteGauge.IsIndeterminate = !next.Percent.HasValue;
            DeleteGauge.Value = next.Percent ?? 0;
        };
        timer.Start();
        FolderDeleteResult? result = null;
        try
        {
            result = await OnShellThread(() => _folderDeleteService.Execute(preview,
                FolderDeleteConsent.SensitiveConfirmed, confirm: _ => true, ct: cts.Token, current: Report));
            ClearSelectionOfRecycled(result);
        }
        catch (Exception ex)
        {
            AppLog.Record("Organize", ex, "recycle operation");
            ShowAlert(FolderDeleteText.ResultTitle, "回收中断，请核对回收站和原目录。");
        }
        finally
        {
            timer.Stop();
            bool stopped = result?.Canceled == true || cts.IsCancellationRequested;
            if (result?.State == FolderDeleteState.Completed && !stopped)
                ShowFeedback(Loc.IsEn ? $"Recycled {result.Recycled:N0} items" : $"已移入回收站 {result.Recycled:N0} 项", Feedback.Success);
            else if (stopped)
                ShowFeedback(Loc.IsEn ? "Cleanup stopped" : "已停止清理", Feedback.Stopped);
            else
                ShowFeedback(Loc.IsEn ? "Cleanup incomplete" : "清理未全部完成", Feedback.Failed);
            EndFolderWork(result);
        }
        if (_closeWhenIdle || result == null) return;
        string problems = FolderDeleteText.ResultProblems(result);
        if (problems.Length > 0 || result.Canceled)
            ShowAlert(FolderDeleteText.ResultTitle, result.SummaryText + (problems.Length > 0 ? "\n\n" + problems : ""));
        else
            SetStatus(result.Headline);
        AppLog.Info("Organize", $"op=folder-delete state={result.State} recycled={result.Recycled} "
            + $"uncertain={result.Uncertain} failed={result.Failed} blocked={result.Protected} "
            + $"skipped={result.Skipped} total={result.Total}");
        SaveActiveDriveToCache();
        if (result.Recycled > 0 || result.Uncertain > 0 || result.Items.Any(i => i.Outcome == FolderDeleteOutcome.PartiallyRemoved))
        {
            CloseOrganizeItemDetail();
            _driveInfoMemo.Remove(_activeDriveKey);
            RefreshDriveCards();
            await RunScanCoreAsync(silentRefresh: true);
        }
    }

    private void FolderDeleteClear_Click(object sender, RoutedEventArgs e)
    {
        if (FolderDelete.IsBusy) return;
        foreach (var node in _organizeAll)
            if (node.IsChecked) node.IsChecked = false;
        RefreshFolderDeleteBar();
        RefreshOrganizeItemDetail();
        SaveActiveDriveToCache();
    }

    private void FolderDeleteCancel_Click(object sender, RoutedEventArgs e) => CancelFolderWork();

    private void CancelFolderWork()
    {
        if (!FolderDelete.CanCancel) return;
        DeleteStage.Text = "正在停止，等待当前操作结束…";
        DeleteGauge.IsIndeterminate = true;
        FolderDelete.RequestCancel();
        _folderDeleteCts?.Cancel();
        FolderDelete.SetNote(FolderDeleteText.CancelRequested);
    }

    /// <summary>删除成功的项取消勾选（失败/不确定的保持勾选，方便复查）。</summary>
    private void ClearSelectionOfRecycled(FolderDeleteResult result)
    {
        var gone = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var item in result.Items)
            if (item.Recycled && item.Path.Length > 0) gone.Add(item.Path);
        if (gone.Count == 0) return;
        foreach (var node in _organizeAll)
            if (node.IsChecked && (gone.Contains(node.FullPath) || OrganizeBucket.HasAncestorIn(node.FullPath, gone))) node.IsChecked = false;
        RefreshOrganizeItemDetail();
    }

    // ==================== 底部栏刷新 ====================

    /// <summary>重建/展开/筛选/勾选之后都要调一次（界面在那些流程末尾调用）。</summary>
    private void RefreshFolderDeleteBar(bool animate = true)
    {
        if (OrganizeGrid == null) return;
        var selection = FolderSelectionService.Build(PicksOf(_organizeAll));
        FolderDelete.Refresh(selection.SelectedCount, selection.KeptCount, selection.NestedCount, selection.TotalBytes);
        SelectionTotal.Text = Loc.IsEn ? $"{selection.KeptCount} selected" : $"已选 {selection.KeptCount} 项";
        SelectionBytes.Text = FileEntry.FormatSize(selection.TotalBytes);
        FolderDeleteClearBtn.Visibility = selection.SelectedCount > 0 ? Visibility.Visible : Visibility.Collapsed;
        int total = 0, picked = 0;
        foreach (var n in _organizeRows)
        {
            if (AdviceFor(n) != FolderColorTone.Green) continue;
            total++;
            if (n.IsChecked) picked++;
        }
        SelectListed.IsEnabled = total > 0 && !FolderDelete.IsBusy;
        TreePreview.IsEnabled = !_scanning && !_loadingDrive && !_agentBusy && FolderDelete.CanDelete;
        SelectListed.IsChecked = picked == 0 ? false : picked == total ? true : null;
    }
}
