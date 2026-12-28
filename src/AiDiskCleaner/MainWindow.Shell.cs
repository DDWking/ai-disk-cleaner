using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using AiDiskCleaner.Services.Agent;
using AiDiskCleaner.Services.CleanRules;
using AiDiskCleaner.ViewModels;
using AiDiskCleaner.Views;
using AiDiskCleaner.Views.Duplicates;

namespace AiDiskCleaner;

public partial class MainWindow
{
    private enum ShellView
    {
        Overview,
        Discoveries,
        Duplicates,
        History,
    }

    private ShellView _shellView = ShellView.Overview;
    private bool _showDuplicateOnly;
    private bool _discoveriesLocalMode;
    private bool _duplicatesLocalMode;
    private DuplicateScanService.Outcome? _duplicateOutcome;
    private DuplicateScanService.Outcome? _duplicateReviewOutcome;
    private DuplicateReviewView? _duplicateReviewView;
    private SingleFindingCleanupView? _findingView;

    private void ShellOverview_Click(object sender, RoutedEventArgs e) =>
        ShowShellView(ShellView.Overview);

    private void ShellDiscover_Click(object sender, RoutedEventArgs e)
    {
        _discoveriesLocalMode = false;
        ShowShellView(ShellView.Discoveries);
    }

    private void ShellDuplicates_Click(object sender, RoutedEventArgs e)
    {
        _duplicatesLocalMode = false;
        ShowShellView(ShellView.Duplicates);
    }

    private void ShellHistory_Click(object sender, RoutedEventArgs e) =>
        ShowShellView(ShellView.History);

    private void ShellSettings_Click(object sender, RoutedEventArgs e) =>
        OpenOverlay(Loc.SettingsTitle, settings: true);

    private void ShowLocalFindings_Click(object sender, RoutedEventArgs e)
    {
        _discoveriesLocalMode = true;
        ShowShellView(ShellView.Discoveries);
    }

    private void ShowLocalDuplicates_Click(object sender, RoutedEventArgs e)
    {
        _duplicatesLocalMode = true;
        ShowShellView(ShellView.Duplicates);
    }

    private void FindingBack_Click(object sender, RoutedEventArgs e)
    {
        FindingHost.Content = null;
        _findingView = null;
        ShellFindingDetailView.Visibility = Visibility.Collapsed;
        ShellFindingsListView.Visibility = Visibility.Visible;
        RefreshShellFindingsList();
    }

    private bool InShellFindingsView => _shellView is ShellView.Discoveries or ShellView.Duplicates;

    private IReadOnlyList<ReportItem> RealAiFindings()
        => _agentSession != null && _lastAgentReport != null
            ? _lastAgentReport.AllItems.ToList()
            : Array.Empty<ReportItem>();

    private void ApplyShellFindingsHeader()
    {
        CleanPageTitle.Text = _shellView == ShellView.Duplicates
            ? (Loc.IsEn ? "Duplicate files" : "重复文件")
            : (Loc.IsEn ? "AI discoveries" : "AI 发现");
        CleanPageSub.Text = _shellView == ShellView.Duplicates
            ? (Loc.IsEn ? "Review duplicate candidates by purpose. Nothing is selected automatically."
                : "按用途核对重复文件，软件不会自动选择。")
            : (Loc.IsEn ? "Findings are grouped by purpose and risk. Paths appear when you inspect a finding."
                : "按用途和风险整理发现；查看依据时再展开真实路径。");
        CleanBackBtn.Visibility = Visibility.Collapsed;
        CleanBackBtn.ToolTip = Loc.BackToCleanCenter;
    }

    private void ShowShellView(ShellView view, CleanPurposeNode? focus = null)
    {
        _shellView = view;
        _showDuplicateOnly = view == ShellView.Duplicates;

        ShellOverviewPane.Visibility = view == ShellView.Overview
            ? Visibility.Visible : Visibility.Collapsed;
        ShellHistoryPane.Visibility = view == ShellView.History
            ? Visibility.Visible : Visibility.Collapsed;

        bool showFindings = view == ShellView.Discoveries
            && !_discoveriesLocalMode && RealAiFindings().Count > 0;
        bool showDuplicateReview = view == ShellView.Duplicates
            && !_duplicatesLocalMode && _duplicateOutcome != null;
        bool showLocalFindings = (view is ShellView.Discoveries or ShellView.Duplicates)
            && !showFindings && !showDuplicateReview;

        ShellFindingsPane.Visibility = showFindings ? Visibility.Visible : Visibility.Collapsed;
        ShellDuplicatesPane.Visibility = showDuplicateReview ? Visibility.Visible : Visibility.Collapsed;
        CleanPane.Visibility = showLocalFindings ? Visibility.Visible : Visibility.Collapsed;
        OrganizePane.Visibility = Visibility.Collapsed;
        FilterScroll.Visibility = view == ShellView.Discoveries && showLocalFindings
            ? Visibility.Visible : Visibility.Collapsed;
        if (FolderDeleteBarCard != null) FolderDeleteBarCard.Visibility = Visibility.Collapsed;

        MarkShellNav(ShellOverviewBtn, view == ShellView.Overview);
        MarkShellNav(ShellDiscoverBtn, view == ShellView.Discoveries);
        MarkShellNav(ShellDuplicatesBtn, view == ShellView.Duplicates);
        MarkShellNav(ShellHistoryBtn, view == ShellView.History);
        MarkShellNav(ShellSettingsBtn, false);

        if (view == ShellView.Discoveries)
        {
            if (showFindings)
            {
                ShellFindingDetailView.Visibility = Visibility.Collapsed;
                ShellFindingsListView.Visibility = Visibility.Visible;
                FindingHost.Content = null;
                _findingView = null;
                RefreshShellFindingsList();
            }
            else
            {
                _rightTab = RightTab.Clean;
                ShowPurposePage(restoreScroll: false);
                if (focus != null && PurposeSections.ItemsSource is IEnumerable<CleanPurposeSection> sections)
                {
                    var section = sections.FirstOrDefault(s => s.Rows.Contains(focus));
                    if (section != null) section.IsExpanded = true;
                }
                UpdateSelectionUi();
            }
        }
        else if (view == ShellView.Duplicates)
        {
            if (showDuplicateReview)
            {
                RefreshShellDuplicateReview();
            }
            else
            {
                _rightTab = RightTab.Clean;
                ShowPurposePage(restoreScroll: false);
                if (focus != null && PurposeSections.ItemsSource is IEnumerable<CleanPurposeSection> sections)
                {
                    var section = sections.FirstOrDefault(s => s.Rows.Contains(focus));
                    if (section != null) section.IsExpanded = true;
                }
                UpdateSelectionUi();
            }
        }
        else if (view == ShellView.History)
        {
            RefreshShellHistory();
        }
        else
        {
            RefreshShellOverview();
        }
    }

    private void RefreshShellFindingsList()
    {
        if (FindingsListPanel == null) return;
        FindingsListPanel.Children.Clear();
        FindingsTitle.Text = Loc.IsEn ? "AI discoveries" : "AI 发现";
        FindingsSubtitle.Text = Loc.IsEn
            ? "Only real findings produced by AI analysis for the current scan appear here. Open one to inspect its evidence and real paths."
            : "仅展示当前扫描中由 AI 分析产生的真实发现。点开一项查看依据与真实路径。";
        FindingsLocalBtnText.Text = Loc.IsEn ? "Local rule candidates" : "本地规则候选";
        FindingBackText.Text = Loc.IsEn ? "Back to AI discoveries" : "返回 AI 发现";

        var items = RealAiFindings();
        if (items.Count == 0)
        {
            FindingsStatusText.Text = Loc.IsEn
                ? "No real AI findings yet. Run AI analysis to inspect evidence-backed findings; the local rule candidates remain available in the meantime."
                : "还没有真实的 AI 发现。运行 AI 分析后会在这里显示带依据的发现；在此之前仍可查看本地规则候选。";
            return;
        }

        long reclaimable = items.Sum(x => Math.Max(0, x.ReclaimableBytes));
        FindingsStatusText.Text = Loc.IsEn
            ? $"{items.Count:N0} real AI finding(s) · about {FileEntry.FormatSize(reclaimable)} estimated reclaimable · nothing is selected until you confirm cleanup."
            : $"{items.Count:N0} 条真实 AI 发现 · 预计可回收约 {FileEntry.FormatSize(reclaimable)} · 未确认清理前不会选择或改动文件。";

        int Rank(ReportVerdict verdict) => verdict switch
        {
            ReportVerdict.Recommend => 0,
            ReportVerdict.Consider => 1,
            ReportVerdict.Keep => 2,
            _ => 3,
        };
        string Verdict(ReportVerdict verdict) => verdict switch
        {
            ReportVerdict.Recommend => Loc.IsEn ? "AI recommends cleanup" : "AI 建议清理",
            ReportVerdict.Consider => Loc.IsEn ? "Needs your judgment" : "需要你判断",
            ReportVerdict.Keep => Loc.IsEn ? "AI recommends keeping" : "建议保留",
            _ => Loc.IsEn ? "Uncertain" : "结论不确定",
        };

        foreach (var item in items
                     .OrderBy(x => Rank(x.Verdict))
                     .ThenByDescending(x => x.ReclaimableBytes)
                     .ThenBy(x => x.Title, StringComparer.CurrentCultureIgnoreCase))
        {
            var finding = item;
            var row = new Button
            {
                Style = (Style)FindResource("WorkButton"),
                HorizontalContentAlignment = HorizontalAlignment.Stretch,
                Padding = new Thickness(12, 10, 10, 10),
                Margin = new Thickness(0, 0, 0, 6),
                ToolTip = Verdict(finding.Verdict),
                Tag = finding,
            };
            row.Click += (_, _) => ShowShellFinding(finding);

            var body = new Grid();
            body.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            body.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var text = new StackPanel { Margin = new Thickness(0, 0, 14, 0) };
            text.Children.Add(new TextBlock
            {
                Text = FindingTitle(finding),
                Foreground = ThemeService.Brush("Text"),
                FontSize = 13.5,
                FontWeight = FontWeights.SemiBold,
                TextTrimming = TextTrimming.CharacterEllipsis,
            });
            text.Children.Add(new TextBlock
            {
                Text = Verdict(finding.Verdict),
                Foreground = ThemeService.Brush(finding.Verdict == ReportVerdict.Keep ? "TextMuted" : "BrandAccent"),
                FontSize = 11,
                Margin = new Thickness(0, 3, 0, 0),
            });
            if (!string.IsNullOrWhiteSpace(finding.Why))
            {
                text.Children.Add(new TextBlock
                {
                    Text = finding.Why.Trim(),
                    Foreground = ThemeService.Brush("TextDim"),
                    FontSize = 11.5,
                    TextWrapping = TextWrapping.Wrap,
                    Margin = new Thickness(0, 3, 0, 0),
                });
            }
            Grid.SetColumn(text, 0);
            body.Children.Add(text);

            var stats = new StackPanel { HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center };
            stats.Children.Add(new TextBlock
            {
                Text = FileEntry.FormatSize(finding.ReclaimableBytes),
                Foreground = ThemeService.Brush("BrandAccent"),
                FontSize = 13.5,
                FontWeight = FontWeights.SemiBold,
                HorizontalAlignment = HorizontalAlignment.Right,
            });
            stats.Children.Add(new TextBlock
            {
                Text = Loc.IsEn ? "estimated reclaimable" : "预计可回收",
                Foreground = ThemeService.Brush("TextMuted"),
                FontSize = 10.5,
                HorizontalAlignment = HorizontalAlignment.Right,
                Margin = new Thickness(0, 2, 0, 0),
            });
            Grid.SetColumn(stats, 1);
            body.Children.Add(stats);

            row.Content = body;
            FindingsListPanel.Children.Add(row);
        }
    }

    private void ShowShellFinding(ReportItem finding)
    {
        var session = _agentSession;
        if (session == null || _lastAgentReport == null) return;
        _shellView = ShellView.Discoveries;
        _discoveriesLocalMode = false;
        ShellOverviewPane.Visibility = Visibility.Collapsed;
        ShellHistoryPane.Visibility = Visibility.Collapsed;
        ShellDuplicatesPane.Visibility = Visibility.Collapsed;
        CleanPane.Visibility = Visibility.Collapsed;
        OrganizePane.Visibility = Visibility.Collapsed;
        FilterScroll.Visibility = Visibility.Collapsed;
        if (FolderDeleteBarCard != null) FolderDeleteBarCard.Visibility = Visibility.Collapsed;
        ShellFindingsPane.Visibility = Visibility.Visible;
        ShellFindingsListView.Visibility = Visibility.Collapsed;
        ShellFindingDetailView.Visibility = Visibility.Visible;
        MarkShellNav(ShellOverviewBtn, false);
        MarkShellNav(ShellDiscoverBtn, true);
        MarkShellNav(ShellDuplicatesBtn, false);
        MarkShellNav(ShellHistoryBtn, false);
        MarkShellNav(ShellSettingsBtn, false);

        var view = new SingleFindingCleanupView();
        view.CleanupCompleted += FindingView_CleanupCompleted;
        _findingView = view;
        try
        {
            view.ShowFinding(finding, session);
            FindingHost.Content = view;
        }
        catch (Exception ex)
        {
            FindingHost.Content = new TextBlock
            {
                Text = Loc.IsEn
                    ? "This finding no longer matches the current scan tree. Run AI analysis again."
                    : "这条发现已无法对应当前扫描目录，请重新运行 AI 分析。",
                Foreground = ThemeService.Brush("TextDim"),
                FontSize = 12.5,
                TextWrapping = TextWrapping.Wrap,
                Margin = new Thickness(12),
            };
            AppLog.Record("Shell", ex, "show finding");
        }
    }

    private void FindingView_CleanupCompleted(object? sender, SingleFindingCleanupCompletedEventArgs e)
    {
        ApplyDeletionToReport(e.Batch);
        if (_lastAgentReport != null && e.Batch.Total > 0 && e.Batch.Recycled == e.Batch.Total)
        {
            foreach (var group in _lastAgentReport.Groups)
                group.Items.Remove(e.Finding);
            _lastAgentReport.Groups.RemoveAll(group => group.Items.Count == 0);
            _lastAgentReport.TotalReclaimableBytes = Math.Max(0,
                _lastAgentReport.TotalReclaimableBytes - Math.Max(0, e.Finding.ReclaimableBytes));
        }
        _lastResultText = string.Join(Environment.NewLine, DeletionCoordinator.Summarize(e.Batch));
        SetStatus(Loc.DeleteResultHead(e.Batch.Recycled, FileEntry.FormatSize(e.Batch.FreedBytes), e.Batch.Total));
        OnShellCleanupCompleted(keepFindingView: true);
    }

    private void RefreshShellDuplicateReview()
    {
        if (DuplicateHost == null || _duplicateOutcome == null) return;
        if (_duplicateReviewView == null || !ReferenceEquals(_duplicateReviewOutcome, _duplicateOutcome))
        {
            try
            {
                _duplicateReviewOutcome = _duplicateOutcome;
                _duplicateReviewView = new DuplicateReviewView(new DuplicateReviewViewModel(_duplicateOutcome));
                _duplicateReviewView.ConfirmationRequested += DuplicateReview_ConfirmationRequested;
            }
            catch (Exception ex)
            {
                _duplicateReviewView = null;
                _duplicateReviewOutcome = null;
                _duplicateOutcome = null;
                _duplicatesLocalMode = true;
                AppLog.Record("Shell", ex, "duplicate review");
                ShowShellView(ShellView.Duplicates);
                return;
            }
        }
        DuplicateHost.Content = _duplicateReviewView;
    }

    private void DuplicateReview_ConfirmationRequested(object? sender, DuplicateConfirmationRequestedEventArgs e)
    {
        var confirmationView = new DuplicateCleanupConfirmationView(e.Confirmation);
        confirmationView.BackRequested += (_, _) =>
        {
            if (_shellView == ShellView.Duplicates && DuplicateHost != null)
                DuplicateHost.Content = _duplicateReviewView;
        };
        confirmationView.ConfirmRequested += (_, args) =>
        {
            var picked = args.Confirmation.SelectedItems
                .Where(x => x.CanDelete && !string.IsNullOrEmpty(x.FullPath))
                .ToList();
            if (picked.Count == 0) return;
            if (DuplicateHost != null) DuplicateHost.Content = _duplicateReviewView;
            RunCleanFor(picked);
        };
        DuplicateHost.Content = confirmationView;
    }

    /// <summary>Called when a selected duplicate outcome finishes; keeps a live dedicated review.</summary>
    private void OnShellDuplicatesCaptured()
    {
        _duplicateReviewView = null;
        _duplicateReviewOutcome = null;
        if (_shellView == ShellView.Duplicates && !_duplicatesLocalMode)
            ShowShellView(ShellView.Duplicates);
    }

    private void ResetShellTransientState()
    {
        _discoveriesLocalMode = false;
        _duplicatesLocalMode = false;
        _duplicateOutcome = null;
        _duplicateReviewView = null;
        _duplicateReviewOutcome = null;
        _findingView = null;
        if (FindingHost != null) FindingHost.Content = null;
        if (DuplicateHost != null) DuplicateHost.Content = null;
    }

    /// <summary>Called after a scan reset/switch begins so stale AI/duplicate views never linger.</summary>
    private void OnShellScanReset()
    {
        ResetShellTransientState();
        if (ShellOverviewPane == null) return;
        if (_shellView is ShellView.Discoveries or ShellView.Duplicates)
            ShowShellView(_shellView);
        else
            RefreshShellOverview();
    }

    private void OnShellAnalysisCompleted()
    {
        if (ShellOverviewPane == null) return;
        RefreshShellOverview();
        if (_shellView == ShellView.Discoveries
            && ShellFindingDetailView.Visibility != Visibility.Visible)
        {
            if (!_discoveriesLocalMode)
                ShowShellView(ShellView.Discoveries);
        }
    }

    private void OnShellCleanupCompleted(bool keepFindingView = false)
    {
        _duplicateOutcome = null;
        _duplicateReviewView = null;
        _duplicateReviewOutcome = null;
        RefreshShellHistory();
        RefreshShellOverview();
        if (_shellView == ShellView.Duplicates)
        {
            ShowShellView(ShellView.Duplicates);
        }
        else if (_shellView == ShellView.Discoveries)
        {
            if (keepFindingView) RefreshShellFindingsList();
            else if (ShellFindingsListView.Visibility == Visibility.Visible) RefreshShellFindingsList();
        }
    }

    private static void MarkShellNav(Button button, bool active)
    {
        button.Background = active ? ThemeService.Brush("BrandAccentSoft") : Brushes.Transparent;
        button.Foreground = ThemeService.Brush(active ? "BrandAccent" : "TextDim");
        button.FontWeight = active ? FontWeights.SemiBold : FontWeights.Normal;
    }

    private string ReportVerdictLabel(ReportVerdict verdict) => verdict switch
    {
        ReportVerdict.Recommend => Loc.IsEn ? "AI recommends cleanup" : "AI 建议清理",
        ReportVerdict.Consider => Loc.IsEn ? "Needs your judgment" : "需要你判断",
        ReportVerdict.Keep => Loc.IsEn ? "AI recommends keeping" : "建议保留",
        _ => Loc.IsEn ? "Uncertain" : "结论不确定",
    };

    /// <summary>
    /// The overview is deliberately a projection of scan/report state. It never
    /// creates sample rows when the scanner has not produced a real result.
    /// </summary>
    private void RefreshShellOverview()
    {
        if (ShellOverviewPane == null) return;

        string drive = DriveBox?.SelectedItem?.ToString() ?? "";
        string key = NormalizeDriveKey(drive);
        string disk = drive.TrimEnd('\\');
        if (disk.Length == 0) disk = "—";

        OverviewCleanableValue.Text = _layered.TotalFiles > 0
            ? FileEntry.FormatSize(_layered.TotalBytes)
            : "—";
        OverviewCleanableMeta.Text = _layered.SelectableTotal > 0
            ? (Loc.IsEn
                ? $"{_layered.SelectableTotal:N0} candidates · choose manually"
                : $"{_layered.SelectableTotal:N0} 项候选 · 需手动选择")
            : (_root == null
                ? (Loc.IsEn ? "Waiting for scan" : "等待扫描")
                : (Loc.IsEn ? "No cleanable candidates yet" : "暂未发现可清理候选"));

        if (_driveInfoMemo.TryGetValue(key, out var memo) && memo.Total > 0)
        {
            long used = Math.Max(0, memo.Total - memo.Free);
            OverviewDiskValue.Text = $"{FileEntry.FormatSize(used)} / {FileEntry.FormatSize(memo.Total)}";
            OverviewDiskMeta.Text = _root == null
                ? disk
                : (Loc.IsEn
                    ? $"{_root.FileCount:N0} files indexed · {disk}"
                    : $"已索引 {_root.FileCount:N0} 个文件 · {disk}");
        }
        else
        {
            OverviewDiskValue.Text = _root != null ? FileEntry.FormatSize(_root.Size) : "—";
            OverviewDiskMeta.Text = _root == null
                ? (Loc.IsEn ? "Waiting for scan" : "等待扫描")
                : (Loc.IsEn ? $"{_root.FileCount:N0} files indexed · {disk}"
                    : $"已索引 {_root.FileCount:N0} 个文件 · {disk}");
        }

        var aiFindings = RealAiFindings();
        bool hasAiFindings = aiFindings.Count > 0;
        int findingCount = hasAiFindings ? aiFindings.Count : _layered.Purposes.Count;
        OverviewDiscoveryValue.Text = findingCount > 0 ? findingCount.ToString("N0") : "—";
        OverviewDiscoveryMeta.Text = hasAiFindings
            ? (Loc.IsEn
                ? $"{aiFindings.Count:N0} real AI finding(s) · inspect evidence before cleanup"
                : $"{aiFindings.Count:N0} 条真实 AI 发现 · 查看依据后再选择")
            : (_classifyHasAiPlan
                ? (Loc.IsEn ? "AI classification is available" : "AI 分类结果已就绪")
                : (_root == null
                    ? (Loc.IsEn ? "Scan first" : "请先扫描")
                    : (Loc.IsEn ? "Local findings ready · AI analysis is optional"
                        : "本地发现已就绪 · AI 分析可按需发起")));

        OverviewFindingsPanel.Children.Clear();
        if (findingCount == 0)
        {
            OverviewFindingsHint.Text = _root == null
                ? (Loc.IsEn ? "No scan yet" : "尚未扫描")
                : (Loc.IsEn ? "No findings yet" : "暂无发现");
            OverviewFindingsPanel.Children.Add(new TextBlock
            {
                Text = _root == null
                    ? (Loc.IsEn ? "Start a scan to build the evidence used by AI discoveries."
                        : "开始扫描后，这里会显示基于真实磁盘数据的发现。")
                    : (Loc.IsEn ? "The current scan did not produce a cleanable finding."
                        : "本次扫描暂未产生可清理发现。"),
                Foreground = ThemeService.Brush("TextDim"),
                FontSize = 12,
                TextWrapping = TextWrapping.Wrap,
                Margin = new Thickness(0, 0, 0, 4),
            });
            return;
        }

        if (hasAiFindings)
        {
            OverviewFindingsHint.Text = Loc.IsEn
                ? $"{findingCount:N0} real AI finding(s) · open to inspect evidence"
                : $"{findingCount:N0} 条真实 AI 发现 · 点开查看依据";
            int Rank(ReportVerdict verdict) => verdict switch
            {
                ReportVerdict.Recommend => 0,
                ReportVerdict.Consider => 1,
                ReportVerdict.Keep => 2,
                _ => 3,
            };
            foreach (var finding in aiFindings
                         .OrderBy(x => Rank(x.Verdict))
                         .ThenByDescending(x => x.ReclaimableBytes)
                         .Take(6))
            {
                var item = finding;
                var row = new Button
                {
                    Style = (Style)FindResource("WorkButton"),
                    HorizontalContentAlignment = HorizontalAlignment.Stretch,
                    Padding = new Thickness(10, 9, 8, 9),
                    Margin = new Thickness(0, 0, 0, 4),
                    ToolTip = FindingTitle(item),
                    Tag = item,
                };
                row.Click += (_, _) => ShowShellFinding(item);

                var body = new Grid();
                body.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                body.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                var text = new StackPanel { Margin = new Thickness(0, 0, 14, 0) };
                text.Children.Add(new TextBlock
                {
                    Text = FindingTitle(item),
                    Foreground = ThemeService.Brush("Text"),
                    FontSize = 13,
                    FontWeight = FontWeights.SemiBold,
                });
                string why = item.Why?.Trim() ?? "";
                text.Children.Add(new TextBlock
                {
                    Text = why.Length > 0 ? why : ReportVerdictLabel(item.Verdict),
                    Foreground = ThemeService.Brush("TextDim"),
                    FontSize = 11,
                    TextWrapping = TextWrapping.Wrap,
                    Margin = new Thickness(0, 3, 0, 0),
                });
                Grid.SetColumn(text, 0);
                body.Children.Add(text);
                var stats = new StackPanel { HorizontalAlignment = HorizontalAlignment.Right };
                stats.Children.Add(new TextBlock
                {
                    Text = FileEntry.FormatSize(item.ReclaimableBytes),
                    Foreground = ThemeService.Brush("BrandAccent"),
                    FontSize = 13,
                    FontWeight = FontWeights.SemiBold,
                    HorizontalAlignment = HorizontalAlignment.Right,
                });
                stats.Children.Add(new TextBlock
                {
                    Text = ReportVerdictLabel(item.Verdict),
                    Foreground = ThemeService.Brush("TextMuted"),
                    FontSize = 10.5,
                    HorizontalAlignment = HorizontalAlignment.Right,
                    Margin = new Thickness(0, 2, 0, 0),
                });
                Grid.SetColumn(stats, 1);
                body.Children.Add(stats);
                row.Content = body;
                OverviewFindingsPanel.Children.Add(row);
            }
            return;
        }

        OverviewFindingsHint.Text = Loc.IsEn
            ? $"{findingCount:N0} categories · inspect before selecting"
            : $"{findingCount:N0} 类 · 查看依据后再选择";

        foreach (var purpose in _layered.Purposes
                     .OrderBy(p => p.RiskTier)
                     .ThenByDescending(p => p.Bytes)
                     .Take(6))
        {
            var row = new Button
            {
                Style = (Style)FindResource("WorkButton"),
                HorizontalContentAlignment = HorizontalAlignment.Stretch,
                Padding = new Thickness(10, 9, 8, 9),
                Margin = new Thickness(0, 0, 0, 4),
                ToolTip = purpose.PurposeName,
                Tag = purpose,
            };
            row.Click += (_, _) =>
            {
                purpose.IsExpanded = true;
                ShowShellView(purpose.Purpose == CleanPurpose.Duplicate
                    ? ShellView.Duplicates : ShellView.Discoveries, purpose);
            };

            var body = new Grid();
            body.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            body.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            var text = new StackPanel { Margin = new Thickness(0, 0, 14, 0) };
            text.Children.Add(new TextBlock
            {
                Text = purpose.PurposeName,
                Foreground = ThemeService.Brush("Text"),
                FontSize = 13,
                FontWeight = FontWeights.SemiBold,
            });
            text.Children.Add(new TextBlock
            {
                Text = purpose.Impact,
                Foreground = ThemeService.Brush("TextDim"),
                FontSize = 11,
                TextWrapping = TextWrapping.Wrap,
                Margin = new Thickness(0, 3, 0, 0),
            });
            Grid.SetColumn(text, 0);
            body.Children.Add(text);
            var stats = new StackPanel { HorizontalAlignment = HorizontalAlignment.Right };
            stats.Children.Add(new TextBlock
            {
                Text = purpose.SizeText,
                Foreground = ThemeService.Brush("BrandAccent"),
                FontSize = 13,
                FontWeight = FontWeights.SemiBold,
                HorizontalAlignment = HorizontalAlignment.Right,
            });
            stats.Children.Add(new TextBlock
            {
                Text = purpose.LocationCountText,
                Foreground = ThemeService.Brush("TextMuted"),
                FontSize = 10.5,
                HorizontalAlignment = HorizontalAlignment.Right,
                Margin = new Thickness(0, 2, 0, 0),
            });
            Grid.SetColumn(stats, 1);
            body.Children.Add(stats);
            row.Content = body;
            OverviewFindingsPanel.Children.Add(row);
        }
    }

    private string FindingTitle(ReportItem item)
        => string.IsNullOrWhiteSpace(item.Title)
            ? (Loc.IsEn ? "Untitled finding" : "未命名发现")
            : item.Title.Trim();

    private void RefreshShellHistory()
    {
        if (ShellHistoryPane == null) return;
        bool hasResult = !string.IsNullOrWhiteSpace(_lastResultText);
        ShellHistoryStatus.Text = hasResult
            ? (Loc.IsEn ? "Latest cleanup result" : "最近一次清理结果")
            : (Loc.IsEn ? "No cleanup has been completed in this session"
                : "本次会话还没有完成清理");
        ShellHistoryText.Text = hasResult
            ? _lastResultText
            : (Loc.IsEn
                ? "After you manually select candidates, review the preflight list and confirm the Recycle Bin operation. The result will appear here."
                : "手动选择候选项目并完成清理前核对后，真实的回收结果会显示在这里。");
        ShellHistoryDetailsBtn.Visibility = hasResult ? Visibility.Visible : Visibility.Collapsed;
    }

    /// <summary>Used by the clean page to show only duplicate-purpose rows.</summary>
    private IReadOnlyList<CleanPurposeSection> VisiblePurposeSections()
    {
        if (!_showDuplicateOnly) return _sections;
        return CleanPurposeSection.Build(
            _sections.SelectMany(section => section.Rows)
                .Where(row => row.Purpose == CleanPurpose.Duplicate)
                .ToList());
    }
}
