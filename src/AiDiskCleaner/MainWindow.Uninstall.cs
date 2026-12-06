using System.ComponentModel;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Data;
using System.Windows.Input;
using System.Windows.Threading;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using AiDiskCleaner.ViewModels;
using UninstallTools;
using UninstallTools.Uninstaller;

namespace AiDiskCleaner;

public partial class MainWindow
{
    private readonly List<AppUninstallItem> _apps = [];
    private readonly List<JunkItem> _junk = [];
    private CancellationTokenSource? _uninstallCts;
    private BulkUninstallTask? _uninstallTask;
    private BulkUninstallTask? _handledUninstallTask;
    private int _uninstallGeneration;
    private bool _uninstallVisited;
    private bool _listingApps;
    private bool _deletingJunk;
    private bool _showingJunk;
    private string _uninstallResultNote = string.Empty;
    private string _uninstallSearchQuery = string.Empty;
    private bool _syncingSelectAllState;

    public static readonly DependencyProperty UninstallSelectAllStateProperty = DependencyProperty.Register(
        nameof(UninstallSelectAllState), typeof(bool?), typeof(MainWindow),
        new PropertyMetadata(false, OnUninstallSelectAllStateChanged));

    public static readonly DependencyProperty JunkSelectAllStateProperty = DependencyProperty.Register(
        nameof(JunkSelectAllState), typeof(bool?), typeof(MainWindow),
        new PropertyMetadata(false, OnJunkSelectAllStateChanged));

    public bool? UninstallSelectAllState
    {
        get => (bool?)GetValue(UninstallSelectAllStateProperty);
        set => SetValue(UninstallSelectAllStateProperty, value);
    }

    public bool? JunkSelectAllState
    {
        get => (bool?)GetValue(JunkSelectAllStateProperty);
        set => SetValue(JunkSelectAllStateProperty, value);
    }

    private void EnsureAppsLoaded()
    {
        if (_uninstallVisited) return;
        _uninstallVisited = true;
        _ = LoadAppsAsync();
    }

    internal void SetSampleAppsForVisualTest(IReadOnlyList<AppUninstallItem> apps)
    {
        _uninstallVisited = true;
        AttachAppSelectionHooks(apps);
        _apps.Clear();
        _apps.AddRange(apps);
        _junk.Clear();
        ShowAppList();
    }

    internal void SetSampleJunkForVisualTest(IReadOnlyList<JunkItem> junk)
    {
        _uninstallVisited = true;
        AttachJunkSelectionHooks(junk);
        _junk.Clear();
        _junk.AddRange(junk);
        ShowJunkList();
    }

    private void UninstallSearchBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        _uninstallSearchQuery = (UninstallSearchBox.Text ?? string.Empty).Trim();
        UninstallSearchClearBtn.Visibility = string.IsNullOrEmpty(UninstallSearchBox.Text) ? Visibility.Collapsed : Visibility.Visible;
        ApplyUninstallFilter();
    }

    private void ClearUninstallSearch_Click(object sender, RoutedEventArgs e)
    {
        UninstallSearchBox.Text = string.Empty;
        UninstallSearchBox.Focus();
    }

    private void ApplyUninstallFilter()
    {
        if (_showingJunk)
        {
            if (JunkGrid.ItemsSource is ICollectionView junkView)
            {
                junkView.Filter = string.IsNullOrWhiteSpace(_uninstallSearchQuery)
                    ? null
                    : item => item is JunkItem junk && MatchesUninstallQuery(junk.AppName, junk.Category, junk.Path);
            }
            UpdateJunkSelHint();
            UpdateUninstallEmptyState();
            return;
        }

        if (UninstallGrid.ItemsSource is ICollectionView appView)
        {
            appView.Filter = string.IsNullOrWhiteSpace(_uninstallSearchQuery)
                ? null
                : item => item is AppUninstallItem app && MatchesUninstallQuery(app.Name, app.PurposeText, app.InstallLocation);
        }
        UpdateUninstallSelHint();
        UpdateUninstallEmptyState();
    }

    private void UpdateUninstallEmptyState()
    {
        var view = _showingJunk ? JunkGrid.ItemsSource as ICollectionView : UninstallGrid.ItemsSource as ICollectionView;
        bool hasVisible = view?.Cast<object>().Any() ?? (_showingJunk ? _junk.Count > 0 : _apps.Count > 0);
        UninstallEmptyText.Visibility = hasVisible ? Visibility.Collapsed : Visibility.Visible;
        UninstallEmptyText.Text = _listingApps
            ? Loc.UninstallListing
            : !string.IsNullOrWhiteSpace(_uninstallSearchQuery)
                ? "没有匹配的软件项目。"
                : _showingJunk ? Loc.JunkNone : Loc.UninstallEmpty;
    }

    private bool MatchesUninstallQuery(params string?[] fields)
    {
        if (string.IsNullOrWhiteSpace(_uninstallSearchQuery)) return true;
        foreach (string? field in fields)
        {
            if (!string.IsNullOrWhiteSpace(field) && field.Contains(_uninstallSearchQuery, StringComparison.OrdinalIgnoreCase))
                return true;
        }
        return false;
    }

    private static void OnUninstallSelectAllStateChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is not MainWindow window || window._syncingSelectAllState) return;
        if (e.OldValue is null && e.NewValue is false)
        {
            window.Dispatcher.BeginInvoke(DispatcherPriority.DataBind, () => window.ApplySelectAllFilteredApps(true));
            return;
        }
        bool target = e.NewValue is true;
        window.ApplySelectAllFilteredApps(target);
    }

    private static void OnJunkSelectAllStateChanged(DependencyObject d, DependencyPropertyChangedEventArgs e)
    {
        if (d is not MainWindow window || window._syncingSelectAllState) return;
        if (e.OldValue is null && e.NewValue is false)
        {
            window.Dispatcher.BeginInvoke(DispatcherPriority.DataBind, () => window.ApplySelectAllFilteredJunk(true));
            return;
        }
        bool target = e.NewValue is true;
        window.ApplySelectAllFilteredJunk(target);
    }

    private void ApplySelectAllFilteredApps(bool target)
    {
        _syncingSelectAllState = true;
        int eligibleCount = 0;
        try
        {
            var eligible = _apps.Where(a => a.CanUninstall && MatchesUninstallQuery(a.Name, a.PurposeText, a.InstallLocation)).ToList();
            eligibleCount = eligible.Count;
            foreach (var app in eligible)
            {
                app.Selected = target;
            }
            UpdateUninstallSelHint();
        }
        finally
        {
            _syncingSelectAllState = false;
        }
        if (target && eligibleCount == 0)
        {
            Dispatcher.BeginInvoke(DispatcherPriority.DataBind, SyncUninstallSelectAllState);
        }
    }

    private void ApplySelectAllFilteredJunk(bool target)
    {
        _syncingSelectAllState = true;
        int eligibleCount = 0;
        try
        {
            var eligible = _junk.Where(j => MatchesUninstallQuery(j.AppName, j.Category, j.Path)).ToList();
            eligibleCount = eligible.Count;
            foreach (var junk in eligible)
            {
                junk.Selected = target;
            }
            UpdateJunkSelHint();
        }
        finally
        {
            _syncingSelectAllState = false;
        }
        if (target && eligibleCount == 0)
        {
            Dispatcher.BeginInvoke(DispatcherPriority.DataBind, SyncJunkSelectAllState);
        }
    }

    private void UninstallRefresh_Click(object sender, RoutedEventArgs e)
    {
        _uninstallVisited = true;
        _ = LoadAppsAsync();
    }

    private CancellationToken ResetUninstallCts()
    {
        _uninstallCts?.Cancel();
        _uninstallCts?.Dispose();
        _uninstallCts = new CancellationTokenSource();
        return _uninstallCts.Token;
    }

    private async Task LoadAppsAsync()
    {
        if (_listingApps) return;
        var ct = ResetUninstallCts();
        int generation = ++_uninstallGeneration;
        _listingApps = true;
        UninstallProgressPanel.Visibility = Visibility.Visible;
        UninstallProgressBar.IsIndeterminate = true;
        UninstallProgressText.Text = Loc.UninstallListing;
        UninstallSummary.Text = Loc.UninstallListing;
        UninstallEmptyText.Text = Loc.UninstallListing;
        UninstallEmptyText.Visibility = _apps.Count == 0 ? Visibility.Visible : Visibility.Collapsed;

        try
        {
            var progress = new Progress<ScanProgress>(p => Dispatcher.BeginInvoke(() =>
            {
                if (generation != _uninstallGeneration) return;
                UninstallProgressBar.IsIndeterminate = p.Percent < 0;
                if (p.Percent >= 0) UninstallProgressBar.Value = p.Percent;
                UninstallProgressText.Text = p.CurrentDirectory;
            }));

            var list = await Task.Run(() =>
            {
                var raw = BcuUninstallService.ListApps(progress, ct);
                foreach (var app in raw)
                {
                    ct.ThrowIfCancellationRequested();
                    try { app.Icon = BcuUninstallService.ToImage(app.IconBytes); }
                    catch (Exception ex) { AppLog.Record("Uninstall", ex, "icon decode"); }
                    app.IconBytes = null;
                }
                AppFactualInfoService.Apply(raw);
                return raw;
            }, ct);

            if (generation != _uninstallGeneration) return;
            AttachAppSelectionHooks(list);
            _apps.Clear();
            _apps.AddRange(list);
            _junk.Clear();
            ShowAppList();
        }
        catch (OperationCanceledException)
        {
        }
        catch (Exception ex)
        {
            AppLog.Record("Uninstall", ex, "list apps");
            ShowAlert(Loc.TabUninstall, AppError.From(ex, "list apps").UserMessage);
        }
        finally
        {
            if (generation == _uninstallGeneration)
            {
                _listingApps = false;
                UninstallProgressPanel.Visibility = Visibility.Collapsed;
                UninstallProgressBar.IsIndeterminate = false;
            }
        }
    }

    private void AttachAppSelectionHooks(IEnumerable<AppUninstallItem> apps)
    {
        foreach (var app in apps)
        {
            app.PropertyChanged += (_, e) =>
            {
                if (e.PropertyName == nameof(AppUninstallItem.Selected))
                {
                    if (_syncingSelectAllState) return;
                    if (Dispatcher.CheckAccess()) UpdateUninstallSelHint();
                    else Dispatcher.BeginInvoke(UpdateUninstallSelHint);
                }
            };
        }
    }

    private void AttachJunkSelectionHooks(IEnumerable<JunkItem> items)
    {
        foreach (var junk in items)
        {
            junk.PropertyChanged += (_, e) =>
            {
                if (e.PropertyName == nameof(JunkItem.Selected))
                {
                    if (_syncingSelectAllState) return;
                    if (Dispatcher.CheckAccess()) UpdateJunkSelHint();
                    else Dispatcher.BeginInvoke(UpdateJunkSelHint);
                }
            };
        }
    }

    private void ShowAppList()
    {
        _showingJunk = false;
        UninstallGrid.Visibility = Visibility.Visible;
        JunkGrid.Visibility = Visibility.Collapsed;
        UninstallRunBtn.Visibility = Visibility.Visible;
        JunkDeleteBtn.Visibility = Visibility.Collapsed;
        JunkSafeBtn.Visibility = Visibility.Collapsed;

        var view = CollectionViewSource.GetDefaultView(_apps);
        using (view.DeferRefresh())
        {
            view.GroupDescriptions.Clear();
            view.SortDescriptions.Clear();
            view.SortDescriptions.Add(new SortDescription(nameof(AppUninstallItem.EffectiveFootprintBytes), ListSortDirection.Descending));
            view.SortDescriptions.Add(new SortDescription(nameof(AppUninstallItem.Name), ListSortDirection.Ascending));
            view.Filter = string.IsNullOrWhiteSpace(_uninstallSearchQuery)
                ? null
                : item => item is AppUninstallItem app && MatchesUninstallQuery(app.Name, app.PurposeText, app.InstallLocation);
        }
        UninstallGrid.ItemsSource = view;
        RefreshUninstallPaneText();
    }

    private void ShowJunkList()
    {
        _showingJunk = true;
        UninstallGrid.Visibility = Visibility.Collapsed;
        JunkGrid.Visibility = Visibility.Visible;
        UninstallRunBtn.Visibility = Visibility.Collapsed;
        JunkDeleteBtn.Visibility = Visibility.Visible;
        JunkSafeBtn.Visibility = Visibility.Visible;

        var view = CollectionViewSource.GetDefaultView(_junk);
        using (view.DeferRefresh())
        {
            view.SortDescriptions.Clear();
            view.SortDescriptions.Add(new SortDescription(nameof(JunkItem.ConfidenceScore), ListSortDirection.Descending));
            view.SortDescriptions.Add(new SortDescription(nameof(JunkItem.AppName), ListSortDirection.Ascending));
            view.Filter = string.IsNullOrWhiteSpace(_uninstallSearchQuery)
                ? null
                : item => item is JunkItem junk && MatchesUninstallQuery(junk.AppName, junk.Category, junk.Path);
        }
        JunkGrid.ItemsSource = view;
        RefreshUninstallPaneText();
    }

    private void RefreshUninstallPaneText()
    {
        if (_showingJunk)
        {
            UninstallSummary.Text = _junk.Count == 0
                ? Loc.JunkNone
                : Loc.JunkHint(_junk.Count, _junk.Count(static x => x.Safe));
            UpdateJunkSelHint();
            return;
        }

        UninstallSummary.Text = _apps.Count == 0
            ? Loc.UninstallFactsOnly + " · " + Loc.UninstallEmpty
            : Loc.UninstallFactsOnly;
        if (!string.IsNullOrWhiteSpace(_uninstallResultNote))
        {
            UninstallSummary.Text += Environment.NewLine + _uninstallResultNote;
        }
        UpdateUninstallSelHint();
        UpdateUninstallEmptyState();
    }

    private void UpdateUninstallSelHint()
    {
        var picked = _apps.Where(static x => x.Selected && x.CanUninstall).ToList();
        UninstallSelHint.Text = picked.Count == 0 ? string.Empty : Loc.UninstallCount(picked.Count);
        UninstallRunBtn.IsEnabled = picked.Count > 0 && _uninstallTask is not { Finished: false };
        SyncUninstallSelectAllState();
    }

    private void UpdateJunkSelHint()
    {
        var picked = _junk.Where(static x => x.Selected).ToList();
        UninstallSelHint.Text = picked.Count == 0 ? string.Empty : Loc.UninstallCount(picked.Count);
        JunkDeleteBtn.IsEnabled = picked.Count > 0 && !_deletingJunk;
        SyncJunkSelectAllState();
    }

    private void SyncUninstallSelectAllState()
    {
        var eligible = _apps.Where(a => a.CanUninstall && MatchesUninstallQuery(a.Name, a.PurposeText, a.InstallLocation)).ToList();
        bool? next = eligible.Count == 0
            ? false
            : eligible.All(static a => a.Selected)
                ? true
                : eligible.Any(static a => a.Selected)
                    ? null
                    : false;
        _syncingSelectAllState = true;
        try { UninstallSelectAllState = next; }
        finally { _syncingSelectAllState = false; }
    }

    private void SyncJunkSelectAllState()
    {
        var eligible = _junk.Where(j => MatchesUninstallQuery(j.AppName, j.Category, j.Path)).ToList();
        bool? next = eligible.Count == 0
            ? false
            : eligible.All(static j => j.Selected)
                ? true
                : eligible.Any(static j => j.Selected)
                    ? null
                    : false;
        _syncingSelectAllState = true;
        try { JunkSelectAllState = next; }
        finally { _syncingSelectAllState = false; }
    }

    private AppUninstallItem? SelectedApp() => UninstallGrid.SelectedItem as AppUninstallItem;

    private void UninstallGrid_Click(object sender, MouseButtonEventArgs e) => UpdateUninstallSelHint();

    private void JunkGrid_Click(object sender, MouseButtonEventArgs e) => UpdateJunkSelHint();

    private void UninstallGrid_DoubleClick(object sender, MouseButtonEventArgs e)
    {
        if (SelectedApp() is { } app) ShellReveal.Reveal(app.InstallLocation ?? app.Entry?.InstallLocation);
    }

    private void JunkGrid_DoubleClick(object sender, MouseButtonEventArgs e)
    {
        if (JunkGrid.SelectedItem is JunkItem junk) ShellReveal.Reveal(junk.Path);
    }

    private void UninstallOpenOfficial_Click(object sender, RoutedEventArgs e)
    {
        var app = (sender as FrameworkElement)?.DataContext as AppUninstallItem ?? SelectedApp();
        if (app?.Entry is null) return;
        if (!app.CanUninstall
            || !app.Entry.UninstallPossible
            || app.Entry.IsProtected
            || app.Entry.SystemComponent
            || app.Entry.UninstallerKind == UninstallerType.WindowsFeature)
        {
            ShowAlert(Loc.TabUninstall, Loc.UninstallProtectedNote);
            return;
        }
        try { UninstallManager.RunUninstaller(app.Entry); }
        catch (Exception ex) { ShowAlert(Loc.TabUninstall, ex.Message); }
    }

    private void UninstallReveal_Click(object sender, RoutedEventArgs e)
    {
        var app = (sender as FrameworkElement)?.DataContext as AppUninstallItem ?? SelectedApp();
        if (app is null) return;
        string? path = !string.IsNullOrWhiteSpace(app.InstallLocation) ? app.InstallLocation : app.Entry?.InstallLocation;
        if (string.IsNullOrWhiteSpace(path))
        {
            ShowAlert(Loc.TabUninstall, Loc.UninstallProtectedNote);
            return;
        }
        ShellReveal.Reveal(path);
    }

    private void UninstallRetry_Click(object sender, RoutedEventArgs e)
    {
        if (SelectedApp() is { CanUninstall: true } app) RunUninstall([app]);
    }

    private void UninstallRun_Click(object sender, RoutedEventArgs e)
    {
        var picked = _apps.Where(static x => x.Selected && x.CanUninstall).ToList();
        if (picked.Count == 0)
        {
            ShowAlert(Loc.TabUninstall, Loc.NothingSelected);
            return;
        }

        long bytes = picked.Sum(static x => x.EffectiveFootprintBytes > 0
            ? x.EffectiveFootprintBytes
            : x.ActualSizeBytes > 0 ? x.ActualSizeBytes : x.SizeBytes);
        var names = picked.Select(static x => "- " + x.Name).Take(20);
        string msg = Loc.UninstallConfirmDetails(names, picked.Count, FormatSizeHelper.FormatBytes(bytes));
        AskConfirm(Loc.TabUninstall, msg, () => RunUninstall(picked));
    }

    private void RunUninstall(List<AppUninstallItem> picked)
    {
        try
        {
            picked = picked.Where(static x => x.Entry is not null && x.CanUninstall && x.Entry.UninstallPossible
                && !x.Entry.IsProtected && !x.Entry.SystemComponent
                && x.Entry.UninstallerKind != UninstallerType.WindowsFeature).ToList();
            if (picked.Count == 0)
            {
                ShowAlert(Loc.TabUninstall, Loc.NothingSelected);
                return;
            }

            _uninstallTask?.Dispose();
            _handledUninstallTask = null;
            _uninstallResultNote = string.Empty;
            _uninstallTask = BcuUninstallService.StartUninstall(picked);
            UninstallProgressPanel.Visibility = Visibility.Visible;
            UninstallProgressBar.IsIndeterminate = true;
            UninstallProgressText.Text = Loc.UninstallRunning;
            UninstallRunBtn.IsEnabled = false;
            _uninstallTask.OnStatusChanged += (_, _) => Dispatcher.BeginInvoke(RefreshUninstallTask);
            Dispatcher.BeginInvoke(RefreshUninstallTask);
        }
        catch (Exception ex)
        {
            ShowAlert(Loc.TabUninstall, ex.Message);
        }
    }

    private void RefreshUninstallTask()
    {
        var task = _uninstallTask;
        if (task is null || (task.Finished && ReferenceEquals(_handledUninstallTask, task))) return;

        var byEntry = task.AllUninstallersList.ToDictionary(static x => x.UninstallerEntry);
        foreach (var app in _apps)
        {
            if (app.Entry is null || !byEntry.TryGetValue(app.Entry, out var row)) continue;
            app.Status = row.CurrentStatus switch
            {
                UninstallStatus.Waiting => Loc.UninstallWaiting,
                UninstallStatus.Uninstalling => Loc.UninstallRunning,
                UninstallStatus.Completed => Loc.UninstallDone,
                UninstallStatus.Failed => Loc.UninstallFailed,
                UninstallStatus.Protected => Loc.UninstallProtected,
                UninstallStatus.Skipped => Loc.UninstallSkipped,
                _ => app.Status,
            };
        }

        int done = task.AllUninstallersList.Count(static x => x.Finished);
        int total = task.AllUninstallersList.Count;
        UninstallProgressBar.IsIndeterminate = false;
        UninstallProgressBar.Value = total == 0 ? 0 : done * 100.0 / total;
        UninstallProgressText.Text = Loc.UninstallRunning + $" {done}/{total}";
        if (!task.Finished) return;

        _handledUninstallTask = task;
        UpdateUninstallSelHint();
        int ok = task.AllUninstallersList.Count(static x => x.CurrentStatus == UninstallStatus.Completed);
        int fail = task.AllUninstallersList.Count(static x => x.CurrentStatus == UninstallStatus.Failed);
        int skip = task.AllUninstallersList.Count(static x => x.CurrentStatus is UninstallStatus.Skipped or UninstallStatus.Protected);
        long freed = _apps.Where(x => x.Status == Loc.UninstallDone)
            .Sum(static x => x.ActualSizeBytes > 0 ? x.ActualSizeBytes : x.SizeBytes);

        _uninstallResultNote = Loc.UninstallResultSummary(ok, fail, skip, FormatSizeHelper.FormatBytes(freed));
        LogUninstallResults(task);

        var finished = task.AllUninstallersList
            .Where(static x => x.CurrentStatus == UninstallStatus.Completed && x.UninstallerEntry is not null)
            .Select(static x => x.UninstallerEntry)
            .ToList();
        if (finished.Count > 0)
        {
            _ = ScanLeftoversAsync(finished);
        }
        else
        {
            UninstallProgressPanel.Visibility = Visibility.Collapsed;
            _ = LoadAppsAsync();
        }
    }

    private void LogUninstallResults(BulkUninstallTask task)
    {
        foreach (var row in task.AllUninstallersList)
        {
            var app = _apps.FirstOrDefault(a => ReferenceEquals(a.Entry, row.UninstallerEntry));
            string name = (app?.Name ?? row.UninstallerEntry?.DisplayName ?? "?").Trim();
            var level = row.CurrentStatus == UninstallStatus.Completed ? LogLevel.Info : LogLevel.Warn;
            AppLog.Write(new LogEntry(DateTime.UtcNow, level, "Uninstall", "", row.CurrentStatus.ToString(), name));
        }
    }

    private async Task ScanLeftoversAsync(List<ApplicationUninstallerEntry> finished)
    {
        var ct = ResetUninstallCts();
        int generation = ++_uninstallGeneration;
        UninstallProgressPanel.Visibility = Visibility.Visible;
        UninstallProgressBar.IsIndeterminate = true;
        UninstallProgressText.Text = Loc.JunkScanning;
        UninstallSummary.Text = Loc.JunkScanning;
        try
        {
            var all = _apps.Select(static x => x.Entry).Where(static x => x is not null).Cast<ApplicationUninstallerEntry>().ToList();
            var progress = new Progress<ScanProgress>(p => Dispatcher.BeginInvoke(() =>
            {
                if (generation != _uninstallGeneration) return;
                UninstallProgressBar.IsIndeterminate = p.Percent < 0;
                if (p.Percent >= 0) UninstallProgressBar.Value = p.Percent;
                UninstallProgressText.Text = p.CurrentDirectory;
            }));
            var list = await Task.Run(() => BcuUninstallService.FindLeftovers(finished, all, progress, ct), ct);
            if (generation != _uninstallGeneration) return;
            AttachJunkSelectionHooks(list);
            _junk.Clear();
            _junk.AddRange(list);
            ShowJunkList();
        }
        catch (OperationCanceledException)
        {
        }
        catch (Exception ex)
        {
            if (generation != _uninstallGeneration) return;
            AppLog.Record("Uninstall", ex, "leftover scan");
            ShowAlert(Loc.TabUninstall, AppError.From(ex, "leftover scan").UserMessage);
        }
        finally
        {
            if (generation == _uninstallGeneration)
            {
                UninstallProgressPanel.Visibility = Visibility.Collapsed;
                UninstallProgressBar.IsIndeterminate = false;
            }
        }
    }

    private void JunkSafe_Click(object sender, RoutedEventArgs e)
    {
        bool allSafe = _junk.Any(static x => x.Safe) && _junk.Where(static x => x.Safe).All(static x => x.Selected);
        foreach (var j in _junk) j.Selected = !allSafe && j.Safe;
        UpdateJunkSelHint();
    }

    private void JunkDelete_Click(object sender, RoutedEventArgs e)
    {
        var picked = _junk.Where(static x => x.Selected).ToList();
        if (picked.Count == 0)
        {
            ShowAlert(Loc.JunkDelete, Loc.NothingSelected);
            return;
        }
        if (_deletingJunk) return;
        AskConfirm(Loc.JunkDelete, Loc.JunkConfirm(picked.Count), () => _ = DeleteLeftoversAsync(picked));
    }

    private async Task DeleteLeftoversAsync(List<JunkItem> picked)
    {
        if (_deletingJunk) return;
        var ct = ResetUninstallCts();
        int generation = ++_uninstallGeneration;
        _deletingJunk = true;
        JunkDeleteBtn.IsEnabled = false;
        UninstallProgressPanel.Visibility = Visibility.Visible;
        UninstallProgressBar.IsIndeterminate = true;
        UninstallProgressText.Text = Loc.JunkDelete;
        try
        {
            var (ok, fail, succeeded) = await Task.Run(() => BcuUninstallService.DeleteLeftoversDetailed(picked, ct), ct);
            if (generation != _uninstallGeneration) return;
            foreach (var item in succeeded) _junk.Remove(item);
            ShowJunkList();
            UninstallSelHint.Text = Loc.JunkDeleted(ok, fail);
        }
        catch (OperationCanceledException)
        {
        }
        catch (Exception ex)
        {
            if (generation != _uninstallGeneration) return;
            AppLog.Record("Uninstall", ex, "leftover delete");
            ShowAlert(Loc.TabUninstall, AppError.From(ex, "leftover delete").UserMessage);
        }
        finally
        {
            if (generation == _uninstallGeneration)
            {
                _deletingJunk = false;
                UninstallProgressPanel.Visibility = Visibility.Collapsed;
                UninstallProgressBar.IsIndeterminate = false;
                if (_showingJunk)
                {
                    JunkDeleteBtn.IsEnabled = _junk.Any(static x => x.Selected);
                    SyncJunkSelectAllState();
                }
            }
        }
    }
}
