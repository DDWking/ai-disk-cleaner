using System.IO;
using System.Net;
using System.Text.Json;
using AiDiskCleaner.Core.Agent;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Graph;
using AiDiskCleaner.Core.Llm;
using AiDiskCleaner.Core.Scan;
using AiDiskCleaner.Services;
using Xunit;

namespace AiDiskCleaner.Tests.Agent;

public sealed class DiskPartitionPlannerTests
{
    private static readonly SingleModelConfig Config = new("https://example.test/v1", "offline", "planner-model",
        EnableThinking: true, ReasoningEffort: "max");
    private static readonly UnifiedTokenUsage Usage = new(11, 7, 3, 1);

    private sealed class Client(Func<SingleModelConfig, UnifiedLlmRequest, CancellationToken, Task<UnifiedLlmResponse>> answer) : IUnifiedLlmClient
    {
        public string Name => "planner-test-client";
        public Task<bool> ProbeConnectivityAsync(CancellationToken ct) => throw new NotSupportedException();
        public Task<GatewayProbeResult> ProbeSingleModelAsync(SingleModelConfig config, CancellationToken ct) => throw new NotSupportedException();
        public Task<UnifiedLlmResponse> CompleteAsync(SingleModelConfig config, UnifiedLlmRequest request, CancellationToken ct) => answer(config, request, ct);
    }

    private static SemanticAggregationResult Snapshot(int count)
    {
        var units = Enumerable.Range(1, count).Select(n =>
        {
            string path = $@"D:\data\item{n}";
            long bytes = n * 1024L * 1024;
            var dossier = new FolderDossier(path, bytes, bytes, 4, 2, 0, 0, [], "未知", [], [], [], 0, 0, null);
            return new SemanticUnit($"n{n}", DiskZoneKind.Zone2SemanticAiCandidate, SemanticUnitDomain.UserCustomAndLargeFiles,
                "磁盘目录", path, [path], ["vol"], bytes, bytes, 0, 0, EntityLifecycleStatus.StandaloneDataset, null, [], dossier);
        }).ToArray();
        long total = units.Sum(u => u.AllocatedBytes);
        return new("planner-test", new(0, 0, total, 0, total), [], [], units, [], [], "", count, 0);
    }

    private static UnifiedLlmResponse Response(string? json, string tool = "submit_partition_plan") => new(
        new("assistant", [new(UnifiedPartKind.ToolCall, ToolCallId: "plan", ToolName: tool, ArgumentsJson: json)]),
        Usage, "tool_calls", LlmWireProtocol.OpenAiCompletions);

    private static Task<DiskPartitionPlan> Plan(DiskPartitionPlanner planner, SemanticAggregationResult aggregation, CancellationToken ct = default)
    {
        var outline = DiskOutlineBuilder.BuildCompressedOutline(aggregation);
        return planner.PlanAsync(Config, aggregation, outline, DiskOutlineBuilder.FormatCompactOutline(outline, aggregation), ct);
    }

    [Fact]
    public async Task ParsesTheSingleStructuredToolWithStrictConfigAndSanitizedOutline()
    {
        const string secret = "sk-plannerfixture123456789";
        var snapshot = Snapshot(4);
        var client = new Client((config, request, ct) =>
        {
            Assert.False(config.EnableThinking);
            Assert.Null(config.ReasoningEffort);
            Assert.Equal(2048, config.MaxOutputTokens);
            Assert.False(request.EnableThinking);
            Assert.Equal(2048, request.MaxOutputTokens);
            Assert.True(ct.CanBeCanceled);
            var tool = Assert.Single(request.CanonicalToolsBlock0);
            Assert.Equal("submit_partition_plan", tool.Name);
            using var schema = JsonDocument.Parse(tool.CanonicalParametersJson);
            var kinds = schema.RootElement.GetProperty("properties").GetProperty("directives").GetProperty("items")
                .GetProperty("properties").GetProperty("kind").GetProperty("enum");
            Assert.Equal(4, kinds.GetArrayLength());
            string data = Assert.Single(Assert.Single(request.AppendOnlyHistoryBlock2).Parts).Text!;
            Assert.StartsWith("<untrusted_disk_data nonce=", data);
            Assert.Contains("n1", data);
            Assert.DoesNotContain("profile-fixture", data);
            Assert.DoesNotContain(secret, data);
            Assert.Empty(request.ImmutableSnapshotBlock1);
            return Task.FromResult(Response("""
                {"directives":[{"nodeId":"n1","kind":"SkipKeep","reasonZh":"个人照片应保留。"},
                {"nodeId":"n2","kind":"InspectUnit"},{"nodeId":"n3","kind":"ExpandSubtree","batchTag":"开发"},
                {"nodeId":"n4","kind":"GroupBatch","batchTag":"工具缓存"}]}
                """));
        });
        var outline = DiskOutlineBuilder.BuildCompressedOutline(snapshot);
        var plan = await new DiskPartitionPlanner(client).PlanAsync(Config, snapshot, outline,
            DiskOutlineBuilder.FormatCompactOutline(outline, snapshot) + $"\nD:\\Users\\profile-fixture\\cache {secret}", default);

        Assert.False(plan.FellBackToDeterministic);
        Assert.Null(plan.FallbackReason);
        Assert.Equal(Usage, plan.Usage);
        Assert.Equal(Enum.GetValues<PartitionDirectiveKind>(), plan.Directives.Select(d => d.Kind));
        Assert.Equal("开发", plan.Directives[2].BatchTag);
        Assert.True(Config.EnableThinking);
        Assert.Equal("max", Config.ReasoningEffort);
    }

    [Fact]
    public async Task FiltersUnknownDuplicatesInvalidKindsAndProtectedZonesAndBoundsDisplayText()
    {
        var snapshot = Snapshot(11);
        var units = snapshot.AiUnits.ToArray();
        units[5] = units[5] with { Zone = DiskZoneKind.Zone0SystemHardProtected };
        units[6] = units[6] with { Zone = DiskZoneKind.Zone1DeterministicKnown };
        snapshot = snapshot with { AiUnits = units };
        var outline = DiskOutlineBuilder.BuildCompressedOutline(snapshot).Select(n => n.NodeId == "n5" ? n with { CanExpand = false } : n).ToArray();
        string reason = "DP1 DP6 Wave-0 SHA-256 RulePackEvaluator UnifiedPathGuard T1SafeRegenerable T2ReviewConfirm T3ProtectedAsset " +
            "SkipAndRememberKeep DirectDelete QuarantineVault submit_partition_plan SkipKeep InspectUnit ExpandSubtree GroupBatch " +
            "CWE confidence Tier score QuarantineAndPurgeAfter7Days DecisionCardV2 ScanArena\n" + new string('留', 120);
        string json = """
            {"directives":[null,7,{"nodeId":"unknown","kind":"SkipKeep"},
            {"nodeId":"n1","kind":"SkipKeep"},{"nodeId":"n1","kind":"InspectUnit"},{"nodeId":"n1","kind":"SkipKeep"},
            {"nodeId":"n2","kind":"SkipKeep","reasonZh":REASON},
            {"nodeId":"n3","kind":"GroupBatch","batchTag":" 工具缓存_ABC-123 ./:<>🙂abcdefghijklmnopqrstuvwxyz"},
            {"nodeId":"n4","kind":2},{"nodeId":"n5","kind":"ExpandSubtree"},
            {"nodeId":"n6","kind":"SkipKeep"},{"nodeId":"n7","kind":"GroupBatch","batchTag":"保护"},
            {"nodeId":"n8","kind":"InspectUnit","reasonZh":[]},{"nodeId":"n9","kind":"GroupBatch","batchTag":"/<>"},
            {"nodeId":"n10","kind":"SomethingElse"},{"nodeId":"n11","kind":"InspectUnit"}]}
            """.Replace("REASON", JsonSerializer.Serialize(reason), StringComparison.Ordinal);
        var planner = new DiskPartitionPlanner(new Client((_, _, _) => Task.FromResult(Response(json))));

        var plan = await planner.PlanAsync(Config, snapshot, outline, "outline", default);

        Assert.False(plan.FellBackToDeterministic);
        Assert.Equal(new[] { "n2", "n3", "n11" }, plan.Directives.Select(d => d.NodeId));
        Assert.Equal(new string('留', 80), plan.Directives[0].ReasonZh);
        string tag = plan.Directives[1].BatchTag!;
        Assert.Equal(24, tag.Length);
        Assert.StartsWith("工具缓存_ABC-123", tag);
        Assert.Matches("^[a-zA-Z0-9\\u3400-\\u9fff_-]+$", tag);
        Assert.Same(units, snapshot.AiUnits);
        Assert.Equal(DiskZoneKind.Zone0SystemHardProtected, units[5].Zone);
        Assert.Equal(DiskZoneKind.Zone1DeterministicKnown, units[6].Zone);
    }

    [Fact]
    public async Task ExpansionCapKeepsTheLargestTwentyFourRegardlessOfResponseOrder()
    {
        var snapshot = Snapshot(30);
        string json = JsonSerializer.Serialize(new { directives = snapshot.AiUnits.Select(u => new { nodeId = u.UnitId, kind = "ExpandSubtree" }) });
        var plan = await Plan(new DiskPartitionPlanner(new Client((_, _, _) => Task.FromResult(Response(json)))), snapshot);

        Assert.False(plan.FellBackToDeterministic);
        Assert.Equal(24, plan.Directives.Count);
        Assert.Equal(snapshot.AiUnits.Skip(6).Select(u => u.UnitId).Order(), plan.Directives.Select(d => d.NodeId).Order());
        Assert.All(plan.Directives, d => Assert.Equal(PartitionDirectiveKind.ExpandSubtree, d.Kind));
    }

    [Theory]
    [InlineData(null, "submit_partition_plan")]
    [InlineData("{", "submit_partition_plan")]
    [InlineData("{}", "submit_partition_plan")]
    [InlineData("[]", "submit_partition_plan")]
    [InlineData("{\"directives\":{}}", "submit_partition_plan")]
    [InlineData("{\"directives\":[]}", "commit_verdicts_batch")]
    public async Task InvalidModelResponsesFallBackWithoutLosingUsage(string? json, string tool)
    {
        var plan = await Plan(new DiskPartitionPlanner(new Client((_, _, _) => Task.FromResult(Response(json, tool)))), Snapshot(1));
        Assert.True(plan.FellBackToDeterministic);
        Assert.Empty(plan.Directives);
        Assert.Equal(Usage, plan.Usage);
        Assert.Equal("Protocol/invalid_response", plan.FallbackReason);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task HardTimeoutFallsBackEvenIfClientIgnoresCancellation(bool ignoresCancellation)
    {
        var pending = new TaskCompletionSource<UnifiedLlmResponse>(TaskCreationOptions.RunContinuationsAsynchronously);
        CancellationToken observed = default;
        var client = new Client((_, _, ct) =>
        {
            observed = ct;
            return ignoresCancellation ? pending.Task : pending.Task.WaitAsync(ct);
        });
        try
        {
            var plan = await Plan(new DiskPartitionPlanner(client, TimeSpan.FromMilliseconds(50)), Snapshot(1)).WaitAsync(TimeSpan.FromSeconds(5));
            Assert.True(plan.FellBackToDeterministic);
            Assert.Equal("Timeout/timeout", plan.FallbackReason);
            Assert.Empty(plan.Directives);
            Assert.Equal(UnifiedTokenUsage.Zero, plan.Usage);
            Assert.True(observed.IsCancellationRequested);
        }
        finally { pending.TrySetResult(Response("{\"directives\":[]}")); }
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task CallerCancellationAlwaysPropagates(bool beforeCall)
    {
        using var cts = new CancellationTokenSource();
        int calls = 0;
        var planner = new DiskPartitionPlanner(new Client((_, _, _) =>
        {
            calls++;
            cts.Cancel();
            return Task.FromException<UnifiedLlmResponse>(new LlmTransportException("canceled request", LlmErrorKind.Network));
        }));
        if (beforeCall) cts.Cancel();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => Plan(planner, Snapshot(1), cts.Token));
        Assert.Equal(beforeCall ? 0 : 1, calls);
    }

    [Fact]
    public async Task TransportFallbackLogsOnlyKindAndStatusWithoutPathsOrSecrets()
    {
        const string path = @"D:\private-planner-fixture\personal.dat";
        const string secret = "opaque-planner-secret-fixture";
        var planner = new DiskPartitionPlanner(new Client((_, _, _) => Task.FromException<UnifiedLlmResponse>(
            new LlmTransportException($"Failed {path} {secret}", LlmErrorKind.Forbidden, HttpStatusCode.Forbidden,
                rawResponseBody: path + secret))));
        long previousLength = File.Exists(AppLog.LogPath) ? new FileInfo(AppLog.LogPath).Length : 0;

        var plan = await Plan(planner, Snapshot(1));

        Assert.True(plan.FellBackToDeterministic);
        Assert.Equal("Forbidden/403", plan.FallbackReason);
        Assert.Empty(plan.Directives);
        Assert.Equal(UnifiedTokenUsage.Zero, plan.Usage);
        using var stream = new FileStream(AppLog.LogPath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        if (stream.Length >= previousLength) stream.Seek(previousLength, SeekOrigin.Begin);
        using var reader = new StreamReader(stream);
        string entry = (await reader.ReadToEndAsync()).Split('\n').Last(l => l.Contains("[AiPlan]", StringComparison.Ordinal) &&
            l.Contains("kind=Forbidden status=403", StringComparison.Ordinal));
        Assert.EndsWith("| kind=Forbidden status=403", entry.TrimEnd());
        Assert.DoesNotContain(path, entry);
        Assert.DoesNotContain(secret, entry);
        Assert.DoesNotContain("Failed", entry);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task MidStreamNetworkExceptionsFallBackWithoutAbortingAnalysis(bool httpRequest)
    {
        Exception failure = httpRequest
            ? new System.Net.Http.HttpRequestException("connection reset")
            : new IOException("unexpected EOF");
        var planner = new DiskPartitionPlanner(new Client((_, _, _) => Task.FromException<UnifiedLlmResponse>(failure)));
        var plan = await Plan(planner, Snapshot(1));

        Assert.True(plan.FellBackToDeterministic);
        Assert.Equal("Network/stream_error", plan.FallbackReason);
        Assert.Empty(plan.Directives);
        Assert.Equal(UnifiedTokenUsage.Zero, plan.Usage);
    }

    private sealed class RecordingPlanner : IDiskPartitionPlanner
    {
        public string Name => "threshold-planner";
        public int Calls { get; private set; }
        public Task<DiskPartitionPlan> PlanAsync(SingleModelConfig modelConfig, SemanticAggregationResult aggregation,
            IReadOnlyList<DiskOutlineNode> outline, string compactOutlineText, CancellationToken ct)
        {
            Calls++;
            return Task.FromResult(new DiskPartitionPlan([], Usage, false));
        }
    }

    [Theory]
    [InlineData(40, true, "model", false)]
    [InlineData(41, true, "model", true)]
    [InlineData(41, false, "model", false)]
    [InlineData(41, true, "", false)]
    [InlineData(41, true, "  ", false)]
    public async Task AnalyzerPlansOnlyAboveFortyUnitsWithAnEnabledConfiguredModel(int count, bool enabled, string modelId, bool triggered)
    {
        var planner = new RecordingPlanner();
        var client = new Client((_, request, _) =>
        {
            Assert.Equal("commit_verdicts_batch", request.CanonicalToolsBlock0[0].Name);
            string body = request.AppendOnlyHistoryBlock2[0].Parts[0].Text!;
            var ids = body.Split('\n').Where(l => l.StartsWith("unitId: ", StringComparison.Ordinal)).Select(l => l[8..].Trim());
            return Task.FromResult(Response(JsonSerializer.Serialize(new { verdicts = Array.Empty<object>(), keptUnitIds = ids }), "commit_verdicts_batch"));
        });

        var result = await new FastDiskAiAnalyzer(client, planner: planner, enablePlanner: enabled).AnalyzeAsync(
            Config with { ModelId = modelId }, Snapshot(count), new Dictionary<string, ScanArena>(), null, default);

        Assert.Equal(triggered ? 1 : 0, planner.Calls);
        Assert.Equal(triggered, result.PlannerTriggered);
        Assert.False(result.PlannerFellBack);
        Assert.Equal(count, result.KeptItems.Count);
        Assert.Equal(result.TotalPacks, result.CompletedPacks);
        if (!triggered) Assert.Equal(0, result.PlannerElapsedMs);
        Assert.Equal(0, result.PlannerSkippedUnits);
        Assert.Equal(0, result.PlannerExpandedDirs);
    }

    [Fact]
    public async Task InvalidOperationExceptionFromWireShapeFallsBackGracefully()
    {
        var planner = new DiskPartitionPlanner(new Client((_, _, _) =>
            Task.FromException<UnifiedLlmResponse>(new InvalidOperationException("Unexpected JsonElement ValueKind"))));
        var plan = await Plan(planner, Snapshot(1));

        Assert.True(plan.FellBackToDeterministic);
        Assert.Equal("Protocol/invalid_response", plan.FallbackReason);
        Assert.Empty(plan.Directives);
        Assert.Equal(UnifiedTokenUsage.Zero, plan.Usage);
    }
}
