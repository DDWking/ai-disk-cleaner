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
    private sealed record AnalysisUsage(long Input, long Output, int Requests)
    {
        public long Total => Input + Output;
    }
    private AnalysisUsage? _analysisUsage;

    /// <summary>AI 分析是否在跑：同一时间只允许一次，避免重复扣费。</summary>
    private bool _agentBusy;

    private CancellationTokenSource? _agentCts;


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
            OpenOverlay(Loc.SettingsTitle, settings: true);
            return;
        }
        if (_root == null)
        {
            SetOrganizeNote(Loc.AiReportNeedScan);
            return;
        }

        _agentBusy = true;
        var feedback = Feedback.Failed;
        ShowFeedback(Loc.IsEn ? "Analyzing folders" : "正在分析目录", Feedback.Busy, analysis: true);
        UpdateAiReportButton();
        ShowAnalysisProgress(Loc.IsEn ? "Analyzing folders" : "正在分析目录");
        int generation = _scanGeneration;
        var sw = Stopwatch.StartNew();
        try
        {
            var provider = App.Settings.DecisionProvider();
            var modelId = App.Settings.DecisionModelId();
            if (provider == null || string.IsNullOrWhiteSpace(modelId))
            {
                SetOrganizeNote(Loc.AiReportNotConfigured);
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
            ShowAnalysisProgress(Loc.IsEn ? "Reading local results" : "正在读取已有识别结果");
            var (built, cache) = await Task.Run(() =>
            {
                var snapshot = new AnalysisCache(cachePath, scope, refresh);
                var installed = _classifyFastInstalled.Value;
                var ctx = FolderClassificationService.BuildContext(_folderPurpose.Evidence, installed, ignored);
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
                ShowAnalysisProgress(step, p.Completed, p.Total);
            });

            ShowAnalysisProgress(Loc.IsEn ? "Checking folders" : "正在分析目录和清理建议");

            var reportTask = RunDockedAgentReportCoreAsync(service, root, driveRoot, quality, sessionCapBytes, modelId, progress, sw, cts.Token);
            var classifyTask = RunUnifiedClassifyStreamingAsync(model, built, categories, fullPaths, reportTask, cts.Token);

            await Task.WhenAll(reportTask, classifyTask);
            cts.Token.ThrowIfCancellationRequested();
            var classifyOutcome = classifyTask.Result;
            var result = reportTask.Result;
            if (generation != _scanGeneration || !ReferenceEquals(root, _root)) return;
            var usage = new AnalysisUsage((long)result.Usage.InputTokens + classifyOutcome.Usage.InputTokens,
                (long)result.Usage.OutputTokens + classifyOutcome.Usage.OutputTokens, result.Calls + classifyOutcome.Calls);
            _analysisUsage = usage;
            if (ScanDetailsBody.Visibility == Visibility.Visible && OverlayRoot.Visibility == Visibility.Visible)
                PopulateScanDetailsPanel();

            if (result.Ok && result.Report != null)
            {
                foreach (var item in built.Where(i => i.FromAi && i.IdentityKey.Length > 0 && !i.IsKeepInPlace))
                    cache.RememberIdentity(item.IdentityKey, new(item.CategoryId, item.AiReason));
                if (classifyOutcome.Ok && !await Task.Run(cache.Save, cts.Token))
                    AppLog.Warn("AI", "analysis cache not saved");
                cts.Token.ThrowIfCancellationRequested();
                int requests = usage.Requests;
                long tokens = usage.Total;
                AppLog.Info("AI", $"analysis candidates={result.Candidates} reused={result.Reused} localReports={result.LocalReports} localCategories={built.Count(i => i.LocalConfirmed)} identities={previousIdentities} shared={result.Identities.Count} calls={requests} tokens={tokens} ms={sw.ElapsedMilliseconds}");
                string summary = $"分析 {result.Candidates} 个目录，复用 {result.Reused} 条建议 · {requests} 次请求 · {tokens:N0} Token · {sw.Elapsed.TotalSeconds:0.0} 秒";
                if (!classifyOutcome.Ok && !string.IsNullOrWhiteSpace(classifyOutcome.Error))
                    summary += " · 整理分类：" + classifyOutcome.Error;
                SetOrganizeNote(summary);
                if (classifyOutcome.Ok) feedback = Feedback.Success;
            }
            else
            {
                string errText = !string.IsNullOrWhiteSpace(result.Error)
                    ? result.Error!
                    : (!string.IsNullOrWhiteSpace(classifyOutcome.Error) ? classifyOutcome.Error : "AI 服务请求失败，请检查配置或重试");
                SetOrganizeNote(Loc.AiReportFailed(errText));
            }

            SaveActiveDriveToCache();
            RefreshDriveCards();
        }
        catch (OperationCanceledException)
        {
            feedback = Feedback.Stopped;
            if (generation == _scanGeneration) SetOrganizeNote(Loc.Aborted);
        }
        catch (Exception ex)
        {
            if (generation != _scanGeneration) return;
            string errText = AppError.From(ex, "ai-report").UserMessage;
            SetOrganizeNote(Loc.AiReportFailed(errText));
            AppLog.Record("AI", ex, "agent-report");
        }
        finally
        {
            _agentBusy = false;
            _agentCts = null;
            if (generation == _scanGeneration)
            {
                ScanProgressPanel.Visibility = Visibility.Collapsed;
                ScanProgressBar.IsIndeterminate = false;
                string message = feedback switch
                {
                    Feedback.Success => Loc.IsEn ? "Analysis complete" : "分析完成",
                    Feedback.Stopped => Loc.IsEn ? "Analysis stopped" : "已停止分析",
                    _ => Loc.IsEn ? "Analysis incomplete" : "分析未完成"
                };
                ShowFeedback(message, feedback, analysis: true);
            }
            UpdateAiReportButton();
            OnShellAnalysisCompleted();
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
        AiReportBtn.IsEnabled = _root != null && !_scanning && !_agentBusy && !FolderDelete.IsBusy;
        if (_aiFeedback == Feedback.Idle)
        {
            AiReportBtnText.Text = AiDefaultCaption;
            System.Windows.Automation.AutomationProperties.SetName(AiReportBtn, AiReportBtnText.Text);
        }
        AiReportBtn.ToolTip = Loc.IsEn ? "Analyze folders on this drive" : "分析当前磁盘的目录用途和清理建议";
        UpdateStopButton();
    }

    /// <summary>重扫/关窗时取消正在跑的 AI 分析，清掉旧报告标色并回到预留引导状态。</summary>
    private void CancelAgentReport()
    {
        try { _agentCts?.Cancel(); } catch { /* 已经释放/取消过 */ }
        ResetClassifyStageOnScanChange();
        _lastAgentReport = null;
        _aiReportAnnotations.Clear();
        foreach (var node in _organizeAll) node.ClearAiAnnotation();
        RefreshOrganizeRows();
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

        RefreshOrganizeRows();
    }

    private FileEntry? ResolveReportFolder(string folderId)
    {
        if (_agentSession == null || string.IsNullOrWhiteSpace(folderId)) return null;
        return _agentSession.Index.TryGet(folderId, out var folder) ? folder : null;
    }
}
