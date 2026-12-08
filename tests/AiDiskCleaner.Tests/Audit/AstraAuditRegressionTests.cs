using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Net.Sockets;
using System.Text;
using System.Text.Json;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Llm;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using AiDiskCleaner.Services.Agent;
using Xunit;

namespace AiDiskCleaner.Tests.Audit;

public sealed class AstraAuditRegressionTests : IDisposable
{
    private const long MB = 1024L * 1024;
    private static readonly DateTimeOffset NowRef = new(2026, 12, 8, 18, 0, 0, TimeSpan.FromHours(8));
    private readonly string _tempDir;

    public AstraAuditRegressionTests()
    {
        _tempDir = Directory.CreateTempSubdirectory("DashaoHuoAstraAudit_").FullName;
    }

    public void Dispose()
    {
        try { Directory.Delete(_tempDir, recursive: true); } catch { }
    }

    [Fact]
    public async Task ChatModelCatalog_NoRedirectClientDoesNotFollow302AndScrubsApiKey()
    {
        const string apiKey = "sk-secret-astra-redirect-999";
        int targetHits = 0;

        using var targetListener = new TcpListener(IPAddress.Loopback, 0);
        targetListener.Start();
        int targetPort = ((IPEndPoint)targetListener.LocalEndpoint).Port;

        using var targetCts = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        var targetAcceptTask = Task.Run(async () =>
        {
            try
            {
                using var client = await targetListener.AcceptTcpClientAsync(targetCts.Token);
                Interlocked.Increment(ref targetHits);
            }
            catch
            {
            }
        });

        using var redirectListener = new TcpListener(IPAddress.Loopback, 0);
        redirectListener.Start();
        int redirectPort = ((IPEndPoint)redirectListener.LocalEndpoint).Port;

        var serverTask = Task.Run(async () =>
        {
            using var tcp = await redirectListener.AcceptTcpClientAsync();
            using var stream = tcp.GetStream();
            byte[] buf = new byte[2048];
            _ = await stream.ReadAsync(buf);

            string response =
                "HTTP/1.1 302 Found\r\n" +
                $"Location: http://127.0.0.1:{targetPort}/v1/models\r\n" +
                "Set-Cookie: sid=leaked_cookie; Path=/\r\n" +
                $"X-Echo: {apiKey}\r\n" +
                "Content-Length: 0\r\n" +
                "Connection: close\r\n\r\n";
            byte[] payload = Encoding.ASCII.GetBytes(response);
            await stream.WriteAsync(payload);
            await stream.FlushAsync();
        });

        var res = await ChatModelCatalog.FetchAsync(
            $"http://127.0.0.1:{redirectPort}/v1",
            apiKey,
            LlmWireProtocol.OpenAiCompletions,
            http: null,
            ct: CancellationToken.None);

        await serverTask;
        targetCts.Cancel();
        await targetAcceptTask;

        Assert.False(res.Ok);
        Assert.Contains("302", res.Error, StringComparison.Ordinal);
        Assert.DoesNotContain(apiKey, res.Error, StringComparison.Ordinal);
        Assert.Equal(0, targetHits);
        Assert.NotSame(AiHttp.Client, AiHttp.NoRedirectClient);
    }

    [Theory]
    [InlineData("https://relay.example.com/v1", "https://relay.example.com/v1/models/gemini-2.5-flash:generateContent")]
    [InlineData("https://relay.example.com/v1beta", "https://relay.example.com/v1beta/models/gemini-2.5-flash:generateContent")]
    [InlineData("https://relay.example.com", "https://relay.example.com/v1beta/models/gemini-2.5-flash:generateContent")]
    public async Task GeminiGenerateContent_ResolveEndpointPreservesV1AndV1BetaPrefixes(string baseUrl, string expectedUri)
    {
        var handler = new ScriptedHttpMessageHandler((_, _) =>
            JsonResponse("{\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"OK\"}]},\"finishReason\":\"STOP\"}]}"));

        var client = new UnifiedLlmClient(handler, rateGate: null, useStreaming: false);
        var cfg = new SingleModelConfig(baseUrl, "gem-key", "gemini-2.5-flash", LlmWireProtocol.GeminiGenerateContent);
        var req = new UnifiedLlmRequest(
            "Sys",
            Array.Empty<UnifiedToolDefinition>(),
            "",
            [new UnifiedChatMessage("user", [new UnifiedContentPart(UnifiedPartKind.Text, Text: "Hi")])]);

        var response = await client.CompleteAsync(cfg, req, CancellationToken.None);

        Assert.Single(handler.Calls);
        Assert.Equal(expectedUri, handler.Calls[0].RequestUri.ToString());
        Assert.Equal("OK", response.AssistantMessage.Parts[0].Text);
    }

    [Fact]
    public void AppSettings_MigratePreservesExplicitCustomModeEvenOnOfficialDeepSeekOrGeminiUrl()
    {
        var settings = new AppSettings
        {
            AiActiveId = "custom-ds",
            AiDecisionProviderId = "custom-ds",
            AiProviders =
            [
                new AiProviderCfg
                {
                    Id = "custom-ds",
                    Name = "DeepSeek Custom",
                    Mode = AiProviderMode.Custom,
                    PresetId = "deepseek",
                    BaseUrl = "https://api.deepseek.com/v1",
                    Protocol = "openai-responses",
                    Models = ["deepseek-reasoner"],
                },
                new AiProviderCfg
                {
                    Id = "custom-gem",
                    Name = "Gemini Custom",
                    Mode = AiProviderMode.Custom,
                    PresetId = "",
                    BaseUrl = "https://generativelanguage.googleapis.com/v1beta",
                    Protocol = AiConfigurationService.ChatProtocol,
                    Models = ["gemini-2.5-flash"],
                },
                new AiProviderCfg
                {
                    Id = "preset-gem",
                    Name = "Gemini Official",
                    Mode = AiProviderMode.Preset,
                    PresetId = "gemini",
                    BaseUrl = "https://wrong.example",
                    Protocol = AiConfigurationService.ChatProtocol,
                    Models = ["gemini-2.5-flash"],
                },
            ],
        };

        string json = JsonSerializer.Serialize(settings);
        var roundTripped = JsonSerializer.Deserialize<AppSettings>(json)!;
        roundTripped.Migrate();

        var customDs = roundTripped.AiProviders.Single(p => p.Id == "custom-ds");
        Assert.Equal(AiProviderMode.Custom, customDs.Mode);
        Assert.Equal("", customDs.PresetId);
        Assert.Equal("openai-responses", customDs.Protocol);
        Assert.Equal(LlmWireProtocol.OpenAiResponses, customDs.ResolveWireProtocol());

        var customGem = roundTripped.AiProviders.Single(p => p.Id == "custom-gem");
        Assert.Equal(AiProviderMode.Custom, customGem.Mode);
        Assert.Equal("", customGem.PresetId);
        Assert.Equal(AiConfigurationService.ChatProtocol, customGem.Protocol);
        Assert.Equal(LlmWireProtocol.OpenAiCompletions, customGem.ResolveWireProtocol());

        var presetGem = roundTripped.AiProviders.Single(p => p.Id == "preset-gem");
        Assert.Equal(AiProviderMode.Preset, presetGem.Mode);
        Assert.Equal("gemini", presetGem.PresetId);
        Assert.Equal("https://generativelanguage.googleapis.com/v1beta", presetGem.ResolveBaseUrl());
        Assert.Equal(LlmWireProtocol.GeminiGenerateContent, presetGem.ResolveWireProtocol());
    }

    [Fact]
    public void CandidateSelector_ExcludesParentWithKeptDescendantWhileAllowingSiblingSubfolder()
    {
        var root = NewDir("D:", @"D:\", 1_500 * MB);
        var workspace = NewDir("Workspace", @"D:\Workspace", 1_000 * MB);
        var keepSub = NewDir("ImportantSave", @"D:\Workspace\ImportantSave", 300 * MB);
        var cacheSub = NewDir("BuildCache", @"D:\Workspace\BuildCache", 650 * MB);
        Add(keepSub, NewFile("save.dat", @"D:\Workspace\ImportantSave\save.dat", 300 * MB));
        Add(cacheSub, NewFile("tmp.bin", @"D:\Workspace\BuildCache\tmp.bin", 650 * MB));
        Add(workspace, keepSub);
        Add(workspace, cacheSub);
        Add(root, workspace);

        var session = ScanSession.Create("D:", root, new ScanQuality { Source = ScanSource.Mft, Complete = true }, NowRef, "s_astra_cand", 20 * 1024L * MB);
        var index = new FolderIndex(root);
        var store = new PersistentKeepStore(Path.Combine(_tempDir, "keep-cand.json"));
        store.Add(@"D:\Workspace\ImportantSave", "重要存档");

        var candidateSet = CandidateSelector.Select(session, index, new CandidateOptions
        {
            MinSizeBytes = 10 * MB,
            MaxDepth = 6,
            IsUserKept = store.IsKept,
        });

        string wsId = index.GetFolderId(workspace)!;
        string keepId = index.GetFolderId(keepSub)!;
        string cacheId = index.GetFolderId(cacheSub)!;

        Assert.DoesNotContain(candidateSet.Items, c => c.FolderId == wsId);
        Assert.DoesNotContain(candidateSet.Items, c => c.FolderId == keepId);
        Assert.Contains(candidateSet.Items, c => c.FolderId == cacheId);
    }

    [Fact]
    public void ReportAssembler_CollapsesRedactedHierarchyAndPreservesKeepAppSignature()
    {
        var root = NewDir("D:", @"D:\", 4_000 * MB);

        var outer = NewDir("OuterWrap", @"D:\OuterWrap", 1_000 * MB);
        var inner = NewDir("InnerPayload", @"D:\OuterWrap\InnerPayload", 900 * MB);
        Add(inner, NewFile("big.bin", @"D:\OuterWrap\InnerPayload\big.bin", 900 * MB));
        Add(outer, inner);
        Add(root, outer);

        var wechat = NewDir("wxid_abc", @"D:\WeChat\xwechat_files\wxid_abc", 1_200 * MB);
        var dbStorage = NewDir("db_storage", @"D:\WeChat\xwechat_files\wxid_abc\db_storage", 1_100 * MB);
        Add(dbStorage, NewFile("message.db", @"D:\WeChat\xwechat_files\wxid_abc\db_storage\message.db", 1_100 * MB));
        Add(wechat, dbStorage);
        var wechatContainer = NewDir("xwechat_files", @"D:\WeChat\xwechat_files", 1_200 * MB);
        Add(wechatContainer, wechat);
        var wechatTop = NewDir("WeChat", @"D:\WeChat", 1_200 * MB);
        Add(wechatTop, wechatContainer);
        Add(root, wechatTop);

        var session = ScanSession.Create("D:", root, new ScanQuality { Source = ScanSource.Mft, Complete = true }, NowRef, "s_astra_asm", 20 * 1024L * MB);
        string outerId = session.Index.GetFolderId(outer)!;
        string innerId = session.Index.GetFolderId(inner)!;
        string dbId = session.Index.GetFolderId(dbStorage)!;

        var report = ReportAssembler.Build(
            session,
            new[]
            {
                new ReportItem
                {
                    FolderId = outerId,
                    RelPath = "%ALIAS%\\OuterWrap",
                    SizeBytes = 1_000 * MB,
                    ReclaimableBytes = 1_000 * MB,
                    Verdict = ReportVerdict.Consider,
                    Confidence = 0.85,
                    Why = "外层打包目录",
                },
                new ReportItem
                {
                    FolderId = innerId,
                    RelPath = "InnerPayload",
                    SizeBytes = 900 * MB,
                    ReclaimableBytes = 900 * MB,
                    Verdict = ReportVerdict.Consider,
                    Confidence = 0.85,
                    Why = "内层占用目录",
                },
                new ReportItem
                {
                    FolderId = dbId,
                    RelPath = "WeChat\\db_storage",
                    SizeBytes = 1_100 * MB,
                    ReclaimableBytes = 1_100 * MB,
                    Verdict = ReportVerdict.Keep,
                    Confidence = 0.95,
                    Why = "微信聊天数据库",
                },
            },
            summary: "test",
            questions: Array.Empty<ReportQuestion>(),
            model: "test-model",
            promptVersion: PromptBuilder.Version,
            generatedAt: NowRef,
            dropped: 0,
            warnings: Array.Empty<string>(),
            degraded: null);

        var flat = report.AllItems.ToList();
        Assert.Contains(flat, i => i.FolderId == outerId);
        Assert.DoesNotContain(flat, i => i.FolderId == innerId);
        var dbItem = Assert.Single(flat, i => i.FolderId == dbId);
        Assert.Equal(ReportVerdict.Keep, dbItem.Verdict);
    }

    [Fact]
    public async Task AgentReportService_SkipsSelectiveDrillDownAfterFatalAbort()
    {
        var root = NewDir("D:", @"D:\", 4_000 * MB);

        // Build a depth-6 unknown >=500MB dir whose depth-7 child is NOT in initial candidates (MaxDepth = 6)
        // so selective drill-down WOULD fire if fatalAbort wasn't checked.
        var cur = root;
        string path = @"D:";
        for (int depth = 1; depth <= 5; depth++)
        {
            path = Path.Combine(path, $"L{depth}");
            var next = NewDir($"L{depth}", path, 600 * MB);
            Add(cur, next);
            cur = next;
        }
        var deepUnknown = NewDir("TargetUnknown", Path.Combine(path, "TargetUnknown"), 600 * MB);
        var drillChild = NewDir("HiddenDrillChild", Path.Combine(deepUnknown.FullPath, "HiddenDrillChild"), 50 * MB);
        Add(drillChild, NewFile("chunk.bin", Path.Combine(drillChild.FullPath, "chunk.bin"), 50 * MB));
        Add(deepUnknown, drillChild);
        Add(cur, deepUnknown);

        // Add one more top-level dir so there are multiple batches (Auth failure on batch 2).
        var second = NewDir("SecondBatchDir", @"D:\SecondBatchDir", 600 * MB);
        Add(second, NewFile("b.bin", @"D:\SecondBatchDir\b.bin", 600 * MB));
        Add(root, second);

        var session = ScanSession.Create("D:", root, new ScanQuality { Source = ScanSource.Mft, Complete = true }, NowRef, "s_astra_abort", 20 * 1024L * MB);
        string drillId = session.Index.GetFolderId(drillChild)!;
        string secondId = session.Index.GetFolderId(second)!;
        int totalCalls = 0;
        bool drillCalled = false;

        var model = new ScriptedAsyncModel((req, _) =>
        {
            Interlocked.Increment(ref totalCalls);
            string body = req.Messages[^1].Content;
            int start = body.IndexOf('{');
            int tail = body.IndexOf("\n请按系统提示", StringComparison.Ordinal);
            using var doc = JsonDocument.Parse(tail > start ? body[start..tail] : body[start..]);

            foreach (var card in doc.RootElement.GetProperty("cards").EnumerateArray())
            {
                string cid = card.GetProperty("folderId").GetString() ?? "";
                if (cid == drillId) drillCalled = true;
                if (cid == secondId) throw new ChatModelException("认证失败", ChatErrorKind.Auth, retryable: false);
            }
            return Task.FromResult(BuildUnknownReportResponse(req));
        });

        var result = await new AgentReportService(model, new AgentReportOptions
        {
            CardsPerBatch = 1,
            MaxConcurrency = 1,
            EnableSelectiveDrillDown = true,
            DrillDownMinBytes = 500 * MB,
            Now = NowRef,
        }).AnalyzeAsync(session);

        Assert.False(drillCalled, "Selective drill-down must not run after fatal Auth/Quota abort.");
        Assert.Contains(result.Warnings, w => w.Contains("认证失败", StringComparison.Ordinal));
    }

    [Fact]
    public void PersistentKeepStore_FindCoveringEntryPrefersExactOrDeepestAncestor()
    {
        var store = new PersistentKeepStore(Path.Combine(_tempDir, "keep-cover.json"));
        store.Add(@"D:\Projects", "项目总目录");
        store.Add(@"D:\Projects\Core", "核心模块");

        Assert.Equal(@"D:\Projects\Core", store.FindCoveringEntry(@"D:\Projects\Core")?.Path);
        Assert.Equal(@"D:\Projects\Core", store.FindCoveringEntry(@"D:\Projects\Core\bin\obj")?.Path);
        Assert.Equal(@"D:\Projects", store.FindCoveringEntry(@"D:\Projects\Other\tmp")?.Path);
        Assert.Null(store.FindCoveringEntry(@"D:\Projects2\tmp"));
    }

    [Fact]
    public async Task PreDeleteReminderService_InspectBoundedAsyncHonorsTimeoutAndConcurrencyCap()
    {
        var releaseGate = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        var enteredSlot1 = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        var enteredSlot2 = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        int entered = 0;

        PreDeleteReminderResult SlowProbe(CancellationToken _)
        {
            int idx = Interlocked.Increment(ref entered);
            if (idx == 1) enteredSlot1.TrySetResult(true);
            else if (idx == 2) enteredSlot2.TrySetResult(true);
            releaseGate.Task.GetAwaiter().GetResult();
            return new PreDeleteReminderResult(new[] { "blocker.exe" }, Array.Empty<string>(), Array.Empty<string>(), TimedOut: false);
        }

        // First two calls occupy both concurrent probe slots and time out cleanly around 80ms
        var sw = Stopwatch.StartNew();
        var t1 = PreDeleteReminderService.InspectBoundedAsyncInternal(
            new[] { _tempDir }, timeoutMs: 80, maxFiles: 16, ct: CancellationToken.None, probeRunner: SlowProbe);
        var t2 = PreDeleteReminderService.InspectBoundedAsyncInternal(
            new[] { _tempDir }, timeoutMs: 80, maxFiles: 16, ct: CancellationToken.None, probeRunner: SlowProbe);

        await Task.WhenAll(enteredSlot1.Task, enteredSlot2.Task);

        // Third concurrent call while slots 1 & 2 are still busy returns TimedOut immediately
        var third = await PreDeleteReminderService.InspectBoundedAsyncInternal(
            new[] { _tempDir }, timeoutMs: 80, maxFiles: 16, ct: CancellationToken.None, probeRunner: SlowProbe);
        Assert.True(third.TimedOut);
        Assert.Equal(2, entered);

        var r1 = await t1;
        var r2 = await t2;
        sw.Stop();
        Assert.True(r1.TimedOut);
        Assert.True(r2.TimedOut);
        Assert.True(sw.ElapsedMilliseconds < 1500, $"Expected fast timeout return, elapsed={sw.ElapsedMilliseconds}ms");

        // Let the slow probes finish so slots are released cleanly
        releaseGate.SetResult(true);
        await WaitUntilAsync(async () =>
        {
            var probe4 = await PreDeleteReminderService.InspectBoundedAsyncInternal(
                new[] { _tempDir },
                timeoutMs: 200,
                maxFiles: 16,
                ct: CancellationToken.None,
                probeRunner: _ => new PreDeleteReminderResult(new[] { "ok.exe" }, Array.Empty<string>(), Array.Empty<string>(), TimedOut: false));
            return !probe4.TimedOut && probe4.LockingProcesses.Contains("ok.exe");
        });
    }

    [Fact]
    public void FolderClassificationService_IsIgnoredMatchesDescendantsAtDirectoryBoundaryOnly()
    {
        var root = NewDir("D:", @"D:\", 500 * MB);
        var keepDir = NewDir("KeepRoot", @"D:\KeepRoot", 100 * MB);
        var keepSub = NewDir("Sub", @"D:\KeepRoot\Sub", 80 * MB);
        var siblingDir = NewDir("KeepRoot2", @"D:\KeepRoot2", 120 * MB);
        Add(keepDir, keepSub);
        Add(root, keepDir);
        Add(root, siblingDir);

        var context = FolderClassificationService.BuildContext(
            evidence: null,
            installedLocations: null,
            ignoredPaths: new[] { @"D:\KeepRoot" });

        Assert.True(context.IsIgnored(@"D:\KeepRoot"));
        Assert.True(context.IsIgnored(@"D:\KeepRoot\Sub"));
        Assert.True(context.IsIgnored(@"D:\KeepRoot\Sub\Deep\File.txt"));
        Assert.False(context.IsIgnored(@"D:\KeepRoot2"));
        Assert.False(context.IsIgnored(@"D:\Keep"));

        var items = FolderClassificationService.BuildCandidates(
            root,
            ClassifyCategoryRule.DefaultPresets(),
            context,
            includeDownloadsChildren: false,
            extraPinnedDirs: new[] { keepSub });

        Assert.DoesNotContain(items, i => i.SourcePath.Contains(@"D:\KeepRoot\Sub", StringComparison.OrdinalIgnoreCase)
                                       || string.Equals(i.SourcePath.TrimEnd('\\'), @"D:\KeepRoot", StringComparison.OrdinalIgnoreCase));
        Assert.Contains(items, i => string.Equals(i.SourcePath.TrimEnd('\\'), @"D:\KeepRoot2", StringComparison.OrdinalIgnoreCase));
    }

    private static async Task WaitUntilAsync(Func<Task<bool>> predicate)
    {
        for (int i = 0; i < 40; i++)
        {
            if (await predicate()) return;
            await Task.Delay(25);
        }
        Assert.Fail("Condition not met within timeout.");
    }

    private static ChatResponse BuildUnknownReportResponse(ChatRequest req)
    {
        string body = req.Messages[^1].Content;
        int start = body.IndexOf('{');
        int tail = body.IndexOf("\n请按系统提示", StringComparison.Ordinal);
        using var doc = JsonDocument.Parse(tail > start ? body[start..tail] : body[start..]);
        string scanId = doc.RootElement.GetProperty("scanId").GetString() ?? "";

        var items = new List<Dictionary<string, object?>>();
        foreach (var card in doc.RootElement.GetProperty("cards").EnumerateArray())
        {
            string id = card.GetProperty("folderId").GetString() ?? "";
            items.Add(new Dictionary<string, object?>
            {
                ["folderId"] = id,
                ["verdict"] = "unknown",
                ["confidence"] = 0.25,
                ["why"] = "需下钻核对",
                ["risk"] = "暂不明确",
                ["reclaimableBytes"] = 0,
                ["evidenceRefs"] = new[] { "card:" + id },
            });
        }

        return new ChatResponse
        {
            Content = JsonSerializer.Serialize(new Dictionary<string, object?>
            {
                ["reportVersion"] = 1,
                ["scanId"] = scanId,
                ["summary"] = "partial",
                ["items"] = items,
                ["questions"] = Array.Empty<object>(),
            }),
            Model = "scripted-abort",
            Usage = new ChatUsage(100, 50),
        };
    }

    private static FileEntry NewDir(string name, string path, long size) => new()
    {
        Name = name,
        FullPath = path,
        Kind = EntryKind.Directory,
        Size = size,
        Allocated = size,
        Modified = NowRef.AddDays(-30).DateTime,
        FileCount = 1,
        FolderCount = 1,
    };

    private static FileEntry NewFile(string name, string path, long size) => new()
    {
        Name = name,
        FullPath = path,
        Kind = EntryKind.File,
        Size = size,
        Allocated = size,
        Modified = NowRef.AddDays(-30).DateTime,
    };

    private static void Add(FileEntry parent, FileEntry child)
    {
        child.Parent = parent;
        parent.Children.Add(child);
    }

    private sealed class ScriptedAsyncModel(Func<ChatRequest, CancellationToken, Task<ChatResponse>> handler) : IChatModel
    {
        public string ModelId => "scripted-audit";
        public string Describe() => "scripted · scripted-audit";
        public Task<ChatResponse> CompleteAsync(ChatRequest request, CancellationToken ct) => handler(request, ct);
    }

    private sealed class CapturedHttpCall
    {
        public required Uri RequestUri { get; init; }
        public required string Body { get; init; }
    }

    private sealed class ScriptedHttpMessageHandler(Func<CapturedHttpCall, int, HttpResponseMessage> responder) : HttpMessageHandler
    {
        private int _callIndex;
        public List<CapturedHttpCall> Calls { get; } = new();

        protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
        {
            string body = request.Content is null ? "" : await request.Content.ReadAsStringAsync(cancellationToken);
            var call = new CapturedHttpCall { RequestUri = request.RequestUri!, Body = body };
            int idx = Interlocked.Increment(ref _callIndex) - 1;
            lock (Calls) Calls.Add(call);
            return responder(call, idx);
        }
    }

    private static HttpResponseMessage JsonResponse(string json) => new(HttpStatusCode.OK)
    {
        Content = new StringContent(json, Encoding.UTF8, "application/json"),
    };
}
