using System.Diagnostics;
using System.IO;
using System.Text.Json;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using AiDiskCleaner.Services.Agent;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace AiDiskCleaner;

public sealed partial class MainWindow
{
    private async Task SettingsAsync()
    {
        var current = _settings.DecisionProvider();
        var saved = _settings.AiProviders.ToList();
        var presets = AiConfigurationService.Presets;
        var protocols = AiConfigurationService.SupportedCustomProtocols;
        var provider = new ComboBox { Header = "服务商", HorizontalAlignment = HorizontalAlignment.Stretch };
        foreach (var p in saved) provider.Items.Add($"{p.Name} · {p.ModelLabel}");
        foreach (var preset in presets) provider.Items.Add("添加 " + preset.Name);
        provider.Items.Add("添加自定义服务");
        var address = new TextBox { Header = "服务地址", PlaceholderText = "https://…" };
        var protocol = new ComboBox { Header = "协议", HorizontalAlignment = HorizontalAlignment.Stretch };
        foreach (var p in protocols) protocol.Items.Add(p.DisplayName);
        var model = new TextBox { Header = "模型" };
        var key = new PasswordBox { Header = "API Key", PlaceholderText = "输入密钥" };
        var full = new CheckBox { Content = "允许向模型发送完整路径", IsChecked = _settings.AiSendFullPaths };
        var status = new TextBlock { TextWrapping = TextWrapping.Wrap, FontSize = 13 };
        var test = new Button { Content = "测试连接" };
        var fields = new StackPanel
        {
            Spacing = 9, Padding = new Thickness(0, 0, 12, 0),
            Children = { provider, address, protocol, model, key, test, status, full }
        };
        var dialog = new ContentDialog
        {
            XamlRoot = LayoutRoot.XamlRoot, Title = "设置", PrimaryButtonText = "保存", CloseButtonText = "取消",
            Content = new ScrollViewer { Content = fields, MaxHeight = Math.Clamp(LayoutRoot.ActualHeight - 200, 180, 486) }
        };
        using var lifetime = new CancellationTokenSource();
        AiProviderCfg? previous = null, pending = null;
        AiSetupPresetInfo? presetInfo = null;
        provider.SelectionChanged += (_, _) =>
        {
            int n = provider.SelectedIndex;
            if (n < 0) return;
            previous = saved.ElementAtOrDefault(n);
            presetInfo = previous == null ? presets.ElementAtOrDefault(n - saved.Count)
                : previous.Mode == AiProviderMode.Preset ? AiConfigurationService.PresetByKey(previous.PresetId) : null;
            address.IsReadOnly = presetInfo != null;
            address.Text = presetInfo?.BaseUrl ?? previous?.BaseUrl ?? "";
            protocol.IsEnabled = presetInfo == null;
            string wire = presetInfo?.Protocol ?? AiConfigurationService.NormalizeProtocolKey(previous?.Protocol);
            protocol.SelectedIndex = protocols.ToList().FindIndex(x => x.Key == wire);
            model.Text = previous?.ModelLabel ?? presetInfo?.Model ?? "";
            key.Password = previous?.ApiKey ?? "";
            status.Text = "";
        };
        // Never transfer an existing credential to a newly edited endpoint.
        address.BeforeTextChanging += (_, args) =>
        {
            if (previous != null && args.NewText.Trim() != previous.ResolveBaseUrl()) key.Password = "";
            status.Text = "";
        };
        provider.SelectedIndex = current == null ? saved.Count : saved.IndexOf(current);

        AiProviderCfg? ReadFields()
        {
            if (!Uri.TryCreate(address.Text.Trim(), UriKind.Absolute, out var uri)
                || uri.Scheme is not ("http" or "https") || uri.UserInfo.Length != 0 || uri.Host.Length == 0)
            {
                status.Text = "请填写有效的 HTTP 或 HTTPS 服务地址。";
                return null;
            }
            if (string.IsNullOrWhiteSpace(model.Text) || protocol.SelectedIndex < 0)
            {
                status.Text = "请填写模型并选择协议。";
                return null;
            }
            if (presetInfo?.RequiresApiKey == true && string.IsNullOrWhiteSpace(key.Password))
            {
                status.Text = "请填写 API Key。";
                return null;
            }
            return new AiProviderCfg
            {
                Id = previous?.Id ?? Guid.NewGuid().ToString("N"), Name = presetInfo?.Name ?? previous?.Name ?? uri.Host,
                Mode = presetInfo == null ? AiProviderMode.Custom : AiProviderMode.Preset,
                PresetId = presetInfo?.PresetKey ?? "", BaseUrl = address.Text.Trim(),
                Protocol = protocols[protocol.SelectedIndex].Key, ApiKey = key.Password.Trim(),
                Models = new[] { model.Text.Trim() }.Concat(previous?.Models ?? []).Distinct().ToList()
            };
        }
        test.Click += async (_, _) =>
        {
            if (ReadFields() is not { } cfg) return;
            fields.IsHitTestVisible = false;
            dialog.IsPrimaryButtonEnabled = test.IsEnabled = false;
            status.Text = "正在测试连接…";
            try
            {
                var result = await AiConfigurationService.TestConnectionAsync(cfg, cfg.ModelLabel, false, ct: lifetime.Token);
                status.Text = (result.Summary + " " + result.NextStep).Trim();
            }
            catch (OperationCanceledException) { }
            finally
            {
                fields.IsHitTestVisible = true;
                dialog.IsPrimaryButtonEnabled = test.IsEnabled = true;
            }
        };
        dialog.PrimaryButtonClick += (_, args) =>
        {
            bool noProvider = previous == null && key.Password.Length == 0 &&
                              (presetInfo != null || address.Text.Length == 0);
            if (!noProvider && (pending = ReadFields()) == null) args.Cancel = true;
        };
        var choice = await dialog.ShowAsync();
        lifetime.Cancel();
        if (choice != ContentDialogResult.Primary) return;
        if (pending != null)
        {
            if (previous == null) _settings.AiProviders.Add(pending);
            else _settings.AiProviders[_settings.AiProviders.IndexOf(previous)] = pending;
            _settings.SetActiveProvider(pending.Id);
        }
        _settings.AiSendFullPaths = full.IsChecked == true;
        _settings.Save();
        Notice("设置已更新");
    }

    private async Task AnalyzeAsync(ExplorerRow? row)
    {
        if (_busy || _disk is not { } disk) return;
        if (row != null && (!row.CanSelect || !row.IsFolder || !FolderIndex.IsRealFolder(row.Entry)
            || ProtectedPaths.IsCleanupBlocked(row.Entry) || disk.KeepStore.IsKept(row.Path)))
        {
            Notice("请选择未受保护的文件夹进行分析。");
            return;
        }
        if (!_settings.DecisionConfigured() || _settings.DecisionProvider() is not { } provider)
        {
            await SettingsAsync();
            return;
        }
        var modelId = _settings.DecisionModelId();
        bool refresh = Microsoft.UI.Input.InputKeyboardSource.GetKeyStateForCurrentThread(Windows.System.VirtualKey.Shift)
            .HasFlag(Windows.UI.Core.CoreVirtualKeyStates.Down);
        var elapsed = Stopwatch.StartNew();
        var categories = _settings.EffectiveClassifyCategories();
        var categoryNames = categories.Where(c => c.Enabled && c.Id.Length != 0)
            .GroupBy(c => c.Id, StringComparer.OrdinalIgnoreCase)
            .ToDictionary(g => g.Key, g => g.First().Name, StringComparer.OrdinalIgnoreCase);
        var categoryDescriptions = categories.Where(c => c.Enabled && c.Id.Length != 0)
            .GroupBy(c => c.Id, StringComparer.OrdinalIgnoreCase)
            .ToDictionary(g => g.Key, g => g.First().Name + "：" + g.First().Description, StringComparer.OrdinalIgnoreCase);
        var fullPaths = _settings.AiSendFullPaths;
        var includeDownloads = _settings.ClassifyIncludeDownloadsChildren;
        var ignored = _settings.ClassifyIgnoredPaths.Concat(disk.KeepStore.ListAll().Select(k => k.Path)).ToArray();
        var target = row?.Entry;
        _operation.Cancel();
        _operation.Dispose();
        var owner = _operation = new CancellationTokenSource();
        var ct = owner.Token;
        bool Current() => !_closed && ReferenceEquals(_operation, owner) && ReferenceEquals(_disk, disk);
        SetBusy(true, "正在读取目录摘要…");
        string summary = "";
        try
        {
            var model = ChatModelFactory.Create(provider, modelId);
            var progress = new Progress<AgentReportProgress>(p =>
            {
                if (Current() && !ct.IsCancellationRequested && p.Phase != "done")
                    StatusText.Text = p.Message ?? $"分析目录 {p.Completed} / {p.Total}";
            });
            var classifyProgress = new Progress<ClassifyProgress>(p =>
            {
                if (Current() && !ct.IsCancellationRequested && p.Phase == "calling")
                    StatusText.Text = $"正在识别目录用途 {p.Completed} / {p.Total}";
            });
            var (report, session, entries, classification) = await Task.Run(async () =>
            {
                if (target != null)
                {
                    // A single request only needs an index of this folder, not its siblings.
                    var root = new FileEntry { FullPath = disk.Root, Kind = EntryKind.Directory, Size = target.Size };
                    root.Children.Add(target);
                    var one = ScanSession.Create(disk.Root, root, disk.Quality, freeBytes: target.Size);
                    var reply = await AnalyzeFolderAsync(model, one, target, categoryDescriptions, ct);
                    return (reply, one, new List<ClassifyItem>(), new ClassifyAiResult(true, 0, 0));
                }
                var scope = JsonSerializer.Serialize(new
                {
                    PromptBuilder.Version, provider.Id, provider.Protocol, provider.BaseUrl,
                    modelId, fullPaths, includeDownloads, categories
                });
                var path = Path.Combine(AppPaths.ConfigDirectory, $"analysis-{FolderIndex.MakeFolderId(disk.Tree.FullPath)}.json");
                var cache = new AnalysisCache(path, scope, refresh);
                var context = FolderClassificationService.BuildContext(LocalEvidenceService.CreateSystemOnly(),
                    FolderClassificationService.ReadInstalledLocationsFast(), ignored);
                var built = FolderClassificationService.BuildCandidates(disk.Tree, categories, context, includeDownloads, cache: cache);
                ct.ThrowIfCancellationRequested();
                var service = new AgentReportService(model, new AgentReportOptions
                {
                    IsUserKept = disk.KeepStore.IsKept, Cache = cache, PreferLocalIdentities = true,
                    CardOptions = new EvidenceCardOptions { ReadProduct = ReadApplicationProduct },
                    ClassificationHints = built.Where(i => !i.IsBlocked && !i.LocalConfirmed)
                        .ToDictionary(i => i.SourceEntry, i => new ClassificationInput(i.IdentityKey, i.FromAi ? null : i.ClassificationHint)),
                    Categories = categoryDescriptions
                });
                var scan = ScanSession.Create(disk.Root, disk.Tree, disk.Quality, freeBytes: disk.Tree.Size);
                var result = await service.AnalyzeAsync(scan, progress, ct);
                ct.ThrowIfCancellationRequested();
                foreach (var item in built)
                    if (result.Identities.TryGetValue(item.SourceEntry, out var identity))
                        FolderClassificationService.ApplyIdentity(item, identity);
                var classify = result.Ok
                    ? await new FolderClassificationService().ClassifyWithAiAsync(model, built, categories, fullPaths, progress: classifyProgress, ct: ct)
                    : new ClassifyAiResult(false, 0, 0);
                ct.ThrowIfCancellationRequested();
                if (classify.Ok)
                {
                    foreach (var item in built.Where(i => i.FromAi && i.IdentityKey.Length > 0 && !i.IsKeepInPlace))
                        cache.RememberIdentity(item.IdentityKey, new(item.CategoryId, item.AiReason));
                    cache.Save();
                    VirtualClassifyCache.Save(disk.Root, built, categories, Array.Empty<string>(), hasAiResults: true);
                }
                return (result, scan, built, classify);
            }, ct);
            ct.ThrowIfCancellationRequested();
            if (!Current()) return;
            long input = (long)report.Usage.InputTokens + classification.Usage.InputTokens;
            long output = (long)report.Usage.OutputTokens + classification.Usage.OutputTokens;
            _tokens = disk.LastAnalysisUsage = $"{input + output:N0} Token（输入 {input:N0}，输出 {output:N0}） · {report.Calls + classification.Calls} 次请求";
            if (_detail == null && Drawer.IsPaneOpen) ShowInfo(this, null!);
            if (report.Ok && report.Report != null)
            {
                var annotations = new Dictionary<FileEntry, ReportItem>();
                foreach (var item in report.Report.AllItems)
                {
                    if (!session.Index.TryGet(item.FolderId, out var folder)) continue;
                    annotations[folder] = item;
                }
                var reviewed = annotations.Keys.ToHashSet();
                foreach (var entry in entries.Where(i => !i.IsBlocked && !i.IsKeepInPlace))
                {
                    if (!annotations.TryGetValue(entry.SourceEntry, out var item))
                        annotations[entry.SourceEntry] = item = new ReportItem();
                    if (entry.FromAi && string.IsNullOrWhiteSpace(item.Purpose)) item.Purpose = entry.AiReason;
                    item.CategoryId = entry.CategoryId;
                }
                foreach (var (folder, item) in annotations)
                {
                    string reason = string.IsNullOrWhiteSpace(item.Why) ? item.Title : item.Why;
                    if (!string.IsNullOrWhiteSpace(item.Risk)) reason += " · 风险：" + item.Risk;
                    disk.Annotate(folder, item.Purpose, reason, categoryNames.GetValueOrDefault(item.CategoryId),
                        reviewed.Contains(folder) ? item.Verdict : null);
                }
                RenderPage();
                var signature = PurposeHistory.Signature(_settings);
                await Task.Run(() =>
                {
                    foreach (var (folder, item) in annotations)
                    {
                        ct.ThrowIfCancellationRequested();
                        _session.History.Remember(folder, signature, item.Purpose,
                            categoryNames.GetValueOrDefault(item.CategoryId) ?? "", item.Why);
                    }
                }, ct);
                summary = $"分析 {report.Candidates} 个目录，复用 {report.Reused} 条建议 · {_tokens} · {elapsed.Elapsed.TotalSeconds:0.0} 秒";
                if (!classification.Ok) summary += " · 部分用途分类未完成";
            }
            else summary = $"{report.Error ?? "未获得可用的分析结果"} · {_tokens}";
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested) { summary = "已停止分析"; }
        catch (Exception ex) { summary = AppError.From(ex, "ai-report").UserMessage; }
        finally
        {
            if (Current())
            {
                owner.Cancel();
                SetBusy(false, "");
                Notice(summary);
            }
        }
    }

    private static string? ReadApplicationProduct(FileEntry exe)
    {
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

    private static async Task<AgentReportResult> AnalyzeFolderAsync(IChatModel model, ScanSession session, FileEntry target,
        IReadOnlyDictionary<string, string> categories, CancellationToken ct)
    {
        var card = EvidenceCardBuilder.Build(session, session.Index, target,
            new EvidenceCardOptions { ReadProduct = ReadApplicationProduct }) with { ClassificationHint = "识别目录用途" };
        var cards = new[] { card };
        var response = await model.CompleteAsync(new ChatRequest
        {
            Model = model.ModelId,
            Messages = new[]
            {
                new ChatMessage(ChatRole.System, PromptBuilder.SystemPrompt),
                new ChatMessage(ChatRole.User, PromptBuilder.BuildUserPrompt(session, cards, 1, 1, categories))
            },
            MaxTokens = 1024
        }, ct);
        var parsed = ReportParser.Parse(response.Content, session, cards);
        AgentReportService.ApplyDeterministicSafetyGuardrail(parsed.Items,
            new(StringComparer.OrdinalIgnoreCase) { [card.FolderId] = (card, target) });
        var report = new AgentReport();
        report.Groups.Add(new ReportGroup { Items = parsed.Items });
        return new AgentReportResult
        {
            Ok = parsed.FatalError == null && parsed.Items.Count == 1,
            Report = report, Usage = response.Usage, Calls = 1, Candidates = 1
        };
    }
}
