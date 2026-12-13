using System.ComponentModel;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;

namespace AiDiskCleaner;

public sealed record DetailEntryRow(string DisplayPath, string FullPath, string SizeText, bool IsDirectory);

/// <summary>
/// 「按文件夹删除」页右侧可折叠、可拖拽的项目详情卡片面板。
/// 支持打开资源管理器、复制路径、定位和管理白名单；
/// 复选框勾选由 MainWindow.FolderDelete.cs 单独接管，确保职责边界清晰。
/// </summary>
public partial class MainWindow
{
    private OrganizeNode? _detailTargetNode;

    private void ShowOrganizeItemDetail(OrganizeNode node)
    {
        if (OrganizeItemDetailPanel == null || OrganizeDetailSplitter == null) return;
        if (node.IsClassifyGroupHeader) return;

        bool opening = OrganizeItemDetailPanel.Visibility != Visibility.Visible;
        bool switching = !ReferenceEquals(node, _detailTargetNode);
        HookDetailNode(node);
        PopulateDetailPanel(node);

        if (OrganizeReportSplitterCol != null)
            OrganizeReportSplitterCol.Width = new GridLength(5);
        if (OrganizeReportCol != null)
        {
            OrganizeReportCol.MinWidth = 280;
            if (OrganizeReportCol.Width.Value < 280)
                OrganizeReportCol.Width = new GridLength(320);
        }

        OrganizeDetailSplitter.Visibility = Visibility.Visible;
        OrganizeItemDetailPanel.Visibility = Visibility.Visible;
        if (opening)
            AnimateSlideFadeIn(OrganizeItemDetailPanel, offsetX: 12, offsetY: 0, durationMs: 200, fromOpacity: 0.55);
        else if (switching && OrganizeItemDetailPanel.Child is FrameworkElement content)
            AnimateOpacityBloom(content, 0.65, 110);
        Dispatcher.BeginInvoke(() => ApplyOrganizeColumnPriority(OrganizeContentWidth()));
    }

    private void CloseOrganizeItemDetail()
    {
        HookDetailNode(null);
        if (OrganizeItemDetailPanel != null) OrganizeItemDetailPanel.Visibility = Visibility.Collapsed;
        if (OrganizeDetailSplitter != null) OrganizeDetailSplitter.Visibility = Visibility.Collapsed;
        if (OrganizeReportSplitterCol != null) OrganizeReportSplitterCol.Width = new GridLength(0);
        if (OrganizeReportCol != null)
        {
            OrganizeReportCol.MinWidth = 0;
            OrganizeReportCol.Width = new GridLength(0);
        }
        Dispatcher.BeginInvoke(() => ApplyOrganizeColumnPriority(OrganizeContentWidth()));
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
        if (e.PropertyName is nameof(OrganizeNode.IsChecked) or nameof(OrganizeNode.IsKeptByUser))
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
        if (DetailTitleText != null)
            DetailTitleText.Text = node.DisplayName;

        if (DetailRiskTextBadge != null)
        {
            DetailRiskTextBadge.Text = node.IsAiAnnotated && !string.IsNullOrWhiteSpace(node.ColorBadgeText)
                ? node.ColorBadgeText
                : node.IsClassifySortedItem && !string.IsNullOrWhiteSpace(node.ClassifyBadgeText)
                    ? node.ClassifyBadgeText
                    : node.ColorToneKey switch
                    {
                        "Green" => Loc.AiReportRecommend,
                        "Yellow" => Loc.AiReportConsider,
                        "Red" => Loc.AiReportKeep,
                        _ => "常规目录",
                    };
        }

        if (DetailSourceTextBadge != null)
        {
            bool classifiedByAi = node.IsClassifySortedItem &&
                _classifyItemsById.TryGetValue(node.ClassifyItemId, out var item) && item.FromAi;
            string src = node.IsAiAnnotated || classifiedByAi
                ? "AI 研判"
                : (!string.IsNullOrWhiteSpace(node.SourceText) ? node.SourceText : "本地扫描");
            DetailSourceTextBadge.Text = src;
        }

        var action = GetWhitelistAction(node.FullPath);

        if (DetailKeptBadge != null)
            DetailKeptBadge.Visibility = (action.IsListed || node.IsKeptByUser) ? Visibility.Visible : Visibility.Collapsed;

        if (DetailTotalSizeText != null)
            DetailTotalSizeText.Text = FileEntry.FormatSize(node.Dir.Size);

        if (DetailCountMetricText != null)
        {
            int childDirs = node.ExpandDir.ChildList.Count(c => c.IsDirectory && !c.IsFilesGroup);
            int childFiles = node.Dir.FileCount;
            DetailCountMetricText.Text = childDirs > 0
                ? $"{childDirs} 子目录 · {childFiles:N0} 文件"
                : $"{childFiles:N0} 文件";
        }

        if (DetailSummaryText != null)
        {
            string summary = !string.IsNullOrWhiteSpace(node.AiSummaryText)
                ? node.AiSummaryText
                : (!string.IsNullOrWhiteSpace(node.DetailText)
                    ? node.DetailText
                    : node.DisplayOrClassifyReasonLine);
            DetailSummaryText.Text = summary ?? "";
            DetailSummaryText.Visibility = string.IsNullOrWhiteSpace(summary)
                ? Visibility.Collapsed
                : Visibility.Visible;
        }

        if (DetailKeepBtn != null)
        {
            DetailKeepBtn.Content = action.Label;
            DetailKeepBtn.ToolTip = action.Tip;
        }

        if (DetailCheckBtn != null)
        {
            DetailCheckBtn.Content = node.IsChecked ? "取消勾选" : "勾选此项";
            DetailCheckBtn.IsEnabled = !node.IsSelectionProtected;
            DetailCheckBtn.ToolTip = node.IsSelectionProtected ? node.SelectionNote : null;
        }

        if (DetailEntriesList != null)
        {
            var rows = new List<DetailEntryRow>(25);
            if (!string.IsNullOrWhiteSpace(node.FullPath))
            {
                rows.Add(new DetailEntryRow(
                    node.FullPath,
                    node.FullPath,
                    FileEntry.FormatSize(node.Dir.Size),
                    node.IsDirectoryNode));
            }

            foreach (var child in node.ExpandDir.ChildList
                .Where(c => !c.IsFilesGroup && !string.IsNullOrWhiteSpace(c.FullPath))
                .OrderByDescending(c => c.Size)
                .ThenBy(c => c.Name, StringComparer.OrdinalIgnoreCase)
                .Take(24))
            {
                rows.Add(new DetailEntryRow(
                    child.FullPath,
                    child.FullPath,
                    FileEntry.FormatSize(child.Size),
                    child.IsDirectory));
            }

            DetailEntriesList.ItemsSource = rows;
        }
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

    private void ToggleKeepForPath(string? path, string? note = null, Border? card = null)
    {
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
            if (!_keepStore.Add(clean, note)) return;
            SetOrganizeNote("已加入白名单，后续 AI 清理分析会跳过此项及其子项");
            if (card?.IsVisible == true && CanAnimate && card.Parent is StackPanel rows)
            {
                card.IsHitTestVisible = false;
                SyncKeepStateToOrganizeNodes();
                RefreshOrganizeItemDetail();
                var fade = UiMotion.Ease(1, 0, 155);
                fade.Completed += (_, _) => RefreshWhitelistUi();
                card.BeginAnimation(OpacityProperty, fade);
                for (int index = rows.Children.IndexOf(card) + 1; index < rows.Children.Count; index++)
                {
                    var sibling = rows.Children[index];
                    if (!sibling.IsVisible) continue;
                    EnsureCompositeTransform(sibling).Translate.BeginAnimation(TranslateTransform.YProperty,
                        UiMotion.Ease(0, -card.ActualHeight, 155));
                }
                return;
            }
        }

        RefreshWhitelistUi();
    }

    private void RefreshWhitelistUi()
    {
        SyncKeepStateToOrganizeNodes();
        RefreshKeptPathsUi();
        RefreshOrganizeItemDetail();
        _dockedReportRenderedFor = null;
        if (_lastAgentReport == null) return;
        if (ReportBody?.IsVisible == true)
            PopulateReportPanel(ReportContent, _lastAgentReport, isDocked: false, animate: false);
        if (OrganizeReportContent != null && OrganizeReportPanel?.Visibility == Visibility.Visible)
        {
            PopulateReportPanel(OrganizeReportContent, _lastAgentReport, isDocked: true, animate: false);
            _dockedReportRenderedFor = _lastAgentReport;
        }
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
        if (_detailTargetNode != null)
            RevealOrganizeFolder(_detailTargetNode.Dir);
    }

    private void DetailKeep_Click(object sender, RoutedEventArgs e)
    {
        if (_detailTargetNode != null)
            ToggleKeepForPath(_detailTargetNode.FullPath, _detailTargetNode.DisplayName);
    }
}
