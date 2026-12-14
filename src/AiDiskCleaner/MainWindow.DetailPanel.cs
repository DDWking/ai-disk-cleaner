using System.ComponentModel;
using System.IO;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows;
using System.Windows.Controls;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;

namespace AiDiskCleaner;

/// <summary>项目详情始终使用当前扫描树的节点，和列表共享勾选、白名单及清理保护状态。</summary>
public partial class MainWindow
{
    private OrganizeNode? _detailTargetNode;
    private readonly Stack<OrganizeNode> _detailHistory = new();
    private IInputElement? _detailReturnFocus;

    private void ShowOrganizeItemDetail(OrganizeNode node)
    {
        if (node.IsClassifyGroupHeader) return;
        if (_detailTargetNode == null) _detailReturnFocus = Keyboard.FocusedElement;
        _detailHistory.Clear();
        DisplayDetailNode(node);
        OrganizeItemDetailPanel.Visibility = Visibility.Visible;
        ItemDetailCard.Focus();
    }

    private void DisplayDetailNode(OrganizeNode node)
    {
        HookDetailNode(node);
        DetailBackBtn.Visibility = _detailHistory.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
        DetailTitleText.Text = node.DisplayName;
        DetailPathText.Text = node.FullPath;
        DetailCopyBtn.Tag = DetailOpenBtn.Tag = node.FullPath;
        DetailItemIcon.Data = (Geometry)FindResource(node.IsDirectoryNode ? "IconFolder" : "IconFileLines");
        DetailItemIcon.StrokeThickness = node.IsDirectoryNode ? 1.1 : 0;
        if (node.IsDirectoryNode) DetailItemIcon.Fill = new SolidColorBrush(Color.FromRgb(255, 202, 102));
        else DetailItemIcon.SetResourceReference(System.Windows.Shapes.Shape.FillProperty, "TextDim");
        DetailTotalSizeText.Text = node.Dir.SizeText;
        var modified = node.Dir.Modified;
        DetailModifiedText.Text = modified == DateTime.MinValue ? "—" : modified.Date == DateTime.Today
            ? $"今天 {modified:HH:mm}" : modified.Date == DateTime.Today.AddDays(-1) ? $"昨天 {modified:HH:mm}" : node.Dir.ModifiedText;
        double share = _volumeUsed > 0 ? 100d * node.Size / _volumeUsed : 0;
        var drive = Path.GetPathRoot(node.FullPath)?.TrimEnd('\\', ':');
        DetailUsageBar.Value = Math.Clamp(share, 0, 100);
        DetailUsageBar.Visibility = DetailUsageText.Visibility = _volumeUsed > 0 && !string.IsNullOrWhiteSpace(drive)
            ? Visibility.Visible : Visibility.Collapsed;
        string ratio = share is > 0 and < 0.1 ? "不足 0.1%" : $"{share:0.0}%";
        DetailUsageText.Text = $"占 {drive} 盘已用空间的 {ratio}";

        const int limit = 24;
        var children = node.ExpandDir.ChildList.Where(c => !c.IsFilesGroup && !c.IsReparsePoint &&
            !OrganizeNode.IsProgramComponent(c) && !string.IsNullOrWhiteSpace(c.FullPath));
        int count = children.Count();
        DetailEntriesList.ItemsSource = children.OrderByDescending(c => c.Size).ThenBy(c => c.Name, StringComparer.CurrentCultureIgnoreCase).Take(limit).ToArray();
        DetailCountMetricText.Text = count > limit ? $"包含 {count:N0} 项 · 按大小显示前 {limit} 项" : $"包含 {count:N0} 项";
        DetailCountMetricText.Visibility = count == 0 ? Visibility.Collapsed : Visibility.Visible;
        PopulateDetailPanel(node);
        ItemDetailScroll.ScrollToTop();
    }

    private void DetailChild_Click(object sender, RoutedEventArgs e)
    {
        if (_detailTargetNode is not { } parent || sender is not FrameworkElement { DataContext: FileEntry child }) return;
        // 通过树的正常展开逻辑建立父子关系，避免预览过的子目录被当成独立入口跳过。
        if (!_organizeByDir.TryGetValue(child, out var target))
        {
            if (child.IsDirectory)
            {
                Materialize(parent, FolderOrganize.MaxMaterializePerNode);
                if (!_organizeByDir.TryGetValue(child, out target))
                {
                    // 已达到目录树上限时仍允许查看扫描结果，但不创建超出上限的清理目标。
                    DetailSummaryText.Text = "目录树已达显示上限，可在资源管理器中查看此目录。";
                    return;
                }
            }
            else target = CreateOrganizeFileNode(child, parent.Depth + 1, parent.Level + 1);
            UpdateProtectedParents();
            RefreshFolderDeleteBar();
        }
        if (ReferenceEquals(parent, target)) return;
        _detailHistory.Push(parent);
        DisplayDetailNode(target);
        ItemDetailCard.Focus();
    }

    private void DetailBack_Click(object sender, RoutedEventArgs e)
    {
        if (_detailHistory.TryPop(out var previous)) DisplayDetailNode(previous);
        ItemDetailCard.Focus();
    }

    private void ItemDetail_KeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key != Key.Escape) return;
        e.Handled = true;
        CloseOrganizeItemDetail();
    }

    private void ItemDetailBackdrop_Click(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        CloseOrganizeItemDetail();
    }

    private void CloseOrganizeItemDetail()
    {
        if (_detailTargetNode == null) return;
        HookDetailNode(null);
        _detailHistory.Clear();
        DetailEntriesList.ItemsSource = null;
        OrganizeItemDetailPanel.Visibility = Visibility.Collapsed;
        if (_detailReturnFocus is UIElement { IsVisible: true, IsEnabled: true } previous) previous.Focus();
        else OrganizeGrid.Focus();
        _detailReturnFocus = null;
    }

    private void HookDetailNode(OrganizeNode? node)
    {
        if (ReferenceEquals(_detailTargetNode, node)) return;
        if (_detailTargetNode != null)
            _detailTargetNode.PropertyChanged -= OnDetailNodePropertyChanged;
        _detailTargetNode = node;
        if (_detailTargetNode != null)
            _detailTargetNode.PropertyChanged += OnDetailNodePropertyChanged;
    }

    private void OnDetailNodePropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName is nameof(OrganizeNode.IsChecked) or nameof(OrganizeNode.IsKeptByUser)
            or nameof(OrganizeNode.ContainsProtectedItem) or nameof(OrganizeNode.ColorTone)
            or nameof(OrganizeNode.ColorBadgeTip))
        {
            if (Dispatcher.CheckAccess())
                RefreshOrganizeItemDetail();
            else
                Dispatcher.BeginInvoke(RefreshOrganizeItemDetail);
        }
    }

    private void RefreshOrganizeItemDetail()
    {
        if (OrganizeItemDetailPanel?.Visibility == Visibility.Visible && _detailTargetNode != null)
            PopulateDetailPanel(_detailTargetNode);
    }

    private void PopulateDetailPanel(OrganizeNode node)
    {
        var action = GetWhitelistAction(node.FullPath);
        var tone = AdviceFor(node);
        var kept = action.IsListed || node.IsKeptByUser;
        var protectedItem = tone == FolderColorTone.Red || kept;
        DetailRiskTextBadge.Text = kept ? "白名单" : node.ContainsProtectedItem ? "含保护项" : tone switch
        {
            FolderColorTone.Green => "可清理",
            FolderColorTone.Suggested => OrganizeNode.SuggestionLabel,
            FolderColorTone.Red => "保护",
            _ => "待看"
        };
        bool canClean = !protectedItem && tone == FolderColorTone.Green;
        DetailRiskIcon.Data = (Geometry)FindResource(protectedItem ? "IconShieldOutline" : canClean ? "IconCheckmark" : "IconInfo");
        DetailRiskIcon.Fill = canClean ? null : (Brush)FindResource("TextDim");
        DetailRiskIcon.Stroke = canClean ? (Brush)FindResource("BrandAccent") : null;
        DetailRiskIcon.StrokeThickness = canClean ? 1.7 : 0;
        _classifyView.ByPath.TryGetValue(CleanListSnapshot.NormPath(node.FullPath), out var item);
        DetailSourceTextBadge.Text = node.IsAiAnnotated || item?.FromAi == true ? "AI 研判" : "本地扫描";
        var category = CategoryFor(node);
        DetailCategoryText.Text = _classifyCachedCats.FirstOrDefault(c => c.Id.Equals(category, StringComparison.OrdinalIgnoreCase))?.Name
            ?? (string.IsNullOrWhiteSpace(node.PurposeCategory) ? node.Dir.KindText : node.PurposeCategory);
        DetailPurposeText.Text = node.DisplayOrClassifyReasonLine;
        if (string.IsNullOrWhiteSpace(DetailPurposeText.Text)) DetailPurposeText.Text = item?.AiReason ?? "";
        DetailPurposeText.Visibility = string.IsNullOrWhiteSpace(DetailPurposeText.Text) ? Visibility.Collapsed : Visibility.Visible;
        string advice = kept ? "此项已加入白名单，不参与清理。"
            : node.ContainsProtectedItem ? "包含受保护的子项，请展开目录后单独检查。"
            : node.IsSelectionProtected ? node.SelectionNote
            : node.ColorBadgeTip;
        if (string.IsNullOrWhiteSpace(advice) || advice == DetailPurposeText.Text)
            advice = protectedItem ? "建议保留此项。" : "请核对用途及内容，确认不再需要后再清理。";
        DetailSummaryText.Text = advice;
        DetailKeepBtn.Content = action.Label;
        DetailKeepBtn.ToolTip = action.Tip;
        DetailCheckBtn.Content = node.IsChecked ? "取消勾选" : node.HasSuggestion ? "勾选整个目录" : "勾选此项";
        DetailCheckBtn.IsEnabled = !protectedItem && !FolderDelete.IsBusy;
        DetailCheckBtn.ToolTip = protectedItem ? advice : null;
    }

    private (string Label, string Tip, bool IsListed) GetWhitelistAction(string? path)
    {
        var covering = _keepStore.FindCoveringEntry(path);
        if (covering == null)
            return ("加入白名单", "后续 AI 清理分析会跳过此项及其子项", false);
        if (string.Equals(covering.Path, PersistentKeepStore.NormalizePath(path), StringComparison.OrdinalIgnoreCase))
            return ("移出白名单", $"将此项移出白名单：{covering.Path}", true);
        return ("将上级目录移出白名单", $"将上级目录移出白名单，影响其下所有子项：{covering.Path}", true);
    }

    private void ToggleKeepForPath(string? path, string? note = null)
    {
        if (FolderDelete.IsBusy) return;
        string clean = PersistentKeepStore.NormalizePath(path);
        if (clean.Length == 0) return;

        var covering = _keepStore.FindCoveringEntry(clean);
        if (covering != null)
        {
            if (_keepStore.Remove(covering.Path))
            {
                bool isAncestor = !string.Equals(covering.Path, clean, StringComparison.OrdinalIgnoreCase);
                string removedName = Path.GetFileName(covering.Path);
                if (string.IsNullOrEmpty(removedName)) removedName = covering.Path;
                SetOrganizeNote(isAncestor
                    ? $"已将上级目录移出白名单：{removedName}"
                    : $"已移出白名单：{removedName}");
            }
        }
        else
        {
            _keepStore.Add(clean, note);
            SetOrganizeNote("已加入白名单，后续 AI 清理分析会跳过此项及其子项");
        }

        RefreshWhitelistUi();
    }

    private void RefreshWhitelistUi()
    {
        StopFolderIndex();
        _navigation.Indexed.Clear();
        foreach (var cached in _driveCache.Values) cached.View?.Navigation.Indexed.Clear();
        SyncKeepStateToOrganizeNodes();
        RefreshKeptPathsUi();
        RefreshOrganizeRows();
        RefreshOrganizeItemDetail();
        SaveActiveDriveToCache();
    }

    private void CloseOrganizeDetail_Click(object sender, RoutedEventArgs e)
        => CloseOrganizeItemDetail();

    private void OrgDetailOpenPath_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement { Tag: string path } || string.IsNullOrWhiteSpace(path)) return;
        var res = ShellReveal.Reveal(path);
        if (!res.Ok && res.Kind != RevealKind.NoPath)
            SetOrganizeNote(res.Message);
    }

    private void OrgDetailCopyPath_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement { Tag: string path } || string.IsNullOrWhiteSpace(path)) return;
        try
        {
            Clipboard.SetText(path);
            SetOrganizeNote(Loc.CopyPath);
        }
        catch (Exception ex)
        {
            AppLog.Record("Organize", ex, "detail copy path");
        }
    }

    private void DetailLocate_Click(object sender, RoutedEventArgs e)
    {
        if (_detailTargetNode is not { } target) return;
        CloseOrganizeItemDetail();
        if (_organizeRows.Contains(target))
            SelectOrganizeRow(target, alreadyInCurrentView: true);
        else
        {
            var result = RevealOrganizeFolder(target.Dir);
            if (result.Kind != OrganizeRevealKind.Located)
                SetOrganizeNote(result.Kind == OrganizeRevealKind.Partial ? "已定位到最近的上级目录" : "目录树中未找到此项");
        }
    }

    private void DetailKeep_Click(object sender, RoutedEventArgs e)
    {
        if (_detailTargetNode != null)
            ToggleKeepForPath(_detailTargetNode.FullPath, _detailTargetNode.DisplayName);
    }
}
