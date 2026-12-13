using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;

namespace AiDiskCleaner;

public partial class MainWindow
{
    private bool HasTreeFilter => _organizeColorFilter.HasValue || _classifyView.Category != null || _classifyView.Search.Length != 0;
    private DispatcherTimer? _searchDelay;
    private bool _restoringTree;

    private void RestoreTreeControls()
    {
        if (TreeSearch == null) return;
        _searchDelay?.Stop();
        _restoringTree = true;
        try { TreeSearch.Text = _classifyView.Search; }
        finally { _restoringTree = false; }
        UpdateSortLabels();
        RefreshScanStamp();
    }

    private void RefreshScanStamp()
    {
        ScanStamp.Text = _classifyView.ScannedAt is DateTime at
            ? (Loc.IsEn ? $"Scanned {at:HH:mm}" : $"扫描于 {at:HH:mm}")
            : (Loc.IsEn ? "Scan info" : "扫描信息");
        RescanLabel.Text = _root == null ? (Loc.IsEn ? "Scan" : "开始扫描") : (Loc.IsEn ? "Rescan" : "重新扫描");
    }

    private void ShowTaskProgress(string label, string counters, double percent)
    {
        ScanProgressText.Text = label;
        ScanProgressText.ToolTip = label;
        TaskCounters.Text = counters;
        ScanProgressBar.IsIndeterminate = percent < 0;
        ScanProgressBar.Value = Math.Clamp(percent, 0, 100);
        ScanProgressPanel.Visibility = Visibility.Visible;
    }

    private void ShowScanProgress(int percent, int files, string? directory)
    {
        var label = Loc.IsEn ? "Scanning" : "正在扫描";
        var count = Loc.IsEn ? $"{files:N0} files" : $"{files:N0} 个文件";
        ShowTaskProgress($"{label}  {directory}", percent < 0 ? count : $"{count}  ·  {percent}%", percent);
    }

    private void ShowAnalysisProgress(string step, int done = 0, int total = 0)
    {
        ShowTaskProgress(step, total > 0 ? $"{done:N0} / {total:N0}" : "", total > 0 ? 100d * done / total : -1);
    }

    private void SetTopScanBeam(bool visible, int percent = -1)
    {
        if (_agentBusy) return;
        if (!visible)
        {
            ScanProgressPanel.Visibility = Visibility.Collapsed;
            ScanProgressBar.IsIndeterminate = false;
            return;
        }
        var label = _loadingDrive ? (Loc.IsEn ? "Loading drive" : "正在加载磁盘") : (Loc.IsEn ? "Refreshing drive" : "正在更新磁盘数据");
        ShowTaskProgress(label, percent >= 0 ? $"{percent}%" : "", percent);
    }

    private void TreeSearch_Changed(object sender, TextChangedEventArgs e)
    {
        bool empty = TreeSearch.Text.Length == 0;
        SearchHint.Visibility = empty ? Visibility.Visible : Visibility.Collapsed;
        ClearTreeSearch.Visibility = empty ? Visibility.Hidden : Visibility.Visible;
        if (_restoringTree) return;
        if (_searchDelay == null)
        {
            _searchDelay = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(160) };
            _searchDelay.Tick += (_, _) => CommitTreeSearch();
        }
        _searchDelay.Stop();
        if (empty) CommitTreeSearch();
        else _searchDelay.Start();
    }

    private void CommitTreeSearch()
    {
        _searchDelay?.Stop();
        string value = TreeSearch.Text.Trim();
        if (value == _classifyView.Search) return;
        _classifyView.Search = value;
        ApplyTreeFilter();
    }

    private void TreeSearch_KeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Escape) TreeSearch.Clear();
        else if (e.Key == Key.Enter) CommitTreeSearch();
        else return;
        e.Handled = true;
    }

    private void ClearTreeSearch_Click(object sender, RoutedEventArgs e)
    {
        TreeSearch.Clear();
        TreeSearch.Focus();
    }

    private void ApplyTreeFilter()
    {
        foreach (var n in _organizeAll)
            if (n.IsExpanded) n.Collapse();
        _filterExpandedNodes.Clear();
        RefreshOrganizeRows(restoreScrollOffset: 0);
    }

    private void SetCategoryFilter(string? id)
    {
        _classifyView.Category = _classifyView.Category == id ? null : id;
        ApplyTreeFilter();
    }

    private void ResetCategory_Click(object sender, RoutedEventArgs e) => SetCategoryFilter(null);

    // Even an unexpanded child on the whitelist must prevent a recursive parent deletion.
    private void UpdateProtectedParents()
    {
        var protectedParents = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        void IncludeParents(string path)
        {
            var key = OrganizeNormalizePath(path);
            for (int end = key.LastIndexOf('\\'); end > 2; end = key.LastIndexOf('\\', end - 1))
                if (!protectedParents.Add(key[..end])) break;
        }
        foreach (var entry in _keepStore.ListAll()) IncludeParents(entry.Path);
        foreach (var n in _organizeAll)
        {
            if (n.IsCacheDiscovery)
            {
                bool blocked = false;
                for (var dir = n.Dir.Parent; dir != null; dir = dir.Parent)
                {
                    if (!_organizeByDir.TryGetValue(dir, out var parent)) continue;
                    if (parent.IsKeptByUser || parent.IsSelectionProtected || parent.ColorTone == FolderColorTone.Red)
                    {
                        blocked = true;
                        break;
                    }
                }
                n.SetUnderProtectedFolder(blocked);
            }
            if (n.IsSelectionProtected || n.ColorTone == FolderColorTone.Red) IncludeParents(n.FullPath);
        }
        foreach (var n in _organizeAll)
        {
            n.ContainsProtectedItem = protectedParents.Contains(OrganizeNormalizePath(n.FullPath));
            if (n.IsChecked && AdviceFor(n) == FolderColorTone.Red) n.IsChecked = false;
        }
    }

    private static FolderColorTone AdviceFor(OrganizeNode n) => n.IsKeptByUser || n.IsSelectionProtected || n.ContainsProtectedItem
        ? FolderColorTone.Red : n.HasSuggestion ? FolderColorTone.Suggested
        : n.ColorTone == FolderColorTone.Neutral ? FolderColorTone.Yellow : n.ColorTone;

    private string CategoryFor(OrganizeNode n)
    {
        if (_classifyView.ByPath.TryGetValue(CleanListSnapshot.NormPath(n.FullPath), out var item)) return item.CategoryId;
        if (!_classifyView.LocalCategories.TryGetValue(n, out var id))
        {
            id = FolderClassificationService.SuggestCategoryByName(n.Name, _classifyCachedCats);
            _classifyView.LocalCategories[n] = id;
        }
        return id;
    }

    // 展开或预览创建的文件行只属于父目录，不能成为全局分类和搜索的独立入口。
    private bool IsFilterCandidate(OrganizeNode n) => n.IsDirectoryNode && !_filterDrillOnlyNodes.Contains(n) && !n.IsClassifyGroupHeader;

    private bool MatchesAdvice(OrganizeNode n) => MatchesAdvice(n, _organizeColorFilter);

    private static bool MatchesAdvice(OrganizeNode n, FolderColorTone? filter)
    {
        if (filter is not { } tone) return true;
        if (AdviceFor(n) != tone) return false;
        return tone != FolderColorTone.Yellow || n.IsAiAnnotated || n.Children.Count == 0 || !IsSystemContainerPath(n.FullPath);
    }

    private bool MatchesTreeFilter(OrganizeNode n)
    {
        if (!IsFilterCandidate(n) || !MatchesAdvice(n)) return false;
        if (_classifyView.Category is { } id && !id.Equals(CategoryFor(n), StringComparison.OrdinalIgnoreCase)) return false;
        string q = _classifyView.Search;
        return q.Length == 0 || n.FullPath.Contains(q, StringComparison.OrdinalIgnoreCase)
            || n.DisplayName.Contains(q, StringComparison.OrdinalIgnoreCase)
            || n.DisplayOrClassifyReasonLine.Contains(q, StringComparison.OrdinalIgnoreCase)
            || (n.HasSuggestion && (OrganizeNode.SuggestionLabel.Contains(q, StringComparison.OrdinalIgnoreCase)
                || n.ReviewSummary.Contains(q, StringComparison.OrdinalIgnoreCase)));
    }

    // Collapse overlapping results by path, without comparing every pair of nodes.
    private static IEnumerable<OrganizeNode> TopLevelMatches(IEnumerable<OrganizeNode> nodes)
    {
        var paths = new Dictionary<string, OrganizeNode>(StringComparer.OrdinalIgnoreCase);
        foreach (var node in nodes) paths.TryAdd(OrganizeNormalizePath(node.FullPath), node);
        var keys = paths.Keys.ToHashSet(StringComparer.OrdinalIgnoreCase);
        return paths.Where(p => !OrganizeBucket.HasAncestorIn(p.Key, keys)).Select(p => p.Value);
    }

    private IEnumerable<OrganizeNode> SortSiblings(IEnumerable<OrganizeNode> items)
    {
        var byName = StringComparer.CurrentCultureIgnoreCase;
        var sorted = _classifyView.SortByName
            ? (_classifyView.Ascending ? items.OrderBy(n => n.DisplayName, byName) : items.OrderByDescending(n => n.DisplayName, byName))
            : (_classifyView.Ascending ? items.OrderBy(n => n.Size) : items.OrderByDescending(n => n.Size));
        return sorted.ThenBy(n => n.FullPath, StringComparer.OrdinalIgnoreCase);
    }

    private void SortTree_Click(object sender, RoutedEventArgs e)
    {
        bool name = sender == SortTreeName;
        _classifyView.Ascending = name != _classifyView.SortByName ? name : !_classifyView.Ascending;
        _classifyView.SortByName = name;
        UpdateSortLabels();
        RefreshOrganizeRows(restoreScrollOffset: 0);
    }

    private void UpdateSortLabels()
    {
        string arrow = _classifyView.Ascending ? " ↑" : " ↓";
        SortTreeName.Content = (Loc.IsEn ? "Name" : "名称") + (_classifyView.SortByName ? arrow : " ↕");
        SortTreeSize.Content = (Loc.IsEn ? "Size" : "大小") + (_classifyView.SortByName ? " ↕" : arrow);
    }

    private void FoldTree_Click(object sender, RoutedEventArgs e)
    {
        if (_organizeRows.Any(n => n.IsExpanded))
        {
            ApplyTreeFilter();
            return;
        }
        int budget = _organizeRows.Count;
        foreach (var n in _organizeRows.Where(n => n.CanExpand).ToList())
        {
            if (FolderOrganize.RowBudgetReached(budget)) break;
            if (!n.ChildrenLoaded) Materialize(n, FolderOrganize.MaxMaterializePerNode);
            if (n.Children.Count == 0) continue;
            if (HasTreeFilter) _filterExpandedNodes.Add(n);
            n.Expand();
            budget += n.Children.Count;
        }
        RefreshOrganizeRows();
    }

    private void Density_Click(object sender, RoutedEventArgs e)
    {
        bool compact = !Equals(OrganizeGrid.Tag, "compact");
        OrganizeGrid.Tag = compact ? "compact" : null;
        OrganizeGrid.MinRowHeight = compact ? 36 : 56;
        DensityButton.ToolTip = compact ? (Loc.IsEn ? "Normal rows" : "标准行距") : (Loc.IsEn ? "Compact rows" : "紧凑行距");
    }

    private void RowMenu_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not Button { DataContext: OrganizeNode n } button) return;
        _organizeMenuNode = n;
        OrganizeGrid.SelectedItem = n;
        var menu = OrganizeGrid.ContextMenu;
        menu.PlacementTarget = button;
        menu.Placement = PlacementMode.Bottom;
        menu.IsOpen = true;
    }

    private void OpenWhitelist_Click(object sender, RoutedEventArgs e)
    {
        OpenSettingsFromOrganize();
        ShowSettingsTab(general: true);
        Dispatcher.BeginInvoke(DispatcherPriority.Loaded, new Action(() => KeptPathsTitle.BringIntoView()));
    }

    private void SelectListed_Click(object sender, RoutedEventArgs e)
    {
        if (_folderDeleteService.IsBusy) return;
        foreach (var n in _organizeRows)
            if (AdviceFor(n) == FolderColorTone.Green) n.IsChecked = SelectListed.IsChecked == true;
        OrganizeSelect_Click(sender, e);
    }

    private sealed record SideRow(Button Button, TextBlock Caption, TextBlock Count, TextBlock Capacity);
    private readonly Dictionary<string, SideRow> _sideRows = new(StringComparer.OrdinalIgnoreCase);

    private void UpdateSideRow(StackPanel parent, string key, string caption, string icon,
        int count, long? bytes, bool active, Action select)
    {
        if (!_sideRows.TryGetValue(key, out var row))
        {
            var body = new DockPanel();
            var glyph = new System.Windows.Shapes.Path
            {
                Data = (Geometry)FindResource(icon), Stretch = Stretch.Uniform,
                Width = 15, Height = 15, Margin = new Thickness(0, 0, 9, 0)
            };
            glyph.SetBinding(System.Windows.Shapes.Shape.FillProperty, new System.Windows.Data.Binding("Foreground")
                { RelativeSource = new System.Windows.Data.RelativeSource(System.Windows.Data.RelativeSourceMode.FindAncestor, typeof(Button), 1) });
            body.Children.Add(glyph);
            var capacity = new TextBlock { Style = (Style)FindResource("ToolLabel") };
            DockPanel.SetDock(capacity, Dock.Right);
            body.Children.Add(capacity);
            var number = new TextBlock { Style = (Style)FindResource("ToolLabel"), Margin = new Thickness(5, 0, 0, 0) };
            DockPanel.SetDock(number, bytes == null ? Dock.Right : Dock.Left);
            var title = new TextBlock { VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis };
            if (bytes != null) body.Children.Add(title);
            body.Children.Add(number);
            if (bytes == null) body.Children.Add(title);
            var button = new Button { Style = (Style)FindResource("SideFilter"), Content = body, Tag = key };
            button.Click += (_, _) => select();
            parent.Children.Add(button);
            _sideRows.Add(key, row = new SideRow(button, title, number, capacity));
        }
        row.Caption.Text = caption;
        row.Count.Text = count.ToString("N0");
        row.Capacity.Text = bytes is long size ? FileEntry.FormatSize(size) : "";
        row.Button.ToolTip = $"{caption}  {count:N0}  {row.Capacity.Text}";
        row.Button.IsEnabled = active || count > 0 || key == "all";
        if (active) row.Button.SetResourceReference(BackgroundProperty, "BrandAccentSoft");
        else row.Button.ClearValue(BackgroundProperty);
        row.Button.SetResourceReference(ForegroundProperty, active ? "BrandAccent" : "Text");
        row.Button.FontWeight = active ? FontWeights.SemiBold : FontWeights.Normal;
    }

    private void UpdateColorFilterButtons()
    {
        if (CategoryFilters == null) return;
        if (_classifyCachedCats.Count == 0) RefreshClassifyCategoryMemo();
        var candidates = _organizeAll.Where(IsFilterCandidate).ToList();
        void Advice(string key, string caption, string icon, FolderColorTone? tone)
        {
            var roots = tone == null ? _organizeRoots : TopLevelMatches(candidates.Where(n => MatchesAdvice(n, tone))).ToList();
            long bytes = tone == null ? _root?.Size ?? 0 : roots.Sum(n => n.Size);
            UpdateSideRow(OrganizeFilterBar, key, caption, icon, roots.Count, bytes,
                _organizeColorFilter == tone, () => SetColorFilter(tone));
        }
        Advice("all", Loc.IsEn ? "All" : "全部", "IconApps", null);
        Advice("green", Loc.IsEn ? "Clean" : "可清理", "IconTrash", FolderColorTone.Green);
        Advice("suggested", OrganizeNode.SuggestionLabel, "IconFolderOpen", FolderColorTone.Suggested);
        _sideRows["suggested"].Button.ToolTip = Loc.IsEn
            ? "Total folder size. Only some contents may need attention."
            : "显示相关文件夹的总占用，实际可释放空间取决于保留哪些内容。";
        Advice("yellow", Loc.IsEn ? "Review" : "待看", "IconEye", FolderColorTone.Yellow);
        Advice("red", Loc.IsEn ? "Protected" : "保护", "IconShieldOutline", FolderColorTone.Red);
        var counts = candidates.Where(MatchesAdvice).GroupBy(CategoryFor, StringComparer.OrdinalIgnoreCase)
            .ToDictionary(g => g.Key, g => TopLevelMatches(g).Count(), StringComparer.OrdinalIgnoreCase);
        var categories = _classifyCachedCats.Where(c => c.Enabled).Select(c => (c.Id, c.Name))
            .Append((Id: ClassifyCategoryRule.KeepId, Name: Loc.IsEn ? "Other" : "未归类")).ToList();
        if (!CategoryFilters.Children.OfType<Button>().Select(b => b.Tag as string).SequenceEqual(categories.Select(c => "cat:" + c.Id)))
        {
            foreach (var b in CategoryFilters.Children.OfType<Button>()) _sideRows.Remove((string)b.Tag);
            CategoryFilters.Children.Clear();
        }
        foreach (var (id, name) in categories)
        {
            string icon = id switch { "games" => "IconApps", "media" => "IconEye", "dev" => "IconDriveOutline",
                "docs" => "IconFileLines", "installers" => "IconFolderOpen", _ => "IconFolderOutline" };
            UpdateSideRow(CategoryFilters, "cat:" + id, name, icon, counts.GetValueOrDefault(id), null,
                _classifyView.Category == id, () => SetCategoryFilter(id));
        }
        ResetCategory.Visibility = _classifyView.Category == null ? Visibility.Collapsed : Visibility.Visible;
        WhitelistTotal.Text = _keepStore.ListAll().Count.ToString("N0");
        TreeTitle.Text = Loc.IsEn ? "Folders" : "目录树";
        var visible = _organizeRows.Where(n => !n.IsCoveredByAncestor).ToList();
        TreeStats.Text = (Loc.IsEn ? $"{_organizeRows.Count:N0} items" : $"{_organizeRows.Count:N0} 项") + "  ·  " + FileEntry.FormatSize(visible.Sum(n => n.Size));
        FoldTree.IsEnabled = _organizeRows.Any(n => n.CanExpand || n.IsExpanded);
        FoldTree.ToolTip = _organizeRows.Any(n => n.IsExpanded) ? (Loc.IsEn ? "Collapse all" : "全部收起") : (Loc.IsEn ? "Expand one level" : "展开一级");
    }
}
