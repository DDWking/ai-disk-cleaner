using System.Diagnostics;
using System.IO;
using System.Runtime.CompilerServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using AiDiskCleaner.Services.Agent;

namespace AiDiskCleaner;

/// <summary>
/// 「AI 分析」入口与报告面板（服务「按文件夹删除」页）。
///
/// L1 单发报告：本地选候选 → 证据卡 → 一次/少量批次问模型 → 本地校验 → 可交互报告。
/// 默认以右侧分屏面板停靠在「按文件夹删除」页右侧，点「去处理」直接展开/定位左侧目标文件夹，
/// 不关闭报告面板，方便边看报告边勾选；同时保留「大窗查看」弹层模式。
/// 这里**只读**：不改勾选、不碰文件，勾选与删除仍然全部由用户自己操作。
/// </summary>
public partial class MainWindow
{
    /// <summary>当前这份报告对应的扫描会话（folderId → FileEntry 要靠它解析）。</summary>
    private ScanSession? _agentSession;

    /// <summary>最近一次生成的 AI 报告（供右侧分屏与大窗弹层复用）。</summary>
    private AgentReport? _lastAgentReport;
    private AgentReport? _dockedReportRenderedFor;
    private readonly ConditionalWeakTable<AgentReport, HashSet<string>> _reportExpansions = new();

    /// <summary>AI 分析是否在跑：同一时间只允许一次，避免重复扣费。</summary>
    private bool _agentBusy;

    private CancellationTokenSource? _agentCts;

    /// <summary>大窗报告弹层顶部的临时状态行。</summary>
    private TextBlock? _reportStatusText;

    /// <summary>右侧分屏报告顶部的临时状态行。</summary>
    private TextBlock? _dockedReportStatusText;

    /// <summary>最近一次 AI 分析失败时的简短说明（用于展示在左侧诊断面板）。</summary>
    private string _lastAgentError = "";
    private ChatErrorKind _lastAgentErrorKind = ChatErrorKind.Unknown;

    /// <summary>当前 AI 分析进度文本（用于展示在预留面板）。</summary>
    private string _agentProgressText = "";

    // ==================== 入口 ====================

    /// <summary>
    /// 入口按钮在清理中心页头：有扫描结果才可点；没配置模型时先打开设置。
    /// </summary>
    private async void AiReport_Click(object sender, RoutedEventArgs e)
    {
        if (_agentBusy) return;
        if (!AiConfigured())
        {
            SetOrganizeNote(Loc.AiReportNotConfigured);
            RefreshDockedReportPlaceholder();
            OpenOverlay(Loc.SettingsTitle, settings: true);
            return;
        }
        if (_root == null)
        {
            SetOrganizeNote(Loc.AiReportNeedScan);
            RefreshDockedReportPlaceholder();
            return;
        }

        _agentBusy = true;
        _lastAgentError = "";
        _lastAgentErrorKind = ChatErrorKind.Unknown;
        _agentProgressText = "";
        UpdateAiReportButton();
        SetOrganizeNote(Loc.AiReportBusy);
        if (_lastAgentReport == null) RefreshDockedReportPlaceholder();
        int generation = _scanGeneration;
        var sw = Stopwatch.StartNew();
        try
        {
            var provider = App.Settings.DecisionProvider();
            var modelId = App.Settings.DecisionModelId();
            if (provider == null || string.IsNullOrWhiteSpace(modelId))
            {
                _lastAgentError = Loc.AiReportNotConfigured;
                SetOrganizeNote(_lastAgentError);
                return;
            }

            using var cts = new CancellationTokenSource();
            _agentCts = cts;
            var root = _root;
            var quality = _scanQuality;
            string driveRoot = Path.GetPathRoot(root.FullPath ?? "") ?? "";
            // 用扫描已用总量作为上限参考，避免在剩余空间紧张时把文件夹可清理体积按比例缩水到几百 MB。
            long sessionCapBytes = Math.Max(root.Size, FreeBytesOf(root));

            var model = ChatModelFactory.Create(provider, modelId);
            RefreshClassifyCategoryMemo();
            var categories = _classifyCachedCats.Select(c => c.Clone()).ToList();
            bool fullPaths = App.Settings.AiSendFullPaths;
            bool includeDownloads = App.Settings.ClassifyIncludeDownloadsChildren;
            bool refresh = System.Windows.Input.Keyboard.Modifiers.HasFlag(System.Windows.Input.ModifierKeys.Shift);
            var ignored = new HashSet<string>(App.Settings.ClassifyIgnoredPaths, StringComparer.OrdinalIgnoreCase);
            foreach (var kept in _keepStore.ListAll()) ignored.Add(kept.Path);
            var cachePath = Path.Combine(AppPaths.ConfigDirectory,
                $"analysis-{FolderIndex.MakeFolderId(root.FullPath ?? driveRoot)}.json");
            var scope = System.Text.Json.JsonSerializer.Serialize(new
            {
                PromptBuilder.Version, provider.Id, provider.Protocol, provider.BaseUrl,
                modelId, fullPaths, includeDownloads, categories,
            });
            _agentProgressText = "正在识别软件、项目和已分析的目录…";
            if (_lastAgentReport == null) RefreshDockedReportPlaceholder();
            var (built, cache) = await Task.Run(() =>
            {
                var snapshot = new AnalysisCache(cachePath, scope, refresh);
                _classifyFastInstalled ??= FolderClassificationService.ReadInstalledLocationsFast();
                var ctx = FolderClassificationService.BuildContext(_folderPurpose.Evidence, _classifyFastInstalled, ignored);
                return (FolderClassificationService.BuildCandidates(root, categories, ctx, includeDownloads, cache: snapshot), snapshot);
            }, cts.Token);
            cts.Token.ThrowIfCancellationRequested();
            int previousIdentities = built.Count(x => x.FromAi);
            var service = new AgentReportService(model, new AgentReportOptions
            {
                IsUserKept = _keepStore.IsKept,
                Cache = cache,
                PreferLocalIdentities = true,
                CardOptions = new EvidenceCardOptions { ReadProduct = ReadApplicationProduct },
                ClassificationHints = built.Where(i => !i.IsBlocked && !i.LocalConfirmed)
                    .ToDictionary(i => i.SourceEntry, i => new ClassificationInput(i.IdentityKey, i.FromAi ? null : i.ClassificationHint)),
                Categories = categories.Where(c => c.Enabled && c.Id.Length > 0)
                    .GroupBy(c => c.Id, StringComparer.OrdinalIgnoreCase)
                    .ToDictionary(g => g.Key, g => g.First().Name + "：" + g.First().Description, StringComparer.OrdinalIgnoreCase),
            });
            var progress = new Progress<AgentReportProgress>(p =>
            {
                if (generation != _scanGeneration || !ReferenceEquals(_agentCts, cts) || cts.IsCancellationRequested) return;
                string step = !string.IsNullOrWhiteSpace(p.Message)
                    ? p.Message
                    : (p.Total > 0 ? Loc.AiReportProgress(Math.Min(p.Completed, p.Total), p.Total) : Loc.AiReportBusy);
                if (AiReportBtnText != null)
                {
                    AiReportBtnText.Text = p.Phase == "calling" && p.Total > 0
                        ? Loc.AiReportProgress(Math.Min(p.Completed + 1, p.Total), p.Total)
                        : Loc.AiReportBusy;
                }
                _agentProgressText = step;
                if (_lastAgentReport == null) RefreshDockedReportPlaceholder();
            });

            _agentProgressText = "正在同步分析垃圾并开启逐行智能排序归拢…";
            if (_lastAgentReport == null) RefreshDockedReportPlaceholder();

            CancelStartupChoreographyAndFlush();
            // 若左侧当前正展示上一次报告（点击了「重分析」），先平滑切回四色圆环舞台再启动灵动旋转
            SetDockedReportVisible(false);
            SetRadialAiRotating(true);

            var reportTask = RunDockedAgentReportCoreAsync(service, root, driveRoot, quality, sessionCapBytes, modelId, progress, sw, cts.Token);
            var classifyTask = RunUnifiedClassifyStreamingAsync(model, built, categories, fullPaths, reportTask, cts.Token);

            await Task.WhenAll(reportTask, classifyTask);
            cts.Token.ThrowIfCancellationRequested();
            var classifyOutcome = classifyTask.Result;
            var result = reportTask.Result;

            SetRadialAiRotating(false);

            if (result.Ok && result.Report != null)
            {
                foreach (var item in built.Where(i => i.FromAi && i.IdentityKey.Length > 0 && !i.IsKeepInPlace))
                    cache.RememberIdentity(item.IdentityKey, new(item.CategoryId, item.AiReason));
                if (classifyOutcome.Ok && !await Task.Run(cache.Save, cts.Token))
                    AppLog.Warn("AI", "analysis cache not saved");
                cts.Token.ThrowIfCancellationRequested();
                int requests = result.Calls + classifyOutcome.Calls;
                long tokens = (long)result.Usage.InputTokens + result.Usage.OutputTokens
                    + classifyOutcome.Usage.InputTokens + classifyOutcome.Usage.OutputTokens;
                AppLog.Info("AI", $"analysis candidates={result.Candidates} reused={result.Reused} localReports={result.LocalReports} localCategories={built.Count(i => i.LocalConfirmed)} identities={previousIdentities} shared={result.Identities.Count} calls={requests} tokens={tokens} ms={sw.ElapsedMilliseconds}");
                // 等右侧所有 1200ms 慢赏排序落地完成后，左侧四色圆环丝滑转换为 AI 清理报告面板！
                ShowDockedAgentReport(result.Report);
                SetOrganizeNote($"分析 {result.Candidates} 个目录，复用 {result.Reused} 条建议 · {requests} 次请求 · {tokens:N0} Token · {sw.Elapsed.TotalSeconds:0.0} 秒");
                if (!classifyOutcome.Ok && !string.IsNullOrWhiteSpace(classifyOutcome.Error))
                    SetOrganizeNote(Loc.AiReportMeta(modelId, result.Report.AllItems.Count(),
                        FileEntry.FormatSize(result.Report.TotalReclaimableBytes)) + " · 整理分类：" + classifyOutcome.Error);
            }
            else
            {
                // AI 报告失败（如 HTTP 402 欠费、密钥无效、限流或断网）：
                // 左侧立刻平滑切入醒目诊断面板告知用户原因并提供「打开设置 / 重试」，绝不静默停在圆环上！
                string errText = !string.IsNullOrWhiteSpace(result.Error)
                    ? result.Error!
                    : (!string.IsNullOrWhiteSpace(classifyOutcome.Error) ? classifyOutcome.Error : "AI 服务请求失败，请检查配置或重试");
                ShowDockedAgentError(errText, result.ErrorKind);
                SetOrganizeNote(Loc.AiReportFailed(errText));
            }

            // 同步落入当前盘符的内存会话缓存，切去其他盘再切回秒恢复报告与彩色分组
            SaveActiveDriveToCache();
            RefreshDriveCards();
        }
        catch (OperationCanceledException)
        {
            if (generation == _scanGeneration) SetOrganizeNote(Loc.AiReportNeedScan);
        }
        catch (Exception ex)
        {
            if (generation != _scanGeneration) return;
            string errText = AppError.From(ex, "ai-report").UserMessage;
            ShowDockedAgentError(errText, ChatErrorKind.Unknown);
            SetOrganizeNote(Loc.AiReportFailed(errText));
            AppLog.Record("AI", ex, "agent-report");
        }
        finally
        {
            _agentBusy = false;
            _agentCts = null;
            _agentProgressText = "";
            if (generation == _scanGeneration) SetRadialAiRotating(false);
            if (AiReportBtnText != null) AiReportBtnText.Text = Loc.AiReportBtn;
            UpdateAiReportButton();
            if (generation == _scanGeneration && _lastAgentReport == null) RefreshDockedReportPlaceholder();
        }
    }

    private static string? ReadApplicationProduct(FileEntry exe)
    {
        // 仅查询本地固定盘上排在首位的主程序版本资源，不执行程序或唤醒云文件。
        try
        {
            if (!Path.IsPathFullyQualified(exe.FullPath) || exe.FullPath.StartsWith(@"\\")
                || new DriveInfo(exe.FullPath[..3]).DriveType != DriveType.Fixed) return null;
            var attrs = File.GetAttributes(exe.FullPath);
            if ((attrs & (FileAttributes.Offline | FileAttributes.ReparsePoint | FileAttributes.Directory)) != 0) return null;
            var version = FileVersionInfo.GetVersionInfo(exe.FullPath);
            var product = string.IsNullOrWhiteSpace(version.ProductName) ? version.FileDescription : version.ProductName;
            if (string.IsNullOrWhiteSpace(product)) return null;
            var hint = $"{product} {version.CompanyName}".Trim();
            return hint[..Math.Min(96, hint.Length)];
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException
            or System.ComponentModel.Win32Exception or NotSupportedException) { return null; }
    }

    private async Task<AgentReportResult> RunDockedAgentReportCoreAsync(
        AgentReportService service,
        FileEntry root,
        string driveRoot,
        ScanQuality? quality,
        long sessionCapBytes,
        string modelId,
        IProgress<AgentReportProgress> progress,
        Stopwatch sw,
        CancellationToken ct)
    {
        var (session, result) = await Task.Run(async () =>
        {
            var s = ScanSession.Create(driveRoot, root, quality, freeBytes: sessionCapBytes);
            var r = await service.AnalyzeAsync(s, progress, ct);
            return (s, r);
        }, ct);

        ct.ThrowIfCancellationRequested();
        _agentSession = session;

        if (result.Ok && result.Report != null)
        {
            _lastAgentReport = result.Report;
            _lastAgentError = "";
            SetOrganizeNote(Loc.AiReportMeta(modelId, result.Report.AllItems.Count(),
                FileEntry.FormatSize(result.Report.TotalReclaimableBytes)));
            ApplyReportToOrganizeTree(result.Report);
            AppLog.Info("AI", $"agent-report ok items={result.Report.AllItems.Count()} calls={result.Calls} in={result.Usage.InputTokens} out={result.Usage.OutputTokens} ms={sw.ElapsedMilliseconds}");
        }
        else
        {
            AppLog.Warn("AI", $"agent-report failed kind={result.ErrorKind} calls={result.Calls} ms={sw.ElapsedMilliseconds} err={result.Error}");
        }

        return result;
    }

    /// <summary>按钮可用性只由「有没有扫描结果 + 是否在扫描/分析」决定，与清理列表无关。</summary>
    private void UpdateAiReportButton()
    {
        if (AiReportBtn == null) return;
        AiReportBtn.IsEnabled = _root != null && !_scanning && !_agentBusy;
        UpdateAiReportDockToggle();
    }

    /// <summary>重扫/关窗时取消正在跑的 AI 分析，清掉旧报告标色并回到预留引导状态。</summary>
    private void CancelAgentReport()
    {
        try { _agentCts?.Cancel(); } catch { /* 已经释放/取消过 */ }
        SetRadialAiRotating(false);
        SetDockedReportVisible(false);
        ResetClassifyStageOnScanChange();
        _lastAgentReport = null;
        _dockedReportRenderedFor = null;
        _lastAgentError = "";
        _lastAgentErrorKind = ChatErrorKind.Unknown;
        _agentProgressText = "";
        _aiReportAnnotations.Clear();
        foreach (var node in _organizeAll) node.ClearAiAnnotation();
        RefreshOrganizeRows();
        RefreshDockedReportPlaceholder();
        UpdateAiReportDockToggle();
    }

    private static long FreeBytesOf(FileEntry root)
    {
        try
        {
            var path = Path.GetPathRoot(root.FullPath ?? "");
            if (string.IsNullOrEmpty(path)) return 0;
            var info = new DriveInfo(path);
            return info.IsReady ? info.AvailableFreeSpace : 0;
        }
        catch
        {
            return 0;
        }
    }

    // ==================== 右侧分屏面板 & 大窗弹层 ====================

    /// <summary>将 AI 报告结果同步到左侧文件夹树的三色标记与结论摘要（绝不修改勾选状态）。</summary>
    private void ApplyReportToOrganizeTree(AgentReport report)
    {
        _aiReportAnnotations.Clear();
        foreach (var node in _organizeAll) node.ClearAiAnnotation();

        foreach (var item in report.AllItems)
        {
            var folder = ResolveReportFolder(item.FolderId);
            if (folder == null) continue;

            var (tone, badge) = item.Verdict switch
            {
                ReportVerdict.Recommend => (FolderColorTone.Green, Loc.AiReportRecommend),
                ReportVerdict.Consider => (FolderColorTone.Yellow, Loc.AiReportConsider),
                ReportVerdict.Keep => (FolderColorTone.Red, Loc.AiReportKeep),
                _ => (FolderColorTone.Yellow, Loc.AiReportConsider),
            };
            string brief = !string.IsNullOrWhiteSpace(item.Why) ? item.Why.Trim() : item.Title;
            string summary = brief;
            if (!string.IsNullOrWhiteSpace(item.Risk))
                summary += " · " + Loc.AiReportRisk(item.Risk);

            string norm = CleanListSnapshot.NormPath(folder.FullPath);
            if (norm.Length > 0)
                _aiReportAnnotations[norm] = (tone, badge, summary, brief);

            if (_organizeByDir.TryGetValue(folder, out var node))
                node.ApplyAiAnnotation(tone, badge, summary, brief);
        }

        if (!_classifySortActive)
            RefreshOrganizeRows();
    }

    /// <summary>AI 分析完成后，在左侧主栏丝滑展示清理建议报告（替代圆环舞台，右侧始终保持宽敞双栏）。</summary>
    private void ShowDockedAgentReport(AgentReport report, bool animate = true)
    {
        _lastAgentReport = report;
        if (OrganizeReportHeaderTitle != null)
        {
            string driveTag = !string.IsNullOrWhiteSpace(_activeDriveKey) ? _activeDriveKey.TrimEnd('\\') : "";
            OrganizeReportHeaderTitle.Text = driveTag.Length > 0
                ? $"{Loc.AiReportTitle} · {driveTag}"
                : Loc.AiReportTitle;
        }
        if (OrganizeReportExpandBtn != null)
            OrganizeReportExpandBtn.Visibility = Visibility.Collapsed;
        if (OrganizeReportCloseBtn != null)
            OrganizeReportCloseBtn.Visibility = Visibility.Collapsed;

        _dockedReportRenderedFor = null;
        if (OrganizeReportContent != null)
        {
            PopulateReportPanel(OrganizeReportContent, report, isDocked: true, animate: animate);
            _dockedReportRenderedFor = report;
        }
        SetDockedReportVisible(true, animate);
        UpdateAiReportDockToggle();
    }

    /// <summary>AI 调用失败（如欠费 HTTP 402 / 密钥失效 / 断网）时，左侧切入醒目诊断卡提醒用户。</summary>
    private void ShowDockedAgentError(string errorMessage, ChatErrorKind errorKind)
    {
        _lastAgentReport = null;
        _dockedReportRenderedFor = null;
        _lastAgentError = (errorMessage ?? "").Trim();
        _lastAgentErrorKind = errorKind;
        RefreshDockedReportPlaceholder();
        SetDockedReportVisible(true);
        UpdateAiReportDockToggle();
    }

    private static (string Headline, string Advice) DescribeAgentErrorForUser(string err, ChatErrorKind kind)
    {
        string raw = err ?? "";
        if (raw.Contains("HTTP 404", StringComparison.OrdinalIgnoreCase)
            || raw.Contains("model_not_found", StringComparison.OrdinalIgnoreCase)
            || raw.Contains("未找到模型", StringComparison.Ordinal))
        {
            return (
                "找不到指定的模型或端点",
                "模型服务端返回 404，可能是模型 ID 填错，或自定义的 Base URL 路径/接口协议选错。请在设置中核对模型名称与协议。");
        }

        if (kind == ChatErrorKind.Quota
            || raw.Contains("HTTP 402", StringComparison.OrdinalIgnoreCase)
            || raw.Contains("insufficient balance", StringComparison.OrdinalIgnoreCase)
            || raw.Contains("insufficient_quota", StringComparison.OrdinalIgnoreCase)
            || raw.Contains("quota exceeded", StringComparison.OrdinalIgnoreCase)
            || raw.Contains("余额", StringComparison.Ordinal)
            || raw.Contains("额度不足", StringComparison.Ordinal))
        {
            return (
                "AI 账户余额或额度不足",
                "当前配置的模型接口提示余额耗尽，未能生成 AI 深度清理建议。右侧目录已由本地规则完成软件内初步分类（不改动磁盘文件）；请前往对应平台充值，或在设置中切换其他可用模型。");
        }

        if (kind == ChatErrorKind.Auth
            || raw.Contains("HTTP 401", StringComparison.OrdinalIgnoreCase)
            || raw.Contains("HTTP 403", StringComparison.OrdinalIgnoreCase)
            || raw.Contains("密钥无效", StringComparison.Ordinal))
        {
            return (
                "API 密钥无效或无权限",
                "模型服务端拒绝了当前 API Key。请打开设置检查密钥是否填写正确、是否已过期或拥有该模型权限。");
        }

        if (kind == ChatErrorKind.RateLimited
            || raw.Contains("HTTP 429", StringComparison.OrdinalIgnoreCase)
            || raw.Contains("限流", StringComparison.Ordinal)
            || raw.Contains("频繁", StringComparison.Ordinal))
        {
            return (
                "接口触发限流（请求过频）",
                "当前账号触发了速率限制，请稍等几秒后重试，或在设置中切换到其他可用模型。");
        }

        if (kind == ChatErrorKind.Timeout || raw.Contains("超时", StringComparison.Ordinal))
        {
            return (
                "连接 AI 接口超时",
                "等待模型响应超时。请检查当前网络/代理连接，或切换响应更快的对话模型后重试。");
        }

        if (kind == ChatErrorKind.Network || raw.Contains("无法连接", StringComparison.Ordinal))
        {
            return (
                "无法连接到 AI 服务",
                "未能连上配置的模型接口，请检查网络、代理状态或接口地址（Base URL）。");
        }

        return (
            "AI 深度分析未能完成",
            "模型服务返回异常，右侧目录已由本地规则完成初步归类。请查看下方详细报错，或打开设置切换模型后重试。");
    }

    /// <summary>在尚未生成报告或 AI 调用异常时，在左侧面板渲染极简状态或醒目错误诊断卡。</summary>
    private void RefreshDockedReportPlaceholder()
    {
        if (OrganizeReportContent == null || _lastAgentReport != null) return;
        string driveTag = !string.IsNullOrWhiteSpace(_activeDriveKey) ? _activeDriveKey.TrimEnd('\\') : "";
        if (OrganizeReportHeaderTitle != null)
        {
            OrganizeReportHeaderTitle.Text = !_agentBusy && _lastAgentError.Length > 0
                ? (driveTag.Length > 0 ? $"AI 连接异常 · {driveTag}" : "AI 连接异常")
                : Loc.AiReportTitle;
        }
        if (OrganizeReportExpandBtn != null)
            OrganizeReportExpandBtn.Visibility = Visibility.Collapsed;

        OrganizeReportContent.Children.Clear();

        var ctaStyle = TryFindResource("OrangePillButton") as Style ?? TryFindResource("PrimaryButton") as Style;
        var chipStyle = TryFindResource("ChipButton") as Style;
        var ghostStyle = TryFindResource("GhostButton") as Style;

        // AI 调用失败：在左侧栏展示醒目、人话、可一键修复的诊断卡
        if (!_agentBusy && _lastAgentError.Length > 0)
        {
            var (headline, advice) = DescribeAgentErrorForUser(_lastAgentError, _lastAgentErrorKind);
            var errStack = new StackPanel
            {
                Margin = new Thickness(4, 14, 4, 12),
                HorizontalAlignment = HorizontalAlignment.Stretch,
            };

            var cardBody = new StackPanel();
            cardBody.Children.Add(new TextBlock
            {
                Text = "⚠  " + headline,
                FontSize = 13,
                FontWeight = FontWeights.SemiBold,
                Foreground = ThemeService.Brush("BrandAccent"),
                TextWrapping = TextWrapping.Wrap,
            });
            cardBody.Children.Add(new TextBlock
            {
                Text = advice,
                FontSize = 11.5,
                Foreground = ThemeService.Brush("Text"),
                TextWrapping = TextWrapping.Wrap,
                LineHeight = 18,
                Margin = new Thickness(0, 8, 0, 10),
            });
            cardBody.Children.Add(new Border
            {
                Background = ThemeService.Brush("CardSurface"),
                BorderBrush = ThemeService.Brush("Border"),
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(8),
                Padding = new Thickness(9, 7, 9, 7),
                Child = new TextBlock
                {
                    Text = _lastAgentError,
                    FontSize = 10.5,
                    Foreground = ThemeService.Brush("TextDim"),
                    TextWrapping = TextWrapping.Wrap,
                },
            });

            errStack.Children.Add(new Border
            {
                Background = ThemeService.Brush("BrandAccentSoft"),
                BorderBrush = ThemeService.Brush("BrandAccent"),
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(12),
                Padding = new Thickness(13, 12, 13, 12),
                Margin = new Thickness(0, 0, 0, 12),
                Child = cardBody,
            });

            var openSettingsBtn = new Button
            {
                Content = "打开设置 · 切换模型 / 密钥",
                Style = ctaStyle,
                Height = 34,
                Padding = new Thickness(14, 0, 14, 0),
                FontSize = 11.5,
                HorizontalAlignment = HorizontalAlignment.Stretch,
                Margin = new Thickness(0, 0, 0, 8),
            };
            openSettingsBtn.Click += (_, _) => OpenOverlay(Loc.SettingsTitle, settings: true);
            errStack.Children.Add(openSettingsBtn);

            var retryBtn = new Button
            {
                Content = "↻ 重新连接并分析",
                Style = chipStyle,
                Height = 32,
                Padding = new Thickness(12, 0, 12, 0),
                FontSize = 11.5,
                HorizontalAlignment = HorizontalAlignment.Stretch,
                Margin = new Thickness(0, 0, 0, 6),
            };
            retryBtn.Click += AiReport_Click;
            errStack.Children.Add(retryBtn);

            var backRingBtn = new Button
            {
                Content = "返回磁盘概览圆环",
                Style = ghostStyle,
                Height = 30,
                Padding = new Thickness(10, 0, 10, 0),
                FontSize = 11,
                HorizontalAlignment = HorizontalAlignment.Stretch,
            };
            backRingBtn.Click += (_, _) => SetDockedReportVisible(false);
            errStack.Children.Add(backRingBtn);

            OrganizeReportContent.Children.Add(errStack);
            return;
        }

        var stack = new StackPanel
        {
            Margin = new Thickness(8, 28, 8, 12),
            HorizontalAlignment = HorizontalAlignment.Stretch,
        };

        if (_agentBusy)
        {
            stack.Children.Add(new TextBlock
            {
                Text = _agentProgressText.Length > 0 ? _agentProgressText : (Loc.IsEn ? "Analyzing..." : "分析中…"),
                FontSize = 11.5,
                FontWeight = FontWeights.SemiBold,
                Foreground = ThemeService.Brush("BrandAccent"),
                TextWrapping = TextWrapping.Wrap,
                TextAlignment = TextAlignment.Center,
            });
            stack.Children.Add(new ProgressBar
            {
                Height = 3,
                IsIndeterminate = true,
                Margin = new Thickness(16, 10, 16, 0),
            });
        }
        else if (_scanning)
        {
            stack.Children.Add(new TextBlock
            {
                Text = Loc.IsEn ? "Scanning..." : "扫描中…",
                FontSize = 11.5,
                Foreground = ThemeService.Brush("TextMuted"),
                TextAlignment = TextAlignment.Center,
            });
        }
        else if (_root == null)
        {
            stack.Children.Add(new TextBlock
            {
                Text = Loc.IsEn ? "Scan a drive first" : "请先扫描",
                FontSize = 11.5,
                Foreground = ThemeService.Brush("TextMuted"),
                TextAlignment = TextAlignment.Center,
            });
        }
        else if (!AiConfigured())
        {
            stack.Children.Add(new TextBlock
            {
                Text = Loc.IsEn ? "AI not configured" : "未配置 AI",
                FontSize = 11.5,
                Foreground = ThemeService.Brush("TextDim"),
                TextAlignment = TextAlignment.Center,
                Margin = new Thickness(0, 0, 0, 12),
            });
            var settingsBtn = new Button
            {
                Content = Loc.AiReportPlaceholderOpenSettings,
                Style = ctaStyle,
                Padding = new Thickness(18, 6, 18, 6),
                FontSize = 12,
                HorizontalAlignment = HorizontalAlignment.Center,
            };
            settingsBtn.Click += (_, _) => OpenOverlay(Loc.SettingsTitle, settings: true);
            stack.Children.Add(settingsBtn);
        }
        else
        {
            var runBtn = new Button
            {
                Content = Loc.AiReportPlaceholderAction,
                Style = ctaStyle,
                Padding = new Thickness(20, 7, 20, 7),
                FontSize = 12,
                HorizontalAlignment = HorizontalAlignment.Center,
            };
            runBtn.Click += AiReport_Click;
            stack.Children.Add(runBtn);
        }

        OrganizeReportContent.Children.Add(stack);
    }

    private void SetDockedReportVisible(bool visible, bool animate = true)
    {
        if (OrganizeReportPanel == null) return;

        if (visible)
        {
            bool wasHidden = OrganizeReportPanel.Visibility != Visibility.Visible;
            if (_lastAgentReport == null)
            {
                RefreshDockedReportPlaceholder();
            }
            else if (!ReferenceEquals(_dockedReportRenderedFor, _lastAgentReport) && OrganizeReportContent != null)
            {
                PopulateReportPanel(OrganizeReportContent, _lastAgentReport, isDocked: true);
                _dockedReportRenderedFor = _lastAgentReport;
            }

            OrganizeReportPanel.Visibility = Visibility.Visible;
            if (animate && wasHidden && CanAnimate)
            {
                // 左侧圆环舞台轻柔上浮淡出，AI 清理报告面板从下方丝滑滑入接管左侧栏
                if (RadialRingStageContainer != null && RadialRingStageContainer.Visibility == Visibility.Visible)
                {
                    int ringEpoch = NextMotionEpoch(RadialRingStageContainer);
                    var (rTr, _) = EnsureCompositeTransform(RadialRingStageContainer);
                    var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
                    var rY = new DoubleAnimation(0.0, -18.0, TimeSpan.FromMilliseconds(280)) { EasingFunction = ease };
                    var rO = new DoubleAnimation(1.0, 0.0, TimeSpan.FromMilliseconds(260)) { EasingFunction = ease };
                    rO.Completed += (_, _) =>
                    {
                        if (!IsMotionEpoch(RadialRingStageContainer, ringEpoch)) return;
                        RadialRingStageContainer.Visibility = Visibility.Collapsed;
                        RadialRingStageContainer.BeginAnimation(OpacityProperty, null);
                        rTr.BeginAnimation(TranslateTransform.YProperty, null);
                        RadialRingStageContainer.Opacity = 1.0;
                        rTr.Y = 0.0;
                    };
                    rTr.BeginAnimation(TranslateTransform.YProperty, rY);
                    RadialRingStageContainer.BeginAnimation(OpacityProperty, rO);
                }

                AnimateSlideFadeIn(OrganizeReportPanel, offsetX: 0, offsetY: 22, durationMs: 420, fromOpacity: 0.0);
            }
            else
            {
                if (RadialRingStageContainer != null)
                {
                    NextMotionEpoch(RadialRingStageContainer);
                    RadialRingStageContainer.Visibility = Visibility.Collapsed;
                    RadialRingStageContainer.Opacity = 1.0;
                }
                OrganizeReportPanel.BeginAnimation(OpacityProperty, null);
                OrganizeReportPanel.Opacity = 1.0;
            }
        }
        else
        {
            bool wasReportVisible = OrganizeReportPanel.Visibility == Visibility.Visible;
            NextMotionEpoch(OrganizeReportPanel);
            OrganizeReportPanel.BeginAnimation(OpacityProperty, null);
            OrganizeReportPanel.Visibility = Visibility.Collapsed;
            OrganizeReportPanel.Opacity = 1.0;

            if (RadialRingStageContainer != null)
            {
                NextMotionEpoch(RadialRingStageContainer);
                RadialRingStageContainer.BeginAnimation(OpacityProperty, null);
                if (RadialRingStageContainer.RenderTransform is TransformGroup)
                {
                    var (rTr, _) = EnsureCompositeTransform(RadialRingStageContainer);
                    rTr.BeginAnimation(TranslateTransform.YProperty, null);
                    rTr.Y = 0.0;
                }
                RadialRingStageContainer.Visibility = Visibility.Visible;
                RadialRingStageContainer.Opacity = 1.0;
                if (animate && wasReportVisible && CanAnimate)
                    AnimateSlideFadeIn(RadialRingStageContainer, offsetX: 0, offsetY: -12, durationMs: 280, fromOpacity: 0.0);
            }
        }
        UpdateAiReportDockToggle();
    }

    private void UpdateAiReportDockToggle()
    {
        if (AiReportToggleBtn == null) return;
        // 报告直接由左侧圆环栏丝滑转换呈现，不再显示多余的切换按钮
        AiReportToggleBtn.Visibility = Visibility.Collapsed;
    }

    private void AiReportToggle_Click(object sender, RoutedEventArgs e)
    {
        bool isOpen = OrganizeReportPanel?.Visibility == Visibility.Visible;
        SetDockedReportVisible(!isOpen);
    }

    private void OrganizeReportClose_Click(object sender, RoutedEventArgs e)
        => SetDockedReportVisible(false);

    private void OrganizeReportExpand_Click(object sender, RoutedEventArgs e)
    {
        if (_lastAgentReport == null) return;
        ShowAgentReport(_lastAgentReport);
    }

    private void ShowAgentReport(AgentReport report)
    {
        _lastAgentReport = report;
        DialogTitle.Text = Loc.AiReportTitle;
        SettingsBody.Visibility = Visibility.Collapsed;
        ProvEditBody.Visibility = Visibility.Collapsed;
        AboutBody.Visibility = Visibility.Collapsed;
        ScanDetailsBody.Visibility = Visibility.Collapsed;
        if (AdminAdviceBody != null) AdminAdviceBody.Visibility = Visibility.Collapsed;
        SelectionBody.Visibility = Visibility.Collapsed;
        RuleSelectBody.Visibility = Visibility.Collapsed;
        AlertBody.Visibility = Visibility.Collapsed;
        ConfirmButtons.Visibility = Visibility.Collapsed;
        ReportBody.Visibility = Visibility.Visible;
        DialogCard.Width = 940;
        DialogCard.MaxHeight = 760;
        DialogClose.Visibility = Visibility.Visible;
        DialogClose.Content = Loc.Close;

        BuildReportContent(report);
        ShowOverlay();
    }

    private void BuildReportContent(AgentReport report)
    {
        PopulateReportPanel(ReportContent, report, isDocked: false);
    }

    private void PopulateReportPanel(StackPanel container, AgentReport report, bool isDocked, bool animate = true)
    {
        container.Children.Clear();
        bool runStagger = animate && CanAnimate;

        var allItems = report.AllItems.ToLookup(i => i.Verdict == ReportVerdict.Unknown ? ReportVerdict.Consider : i.Verdict);
        var expanded = _reportExpansions.GetOrCreateValue(report);
        string meta = Loc.AiReportMeta(report.Model, report.AllItems.Count(), FileEntry.FormatSize(report.TotalReclaimableBytes));
        if (!string.IsNullOrWhiteSpace(report.Summary)) meta += "\n" + report.Summary.Trim();

        var statusBlock = AddText("", 11, "TextMuted", FontWeights.Normal, new Thickness(0, 0, 0, 8));
        statusBlock.Visibility = Visibility.Collapsed;
        if (isDocked) _dockedReportStatusText = statusBlock;
        else _reportStatusText = statusBlock;
        container.Children.Add(statusBlock);

        if (!string.IsNullOrEmpty(report.Degraded))
        {
            var reason = report.Warnings.Count > 0 ? report.Warnings[0] : "degraded";
            container.Children.Add(AddText(Loc.AiReportDegraded(reason), 11, "ToneYellowAccent", FontWeights.Normal, new Thickness(0, 0, 0, 8)));
        }

        if (allItems.Count == 0)
        {
            container.Children.Add(AddText(Loc.AiReportEmpty, 12, "TextDim", FontWeights.Normal, new Thickness(0, 6, 0, 6)));
            return;
        }

        var categories = _classifyCachedCats.Count > 0 ? _classifyCachedCats : App.Settings.EffectiveClassifyCategories();
        var byPath = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var entry in _classifyAllItems)
            byPath[OrganizeNormalizePath(entry.SourcePath)] = EffectiveGroupKey(entry);

        (string Id, string Name) ClassifySingle(ReportItem item)
        {
            var entry = ResolveReportFolder(item.FolderId);
            string id = item.CategoryId;
            if (entry != null && byPath.TryGetValue(OrganizeNormalizePath(entry.FullPath), out var current))
                id = current;
            if (string.IsNullOrWhiteSpace(id))
            {
                var name = entry?.Name ?? Path.GetFileName(item.RelPath);
                id = FolderClassificationService.SuggestCategoryByName(
                    string.IsNullOrWhiteSpace(name) ? item.Title : name, categories);
            }
            var rule = categories.FirstOrDefault(c => c.Enabled && string.Equals(c.Id, id, StringComparison.OrdinalIgnoreCase));
            return rule == null
                ? (ClassifyCategoryRule.KeepId, Loc.IsEn ? "Uncategorized" : "未归类")
                : (rule.Id, rule.Name);
        }

        var groups = new[]
        {
            (ReportVerdict.Recommend, Loc.IsEn ? "Cleanable" : "可清理"),
            (ReportVerdict.Consider, Loc.IsEn ? "Review" : "待看"),
            (ReportVerdict.Keep, Loc.IsEn ? "Protected" : "保护"),
        };
        foreach (var (verdict, title) in groups)
        {
            var tree = ReportFolderTree.Build(allItems[verdict], i => ResolveReportFolder(i.FolderId)?.FullPath);
            tree.GroupStandaloneItems(ClassifySingle);
            var group = BuildReportFold(tree, verdict, expanded, isDocked, title, meta);
            container.Children.Add(group);
            if (runStagger)
                AnimateSlideFadeIn(group, offsetY: 6, durationMs: 200, delayMs: (int)verdict * 32, fromOpacity: 0.0);
        }
    }

    private Grid BuildReportHeader(ReportFolderTree tree, string? groupTitle, string? meta)
    {
        bool isGroup = groupTitle != null;
        string label = groupTitle ?? tree.Label;
        var header = new Grid { Height = isGroup ? 39 : 32, ToolTip = meta ?? label };
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(isGroup ? 0 : 18) });
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        header.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(57) });
        if (!isGroup)
        {
            Brush iconBrush = ThemeService.Brush("TextDim");
            if (tree.CategoryId is string id)
            {
                int index = _classifyCachedCats.FindIndex(c => string.Equals(c.Id, id, StringComparison.OrdinalIgnoreCase));
                iconBrush = CachedHexBrushConverter.Resolve(ClassifyCategoryPalette.For(id, Math.Max(0, index)).AccentHex);
            }
            header.Children.Add(new System.Windows.Shapes.Path
            {
                Data = TryFindResource(tree.CategoryId == null ? "IconFolderOutline" : "IconApps") as Geometry,
                Stretch = Stretch.Uniform, Width = 13, Height = 13, Fill = iconBrush,
                VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Left,
            });
        }

        void AddColumn(int column, string text, double fontSize, string color, FontWeight weight)
        {
            var block = new TextBlock
            {
                Text = text, FontSize = fontSize, FontWeight = weight, Foreground = ThemeService.Brush(color),
                TextAlignment = column == 1 ? TextAlignment.Left : TextAlignment.Right,
                VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis,
                Margin = column == 1 ? new Thickness(0, 0, 4, 0) : new Thickness(0),
            };
            Grid.SetColumn(block, column);
            header.Children.Add(block);
        }
        int separator = label.LastIndexOf('\\');
        if (!isGroup && tree.CategoryId == null && separator >= 0)
        {
            // 压缩路径优先保留末级目录；宽度不够时只截短它前面的路径。
            var path = new DockPanel { HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(0, 0, 4, 0) };
            var leaf = new TextBlock { Text = label[separator..], FontSize = 13, FontWeight = FontWeights.Medium, Foreground = ThemeService.Brush("Text"),
                TextTrimming = TextTrimming.CharacterEllipsis };
            DockPanel.SetDock(leaf, Dock.Right);
            path.Children.Add(leaf);
            path.Children.Add(new TextBlock { Text = label[..separator], FontSize = 12, Foreground = ThemeService.Brush("TextDim"),
                TextTrimming = TextTrimming.CharacterEllipsis });
            Grid.SetColumn(path, 1);
            header.Children.Add(path);
        }
        else AddColumn(1, label, isGroup ? 14 : 13, "Text", isGroup ? FontWeights.SemiBold : FontWeights.Medium);
        AddColumn(2, Loc.IsEn ? tree.Count.ToString() : $"{tree.Count} 项", 10.5, "TextDim", FontWeights.Normal);
        AddColumn(3, FileEntry.FormatSize(tree.Bytes), isGroup ? 12.5 : 11.5, isGroup ? "Text" : "TextDim",
            isGroup ? FontWeights.SemiBold : FontWeights.Normal);
        return header;
    }

    private Expander BuildReportFold(ReportFolderTree tree, ReportVerdict verdict, HashSet<string> expanded,
        bool isDocked, string? groupTitle = null, string? meta = null)
    {
        bool isGroup = groupTitle != null;
        string key = $"{verdict}:{tree.Key}";
        var fold = new Expander
        {
            Style = TryFindResource(isGroup ? "ReportSectionFold" : "ReportFolderFold") as Style,
            Header = BuildReportHeader(tree, groupTitle, meta), IsEnabled = tree.Count > 0,
        };
        System.Windows.Automation.AutomationProperties.SetName(fold,
            $"{groupTitle ?? tree.Label} · {tree.Count} · {FileEntry.FormatSize(tree.Bytes)}");
        fold.Expanded += (_, e) =>
        {
            if (e.OriginalSource != fold) return;
            expanded.Add(key);
            if (fold.Content != null) return;
            var body = new StackPanel();
            if (isGroup)
            {
                // 分类框只收纳散项，两个分段分别沿用原树按容量降序的顺序。
                var sections = tree.Children.ToLookup(child => child.CategoryId != null);
                foreach (bool byCategory in new[] { false, true })
                {
                    if (!sections.Contains(byCategory)) continue;
                    if (sections.Count > 1)
                    {
                        string caption = byCategory ? (Loc.IsEn ? "By category" : "按用途") : (Loc.IsEn ? "By folder" : "按文件夹");
                        body.Children.Add(AddText(caption, 10.5, "TextDim", FontWeights.SemiBold, new Thickness(6, 8, 0, 3)));
                    }
                    var rows = new StackPanel();
                    foreach (var branch in sections[byCategory])
                        rows.Children.Add(BuildReportFold(branch, verdict, expanded, isDocked));
                    body.Children.Add(new Border
                    {
                        BorderBrush = ThemeService.Brush("Border"), BorderThickness = new Thickness(1),
                        Background = ThemeService.Brush("CardSurface"), CornerRadius = new CornerRadius(6),
                        Margin = new Thickness(0, 2, 0, 2), Child = rows,
                    });
                }
            }
            else
            {
                // 仅真实建议有定位与白名单操作。
                foreach (var item in tree.Items)
                    body.Children.Add(BuildReportItem(item, !isDocked, tree.Label));
                foreach (var child in tree.Children)
                    body.Children.Add(child.IsSingleItem
                        ? BuildReportItem(child.Items[0], !isDocked, child.Label)
                        : BuildReportFold(child, verdict, expanded, isDocked));
            }
            fold.Content = body;
        };
        fold.Collapsed += (_, e) =>
        {
            if (e.OriginalSource == fold) expanded.Remove(key);
        };
        if (expanded.Contains(key)) fold.IsExpanded = true;
        return fold;
    }

    private Border BuildReportItem(ReportItem item, bool closeModalOnJump, string label)
    {
        long displayBytes = item.SizeBytes > 0 ? item.SizeBytes : item.ReclaimableBytes;

        var tipParts = new List<string>
        {
            $"{item.RelPath} · {FileEntry.FormatSize(displayBytes)}",
        };
        if (!string.IsNullOrWhiteSpace(item.Why)) tipParts.Add(item.Why);
        if (!string.IsNullOrWhiteSpace(item.Risk)) tipParts.Add(Loc.AiReportRisk(item.Risk));
        if (item.Evidence.Count > 0)
            tipParts.Add(Loc.AiReportEvidence + string.Join(" · ", item.Evidence.Select(x => x.Label)));
        tipParts.Add(Loc.AiReportJumpTip);

        var card = new Border
        {
            BorderBrush = ThemeService.Brush("GridLine"),
            BorderThickness = new Thickness(0, 1, 0, 0),
            Background = ThemeService.Brush("CardSurface"),
            Padding = new Thickness(6, 7, 8, 7),
            Cursor = System.Windows.Input.Cursors.Hand,
            ToolTip = string.Join("\n", tipParts),
        };
        card.MouseEnter += (_, _) => card.Background = ThemeService.Brush("HoverBg");
        card.MouseLeave += (_, _) => card.Background = ThemeService.Brush("CardSurface");
        card.MouseLeftButtonUp += (_, e) =>
        {
            if (e.Handled) return;
            e.Handled = true;
            RevealReportFolder(item, closeModal: closeModalOnJump);
        };

        var body = new StackPanel();
        string path = closeModalOnJump ? item.RelPath : label;
        bool showPath = !string.IsNullOrWhiteSpace(path) && !path.Equals(item.Title, StringComparison.OrdinalIgnoreCase);
        string detailLine = !string.IsNullOrWhiteSpace(item.Why) ? item.Why.Trim() : (item.Risk?.Trim() ?? "");
        bool hasSubline = showPath || !string.IsNullOrWhiteSpace(detailLine);

        // 第 1 行：状态圆点 + 名称 + 右侧实际容量 & 跳转箭头
        var top = new Grid { Margin = hasSubline ? new Thickness(0, 0, 0, 2) : new Thickness(0) };
        top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        top.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        var badge = MakeBadge(item.Verdict, compact: !closeModalOnJump);
        badge.Margin = new Thickness(0, 0, 7, 0);
        Grid.SetColumn(badge, 0);
        top.Children.Add(badge);

        var title = new TextBlock
        {
            Text = item.Title,
            FontSize = closeModalOnJump ? 12 : 11.5,
            FontWeight = FontWeights.Normal,
            Foreground = ThemeService.Brush(item.Verdict == ReportVerdict.Keep ? "TextDim" : "Text"),
            TextTrimming = TextTrimming.CharacterEllipsis,
            VerticalAlignment = VerticalAlignment.Center,
        };
        Grid.SetColumn(title, 1);
        top.Children.Add(title);

        var sizeText = new TextBlock
        {
            Text = FileEntry.FormatSize(displayBytes) + "  ›",
            FontSize = 11,
            FontWeight = FontWeights.Normal,
            Foreground = ThemeService.Brush("TextDim"),
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(8, 0, 0, 0),
        };
        Grid.SetColumn(sizeText, 2);
        top.Children.Add(sizeText);

        body.Children.Add(top);

        // 同一软件的多个版本可能共用标题，用相对目录区分。
        if (showPath)
        {
            body.Children.Add(new TextBlock
            {
                Text = path,
                FontSize = 10.5,
                FontFamily = Application.Current?.TryFindResource("MonoFont") as FontFamily ?? new FontFamily("Consolas"),
                Foreground = ThemeService.Brush("TextDim"),
                TextTrimming = TextTrimming.CharacterEllipsis,
                Margin = new Thickness(closeModalOnJump ? 0 : 13, 0, 0, !string.IsNullOrWhiteSpace(detailLine) ? 2 : 0),
            });
        }

        // 第 2 行：仅保留单行简短说明（风险与证据完整详情放在 ToolTip）
        if (!string.IsNullOrWhiteSpace(detailLine))
        {
            body.Children.Add(new TextBlock
            {
                Text = detailLine,
                FontSize = 10.5,
                Foreground = ThemeService.Brush("TextDim"),
                Margin = new Thickness(closeModalOnJump ? 0 : 13, 0, 0, 0),
                TextWrapping = TextWrapping.NoWrap,
                TextTrimming = TextTrimming.CharacterEllipsis,
            });
        }

        var targetEntry = ResolveReportFolder(item.FolderId);
        if (targetEntry != null && !string.IsNullOrWhiteSpace(targetEntry.FullPath))
        {
            var actionRow = new StackPanel
            {
                Orientation = Orientation.Horizontal,
                HorizontalAlignment = HorizontalAlignment.Right,
                Margin = new Thickness(0, 5, 0, 0),
            };
            string fullPath = targetEntry.FullPath;
            var action = GetWhitelistAction(fullPath);
            var keepBtn = new Button
            {
                Content = action.Label, ToolTip = action.Tip,
                Style = TryFindResource("ChipButton") as Style,
                Padding = new Thickness(8, 2, 8, 2),
                FontSize = 10,
            };
            keepBtn.Click += (_, e) =>
            {
                e.Handled = true;
                ToggleKeepForPath(fullPath, item.Title);
            };
            actionRow.Children.Add(keepBtn);
            body.Children.Add(actionRow);
        }

        card.Child = body;
        return card;
    }

    private Border MakeBadge(ReportVerdict verdict, bool compact = false)
    {
        var (text, fgKey) = verdict switch
        {
            ReportVerdict.Recommend => (Loc.AiReportRecommend, "ToneGreenAccent"),
            ReportVerdict.Consider => (Loc.AiReportConsider, "ToneYellowAccent"),
            ReportVerdict.Keep => (Loc.AiReportKeep, "ToneRedAccent"),
            _ => (Loc.AiReportConsider, "TextMuted"),
        };
        var dot = new System.Windows.Shapes.Ellipse
        {
            Width = 6,
            Height = 6,
            Fill = ThemeService.Brush(fgKey),
            VerticalAlignment = VerticalAlignment.Center,
        };
        if (compact)
        {
            return new Border
            {
                VerticalAlignment = VerticalAlignment.Center,
                Child = dot,
            };
        }

        dot.Margin = new Thickness(0, 0, 4, 0);
        var row = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        row.Children.Add(dot);
        row.Children.Add(new TextBlock
        {
            Text = text,
            FontSize = 10.5,
            FontWeight = FontWeights.SemiBold,
            Foreground = ThemeService.Brush(fgKey),
            VerticalAlignment = VerticalAlignment.Center,
        });
        return new Border
        {
            VerticalAlignment = VerticalAlignment.Center,
            Child = row,
        };
    }

    private static TextBlock AddText(string text, double size, string brush, FontWeight weight,
        Thickness margin, Panel? parent = null)
    {
        var block = new TextBlock
        {
            Text = text,
            FontSize = size,
            FontWeight = weight,
            Foreground = ThemeService.Brush(brush),
            TextWrapping = TextWrapping.Wrap,
            Margin = margin,
        };
        if (parent != null) parent.Children.Add(block);
        return block;
    }

    private void SetReportStatus(string text, bool muted = false)
    {
        foreach (var block in new[] { _reportStatusText, _dockedReportStatusText })
        {
            if (block == null) continue;
            block.Text = text;
            block.Foreground = ThemeService.Brush(muted ? "TextMuted" : "Accent");
            block.Visibility = string.IsNullOrEmpty(text) ? Visibility.Collapsed : Visibility.Visible;
        }
    }

    // ==================== 动作（只切页 + 定位，不勾选、不删除） ====================

    /// <summary>
    /// 定位并高亮「按文件夹删除」页里的目标文件夹行。
    /// 分屏模式下不关闭右侧报告面板；大窗弹层模式下关闭弹层并保持右侧分屏可用。
    /// </summary>
    private void RevealReportFolder(ReportItem item, bool closeModal = false)
    {
        var folder = ResolveReportFolder(item.FolderId);
        if (folder == null)
        {
            SetReportStatus(Loc.AiReportNotInTree, muted: true);
            SetOrganizeNote(Loc.AiReportNotInTree);
            return;
        }

        if (closeModal)
            HideOverlay();
        ShowRightTab(RightTab.Organize);
        var result = RevealOrganizeFolder(folder);
        string note = result.Kind switch
        {
            OrganizeRevealKind.Located when result.Node != null => Loc.AiReportJumped(result.Node.Name),
            OrganizeRevealKind.Partial => Loc.AiReportJumpPartial(result.Node?.Name ?? folder.Name),
            _ => Loc.AiReportNotInTree,
        };
        SetReportStatus(note, muted: false);
        SetOrganizeNote(note);
    }

    private FileEntry? ResolveReportFolder(string folderId)
    {
        if (_agentSession == null || string.IsNullOrWhiteSpace(folderId)) return null;
        return _agentSession.Index.TryGet(folderId, out var folder) ? folder : null;
    }
}
