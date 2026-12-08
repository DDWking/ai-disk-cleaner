using System.IO;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using AiDiskCleaner.Core.Graph;
using AiDiskCleaner.Core.Storage;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using UninstallTools.Junk.Containers;
using Xunit;

namespace AiDiskCleaner.Tests.Services;

public sealed class BcuLeftoverSafetyTests : IDisposable
{
    private readonly string _root = Directory.CreateTempSubdirectory("dsh-bcu-safety-").FullName;

    [Theory]
    [InlineData("anchor")]
    [InlineData("keep")]
    [InlineData("replaced")]
    [InlineData("missing-identity")]
    [InlineData("canceled")]
    [InlineData("collector-failure")]
    [InlineData("rule")]
    [InlineData("success")]
    public void FileSystemLeftoversAlwaysUseReviewedIdentityAndProtectedRecycle(string scenario)
    {
        string target = Directory.CreateDirectory(Path.Combine(_root, "leftover")).FullName;
        string file = Path.Combine(target, "safe.tmp");
        File.WriteAllText(file, "intact");
        var raw = new NoDirectDeleteJunk(new DirectoryInfo(target));
        var item = BcuUninstallService.WrapJunk(raw);
        Assert.False(item.Selected);
        Assert.Equal(ReviewTargetIdentity.NormalizeCanonicalPath(target), item.ReviewedCanonicalPath);
        Assert.True(ReviewTargetIdentity.VerifyTarget(item.ReviewedIdentityOptionsJson!, target));
        if (scenario == "missing-identity") item = new JunkItem { Result = raw, Path = target };
        item.Selected = true;
        var catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        catalog.InitializeSchema();
        if (scenario == "keep")
        {
            using var connection = catalog.OpenConnection();
            using var command = connection.CreateCommand();
            command.CommandText = "INSERT INTO user_decisions(path_hash, canonical_path, decision, note, fingerprint, updated_at_utc) VALUES('keep', $path, 'Keep', '', '', $time)";
            command.Parameters.AddWithValue("$path", target);
            command.Parameters.AddWithValue("$time", DateTimeOffset.UtcNow.ToString("O"));
            command.ExecuteNonQuery();
        }
        if (scenario == "replaced")
        {
            Directory.Move(target, target + "-original");
            Directory.CreateDirectory(target);
            File.WriteAllText(file, "replacement");
        }
        if (scenario == "rule") File.WriteAllText(Path.Combine(target, "model.gguf"), "protected");
        var recycle = new MovingRecycle(Path.Combine(_root, "recycled"));
        int refreshes = 0;
        var executor = new V4CleanupExecutor(catalog, lockDetector: new NoLocks(), recycleBinService: recycle,
            refreshAnchorsAsync: _ =>
            {
                refreshes++;
                if (scenario == "collector-failure") throw new InvalidOperationException("incomplete anchors");
                return Task.FromResult<IReadOnlyList<LiveAnchorRecord>>(scenario == "anchor"
                    ? [new("late", AnchorKind.WindowsServiceOrTask, "late app", null, null, target, file)] : []);
            });
        using var cts = new CancellationTokenSource();
        if (scenario == "canceled") cts.Cancel();

        var result = BcuUninstallService.DeleteLeftoversDetailed([item], cts.Token, executor, RulePackEvaluator.Default);

        Assert.Equal(0, raw.DirectDeletes);
        Assert.Equal(scenario is "canceled" or "missing-identity" ? 0 : 1, refreshes);
        if (scenario == "success")
        {
            Assert.Equal(1, result.Ok);
            Assert.Equal(0, result.Fail);
            Assert.Same(item, Assert.Single(result.Succeeded));
            Assert.Equal(1, recycle.Calls);
            Assert.False(Directory.Exists(target));
            Assert.Equal("intact", File.ReadAllText(Path.Combine(_root, "recycled", "safe.tmp")));
        }
        else
        {
            Assert.Equal(0, result.Ok);
            Assert.Equal(1, result.Fail);
            Assert.Empty(result.Succeeded);
            Assert.Equal(0, recycle.Calls);
            Assert.Equal(scenario == "replaced" ? "replacement" : "intact", File.ReadAllText(file));
        }
    }

    [Fact]
    public void MissingOnDiskIdentityCannotBecomeSafeOrSelected()
    {
        var item = BcuUninstallService.WrapJunk(new NoDirectDeleteJunk(new FileInfo(Path.Combine(_root, "missing.tmp"))));
        Assert.Null(item.ReviewedCanonicalPath);
        Assert.Null(item.ReviewedIdentityOptionsJson);
        Assert.False(item.Selected);
        Assert.False(item.Safe);
    }

    [Fact]
    public void MissingFileSystemPathCannotAcquireReviewedIdentity()
    {
        var item = BcuUninstallService.WrapJunk(new NoDirectDeleteJunk(null!));
        Assert.Null(item.ReviewedCanonicalPath);
        Assert.Null(item.ReviewedIdentityOptionsJson);
        Assert.False(item.Safe);
        Assert.False(item.Selected);
    }

    [Fact]
    public void ReplacedFileIdentityBlocksDeletion()
    {
        string file = Path.Combine(_root, "leftover.tmp");
        File.WriteAllText(file, "original");
        var raw = new NoDirectDeleteJunk(new FileInfo(file));
        var item = BcuUninstallService.WrapJunk(raw);
        item.Selected = true;
        File.Move(file, file + ".original");
        File.WriteAllText(file, "replacement");
        var recycle = new MovingRecycle(Path.Combine(_root, "recycled"));
        var executor = new V4CleanupExecutor(new SqliteCatalogStore(Path.Combine(_root, "catalog.db")),
            lockDetector: new NoLocks(), recycleBinService: recycle,
            refreshAnchorsAsync: _ => Task.FromResult<IReadOnlyList<LiveAnchorRecord>>([]));

        var report = BcuUninstallService.DeleteLeftoversDetailed([item], filesystemExecutor: executor);

        Assert.Equal(0, report.Ok);
        Assert.Equal(1, report.Fail);
        Assert.Empty(report.Succeeded);
        Assert.Equal(0, raw.DirectDeletes);
        Assert.Equal(0, recycle.Calls);
        Assert.Equal("replacement", File.ReadAllText(file));
    }

    [Fact]
    public void DynamicOllamaModelsRuleProtectsExtensionlessBlobWhenRulesAreOmitted()
    {
        string? original = Environment.GetEnvironmentVariable("OLLAMA_MODELS");
        string models = Directory.CreateDirectory(Path.Combine(_root, "ollama-models")).FullName;
        string blobDir = Directory.CreateDirectory(Path.Combine(models, "blobs")).FullName;
        string blob = Path.Combine(blobDir, "sha256-testblob");
        File.WriteAllText(blob, "model");
        var raw = new NoDirectDeleteJunk(new FileInfo(blob));
        var item = BcuUninstallService.WrapJunk(raw);
        item.Selected = true;
        var recycle = new MovingRecycle(Path.Combine(_root, "recycled"));
        var executor = new V4CleanupExecutor(new SqliteCatalogStore(Path.Combine(_root, "catalog.db")),
            lockDetector: new NoLocks(), recycleBinService: recycle,
            refreshAnchorsAsync: _ => Task.FromResult<IReadOnlyList<LiveAnchorRecord>>([]));
        try
        {
            Environment.SetEnvironmentVariable("OLLAMA_MODELS", models);
            var report = BcuUninstallService.DeleteLeftoversDetailed([item], filesystemExecutor: executor, rules: null);
            Assert.Equal(0, report.Ok);
            Assert.Equal(1, report.Fail);
            Assert.Empty(report.Succeeded);
            Assert.Equal(0, recycle.Calls);
            Assert.Equal("model", File.ReadAllText(blob));
            Assert.Equal(0, raw.DirectDeletes);

            // Prove protection came from dynamic rules, not another execution failure.
            var staticReport = BcuUninstallService.DeleteLeftoversDetailed([item], filesystemExecutor: executor, rules: RulePackEvaluator.Default);
            Assert.Equal(1, staticReport.Ok);
            Assert.Equal(0, staticReport.Fail);
            Assert.Equal(1, recycle.Calls);
            Assert.False(File.Exists(blob));
            Assert.Equal("model", File.ReadAllText(Path.Combine(_root, "recycled")));
        }
        finally
        {
            Environment.SetEnvironmentVariable("OLLAMA_MODELS", original);
        }
    }

    private sealed class NoDirectDeleteJunk(FileSystemInfo path) : FileSystemJunk(path, null!, null!)
    {
        public int DirectDeletes { get; private set; }
        public override void Delete() { DirectDeletes++; throw new InvalidOperationException("BCU deletion must not be called"); }
    }

    private sealed class MovingRecycle(string destination) : IRecycleBinService
    {
        public int Calls { get; private set; }
        public void SendToRecycleBin(string path, Action<string>? preDeleteVerify = null)
        {
            preDeleteVerify!(path);
            if (Directory.Exists(path)) Directory.Move(path, destination);
            else File.Move(path, destination);
            Calls++;
        }
    }

    private sealed class NoLocks : ILockDetector
    {
        public LockCheckResult CheckLocks(string canonicalPath, CancellationToken ct = default) => LockCheckResult.Unlocked;
    }

    public void Dispose()
    {
        SqliteCatalogStore.ClearConnectionPools();
        Directory.Delete(_root, true);
    }
}
