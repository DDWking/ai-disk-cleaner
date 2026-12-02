using System.IO;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using Xunit;

namespace AiDiskCleaner.Tests.Execution;

public sealed partial class CleanupExecutorSecurityTests
{
    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task SameNameReplacement_RequiresFreshApproval(bool isDirectory)
    {
        var target = Path.Combine(_tempRoot, "reviewed");
        var old = Path.Combine(_tempRoot, "original");
        if (isDirectory) Directory.CreateDirectory(target);
        else File.WriteAllText(target, "old");

        var order = QuarantineOrder(target, target, ReviewTargetIdentity.CaptureOptions(new[] { target }));
        if (isDirectory)
        {
            Directory.Move(target, old);
            Directory.CreateDirectory(target);
        }
        else
        {
            File.Move(target, old);
            File.WriteAllText(target, "new");
        }

        var executor = new V4CleanupExecutor(_store, _vault);
        foreach (var dryRun in new[] { true, false })
        {
            var report = await executor.ExecuteOrdersAsync(new[] { order }, dryRun, null, CancellationToken.None);
            Assert.Equal(CleanupDisposition.SkippedProtected, Assert.Single(report.ItemOutcomes).Disposition);
        }
        Assert.Empty(await _vault.ListActiveEntriesAsync(null, CancellationToken.None));
        Assert.True(Path.Exists(target));
        Assert.True(Path.Exists(old));

        var fresh = QuarantineOrder(target, target, ReviewTargetIdentity.CaptureOptions(new[] { target }));
        var accepted = await executor.ExecuteOrdersAsync(new[] { fresh }, false, null, CancellationToken.None);
        Assert.Equal(CleanupDisposition.Quarantined, Assert.Single(accepted.ItemOutcomes).Disposition);
        Assert.False(Path.Exists(target));
        Assert.True(Path.Exists(old));
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task LegacyApprovalAndUnreviewedDescendant_RejectCleanup(bool legacyApproval)
    {
        var parent = Directory.CreateDirectory(Path.Combine(_tempRoot, "cache")).FullName;
        var target = Path.Combine(parent, "data.bin");
        File.WriteAllText(target, "retained");
        var approved = legacyApproval ? target : parent;
        var options = legacyApproval ? "{}" : ReviewTargetIdentity.CaptureOptions(new[] { approved });
        var order = QuarantineOrder(approved, target, options);

        var executor = new V4CleanupExecutor(_store, _vault);
        var report = await executor.ExecuteOrdersAsync(new[] { order }, false, null, CancellationToken.None);
        Assert.Equal(CleanupDisposition.SkippedProtected, Assert.Single(report.ItemOutcomes).Disposition);
        Assert.Equal("retained", File.ReadAllText(target));
        Assert.Empty(await _vault.ListActiveEntriesAsync(null, CancellationToken.None));
    }

    private static SignedCleanupOrder QuarantineOrder(string approved, string selected, string options)
    {
        var paths = new[] { approved };
        var signature = ReviewSignatureCodec.Compute("scan_identity", ExecutorAction.QuarantineVault, paths, null, options);
        return new SignedCleanupOrder("order", "scan_identity", "card", ExecutorAction.QuarantineVault,
            paths, new[] { selected }, null, options, signature, 0);
    }
}
