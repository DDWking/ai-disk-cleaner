using System.IO;
using System.Security.Cryptography;
using System.Text;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using Xunit;

namespace AiDiskCleaner.Tests.Execution;

public sealed partial class CleanupExecutorSecurityTests
{
    [Fact]
    public async Task PublicSha256RecomputationCannotForgeCurrentApproval()
    {
        var path = Path.Combine(_tempRoot, "sealed.dat");
        File.WriteAllText(path, "retain");
        var options = ReviewTargetIdentity.CaptureOptions([path]);
        var approved = new[] { path };
        var seal = ReviewSignatureCodec.Compute("seal_scan", ExecutorAction.QuarantineVault, approved, null, options);
        Assert.True(ReviewSignatureCodec.Verify(seal, "seal_scan", ExecutorAction.QuarantineVault, approved, null, options));
        var publicPayload = "AiDiskCleaner.ReviewLock.v4\nscan:seal_scan\naction:DirectDelete\ncmd:\nopts:" + options +
                            "\npaths:1\n" + ReviewSignatureCodec.NormalizeCanonicalPath(path).ToUpperInvariant() + "\n";
        var forged = "v4sig_" + Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(publicPayload))).ToLowerInvariant();
        var order = new SignedCleanupOrder("forged", "seal_scan", "card", ExecutorAction.DirectDelete,
            approved, approved, null, options, forged, 1);
        var report = await new V4CleanupExecutor(_store, _vault).ExecuteOrdersAsync([order], false, null, default);
        Assert.Equal(CleanupDisposition.RejectedInvalidSignature, Assert.Single(report.ItemOutcomes).Disposition);
        Assert.Equal("retain", File.ReadAllText(path));
    }

    [Theory]
    [InlineData("action")]
    [InlineData("scan")]
    [InlineData("paths")]
    [InlineData("identity")]
    [InlineData("options")]
    [InlineData("command")]
    public async Task RegisteredApprovalRejectsReissuedSignatureForChangedOrder(string field)
    {
        var path = Path.Combine(_tempRoot, "registered.dat");
        File.WriteAllText(path, "retain");
        var original = QuarantineOrder(path, path, ReviewTargetIdentity.CaptureOptions([path]));
        var executor = new V4CleanupExecutor(_store, _vault, requireRegisteredApproval: true);
        executor.RegisterApprovedOrder(original);
        var changed = field switch
        {
            "action" => original with { Action = ExecutorAction.DirectDelete },
            "scan" => original with { ScanId = "other_scan" },
            "paths" => original with { ApprovedCanonicalPaths = [path, Path.Combine(_tempRoot, "extra.dat")] },
            "identity" => original with { ActionOptionsJson = "{\"reviewedTargets\":{}}" },
            "options" => original with { ActionOptionsJson = original.ActionOptionsJson[..^1] + ",\"changed\":true}" },
            _ => original with { CanonicalCommand = "uv cache prune" },
        };
        Assert.False(ReviewSignatureCodec.Verify(original.ReviewSignature, changed.ScanId, changed.Action,
            changed.ApprovedCanonicalPaths, changed.CanonicalCommand, changed.ActionOptionsJson));
        changed = changed with { ReviewSignature = ReviewSignatureCodec.Compute(changed.ScanId, changed.Action,
            changed.ApprovedCanonicalPaths, changed.CanonicalCommand, changed.ActionOptionsJson) };
        var report = await executor.ExecuteOrdersAsync([changed], false, null, default);
        Assert.Equal(CleanupDisposition.RejectedInvalidSignature, Assert.Single(report.ItemOutcomes).Disposition);
        Assert.Throws<InvalidOperationException>(() => executor.RegisterApprovedOrder(changed));
        Assert.True(File.Exists(path));
        var valid = await executor.ExecuteOrdersAsync([original], true, null, default);
        Assert.Equal(CleanupDisposition.DryRunVerified, Assert.Single(valid.ItemOutcomes).Disposition);
    }

    [Fact]
    public async Task RegisteredApprovalAllowsSubsetAndRejectsUnregisteredOrder()
    {
        var paths = new[] { Path.Combine(_tempRoot, "a.dat"), Path.Combine(_tempRoot, "b.dat") };
        foreach (var path in paths) File.WriteAllText(path, "retain");
        var options = ReviewTargetIdentity.CaptureOptions(paths);
        var order = new SignedCleanupOrder("registered", "scan", "card", ExecutorAction.DirectDelete, paths, paths,
            null, options, ReviewSignatureCodec.Compute("scan", ExecutorAction.DirectDelete, paths, null, options), 2);
        var executor = new V4CleanupExecutor(_store, _vault, requireRegisteredApproval: true);
        var rejected = await executor.ExecuteOrdersAsync([order], true, null, default);
        Assert.All(rejected.ItemOutcomes, item => Assert.Equal(CleanupDisposition.RejectedInvalidSignature, item.Disposition));
        executor.RegisterApprovedOrder(order);
        var report = await executor.ExecuteOrdersAsync([order with { SelectedSubsetPaths = [paths[0]] }], true, null, default);
        Assert.Equal(CleanupDisposition.DryRunVerified, Assert.Single(report.ItemOutcomes).Disposition);
    }

    [Theory]
    [InlineData(false, ExecutorAction.DirectDelete)]
    [InlineData(true, ExecutorAction.DirectDelete)]
    [InlineData(false, ExecutorAction.QuarantineVault)]
    [InlineData(true, ExecutorAction.QuarantineVault)]
    public async Task ReplacementAfterPreflightCannotBeMutated(bool directory, ExecutorAction action)
    {
        var path = Path.Combine(_tempRoot, "reviewed-target");
        var saved = path + ".original";
        if (directory) Directory.CreateDirectory(path); else File.WriteAllText(path, "original");
        var options = ReviewTargetIdentity.CaptureOptions([path]);
        var order = new SignedCleanupOrder("race", "scan_race", "card", action, [path], [path], null, options,
            ReviewSignatureCodec.Compute("scan_race", action, [path], null, options), 1);
        var detector = new CallbackLockDetector(() =>
        {
            if (directory) { Directory.Move(path, saved); Directory.CreateDirectory(path); }
            else { File.Move(path, saved); File.WriteAllText(path, "replacement"); }
        });
        var report = await new V4CleanupExecutor(_store, _vault, lockDetector: detector)
            .ExecuteOrdersAsync([order], false, null, default);
        Assert.Equal(CleanupDisposition.SkippedProtected, Assert.Single(report.ItemOutcomes).Disposition);
        Assert.True(Path.Exists(path));
        Assert.True(Path.Exists(saved));
    }

    [Fact]
    public async Task PostDeleteAuditFailurePreservesAllCompletedOutcomes()
    {
        var paths = new[] { Path.Combine(_tempRoot, "audit1.dat"), Path.Combine(_tempRoot, "audit2.dat") };
        foreach (var path in paths) File.WriteAllText(path, "cache");
        var options = ReviewTargetIdentity.CaptureOptions(paths);
        var order = new SignedCleanupOrder("audit", "scan_audit", "card", ExecutorAction.DirectDelete, paths, paths,
            null, options, ReviewSignatureCodec.Compute("scan_audit", ExecutorAction.DirectDelete, paths, null, options), 2);
        var executor = new V4CleanupExecutor(_store, _vault, lockDetector: new CallbackLockDetector(() => { }));
        using (var connection = _store.OpenConnection())
        using (var command = connection.CreateCommand())
        {
            command.CommandText = "CREATE TRIGGER fail_outcome BEFORE INSERT ON audit_log WHEN NEW.disposition = 'Executed' BEGIN SELECT RAISE(FAIL, 'injected audit storage failure'); END;";
            command.ExecuteNonQuery();
        }
        var report = await executor.ExecuteOrdersAsync([order], false, null, default);
        Assert.Equal(2, report.ItemOutcomes.Count);
        Assert.All(report.ItemOutcomes, outcome =>
        {
            Assert.Equal(CleanupDisposition.Executed, outcome.Disposition);
            Assert.Contains("injected audit storage failure", outcome.AuditError);
            Assert.False(File.Exists(outcome.CanonicalPath));
        });
        Assert.Equal(2, CountAuditRows("MutationIntent"));
    }

    [Fact]
    public async Task IntentStorageFailurePreventsDeletion()
    {
        var path = Path.Combine(_tempRoot, "no-intent.dat");
        File.WriteAllText(path, "retain");
        var options = ReviewTargetIdentity.CaptureOptions([path]);
        var order = new SignedCleanupOrder("intent", "scan", "card", ExecutorAction.DirectDelete, [path], [path],
            null, options, ReviewSignatureCodec.Compute("scan", ExecutorAction.DirectDelete, [path], null, options), 1);
        var executor = new V4CleanupExecutor(_store, _vault, lockDetector: new CallbackLockDetector(() => { }));
        using (var connection = _store.OpenConnection())
        using (var command = connection.CreateCommand())
        {
            command.CommandText = "CREATE TRIGGER fail_intent BEFORE INSERT ON audit_log BEGIN SELECT RAISE(FAIL, 'intent unavailable'); END;";
            command.ExecuteNonQuery();
        }
        var report = await executor.ExecuteOrdersAsync([order], false, null, default);
        var outcome = Assert.Single(report.ItemOutcomes);
        Assert.Equal(CleanupDisposition.FailedIoError, outcome.Disposition);
        Assert.NotNull(outcome.AuditError);
        Assert.Equal("retain", File.ReadAllText(path));
    }

    [Fact]
    public async Task LaterCatalogFailureDoesNotRelabelAnAlreadyCompletedTarget()
    {
        var paths = new[] { Path.Combine(_tempRoot, "first-keep"), Path.Combine(_tempRoot, "second-keep") };
        paths[0] = paths[0].Replace(Path.DirectorySeparatorChar, '/');
        var order = new SignedCleanupOrder("keep-fault", "keep-fault", "card", ExecutorAction.SkipAndRememberKeep,
            paths, paths, null, "{}", ReviewSignatureCodec.Compute("keep-fault", ExecutorAction.SkipAndRememberKeep, paths), 0);
        var executor = new V4CleanupExecutor(_store, _vault);
        using (var connection = _store.OpenConnection())
        using (var command = connection.CreateCommand())
        {
            command.CommandText = "CREATE TRIGGER fail_second_keep BEFORE INSERT ON user_decisions WHEN NEW.canonical_path LIKE '%second-keep' BEGIN SELECT RAISE(FAIL, 'later DB fault'); END;";
            command.ExecuteNonQuery();
        }
        var report = await executor.ExecuteOrdersAsync([order], false, null, default);
        Assert.Equal(2, report.ItemOutcomes.Count);
        Assert.Equal(CleanupDisposition.Executed, report.ItemOutcomes[0].Disposition);
        Assert.Equal(CleanupDisposition.FailedIoError, report.ItemOutcomes[1].Disposition);
        Assert.Equal(paths[1], report.ItemOutcomes[1].CanonicalPath);
        Assert.Equal(1, CountUserKeepDecisions());
    }

    private sealed class CallbackLockDetector(Action callback) : ILockDetector
    {
        public LockCheckResult CheckLocks(string canonicalPath, CancellationToken ct = default)
        {
            callback();
            return LockCheckResult.Unlocked;
        }
    }
}
