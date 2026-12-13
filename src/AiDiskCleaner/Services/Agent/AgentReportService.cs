using AiDiskCleaner.Models;

namespace AiDiskCleaner.Services.Agent;

public sealed record AgentReportProgress(string Phase, int Completed, int Total, string? Message = null);
public sealed record ClassificationInput(string Fingerprint, string? Hint);

public sealed class AgentReportOptions
{
    /// <summary>每批发多少张证据卡（默认 25 张/批）。</summary>
    public int CardsPerBatch { get; init; } = 25;

    /// <summary>最多几批（0 或负数表示全量无硬上限）。</summary>
    public int MaxBatches { get; init; } = 0;

    /// <summary>最多筛选多少个候选（0 或负数表示全量无硬上限）。</summary>
    public int MaxCandidates { get; init; } = 0;

    /// <summary>输入 token 预算（0 或负数表示无硬截断；显式设正数时按序扣减并在超额后停止后续批次）。</summary>
    public int MaxInputTokens { get; init; } = 0;

    /// <summary>并发批次数（默认 4，与全局速率门对齐）。</summary>
    public int MaxConcurrency { get; init; } = 4;

    /// <summary>对单遍中 &gt;= DrillDownMinBytes 且置信度不足的未知大目录，最多补做 1 轮下钻细化。</summary>
    public bool EnableSelectiveDrillDown { get; init; } = true;

    public long DrillDownMinBytes { get; init; } = 500L * 1024 * 1024;

    public int MaxOutputTokens { get; init; } = 8192;

    public double Temperature { get; init; } = 0.2;

    public string PromptVersion { get; init; } = PromptBuilder.Version;

    public CandidateOptions Candidates { get; init; } = new();
    public AnalysisCache? Cache { get; init; }
    public EvidenceCardOptions CardOptions { get; init; } = new();
    public bool PreferLocalIdentities { get; init; }
    public IReadOnlyDictionary<FileEntry, ClassificationInput>? ClassificationHints { get; init; }
    public IReadOnlyDictionary<string, string>? Categories { get; init; }

    /// <summary>用户显式保留的目录判定；传给候选筛选与下钻，防止再次推荐。</summary>
    public Func<string, bool>? IsUserKept { get; init; }

    /// <summary>测试注入固定时钟；生产为 null（取当前时间）。</summary>
    public DateTimeOffset? Now { get; init; }
}

public sealed class AgentReportResult
{
    public AgentReport? Report { get; set; }
    public bool Ok { get; set; }
    public string? Error { get; set; }
    public ChatErrorKind ErrorKind { get; set; }
    public int Batches { get; set; }
    public int Calls { get; set; }
    public int Reused { get; set; }
    public int LocalReports { get; set; }
    public int Candidates { get; set; }
    public Dictionary<FileEntry, AnalysisCache.Identity> Identities { get; } = new(ReferenceEqualityComparer.Instance);
    public ChatUsage Usage { get; set; }
    public List<string> Warnings { get; } = new();
    public List<string> RawOutputs { get; } = new();
}

/// <summary>
/// 并发无截断单发报告编排：全量确定性候选 → 富证据卡 → 并发批调用（401/402 快速熔断）
/// → 最多 1 轮下钻大未知目录 → 确定性降级护栏 → 报告卡。
/// 绝不执行静默丢弃或非系统硬留：非系统异常风险仅降级为「待确认」。
/// </summary>
public sealed class AgentReportService
{
    private readonly IChatModel _model;
    private readonly AgentReportOptions _options;

    private sealed class BatchOutcome
    {
        public int Calls;
        public ChatUsage Usage;
        public string? RawOutput;
        public ParsedBatch? Parsed;
        public string? ReasoningWarning;
        public string? FatalMessage;
        public ChatErrorKind ErrorKind = ChatErrorKind.Unknown;
        public string? DegradedCode;
        public bool Succeeded;
        public List<string> Warnings { get; } = new();
    }

    public AgentReportService(IChatModel model, AgentReportOptions? options = null)
    {
        _model = model;
        _options = options ?? new AgentReportOptions();
    }

    public async Task<AgentReportResult> AnalyzeAsync(
        ScanSession session,
        IProgress<AgentReportProgress>? progress = null,
        CancellationToken ct = default)
    {
        var result = new AgentReportResult();
        var index = session.Index;

        var candOptions = _options.Candidates.CloneWithUserKept(_options.IsUserKept);

        progress?.Report(new AgentReportProgress("selecting", 0, 1, "正在筛选候选目录…"));
        var candidates = CandidateSelector.Select(session, index, candOptions);
        if (candidates.Items.Count == 0)
        {
            result.Ok = true;
            result.Report = ReportAssembler.Build(
                session,
                Array.Empty<ReportItem>(),
                "",
                Array.Empty<ReportQuestion>(),
                _model.Describe(),
                _options.PromptVersion,
                _options.Now ?? DateTimeOffset.Now,
                0,
                Array.Empty<string>(),
                null);
            progress?.Report(new AgentReportProgress("done", 1, 1, "AI 报告整理完成"));
            return result;
        }

        progress?.Report(new AgentReportProgress("packing", 0, candidates.Items.Count, "正在提取目录摘要…"));

        int batchSize = Math.Max(1, _options.CardsPerBatch);
        int cardLimit = (_options.MaxBatches > 0 && _options.MaxCandidates > 0)
            ? Math.Min(_options.MaxBatches * batchSize, _options.MaxCandidates)
            : _options.MaxCandidates > 0
                ? _options.MaxCandidates
                : _options.MaxBatches > 0
                    ? _options.MaxBatches * batchSize
                    : int.MaxValue;

        var cards = new List<EvidenceCard>();
        var allItems = new List<ReportItem>();
        var cacheKeys = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        var cardLookup = new Dictionary<string, (EvidenceCard Card, FileEntry Entry)>(StringComparer.OrdinalIgnoreCase);

        foreach (var candidate in candidates.Items)
        {
            ct.ThrowIfCancellationRequested();
            if (cardLookup.Count >= cardLimit) break;
            if (!index.TryGet(candidate.FolderId, out var directory)) continue;
            var card = EvidenceCardBuilder.Build(session, index, directory, _options.CardOptions);
            cardLookup[card.FolderId] = (card, directory);
            var classification = _options.ClassificationHints?.GetValueOrDefault(directory);
            if (LocalAssessment(directory, card, _options.PreferLocalIdentities) is { } local)
            {
                allItems.Add(local);
                result.LocalReports++;
                continue;
            }
            if (_options.Cache is { } cache && !directory.IsCachePartial)
            {
                var key = cache.Fingerprint(new
                {
                    session.Drive, _model.ModelId, _options.PromptVersion, card,
                    identity = classification?.Fingerprint,
                    programs = directory.ChildList.Where(f => !f.IsDirectory && f.Name.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
                        .Select(f => new { f.Name, f.Modified, f.Size }),
                });
                cacheKeys.Add(card.FolderId, key);
                if (cache.FindReport(key, card) is { } cached)
                {
                    allItems.Add(cached);
                    result.Reused++;
                    continue;
                }
            }
            if (classification?.Hint is { } hint)
                card = card with { ClassificationHint = hint };
            cards.Add(card);
        }

        result.Candidates = cardLookup.Count;
        if (candidates.Truncated || candidates.Items.Count > cardLimit)
            result.Warnings.Add($"候选目录较多，本次共分析 {cardLookup.Count} 个");

        var batches = new List<List<EvidenceCard>>();
        for (int i = 0; i < cards.Count; i += batchSize)
            batches.Add(cards.GetRange(i, Math.Min(batchSize, cards.Count - i)));

        if (_options.MaxBatches > 0 && batches.Count > _options.MaxBatches)
            batches = batches.Take(_options.MaxBatches).ToList();

        var outcomes = new BatchOutcome[batches.Count];
        for (int b = 0; b < batches.Count; b++)
            outcomes[b] = new BatchOutcome();

        int completedCount = 0;
        int fatalAbort = 0;
        string? fatalAuthQuotaMsg = null;
        ChatErrorKind fatalAuthQuotaKind = ChatErrorKind.Unknown;
        object fatalLock = new();

        bool sequentialBudgetMode = _options.MaxInputTokens > 0;
        int concurrency = sequentialBudgetMode ? 1 : Math.Clamp(_options.MaxConcurrency, 1, 8);

        using var batchCts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        using var semaphore = new SemaphoreSlim(concurrency, concurrency);

        async Task RunBatchAsync(int batchIdx)
        {
            var outcome = outcomes[batchIdx];
            bool entered = false;
            try
            {
                await semaphore.WaitAsync(batchCts.Token).ConfigureAwait(false);
                entered = true;

                if (Volatile.Read(ref fatalAbort) != 0 || batchCts.IsCancellationRequested)
                    return;

                var request = new ChatRequest
                {
                    Model = _model.ModelId,
                    Messages = new[]
                    {
                        new ChatMessage(ChatRole.System, PromptBuilder.SystemPrompt),
                        new ChatMessage(ChatRole.User, PromptBuilder.BuildUserPrompt(session, batches[batchIdx], batchIdx + 1, batches.Count, _options.Categories)),
                    },
                    Temperature = _options.Temperature,
                    MaxTokens = _options.MaxOutputTokens,
                    JsonMode = true,
                };

                outcome.Calls = 1;
                var response = await _model.CompleteAsync(request, batchCts.Token).ConfigureAwait(false);
                outcome.Usage = response.Usage;

                if (string.IsNullOrWhiteSpace(response.Content))
                {
                    outcome.ReasoningWarning = $"第 {batchIdx + 1} 批只回了思考、没有正文；换对话模型（如 deepseek-chat）或调大输出额度。";
                    outcome.DegradedCode = "reasoning_only";
                    outcome.ErrorKind = ChatErrorKind.Protocol;
                }
                else
                {
                    outcome.RawOutput = Truncate(response.Content, 8000);
                    var parsed = ReportParser.Parse(response.Content, session, batches[batchIdx]);
                    outcome.Parsed = parsed;
                    if (parsed.FatalError != null)
                    {
                        outcome.Warnings.Add($"第 {batchIdx + 1} 批无法使用：{parsed.FatalError}");
                        outcome.DegradedCode = "parse_failed";
                    }
                    else
                    {
                        outcome.Succeeded = true;
                    }
                }
            }
            catch (OperationCanceledException) when (!ct.IsCancellationRequested && batchCts.IsCancellationRequested)
            {
                // 被其他批次的 401/402 快速取消触发，静默退出
            }
            catch (ChatModelException ex)
            {
                outcome.Calls = Math.Max(outcome.Calls, 1);
                outcome.Warnings.Add($"第 {batchIdx + 1} 批调用失败：{ex.Message}");
                outcome.FatalMessage = ex.Message;
                outcome.ErrorKind = ex.Kind;
                outcome.DegradedCode = ex.Retryable ? "call_failed_retryable" : "call_failed";

                if (ex.Kind is ChatErrorKind.Auth or ChatErrorKind.Quota)
                {
                    Interlocked.Exchange(ref fatalAbort, 1);
                    lock (fatalLock)
                    {
                        fatalAuthQuotaMsg ??= ex.Message;
                        if (fatalAuthQuotaKind == ChatErrorKind.Unknown)
                            fatalAuthQuotaKind = ex.Kind;
                    }
                    try { batchCts.Cancel(); } catch { }
                }
            }
            finally
            {
                if (entered) semaphore.Release();
                int done = Interlocked.Increment(ref completedCount);
                progress?.Report(new AgentReportProgress("calling", done, batches.Count,
                    $"正在并发分析（{done}/{batches.Count} 批）…"));
            }
        }

        if (sequentialBudgetMode)
        {
            long runningInput = 0;
            for (int b = 0; b < batches.Count; b++)
            {
                ct.ThrowIfCancellationRequested();
                if (Volatile.Read(ref fatalAbort) != 0) break;
                await RunBatchAsync(b).ConfigureAwait(false);
                runningInput += outcomes[b].Usage.InputTokens;
                if (runningInput > _options.MaxInputTokens)
                {
                    outcomes[b].DegradedCode ??= "budget";
                    outcomes[b].Warnings.Add("输入 token 已超过预算，停止分析剩余批次");
                    break;
                }
            }
        }
        else
        {
            var tasks = new Task[batches.Count];
            for (int b = 0; b < batches.Count; b++)
                tasks[b] = RunBatchAsync(b);
            await Task.WhenAll(tasks).ConfigureAwait(false);
        }

        ct.ThrowIfCancellationRequested();

        var questions = new List<ReportQuestion>();
        var summaries = new List<string>();
        string? degraded = null;
        int dropped = 0;
        int succeeded = 0;
        int totalBatchesRun = 0;
        long totalIn = 0;
        long totalOut = 0;
        string? firstFailureMsg = null;
        ChatErrorKind firstFailureKind = ChatErrorKind.Unknown;

        for (int b = 0; b < batches.Count; b++)
        {
            var o = outcomes[b];
            if (o.Calls == 0 && o.Warnings.Count == 0 && o.FatalMessage == null)
                continue;

            totalBatchesRun++;
            result.Calls += o.Calls;
            totalIn += o.Usage.InputTokens;
            totalOut += o.Usage.OutputTokens;

            if (!string.IsNullOrEmpty(o.RawOutput))
                result.RawOutputs.Add(o.RawOutput);
            if (!string.IsNullOrEmpty(o.ReasoningWarning))
                result.Warnings.Add(o.ReasoningWarning);

            result.Warnings.AddRange(o.Warnings);
            degraded ??= o.DegradedCode;

            if (!string.IsNullOrWhiteSpace(o.FatalMessage) && firstFailureMsg == null)
            {
                firstFailureMsg = o.FatalMessage;
                firstFailureKind = o.ErrorKind;
            }

            if (o.Succeeded && o.Parsed != null)
            {
                succeeded++;
                allItems.AddRange(o.Parsed.Items);
                questions.AddRange(o.Parsed.Questions);
                dropped += o.Parsed.Dropped;
                result.Warnings.AddRange(o.Parsed.Warnings);
                if (!string.IsNullOrWhiteSpace(o.Parsed.Summary))
                    summaries.Add(o.Parsed.Summary);
                degraded ??= o.Parsed.Degraded;
            }
        }

        result.Usage = new ChatUsage(
            (int)Math.Clamp(totalIn, 0, int.MaxValue),
            (int)Math.Clamp(totalOut, 0, int.MaxValue));

        if (fatalAuthQuotaMsg != null && succeeded == 0)
        {
            result.Ok = false;
            result.Error = fatalAuthQuotaMsg;
            result.ErrorKind = fatalAuthQuotaKind;
            return result;
        }

        if (succeeded == 0 && batches.Count > 0)
        {
            result.Ok = false;
            result.Error = firstFailureMsg ?? (result.Warnings.Count > 0 ? result.Warnings[^1] : "模型调用失败");
            result.ErrorKind = firstFailureKind != ChatErrorKind.Unknown ? firstFailureKind : ChatErrorKind.Protocol;
            return result;
        }

        // 选择性最多 1 轮下钻：对 >= 500MB 且未知或低置信待确认的大目录，深入展开直接子目录辅助判断
        if (Volatile.Read(ref fatalAbort) == 0 && _options.EnableSelectiveDrillDown && !ct.IsCancellationRequested && (_options.MaxInputTokens <= 0 || totalIn <= _options.MaxInputTokens))
        {
            dropped += await RunSelectiveDrillDownAsync(
                session, index, allItems, cardLookup, candOptions, batchSize,
                result, summaries, questions, ct).ConfigureAwait(false);
        }

        // 确定性仅降级安全护栏：永不静默丢弃、永不把非系统大目录强行变 Keep
        ApplyDeterministicSafetyGuardrail(allItems, cardLookup);

        foreach (var item in allItems)
        {
            if (!cardLookup.TryGetValue(item.FolderId, out var match)) continue;
            if (_options.ClassificationHints?.GetValueOrDefault(match.Entry)?.Hint != null
                && _options.Categories?.ContainsKey(item.CategoryId) == true)
                result.Identities[match.Entry] = new(item.CategoryId, item.Purpose);
            if (cacheKeys.TryGetValue(item.FolderId, out var key))
                _options.Cache?.RememberReport(key, item);
        }

        string mergedSummary = result.Reused == 0 && summaries.Count > 0 ? string.Join(" ", summaries).Trim() : "";
        if (mergedSummary.Length > ReportParser.MaxSummaryChars)
            mergedSummary = mergedSummary[..ReportParser.MaxSummaryChars];

        progress?.Report(new AgentReportProgress("done", batches.Count, batches.Count, "AI 报告整理完成"));

        result.Report = ReportAssembler.Build(
            session,
            allItems,
            mergedSummary,
            questions,
            _model.Describe(),
            _options.PromptVersion,
            _options.Now ?? DateTimeOffset.Now,
            dropped,
            result.Warnings,
            degraded);
        result.Batches = Math.Max(totalBatchesRun, batches.Count);
        result.Ok = true;
        return result;
    }

    private static ReportItem? LocalAssessment(FileEntry dir, EvidenceCard card, bool preferLocal)
    {
        bool personal = CandidateSelector.IsPersonalData(dir);
        bool project = dir.ChildList.Any(child => child.IsDirectory && child.Name == ".git");
        bool program = card.ProductHint.Length > 0 && dir.ChildList.Any(child =>
            !child.IsDirectory && child.Name.EndsWith(".exe", StringComparison.OrdinalIgnoreCase));
        if (!personal && (!preferLocal || (!project && !program) || CandidateSelector.IsCollection(dir))) return null;
        return new ReportItem
        {
            FolderId = card.FolderId, Title = program ? card.ProductHint : dir.Name,
            RelPath = card.RelPath ?? "", SizeBytes = card.SizeBytes, Confidence = 1,
            Verdict = personal ? ReportVerdict.Keep : ReportVerdict.Consider,
            Why = personal ? "存档、配置或个人数据，建议保留" : project ? "本地代码仓库" : "已识别应用程序",
            Risk = personal || project ? "删除可能丢失未备份的数据" : "不再使用时请优先正常卸载",
            Evidence = new() { new() { Ref = "card:" + card.FolderId, Target = "folder", Label = "本地目录特征" } },
        };
    }

    private async Task<int> RunSelectiveDrillDownAsync(
        ScanSession session,
        FolderIndex index,
        List<ReportItem> allItems,
        Dictionary<string, (EvidenceCard Card, FileEntry Entry)> cardLookup,
        CandidateOptions candOptions,
        int batchSize,
        AgentReportResult result,
        List<string> summaries,
        List<ReportQuestion> questions,
        CancellationToken ct)
    {
        var seenFolders = new HashSet<string>(cardLookup.Keys, StringComparer.OrdinalIgnoreCase);
        var drillChildren = new List<FileEntry>();

        foreach (var item in allItems)
        {
            if (item.SizeBytes < _options.DrillDownMinBytes && item.Verdict != ReportVerdict.Unknown) continue;
            bool needDrill = item.Verdict == ReportVerdict.Unknown
                || (item.Verdict == ReportVerdict.Consider && item.Confidence < ReportAssembler.RecommendConfidenceFloor);
            if (!needDrill) continue;

            if (!cardLookup.TryGetValue(item.FolderId, out var pair)) continue;
            bool application = CandidateSelector.HasIdentity(pair.Entry);
            foreach (var child in pair.Entry.ChildList)
            {
                if (!FolderIndex.IsRealFolder(child)) continue;
                if (CandidateSelector.IsPersonalData(child) ||
                    (CandidateSelector.IsComponent(child) && application)) continue;
                if (child.Size < candOptions.MinSizeBytes) continue;
                if (ProtectedPaths.IsCleanupBlocked(child)) continue;
                if (candOptions.IsUserKept?.Invoke(child.FullPath) == true) continue;

                string childId = index.GetFolderId(child) ?? FolderIndex.MakeFolderId(index.GetRelPath(child));
                if (!seenFolders.Add(childId)) continue;
                drillChildren.Add(child);
            }
        }

        if (drillChildren.Count == 0) return 0;

        var drillCards = drillChildren
            .OrderByDescending(c => c.Size)
            .ThenBy(c => c.FullPath, StringComparer.OrdinalIgnoreCase)
            .Take(batchSize)
            .Select(c =>
            {
                var card = EvidenceCardBuilder.Build(session, index, c, _options.CardOptions);
                cardLookup[card.FolderId] = (card, c);
                return card;
            })
            .ToList();

        try
        {
            var req = new ChatRequest
            {
                Model = _model.ModelId,
                Messages = new[]
                {
                    new ChatMessage(ChatRole.System, PromptBuilder.SystemPrompt),
                    new ChatMessage(ChatRole.User, PromptBuilder.BuildUserPrompt(session, drillCards, 1, 1)),
                },
                Temperature = _options.Temperature,
                MaxTokens = _options.MaxOutputTokens,
                JsonMode = true,
            };

            result.Calls++;
            var resp = await _model.CompleteAsync(req, ct).ConfigureAwait(false);
            result.Usage = new ChatUsage(
                result.Usage.InputTokens + resp.Usage.InputTokens,
                result.Usage.OutputTokens + resp.Usage.OutputTokens);

            if (!string.IsNullOrWhiteSpace(resp.Content))
            {
                var parsed = ReportParser.Parse(resp.Content, session, drillCards);
                if (parsed.FatalError == null)
                {
                    allItems.AddRange(parsed.Items);
                    questions.AddRange(parsed.Questions);
                    result.Warnings.AddRange(parsed.Warnings);
                    if (!string.IsNullOrWhiteSpace(parsed.Summary))
                        summaries.Add(parsed.Summary);
                    return parsed.Dropped;
                }
            }
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested)
        {
            throw;
        }
        catch
        {
            // 下钻仅为增强补充，失败不破坏主报告
        }

        return 0;
    }

    internal static void ApplyDeterministicSafetyGuardrail(
        List<ReportItem> items,
        Dictionary<string, (EvidenceCard Card, FileEntry Entry)> cardLookup)
    {
        foreach (var item in items)
        {
            if (!cardLookup.TryGetValue(item.FolderId, out var tuple)) continue;
            var (card, entry) = tuple;

            if (ProtectedPaths.IsCleanupBlocked(entry) || CandidateSelector.IsPersonalData(entry))
            {
                item.Verdict = ReportVerdict.Keep;
                item.ReclaimableBytes = 0;
                if (string.IsNullOrWhiteSpace(item.Risk))
                    item.Risk = "受系统保护目录禁止删除，已自动设为建议保留";
                continue;
            }

            if (item.Verdict == ReportVerdict.Recommend && !AppSignatures.IsSafeCache(entry.FullPath))
            {
                bool riskyEvidence = card.ProjectMarkers.Count > 0
                    || card.ActiveSignals.Contains("has-exe", StringComparer.OrdinalIgnoreCase)
                    || card.ActiveSignals.Contains("game-marker", StringComparer.OrdinalIgnoreCase)
                    || item.Confidence < 0.65;

                if (riskyEvidence)
                {
                    item.Verdict = ReportVerdict.Consider;
                    if (string.IsNullOrWhiteSpace(item.Risk))
                        item.Risk = "检测到工程/程序特征或置信度偏低，已稳妥降级为待确认，请核对后再删";
                }
            }
        }
    }

    private static string Truncate(string value, int max)
        => value.Length <= max ? value : value[..max];
}
