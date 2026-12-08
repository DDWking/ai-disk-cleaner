using System.IO;
using System.Windows;
using System.Windows.Controls;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;

namespace AiDiskCleaner;

public sealed record DetailEntryRow(string DisplayPath, string FullPath, string SizeText, bool IsDirectory);

/// <summary>
/// 「按文件夹删除」页右侧可折叠、可拖拽的项目详情卡片面板。
/// 严格只读：打开资源管理器、复制路径、定位、切换「记住并保留」；
/// 复选框勾选由 MainWindow.FolderDelete.cs 单独接管，确保职责边界清晰。
/// </summary>
public partial class MainWindow
{
    private OrganizeNode? _detailTargetNode;

    private void ShowOrganizeItemDetail(OrganizeNode node)
    {
        if (OrganizeItemDetailPanel == null || OrganizeDetailSplitter == null) return;
        if (node.IsClassifyGroupHeader) return;

        _detailTargetNode = node;
        PopulateDetailPanel(node);

        if (OrganizeReportSplitterCol != null)
            OrganizeReportSplitterCol.Width = new GridLength(5);
        if (OrganizeReportCol != null)
        {
            OrganizeReportCol.MinWidth = 280;
            if (OrganizeReportCol.Width.Value < 280)
                OrganizeReportCol.Width = new GridLength(360);
        }

        OrganizeDetailSplitter.Visibility = Visibility.Visible;
        OrganizeItemDetailPanel.Visibility = Visibility.Visible;
    }

    private void CloseOrganizeItemDetail()
    {
        _detailTargetNode = null;
        if (OrganizeItemDetailPanel != null) OrganizeItemDetailPanel.Visibility = Visibility.Collapsed;
        if (OrganizeDetailSplitter != null) OrganizeDetailSplitter.Visibility = Visibility.Collapsed;
        if (OrganizeReportSplitterCol != null) OrganizeReportSplitterCol.Width = new GridLength(0);
        if (OrganizeReportCol != null)
        {
            OrganizeReportCol.MinWidth = 0;
            OrganizeReportCol.Width = new GridLength(0);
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
            string src = node.IsAiAnnotated
                ? "AI 研判"
                : (!string.IsNullOrWhiteSpace(node.SourceText) ? node.SourceText : "本地扫描");
            DetailSourceTextBadge.Text = src;
        }

        if (DetailKeptBadge != null)
            DetailKeptBadge.Visibility = node.IsKeptByUser ? Visibility.Visible : Visibility.Collapsed;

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
            DetailKeepBtn.Content = node.IsKeptByUser ? "取消保留" : "记住并保留";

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

    private void ToggleKeepForPath(string? path, string? note = null)
    {
        string clean = PersistentKeepStore.NormalizePath(path);
        if (clean.Length == 0) return;

        if (_keepStore.IsKept(clean))
        {
            _keepStore.Remove(clean);
            SetOrganizeNote("已取消记住保留：" + Path.GetFileName(clean));
        }
        else
        {
            _keepStore.Add(clean, note);
            SetOrganizeNote("已记住并保留，后续扫描与 AI 分析将自动跳过此目录");
        }

        SyncKeepStateToOrganizeNodes();
        RefreshKeptPathsUi();
        RefreshOrganizeItemDetail();
        if (_lastAgentReport != null && OrganizeReportContent != null && OrganizeReportPanel?.Visibility == Visibility.Visible)
        {
            PopulateReportPanel(OrganizeReportContent, _lastAgentReport, isDocked: true);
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
