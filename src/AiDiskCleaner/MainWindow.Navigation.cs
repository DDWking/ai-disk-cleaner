using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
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
        FolderPath.Tag = folder;
        FolderPath.Children.Clear();
        if (folder == null) return;
        var chain = new Stack<FileEntry>();
        for (var p = folder.Dir; p != null; p = p.Parent) chain.Push(p);
        foreach (var dir in chain)
        {
            if (FolderPath.Children.Count != 0)
                FolderPath.Children.Add(new TextBlock { Text = "›", FontSize = 17, Foreground = ThemeService.Brush("TextMuted"), VerticalAlignment = VerticalAlignment.Center });
            var crumb = new Button { Content = dir == _root ? dir.FullPath.TrimEnd('\\') : dir.Name,
                Style = (Style)FindResource("WorkButton"), Padding = new Thickness(6, 5, 6, 5),
                ToolTip = dir.FullPath, MaxWidth = 210, FontWeight = dir == folder.Dir ? FontWeights.SemiBold : FontWeights.Normal };
            crumb.Click += (_, _) => { if (dir != folder.Dir) NavigateFolder(ResolveFolder(dir.FullPath)); };
            FolderPath.Children.Add(crumb);
        }
        Dispatcher.BeginInvoke(DispatcherPriority.Loaded, new Action(PathScroll.ScrollToRightEnd));
    }
}
