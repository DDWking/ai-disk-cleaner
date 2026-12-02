using System.IO;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using AiDiskCleaner.Core.Storage;
using Xunit;

namespace AiDiskCleaner.Tests.Execution;

public sealed class PersistentKeepExecutionTests : IDisposable
{
    private readonly string _root = Directory.CreateTempSubdirectory("AiDiskCleaner_Keep_").FullName;
    private readonly SqliteCatalogStore _store;
    private readonly QuarantineVaultService _vault;

    public PersistentKeepExecutionTests()
    {
        _store = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        _store.InitializeSchema();
        _vault = new QuarantineVaultService(_store, vaultRootOverride: Path.Combine(_root, "Vault"));
    }

    public void Dispose()
    {
        SqliteCatalogStore.ClearConnectionPools();
        SafeFileOperations.SafeDeleteNoReparse(_root);
    }

    [Theory]
    [InlineData(ExecutorAction.DirectDelete, "cache", "cache/item.tmp")]
    [InlineData(ExecutorAction.QuarantineVault, "cache/item.tmp", "cache")]
    [InlineData(ExecutorAction.DirectDelete, "cache/item.tmp", "cache/item.tmp")]
    public async Task PersistedKeepOverridesEarlierApprovalAcrossExecutors(ExecutorAction action, string kept, string selected)
    {
        var item = CreateItem();
        var executor = new V4CleanupExecutor(_store, _vault);
        var approved = Order(action, Path.GetFullPath(selected, _root));
        var otherStore = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        var other = new V4CleanupExecutor(otherStore, _vault);
        var keep = Order(ExecutorAction.SkipAndRememberKeep, Path.GetFullPath(kept, _root));
        var saved = await other.ExecuteOrdersAsync([keep], false, null, CancellationToken.None);
        Assert.Equal(CleanupDisposition.Executed, Assert.Single(saved.ItemOutcomes).Disposition);

        var result = await executor.ExecuteOrdersAsync([approved], false, null, CancellationToken.None);

        var skipped = Assert.Single(result.ItemOutcomes);
        Assert.Equal(CleanupDisposition.SkippedProtected, skipped.Disposition);
        Assert.Contains("Keep", skipped.DetailMessage);
        Assert.Equal("preserve", File.ReadAllText(item));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task LaterKeepInBatchProtectsEarlierDeleteInExecutionAndPreview(bool dryRun)
    {
        var item = CreateItem();
        var delete = Order(ExecutorAction.DirectDelete, Path.GetDirectoryName(item)!);
        var keep = Order(ExecutorAction.SkipAndRememberKeep, item);
        var executor = new V4CleanupExecutor(_store, _vault);

        var result = await executor.ExecuteOrdersAsync([delete, keep], dryRun, null, CancellationToken.None);

        Assert.Contains(result.ItemOutcomes, o => o.Action == delete.Action && o.Disposition == CleanupDisposition.SkippedProtected && o.DetailMessage.Contains("Keep", StringComparison.OrdinalIgnoreCase));
        Assert.Contains(result.ItemOutcomes, o => o.Action == keep.Action && o.Disposition == (dryRun ? CleanupDisposition.DryRunVerified : CleanupDisposition.Executed));
        Assert.Equal("preserve", File.ReadAllText(item));
        using var conn = _store.OpenConnection();
        using var cmd = conn.CreateCommand();
        cmd.CommandText = "SELECT COUNT(*) FROM user_decisions WHERE decision = 'Keep';";
        Assert.Equal(dryRun ? 0L : 1L, (long)cmd.ExecuteScalar()!);
    }

    private string CreateItem()
    {
        var dir = Directory.CreateDirectory(Path.Combine(_root, "cache"));
        var item = Path.Combine(dir.FullName, "item.tmp");
        File.WriteAllText(item, "preserve");
        return item;
    }

    private static SignedCleanupOrder Order(ExecutorAction action, string path)
    {
        var options = action == ExecutorAction.SkipAndRememberKeep ? "{}" : ReviewTargetIdentity.CaptureOptions([path]);
        return new(action.ToString(), "keep_scan", "card", action, [path], [path], null, options,
            ReviewSignatureCodec.Compute("keep_scan", action, [path], actionOptionsJson: options), 1);
    }
}
