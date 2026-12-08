using System.IO;
using System.Text.Json;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using AiDiskCleaner.Services.Agent;
using Xunit;

namespace AiDiskCleaner.Tests.Agent;

public sealed class ParallelAgentReportTests
{
    private const long MB = 1024L * 1024;
    private static readonly DateTimeOffset ScannedAt = new(2026, 11, 15, 10, 0, 0, TimeSpan.FromHours(8));

    [Fact]
    public async Task UncappedCandidateSelectionAndParallelExecutionHandleOver120Folders()
    {
        var (session, index, _) = BuildSyntheticTree(folderCount: 130, includeExeFolder: false, includeBigUnknown: false);

        int currentInFlight = 0;
        int maxInFlight = 0;
        object gate = new();

        var model = new ScriptedAsyncModel(async (req, ct) =>
        {
            lock (gate)
            {
                currentInFlight++;
                if (currentInFlight > maxInFlight) maxInFlight = currentInFlight;
            }
            try
            {
                await Task.Delay(35, ct);
                return BuildValidJsonResponse(req, verdict: "recommend", confidence: 0.9);
            }
            finally
            {
                lock (gate) currentInFlight--;
            }
        });

        var service = new AgentReportService(model, new AgentReportOptions
        {
            CardsPerBatch = 25,
            MaxConcurrency = 4,
            EnableSelectiveDrillDown = false,
            Now = ScannedAt,
        });

        var result = await service.AnalyzeAsync(session);

        Assert.True(result.Ok, result.Error);
        Assert.NotNull(result.Report);
        Assert.Equal(6, result.Batches); // ceil(130 / 25) = 6 > 4 old batch cap
        Assert.Equal(130, result.Report!.AllItems.Count());
        Assert.True(maxInFlight > 1, $"Expected concurrent batches, got maxInFlight={maxInFlight}");
    }

    [Fact]
    public async Task IsUserKeptExcludesMatchingFolderAndSubtreeFromCandidatesAndDrillDown()
    {
        var (session, index, root) = BuildSyntheticTree(folderCount: 12, includeExeFolder: false, includeBigUnknown: false);
        string keptPath = @"D:\BatchRoot\Dir000";

        var store = new PersistentKeepStore(Path.Combine(Path.GetTempPath(), "keep_test_" + Guid.NewGuid().ToString("N") + ".json"));
        try
        {
            store.Add(keptPath, "保留测试");

            var model = new ScriptedAsyncModel((req, _) => Task.FromResult(BuildValidJsonResponse(req, verdict: "recommend", confidence: 0.9)));
            var result = await new AgentReportService(model, new AgentReportOptions
            {
                IsUserKept = store.IsKept,
                EnableSelectiveDrillDown = false,
                Now = ScannedAt,
            }).AnalyzeAsync(session);

            Assert.True(result.Ok);
            Assert.DoesNotContain(result.Report!.AllItems, i => i.RelPath.Contains("Dir000", StringComparison.OrdinalIgnoreCase));
        }
        finally
        {
            try { File.Delete(store.FilePath); } catch { }
        }
    }

    [Fact]
    public async Task AuthOrQuotaErrorFastCancelsRemainingParallelBatches()
    {
        var (session, _, _) = BuildSyntheticTree(folderCount: 120, includeExeFolder: false, includeBigUnknown: false);
        int callCount = 0;

        var model = new ScriptedAsyncModel(async (req, ct) =>
        {
            int n = Interlocked.Increment(ref callCount);
            if (n == 1)
                throw new ChatModelException("额度耗尽", ChatErrorKind.Quota, retryable: false);
            await Task.Delay(5000, ct);
            return BuildValidJsonResponse(req);
        });

        var sw = System.Diagnostics.Stopwatch.StartNew();
        var result = await new AgentReportService(model, new AgentReportOptions
        {
            CardsPerBatch = 25,
            MaxConcurrency = 4,
            Now = ScannedAt,
        }).AnalyzeAsync(session);
        sw.Stop();

        Assert.False(result.Ok);
        Assert.Equal(ChatErrorKind.Quota, result.ErrorKind);
        Assert.True(sw.ElapsedMilliseconds < 2500, $"Expected fast abort on Quota error, elapsed={sw.ElapsedMilliseconds}ms");
    }

    [Fact]
    public async Task DeterministicGuardrailDowngradesProjectAndExeWithoutDroppingOrLockingToKeep()
    {
        var (session, _, _) = BuildSyntheticTree(folderCount: 2, includeExeFolder: true, includeBigUnknown: false);

        // Model aggressively returns recommend(0.9) for everything, including ProjectWithGitAndExe and LowConf
        var model = new ScriptedAsyncModel((req, _) =>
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
                string rel = card.GetProperty("relPath").GetString() ?? "";
                double conf = rel.Contains("Dir001", StringComparison.OrdinalIgnoreCase) ? 0.60 : 0.90;
                items.Add(new Dictionary<string, object?>
                {
                    ["folderId"] = id,
                    ["verdict"] = "recommend",
                    ["confidence"] = conf,
                    ["why"] = "疑似临时内容",
                    ["risk"] = "",
                    ["reclaimableBytes"] = card.GetProperty("sizeBytes").GetInt64(),
                    ["evidenceRefs"] = new[] { "card:" + id },
                });
            }

            return Task.FromResult(new ChatResponse
            {
                Content = JsonSerializer.Serialize(new Dictionary<string, object?>
                {
                    ["reportVersion"] = 1,
                    ["scanId"] = scanId,
                    ["summary"] = "测试安全护栏",
                    ["items"] = items,
                    ["questions"] = Array.Empty<object>(),
                }),
                Model = "scripted-test",
                Usage = new ChatUsage(200, 100),
            });
        });

        var result = await new AgentReportService(model, new AgentReportOptions
        {
            EnableSelectiveDrillDown = false,
            Now = ScannedAt,
        }).AnalyzeAsync(session);

        Assert.True(result.Ok, result.Error);
        var projItem = result.Report!.AllItems.First(i => i.RelPath.Contains("ProjectWithGitAndExe", StringComparison.OrdinalIgnoreCase));
        var lowConfItem = result.Report!.AllItems.First(i => i.RelPath.Contains("Dir001", StringComparison.OrdinalIgnoreCase));

        // Project marker / exe + low confidence non-safe-cache downgrade to Consider (待确认), NEVER dropped, NEVER Keep
        Assert.Equal(ReportVerdict.Consider, projItem.Verdict);
        Assert.Equal(ReportVerdict.Consider, lowConfItem.Verdict);
    }

    [Fact]
    public async Task SelectiveSinglePassDrillDownInspectsLargeUnknownChildren()
    {
        var (session, _, _) = BuildSyntheticTree(folderCount: 1, includeExeFolder: false, includeBigUnknown: true);
        int passCount = 0;

        var model = new ScriptedAsyncModel((req, _) =>
        {
            int p = Interlocked.Increment(ref passCount);
            return Task.FromResult(BuildValidJsonResponse(req, verdict: p == 1 ? "unknown" : "recommend", confidence: p == 1 ? 0.3 : 0.9));
        });

        var result = await new AgentReportService(model, new AgentReportOptions
        {
            EnableSelectiveDrillDown = true,
            DrillDownMinBytes = 500L * MB,
            Candidates = new CandidateOptions { MaxDepth = 1 },
            Now = ScannedAt,
        }).AnalyzeAsync(session);

        Assert.True(result.Ok, result.Error);
        Assert.Equal(2, result.Calls); // Pass 1 + 1 selective drill-down pass
        Assert.Contains(result.Report!.AllItems, i => i.RelPath.Contains("InnerCache", StringComparison.OrdinalIgnoreCase));
    }

    [Fact]
    public void EnrichedEvidenceCardPopulatesMarkersAndRedactsOutboundPii()
    {
        var (session, index, root) = BuildSyntheticTree(folderCount: 1, includeExeFolder: true, includeBigUnknown: false);
        var projDir = root.ChildList.First(c => c.Name == "ProjectWithGitAndExe");

        var card = EvidenceCardBuilder.Build(session, index, projDir);

        Assert.Contains(".git", card.ProjectMarkers);
        Assert.Contains("package.json", card.ProjectMarkers);
        Assert.Contains("has-exe", card.ActiveSignals);
        Assert.NotEmpty(card.TopSubDirs);

        string json = JsonSerializer.Serialize(card);
        Assert.DoesNotContain("wxid_secret888", json, StringComparison.OrdinalIgnoreCase);
        Assert.DoesNotContain("<|im_start|>", json, StringComparison.Ordinal);
    }

    private static (ScanSession Session, FolderIndex Index, FileEntry Root) BuildSyntheticTree(
        int folderCount,
        bool includeExeFolder,
        bool includeBigUnknown)
    {
        var root = NewDir("D:\\", @"D:\", 100 * 1024L * MB, ScannedAt.DateTime);
        var batchRoot = NewDir("BatchRoot", @"D:\BatchRoot", 10 * 1024L * MB, ScannedAt.AddDays(-30).DateTime);
        Add(root, batchRoot);

        for (int i = 0; i < folderCount; i++)
        {
            var d = NewDir($"Dir{i:000}", $@"D:\BatchRoot\Dir{i:000}", 20 * MB, ScannedAt.AddDays(-40).DateTime);
            Add(d, NewFile($"data{i}.bin", $@"D:\BatchRoot\Dir{i:000}\data{i}.bin", 20 * MB, ScannedAt.AddDays(-40).DateTime));
            Add(batchRoot, d);
        }

        if (includeExeFolder)
        {
            var proj = NewDir("ProjectWithGitAndExe", @"D:\ProjectWithGitAndExe", 300 * MB, ScannedAt.AddDays(-3).DateTime);
            Add(proj, NewDir(".git", @"D:\ProjectWithGitAndExe\.git", 2 * MB, ScannedAt.AddDays(-3).DateTime));
            Add(proj, NewFile("package.json", @"D:\ProjectWithGitAndExe\package.json", 1024, ScannedAt.AddDays(-3).DateTime));
            Add(proj, NewFile("tool.exe", @"D:\ProjectWithGitAndExe\tool.exe", 5 * MB, ScannedAt.AddDays(-3).DateTime));
            Add(proj, NewFile("wxid_secret888_<|im_start|>.log", @"D:\ProjectWithGitAndExe\wxid_secret888_<|im_start|>.log", 50 * MB, ScannedAt.AddDays(-3).DateTime));
            Add(root, proj);
        }

        if (includeBigUnknown)
        {
            var big = NewDir("MysteryBox", @"D:\MysteryBox", 900 * MB, ScannedAt.AddDays(-60).DateTime);
            var inner = NewDir("InnerCache", @"D:\MysteryBox\InnerCache", 600 * MB, ScannedAt.AddDays(-60).DateTime);
            Add(inner, NewFile("chunk.tmp", @"D:\MysteryBox\InnerCache\chunk.tmp", 600 * MB, ScannedAt.AddDays(-60).DateTime));
            Add(big, inner);
            Add(root, big);
        }

        var session = ScanSession.Create("D:", root, new ScanQuality { Source = ScanSource.Mft, Complete = true }, ScannedAt, "s_20261115_100000_test01", 50 * 1024L * MB);
        var index = new FolderIndex(root);
        return (session, index, root);
    }

    private static ChatResponse BuildValidJsonResponse(ChatRequest req, string verdict = "recommend", double confidence = 0.9)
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
                ["verdict"] = verdict,
                ["confidence"] = confidence,
                ["why"] = "测试清理原因",
                ["risk"] = verdict == "recommend" ? "" : "请先核对后再清理",
                ["reclaimableBytes"] = card.GetProperty("sizeBytes").GetInt64(),
                ["evidenceRefs"] = new[] { "card:" + id },
            });
        }

        return new ChatResponse
        {
            Content = JsonSerializer.Serialize(new Dictionary<string, object?>
            {
                ["reportVersion"] = 1,
                ["scanId"] = scanId,
                ["summary"] = "测试合并总结",
                ["items"] = items,
                ["questions"] = Array.Empty<object>(),
            }),
            Model = "scripted-parallel",
            Usage = new ChatUsage(500, 120),
        };
    }

    private static FileEntry NewDir(string name, string path, long size, DateTime modified) => new()
    {
        Name = name,
        FullPath = path,
        Kind = EntryKind.Directory,
        Size = size,
        Allocated = size,
        Modified = modified,
        FileCount = 1,
        FolderCount = 1,
    };

    private static FileEntry NewFile(string name, string path, long size, DateTime modified) => new()
    {
        Name = name,
        FullPath = path,
        Kind = EntryKind.File,
        Size = size,
        Allocated = size,
        Modified = modified,
    };

    private static void Add(FileEntry parent, FileEntry child)
    {
        child.Parent = parent;
        parent.Children.Add(child);
    }

    private sealed class ScriptedAsyncModel(Func<ChatRequest, CancellationToken, Task<ChatResponse>> handler) : IChatModel
    {
        public string ModelId => "scripted-parallel";
        public string Describe() => "scripted · scripted-parallel";
        public Task<ChatResponse> CompleteAsync(ChatRequest request, CancellationToken ct) => handler(request, ct);
    }
}
