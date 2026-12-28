using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;

namespace AiDiskCleaner;

public partial class MainWindow
{
    // History stores paths rather than scan objects: a calibration replaces the entire tree.
    private sealed record FolderLocation(string? Path, FolderColorTone? Advice, string? Category,
        string Search, double Scroll, string? Selection);

    private sealed class FolderNavigation
    {
        public OrganizeNode? Folder;
        public Stack<FolderLocation> Back { get; } = new();
        public HashSet<FileEntry> Indexed { get; } = new();
    }

    private FolderNavigation _navigation = new();
    private int _folderRequest;
    private CancellationTokenSource? _folderIndexCts;
    private FileEntry? _indexingFolder;

    private void StopFolderIndex()
    {
        CancelQuietly(_folderIndexCts);
        _folderIndexCts = null;
        _indexingFolder = null;
    }

    // 只读本次扫描树。通用目录索引有深度限制，进入文件夹后再补齐深层缓存和临时文件。
    private async Task IndexFolderAsync(OrganizeNode scope)
    {
        var dir = scope.Dir;
        if (_indexingFolder == dir || _navigation.Indexed.Contains(dir) || scope.IsKeptByUser ||
            scope.IsSelectionProtected || dir.IsCachePartial || FolderOrganize.ObjectBudgetReached(_organizeAll.Count)) return;
        StopFolderIndex();
        using var request = new CancellationTokenSource();
        _folderIndexCts = request;
        _indexingFolder = dir;
        var ct = request.Token;
        var root = _root;
        var known = new HashSet<FileEntry>(_organizeByDir.Keys);
        int budget = Math.Min(FolderOrganize.MaxRows, FolderOrganize.MaxObjects - _organizeAll.Count);
        try
        {
            var found = await Task.Run(() => FolderSuggestionRules.FindScopedCleanup(dir, known, _keepStore, budget, ct), ct);
            if (ct.IsCancellationRequested || _root != root || _navigation.Folder != scope) return;
            _navigation.Indexed.Add(dir);
            int added = 0;
            foreach (var (entry, depth) in found)
            {
                if (FolderOrganize.ObjectBudgetReached(_organizeAll.Count)) break;
                if (_organizeByDir.ContainsKey(entry) || _keepStore.IsKept(entry.FullPath)) continue;
                int level = scope.Level + depth;
                var node = entry.IsDirectory
                    ? CreateOrganizeNode(entry, scope.Depth + depth, new OrganizeLevelPolicy(level, entry.Size, entry.FileCount))
                    : CreateOrganizeFileNode(entry, scope.Depth + depth, level);
                _filterDrillOnlyNodes.Add(node);
                added++;
            }
            if (added == 0) return;
            var selected = OrganizeGrid.SelectedItem as OrganizeNode;
            if (HasTreeFilter) RefreshOrganizeRows(selected, OrganizeScrollOffset());
            else
            {
                UpdateProtectedParents();
                UpdateColorFilterButtons();
                RefreshFolderDeleteBar(animate: false);
            }
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested) { }
        catch (Exception ex) { AppLog.Record("Organize", ex, "index folder"); }
        finally
        {
            if (_folderIndexCts == request) { _folderIndexCts = null; _indexingFolder = null; }
        }
    }

    private OrganizeNode? ResolveFolder(string? path)
    {
        if (string.IsNullOrEmpty(path) || _root == null) return null;
        var dir = FolderOrganize.Find(_root, path);
        if (dir == null || dir == _root || dir.IsReparsePoint || !dir.IsDirectory || dir.IsFilesGroup) return null;
        if (_organizeByDir.TryGetValue(dir, out var node)) return node;
        if (FolderOrganize.ObjectBudgetReached(_organizeAll.Count)) return null;
        int depth = 0;
        for (var p = dir.Parent; p != null && p != _root; p = p.Parent) depth++;
        node = CreateOrganizeNode(dir, depth, new OrganizeLevelPolicy(depth + 1, dir.Size, dir.FileCount));
        _filterDrillOnlyNodes.Add(node);
        return node;
    }

    private void RestoreCheckedEntries(HashSet<string> paths)
    {
        foreach (var path in paths)
        {
            var dir = FolderOrganize.Find(_root, System.IO.Path.GetDirectoryName(path));
            var entry = dir?.ChildList.FirstOrDefault(x => OrganizePathIsSame(path, x.FullPath));
            if (entry == null || entry.IsReparsePoint) continue;
            if (!_organizeByDir.TryGetValue(entry, out var item))
            {
                if (FolderOrganize.ObjectBudgetReached(_organizeAll.Count)) break;
                item = entry.IsDirectory ? ResolveFolder(path) : OrganizeNode.IsListableFile(entry)
                    ? CreateOrganizeFileNode(entry, 1, 2) : null;
            }
            if (item != null && AdviceFor(item) != FolderColorTone.Red) item.IsChecked = true;
        }
        UpdateProtectedParents();
        RefreshFolderDeleteBar();
    }

    private void FolderName_Click(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { DataContext: OrganizeNode node }) OpenFolderEntry(node);
        e.Handled = true;
    }

    private void OpenFolderEntry(OrganizeNode node)
    {
        if (node.IsClassifyGroupHeader || node.Dir.IsReparsePoint) return;
        if (!node.IsDirectoryNode) { ShowOrganizeItemDetail(node); return; }
        NavigateFolder(node);
    }

    private void OpenCleanHint_Click(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if (sender is FrameworkElement { DataContext: OrganizeNode { CanOpenCleanHint: true } node }
            && _organizeRows.Contains(node)) NavigateFolder(node, cleanOnly: true);
    }

    private async void NavigateFolder(OrganizeNode? target, FolderLocation? previous = null, bool cleanOnly = false)
    {
        var navigation = _navigation;
        int request = ++_folderRequest;
        var root = _root;
        if (target?.Dir.IsCachePartial == true && !target.Dir.IsReparsePoint)
        {
            // Probe a detached copy. The active drive or the entire tree may change during I/O.
            var source = target.Dir;
            var copy = new FileEntry { Name = source.Name, FullPath = source.FullPath, Kind = source.Kind, IsCachePartial = true };
            copy.Children.AddRange(source.ChildList);
            var temp = new OrganizeNode(copy, target.Id, target.Depth, target.Name);
            try { await Task.Run(() => HydratePartialCacheDirIfNeeded(temp)); }
            catch (Exception ex)
            {
                AppLog.Record("Organize", ex, "load cached directory");
                if (navigation == _navigation && request == _folderRequest) SetOrganizeNote("目录暂时无法读取，请重新扫描。");
                return;
            }
            if (request != _folderRequest || navigation != _navigation || root != _root) return;
            foreach (var child in copy.ChildList.Where(c => ReferenceEquals(c.Parent, copy)))
            {
                child.Parent = source;
                source.Children.Add(child);
            }
            source.IsCachePartial = false;
            target.InvalidateContentMetrics();
            _filterDrillChildren.Remove(target);
        }
        if (previous == null)
            navigation.Back.Push(new(navigation.Folder?.FullPath, _organizeColorFilter, _classifyView.Category,
                _classifyView.Search, OrganizeScrollOffset() ?? 0,
                (OrganizeGrid.SelectedItem as OrganizeNode)?.FullPath));
        else navigation.Back.Pop();
        StopFolderIndex();
        navigation.Folder = target;
        _organizeNote = "";
        _filterExpandedNodes.Clear();
        _organizeColorFilter = cleanOnly ? FolderColorTone.Green : previous?.Advice;
        _classifyView.Category = previous?.Category;
        _classifyView.Search = previous?.Search ?? "";
        RestoreTreeControls();
        RefreshOrganizeRows(restoreScrollOffset: previous?.Scroll ?? 0);
        if (previous?.Selection is { } selected)
            OrganizeGrid.SelectedItem = _organizeRows.FirstOrDefault(n => OrganizePathIsSame(n.FullPath, selected));
        OrganizeGrid.Focus();
    }

    private void FolderBack_Click(object sender, RoutedEventArgs e)
    {
        if (_navigation.Back.TryPeek(out var last)) NavigateFolder(ResolveFolder(last.Path), last);
    }


    private void FolderGrid_KeyDown(object sender, KeyEventArgs e)
    {
        var key = e.Key == Key.System ? e.SystemKey : e.Key;
        bool alt = Keyboard.Modifiers == ModifierKeys.Alt;
        if (key == Key.Back || alt && key == Key.Left) FolderBack_Click(sender, e);
        else if (alt && key == Key.Up && _navigation.Folder is { } folder)
            NavigateFolder(ResolveFolder(folder.Dir.Parent?.FullPath));
        else if (key == Key.Enter && OrganizeGrid.SelectedItem is OrganizeNode node
            && Keyboard.FocusedElement is not System.Windows.Controls.Primitives.ButtonBase) OpenFolderEntry(node);
        else return;
        e.Handled = true;
    }

    private void UpdateFolderPath()
    {
        var folder = _navigation.Folder;
        DockPanel.SetDock(TreeStats, folder != null ? Dock.Right : Dock.Left);
        TreeStats.Margin = new Thickness(folder == null ? 0 : 9, 0, 0, 0);
        FolderBack.Visibility = _navigation.Back.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        TreeTitle.Visibility = folder == null ? Visibility.Visible : Visibility.Collapsed;
        PathScroll.Visibility = folder != null ? Visibility.Visible : Visibility.Collapsed;
        if (ReferenceEquals(FolderPath.Tag, folder)) return;
        HideEntryTip();
        DismissPathFlyout();
        FolderPath.Tag = folder;
        FolderPath.Children.Clear();
        HiddenPaths.Children.Clear();
        PathFlyout.PlacementTarget = null;
        _crumbs.Clear();
        _firstVisibleFolder = 0;
        if (folder == null) return;
        var chain = new Stack<FileEntry>();
        for (var p = folder.Dir; p != null; p = p.Parent) chain.Push(p);
        foreach (var dir in chain)
        {
            var crumb = new Button { Content = dir == _root ? dir.FullPath.TrimEnd('\\') : dir.Name,
                ContentTemplate = (DataTemplate)FindResource("FolderCrumbLabel"),
                Style = (Style)FindResource("WorkButton"), Padding = new Thickness(6, 5, 6, 5),
                ToolTip = dir.FullPath, MaxWidth = dir == _root ? 84 : 210,
                FontWeight = dir == folder.Dir ? FontWeights.SemiBold : FontWeights.Normal };
            AutomationProperties.SetName(crumb, dir.FullPath);
            crumb.Click += (_, _) =>
            {
                DismissPathFlyout();
                if (dir != folder.Dir) NavigateFolder(ResolveFolder(dir.FullPath));
            };
            // Measure once with the window's font and style, not on each resize.
            FolderPath.Children.Add(crumb);
            crumb.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            _crumbs.Add((crumb, Math.Ceiling(crumb.DesiredSize.Width)));
        }
        ArrangeFolderPath();
        var tip = _crumbs[^1].Button;
        tip.RenderTransform = new TranslateTransform();
        UiMotion.To(tip.RenderTransform, TranslateTransform.XProperty, 5, 0, 130);
        UiMotion.To(tip, OpacityProperty, 0.55, 1, 115);
    }

    private readonly List<(Button Button, double Width)> _crumbs = new();
    private int _firstVisibleFolder;
    private readonly DispatcherTimer _pathLeaveDelay = new() { Interval = TimeSpan.FromMilliseconds(135) };

    private void PathScroll_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (e.WidthChanged && _crumbs.Count > 0) ArrangeFolderPath();
    }

    private void ArrangeFolderPath()
    {
        const double gap = 10, more = 32;
        double available = Math.Floor(PathScroll.ActualWidth) - 2;
        if (available <= 0 || _crumbs.Count < 2) return;
        DismissPathFlyout();
        double room = Math.Max(0, available - _crumbs[0].Width - gap);
        int last = _crumbs.Count - 1, first = 1;
        double required = _crumbs.Skip(1).Sum(x => x.Width + gap) - gap;
        if (required > room && last > 1)
        {
            room -= more + gap;
            // Leave room for the parent even when both trailing names need trimming.
            while (first < last && required > room)
            {
                if (first == last - 1 && room >= 150) break;
                required -= _crumbs[first++].Width + gap;
            }
            if (first == 1) room += more + gap;
        }

        bool changed = _firstVisibleFolder != first;
        if (changed)
        {
            _firstVisibleFolder = first;
            FolderPath.Children.Clear();
            HiddenPaths.Children.Clear();
            PathFlyout.PlacementTarget = null;
            FolderPath.Children.Add(_crumbs[0].Button);
        }
        if (changed && first > 1)
        {
            var overflow = new Button { Content = "…", Width = more, Padding = new Thickness(0, 5, 0, 5),
                HorizontalContentAlignment = HorizontalAlignment.Center, Style = (Style)FindResource("WorkButton") };
            AutomationProperties.SetName(overflow, Loc.IsEn ? "Parent folders" : "上级目录");
            overflow.MouseEnter += ShowPathFlyout;
            overflow.GotKeyboardFocus += ShowPathFlyout;
            overflow.Click += ShowPathFlyout;
            overflow.MouseLeave += PathFlyout_Leave;
            overflow.LostKeyboardFocus += PathFlyout_Leave;
            overflow.PreviewKeyDown += PathFlyout_KeyDown;
            PathFlyout.PlacementTarget = overflow;
            AddCrumb(overflow);
            for (int i = 1; i < first; i++)
            {
                _crumbs[i].Button.MaxWidth = 310;
                HiddenPaths.Children.Add(_crumbs[i].Button);
            }
        }
        for (int i = first; i <= last; i++)
        {
            var (button, natural) = _crumbs[i];
            double limit = room;
            if (i == last - 1) limit -= Math.Min(_crumbs[last].Width, room * .56) + gap;
            double width = Math.Max(0, Math.Min(natural, limit));
            button.MaxWidth = width;
            room -= width + gap;
            if (changed) AddCrumb(button);
        }
        void AddCrumb(Button button)
        {
            FolderPath.Children.Add(new TextBlock { Text = "›", Width = gap, FontSize = 17, TextAlignment = TextAlignment.Center,
                Foreground = ThemeService.Brush("TextMuted"), VerticalAlignment = VerticalAlignment.Center });
            FolderPath.Children.Add(button);
        }
    }

    private void ShowPathFlyout(object sender, RoutedEventArgs e)
    {
        if (HiddenPaths.Children.Count == 0) return;
        _pathLeaveDelay.Stop();
        if (!PathFlyout.IsOpen)
        {
            PathFlyout.IsOpen = true;
            UiMotion.To(PathSurface, OpacityProperty, 0, 1, 115);
            Deactivated += DismissPathFlyout;
            LocationChanged += DismissPathFlyout;
            _pathLeaveDelay.Tick += CheckPathFlyout;
        }
        if (e.RoutedEvent == Button.ClickEvent) HiddenPaths.Children[0].Focus();
    }

    private void PathFlyout_Leave(object sender, RoutedEventArgs e)
    {
        if (PathFlyout.IsOpen) _pathLeaveDelay.Start();
    }

    private void CheckPathFlyout(object? sender, EventArgs e)
    {
        _pathLeaveDelay.Stop();
        if (PathSurface.IsMouseOver || PathSurface.IsKeyboardFocusWithin ||
            PathFlyout.PlacementTarget is { IsMouseOver: true } or { IsKeyboardFocused: true }) return;
        DismissPathFlyout();
    }

    private void PathFlyout_KeyDown(object sender, KeyEventArgs e)
    {
        if (HiddenPaths.Children.Count == 0) return;
        if (e.Key == Key.Escape)
        {
            PathFlyout.PlacementTarget?.Focus();
            DismissPathFlyout();
        }
        else if (e.Key is Key.Down or Key.Up)
        {
            ShowPathFlyout(sender, e);
            int index = Keyboard.FocusedElement is Button button ? HiddenPaths.Children.IndexOf(button) : -1;
            int count = HiddenPaths.Children.Count;
            if (index < 0) index = e.Key == Key.Down ? 0 : count - 1;
            else index = (index + (e.Key == Key.Down ? 1 : -1) + count) % count;
            HiddenPaths.Children[index].Focus();
        }
        else return;
        e.Handled = true;
    }

    private void DismissPathFlyout(object? sender = null, EventArgs? e = null)
    {
        _pathLeaveDelay.Stop();
        _pathLeaveDelay.Tick -= CheckPathFlyout;
        Deactivated -= DismissPathFlyout;
        LocationChanged -= DismissPathFlyout;
        PathFlyout.IsOpen = false;
    }

    // Only the hovered row has live subscriptions. Recycling must not reassign a pending tip.
    private readonly DispatcherTimer _entryDelay = new() { Interval = TimeSpan.FromMilliseconds(450) };

    private void EntryName_Enter(object sender, MouseEventArgs e)
    {
        HideEntryTip();
        if (sender is not Button { DataContext: OrganizeNode } button || Mouse.LeftButton != MouseButtonState.Released) return;
        EntryTip.PlacementTarget = button;
        button.DataContextChanged += EntryName_Recycled;
        button.Unloaded += EntryName_Leave;
        Deactivated += HideEntryTip;
        LocationChanged += HideEntryTip;
        _entryDelay.Tick += ShowEntryTip;
        _entryDelay.Start();
    }

    private void ShowEntryTip(object? sender, EventArgs e)
    {
        _entryDelay.Stop();
        if (!IsActive || EntryTip.PlacementTarget is not Button { IsVisible: true, IsMouseOver: true, DataContext: OrganizeNode node })
        {
            HideEntryTip();
            return;
        }
        EntryTipPath.Text = node.FullPath;
        EntryTip.IsOpen = true;
        UiMotion.To(EntryTipSurface, OpacityProperty, 0, 1, 110);
    }

    private void EntryName_Leave(object sender, RoutedEventArgs e) => HideEntryTip();
    private void EntryName_Recycled(object sender, DependencyPropertyChangedEventArgs e) => HideEntryTip();
    private void EntryGrid_ScrollChanged(object sender, ScrollChangedEventArgs e)
    {
        if (e.VerticalChange != 0 || e.HorizontalChange != 0) HideEntryTip();
    }

    private void HideEntryTip(object? sender = null, EventArgs? e = null)
    {
        if (EntryTip?.PlacementTarget is not Button button) return;
        _entryDelay.Stop();
        _entryDelay.Tick -= ShowEntryTip;
        button.DataContextChanged -= EntryName_Recycled;
        button.Unloaded -= EntryName_Leave;
        Deactivated -= HideEntryTip;
        LocationChanged -= HideEntryTip;
        EntryTip.IsOpen = false;
        EntryTip.PlacementTarget = null;
        EntryTipPath.Text = "";
    }
}
