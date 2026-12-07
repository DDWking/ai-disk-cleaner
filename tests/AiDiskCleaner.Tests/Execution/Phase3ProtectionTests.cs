using System.IO;
using System.Security.AccessControl;
using System.Security.Principal;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using AiDiskCleaner.Core.Storage;
using Xunit;

namespace AiDiskCleaner.Tests.Execution;

public sealed class Phase3ProtectionTests : IDisposable
{
    private readonly string _root = Directory.CreateTempSubdirectory("dsh-phase3-protection-").FullName;

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task LateProtectionRefusalIsSkippedProtectedAndPreservesData(bool descendant)
    {
        string target = Directory.CreateDirectory(Path.Combine(_root, "cache")).FullName;
        string file = Path.Combine(target, "retained.tmp");
        File.WriteAllText(file, "retain");
        var store = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        var fence = new LateProtectionFence(descendant);
        var executor = new V4CleanupExecutor(store, fence);
        var order = Order(target);
        var report = await executor.ExecuteOrdersAsync([order], false, null, default);
        Assert.Equal(CleanupDisposition.SkippedProtected, Assert.Single(report.ItemOutcomes).Disposition);
        Assert.Equal("retain", File.ReadAllText(file));
        Assert.Throws<UnauthorizedAccessException>(() => SafeFileOperations.SafeDeleteNoReparse(target, pathFence: fence));
        Assert.Equal("retain", File.ReadAllText(file));
    }

    [Fact]
    public async Task NativeAccessDeniedIsProtectionInExecutorAndSafeDelete()
    {
        var parent = Directory.CreateDirectory(Path.Combine(_root, "private"));
        string path = Path.Combine(parent.FullName, "denied.tmp");
        File.WriteAllText(path, "retain");
        var file = new FileInfo(path);
        var restricted = file.GetAccessControl();
        using var identity = WindowsIdentity.GetCurrent();
        using var restrictedToken = WindowsAclTestToken.Create(identity);
        var denyAttributes = new FileSystemAccessRule(identity.User!, FileSystemRights.ReadAttributes, AccessControlType.Deny);
        restricted.AddAccessRule(denyAttributes);
        var parentRestricted = parent.GetAccessControl();
        var denyListing = new FileSystemAccessRule(identity.User!, FileSystemRights.ListDirectory, AccessControlType.Deny);
        parentRestricted.AddAccessRule(denyListing);
        var store = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        var executor = new V4CleanupExecutor(store, new AllowFence());
        var order = Order(path);
        try
        {
            file.SetAccessControl(restricted);
            parent.SetAccessControl(parentRestricted);
            await WindowsIdentity.RunImpersonatedAsync(restrictedToken, async () =>
            {
                Assert.False(ExecutionNative.TryGetAttributes(path, out _, out int error));
                Assert.Equal(ExecutionNative.ERROR_ACCESS_DENIED, error);
                var report = await executor.ExecuteOrdersAsync([order], false, null, default);
                var outcome = Assert.Single(report.ItemOutcomes);
                Assert.Equal(CleanupDisposition.SkippedProtected, outcome.Disposition);
                Assert.Contains("权限保护", outcome.DetailMessage);
                Assert.Throws<UnauthorizedAccessException>(() => SafeFileOperations.SafeDeleteNoReparse(path));
            });
        }
        finally
        {
            parentRestricted.RemoveAccessRuleSpecific(denyListing);
            parent.SetAccessControl(parentRestricted);
            restricted.RemoveAccessRuleSpecific(denyAttributes);
            file.SetAccessControl(restricted);
        }
        Assert.Equal("retain", File.ReadAllText(path));
    }

    private static SignedCleanupOrder Order(string path) => new("order", "scan", "card", ExecutorAction.DirectDelete,
        [path], [path], ReviewTargetIdentity.CaptureOptions([path]), 6);

    private class AllowFence : IExecutionPathFence
    {
        public virtual PathFenceResult Evaluate(string path, ExecutorAction action) => PathFenceResult.Allow(path);
        public PathFenceResult CheckAncestorsOnly(string path) => PathFenceResult.Allow(path);
        public PathFenceResult CheckProtectedDescendants(string path, ExecutorAction action, CancellationToken ct = default) => PathFenceResult.Allow(path);
        public virtual string? GetProtectedDescendantReason(string path, uint attributes, uint tag) => null;
    }

    private sealed class LateProtectionFence(bool descendant) : AllowFence
    {
        private int _evaluations;
        public override PathFenceResult Evaluate(string path, ExecutorAction action) =>
            !descendant && ++_evaluations > 1 ? PathFenceResult.Block(path, "late protection") : PathFenceResult.Allow(path);
        public override string? GetProtectedDescendantReason(string path, uint attributes, uint tag) =>
            descendant ? "protected descendant" : null;
    }

    public void Dispose()
    {
        SqliteCatalogStore.ClearConnectionPools();
        Directory.Delete(_root, true);
    }
}
