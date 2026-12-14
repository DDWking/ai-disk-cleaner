using System.IO;
using System.Text.Json;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Markup;

namespace AiDiskCleaner;

public sealed partial class MainWindow
{
    private readonly FolderDeleteService _recycler = new();
    private bool _previewing;

    private static ListView ActionList(IEnumerable<string> lines) => new()
    {
        MaxHeight = 235,
        SelectionMode = ListViewSelectionMode.None,
        ItemsSource = lines.ToArray(),
        ItemTemplate = (DataTemplate)XamlReader.Load("""
            <DataTemplate xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
              <TextBlock Margin="0,6" Text="{Binding}" FontSize="13" TextWrapping="Wrap"/>
            </DataTemplate>
            """)
    };

    private async Task KeepAsync(ExplorerRow row)
    {
        if (_busy || _previewing || _disk == null) return;
        var store = _session.KeepStore;
        try
        {
            var existing = store.FindCoveringEntry(row.Path);
            if (existing != null && !string.Equals(existing.Path, row.Path, StringComparison.OrdinalIgnoreCase))
            {
                var confirm = new ContentDialog
                {
                    Title = "将上级目录移出白名单？", XamlRoot = LayoutRoot.XamlRoot,
                    Content = $"{existing.Path}\n\n该目录及其下所有未单独列入白名单的项目将失去白名单保护。",
                    PrimaryButtonText = "移出白名单", CloseButtonText = "取消", DefaultButton = ContentDialogButton.Close
                };
                if (await confirm.ShowAsync() != ContentDialogResult.Primary || _closed) return;
            }
            CleanupKeepGuard.ReloadForEdit(store);
            if (existing == null) store.Add(row.Path);
            else store.Remove(existing.Path);
            RefreshKeepViews();
            Notice(existing == null ? "已加入白名单，此项及其子项不会参加清理。" : "已移出白名单。");
        }
        catch (Exception ex)
        {
            store.Load();
            RefreshKeepViews();
            AppLog.Record("KeepStore", ex, "update");
            Notice("未能更新白名单，请检查白名单文件和配置目录权限。");
        }
    }

    private async Task ManageKeepAsync()
    {
        if (_busy || _previewing) return;
        var store = _session.KeepStore;
        var paths = store.ListAll().Select(entry => entry.Path).ToArray();
        var list = ActionList(paths);
        list.SelectionMode = ListViewSelectionMode.Multiple;
        var dialog = new ContentDialog
        {
            Title = $"白名单  ·  {paths.Length:N0} 项",
            XamlRoot = LayoutRoot.XamlRoot,
            Content = paths.Length == 0 ? "白名单为空" : list,
            PrimaryButtonText = paths.Length == 0 ? "" : "移出白名单",
            IsPrimaryButtonEnabled = false,
            CloseButtonText = "关闭",
            DefaultButton = ContentDialogButton.Close
        };
        list.SelectionChanged += (_, _) => dialog.IsPrimaryButtonEnabled = list.SelectedItems.Count != 0;
        if (await dialog.ShowAsync() != ContentDialogResult.Primary) return;
        try
        {
            CleanupKeepGuard.ReloadForEdit(store);
            foreach (var path in list.SelectedItems.OfType<string>()) store.Remove(path);
            Notice("白名单已更新。");
        }
        catch (Exception ex)
        {
            store.Load();
            AppLog.Record("KeepStore", ex, "remove");
            Notice("白名单未能全部更新，请检查配置目录的写入权限。");
        }
        finally { RefreshKeepViews(); }
    }

    private async Task PreviewAsync()
    {
        if (_busy || _previewing || _disk is not { } disk) return;
        var picks = _selected.Values.Where(r => r.CanSelect && r.Selected)
            .Select(r => new FolderPick(true, r.Path, r.Name, r.Bytes, r.IsFolder)).ToArray();
        if (picks.Length == 0) { Notice(FolderDeleteText.NothingSelected); return; }

        _previewing = true;
        _operation.Dispose();
        _operation = new CancellationTokenSource();
        var token = _operation.Token;
        var closeRequested = false;
        var executing = false;
        var changed = false;
        string? message = null;
        ContentDialog? activeDialog = null;
        async Task<bool> ProtectedAsync(IEnumerable<string> targets)
        {
            bool blocked = await Task.Run(() => CleanupKeepGuard.IncludesKeptItem(targets, disk.KeepStore), token);
            token.ThrowIfCancellationRequested();
            if (!blocked) return false;
            disk.KeepStore.Load();
            RefreshKeepViews();
            message = "选择包含白名单项目，已停止清理。请重新核对。";
            return true;
        }
        void StopOnClose(AppWindow sender, AppWindowClosingEventArgs args)
        {
            args.Cancel = true;
            closeRequested = true;
            _operation.Cancel();
            activeDialog?.Hide();
        }
        AppWindow.Closing += StopOnClose;
        SetBusy(true, "正在核对所选项目…");
        try
        {
            if (await ProtectedAsync(picks.Select(x => x.FullPath))) return;
            var preview = await RecycleThread(() =>
            {
                var selection = FolderSelectionService.Build(picks, token);
                return _recycler.Preview(selection.Targets, selection.SelectedCount, selection.NestedCount, token);
            });
            token.ThrowIfCancellationRequested();
            activeDialog = BuildPreviewDialog(preview, token);
            var confirmation = await activeDialog.ShowAsync();
            activeDialog = null;
            if (confirmation != ContentDialogResult.Primary || !preview.HasAnything || token.IsCancellationRequested
                || _disk != disk) return;

            if (await ProtectedAsync(preview.Items.Where(x => x.CanDelete).Select(x => x.Path))) return;
            token.ThrowIfCancellationRequested();
            executing = true;
            var result = await RecycleAsync(preview, token);
            changed = result.Recycled > 0 || result.Uncertain > 0
                || result.Items.Any(x => x.Outcome == FolderDeleteOutcome.PartiallyRemoved);
            message = result.Headline;
            var problems = FolderDeleteText.ResultProblems(result);
            if (!closeRequested && problems.Length != 0)
            {
                activeDialog = new ContentDialog
                {
                    Title = "清理结果", XamlRoot = LayoutRoot.XamlRoot,
                    Content = result.Headline + "\n\n" + problems, CloseButtonText = "关闭"
                };
                await activeDialog.ShowAsync();
            }
        }
        catch (OperationCanceledException) when (token.IsCancellationRequested)
        {
            changed |= executing;
            message = "已停止清理。";
        }
        catch (Exception ex)
        {
            changed |= executing;
            AppLog.Record("Organize", ex, "recycle");
            message = executing ? "回收中断，请核对原目录和回收站。" : "无法核对所选项目或白名单，已取消清理。";
        }
        finally
        {
            AppWindow.Closing -= StopOnClose;
            _previewing = false;
            SetBusy(false, "");
            if (closeRequested) Close();
            else
            {
                if (changed) await RefreshAsync();
                if (message != null) Notice(message);
            }
        }
    }

    private ContentDialog BuildPreviewDialog(FolderDeletePreview preview, CancellationToken token)
    {
        var summary = new TextBlock
        {
            Text = $"已选 {preview.SelectedCount:N0} 项  ·  合并 {preview.NestedCount:N0} 项  ·  跳过 {preview.Items.Count - preview.DeletableCount:N0} 项",
            TextWrapping = TextWrapping.Wrap
        };
        var rows = preview.Items.OrderBy(x => x.State == FolderDeleteItemState.NeedsConfirm ? 0 : x.CanDelete ? 1 : 2)
            .ThenByDescending(x => x.Size)
            .Select(x => $"{x.Path}\n{x.SizeText}  ·  {x.StateText}" + (x.Reason == x.StateText ? "" : "  ·  " + x.Reason));
        var reminder = new TextBlock { Visibility = Visibility.Collapsed, TextWrapping = TextWrapping.Wrap, FontSize = 12 };
        var body = new StackPanel { Spacing = 10, Children = { summary, ActionList(rows), reminder } };
        var dialog = new ContentDialog
        {
            Title = $"清理预览  ·  {FileEntry.FormatSize(preview.DeletableBytes)}",
            Content = body, XamlRoot = LayoutRoot.XamlRoot,
            DefaultButton = ContentDialogButton.Close,
            PrimaryButtonText = preview.HasAnything ? $"移入回收站（{preview.DeletableCount:N0}）" : "",
            IsPrimaryButtonEnabled = preview.HasAnything && preview.SensitiveCount == 0,
            CloseButtonText = preview.HasAnything ? "取消" : "关闭"
        };
        if (preview.SensitiveCount > 0)
        {
            var confirm = new CheckBox { Content = $"我已核对 {preview.SensitiveCount:N0} 个敏感位置", IsChecked = false };
            confirm.Click += (_, _) => dialog.IsPrimaryButtonEnabled = confirm.IsChecked == true;
            body.Children.Add(confirm);
        }
        dialog.Opened += async (_, _) =>
        {
            var details = await PreDeleteReminderService.InspectBoundedAsync(
                preview.Items.Where(x => x.CanDelete).Select(x => x.Path), ct: token);
            if (!details.HasReminders || token.IsCancellationRequested || !body.IsLoaded) return;
            reminder.Text = details.FormatBannerText();
            reminder.Visibility = Visibility.Visible;
        };
        return dialog;
    }

    private async Task<FolderDeleteResult> RecycleAsync(FolderDeletePreview preview, CancellationToken token)
    {
        (string Text, double? Percent)? pending = null;
        var gate = new object();
        var timer = DispatcherQueue.CreateTimer();
        timer.Interval = TimeSpan.FromMilliseconds(100);
        timer.Tick += (_, _) =>
        {
            if (token.IsCancellationRequested)
            {
                StatusText.Text = "正在停止，等待当前操作结束…";
                Progress.IsIndeterminate = true;
                StopButton.IsEnabled = false;
                return;
            }
            (string Text, double? Percent)? update;
            lock (gate) { update = pending; pending = null; }
            if (update is not { } latest) return;
            StatusText.Text = latest.Text;
            Progress.IsIndeterminate = !latest.Percent.HasValue;
            Progress.Value = latest.Percent ?? 0;
        };
        void Update(string path, int done, int count, double? percent)
        {
            var item = percent.HasValue ? $"{percent:0}%  ·  " : "";
            var text = $"已处理 {done:N0} / {count:N0}  ·  {item}{Path.GetFileName(path)}";
            lock (gate) pending = (text, percent);
        }
        SetBusy(true, "正在移入回收站…");
        timer.Start();
        try
        {
            return await RecycleThread(() => _recycler.Execute(preview,
                preview.SensitiveCount > 0 ? FolderDeleteConsent.SensitiveConfirmed : FolderDeleteConsent.None,
                confirm: p => p == preview && !token.IsCancellationRequested, ct: token, current: Update));
        }
        finally
        {
            timer.Stop();
            Progress.IsIndeterminate = true;
            StopButton.IsEnabled = true;
        }
    }

    private static Task<T> RecycleThread<T>(Func<T> work)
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
}

// A different instance may protect a parent or child while a preview is open.
// Unlike the display cache, a cleanup check must reject unreadable or malformed data.
internal static class CleanupKeepGuard
{
    private static HashSet<string> ReadPaths(string filePath)
    {
        var paths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        try
        {
            using var file = File.OpenRead(filePath);
            var saved = JsonSerializer.Deserialize<KeptPathEntry[]>(file) ?? throw new InvalidDataException();
            foreach (var entry in saved)
            {
                var path = PersistentKeepStore.NormalizePath(entry?.Path);
                if (!Path.IsPathFullyQualified(path)) throw new InvalidDataException();
                paths.Add(Path.GetFullPath(path));
            }
        }
        catch (FileNotFoundException) { }
        catch (DirectoryNotFoundException) { }
        return paths;
    }

    internal static void ReloadForEdit(PersistentKeepStore store)
    {
        var saved = ReadPaths(store.FilePath);
        store.Load();
        if (!saved.SetEquals(store.ListAll().Select(x => x.Path))) throw new InvalidDataException();
    }

    internal static bool IncludesKeptItem(IEnumerable<string> targets, PersistentKeepStore store)
    {
        var paths = ReadPaths(store.FilePath);
        paths.UnionWith(store.ListAll().Select(x => x.Path));
        static bool Covers(string parent, string child) => child.Equals(parent, StringComparison.OrdinalIgnoreCase)
            || child.StartsWith(Path.EndsInDirectorySeparator(parent) ? parent : parent + "\\", StringComparison.OrdinalIgnoreCase);
        return targets.Select(PersistentKeepStore.NormalizePath).Any(path =>
            paths.Any(kept => Covers(path, kept) || Covers(kept, path)));
    }
}
