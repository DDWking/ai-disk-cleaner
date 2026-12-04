using System.IO;
using System.Runtime.InteropServices;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using AiDiskCleaner.Core.Storage;
using Xunit;

namespace AiDiskCleaner.Tests.Execution;

public sealed class QuarantineStorageRegressionTests : IDisposable
{
    private readonly string _root = Directory.CreateTempSubdirectory("quarantine-storage-").FullName;
    private readonly SqliteCatalogStore _store;
    private readonly string _vaultRoot;

    public QuarantineStorageRegressionTests()
    {
        _store = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        _store.InitializeSchema();
        _vaultRoot = Path.Combine(_root, "vault");
    }

    [Fact]
    public async Task BareAndScopedVolumeKeysTrackDeduplicatedHardlinksAcrossRestore()
    {
        var first = Path.Combine(_root, "first.bin");
        var second = Path.Combine(_root, "second.bin");
        File.WriteAllBytes(first, new byte[8192]);
        Assert.True(CreateHardLinkW(second, first, IntPtr.Zero));
        string serial;
        using (var file = RetainedPathHandle.Open(first)) serial = file.VolumeSerial;
        var drive = Path.GetPathRoot(first)!;
        var keys = new[] { serial, $"{drive[0]}-{serial}", $"{drive[0]}-{serial}:SCOPE:fixture" };
        foreach (var key in keys) SeedVolume(key, drive, 0);
        var unrelated = $"{drive[0]}-{serial}0";
        SeedVolume(unrelated, drive, 777);
        var otherDrive = drive[0] == 'Z' ? "Y:" : "Z:";
        var otherKey = $"{otherDrive[0]}-{serial}";
        SeedVolume(otherKey, otherDrive, 0);
        var vault = new QuarantineVaultService(_store, _vaultRoot);
        var a = await Move(vault, first, "hardlink_a");
        var b = await Move(vault, second, "hardlink_b");
        Assert.NotNull(a.TargetIdentity);
        Assert.Equal(a.TargetIdentity, b.TargetIdentity);
        Assert.True(a.AllocatedBytes > 0);
        Assert.Equal(a.AllocatedBytes, await vault.GetPendingQuarantineBytesAsync(drive, default));
        foreach (var key in keys) Assert.Equal(a.AllocatedBytes, ReadPending(key));
        Assert.Equal(777, ReadPending(unrelated));
        Assert.Equal(0, ReadPending(otherKey));

        Assert.True(await vault.RestoreFromQuarantineAsync(a.TransactionId, a.ItemHash, default));
        Assert.Equal(b.AllocatedBytes, await vault.GetPendingQuarantineBytesAsync(drive, default));
        foreach (var key in keys) Assert.Equal(b.AllocatedBytes, ReadPending(key));
        Assert.True(await vault.RestoreFromQuarantineAsync(b.TransactionId, b.ItemHash, default));
        Assert.Equal(0, await vault.GetPendingQuarantineBytesAsync(drive, default));
        foreach (var key in keys) Assert.Equal(0, ReadPending(key));
    }

    [Fact]
    public async Task ReplacedPayloadCannotBeRestoredAsTheApprovedObject()
    {
        var original = Path.Combine(_root, "original.dat");
        File.WriteAllText(original, "original");
        var vault = new QuarantineVaultService(_store, _vaultRoot);
        var entry = await Move(vault, original, "replace_payload");
        var saved = entry.QuarantinePath + ".saved";
        File.Move(entry.QuarantinePath, saved);
        File.WriteAllText(entry.QuarantinePath, "replacement");
        Assert.False(await vault.RestoreFromQuarantineAsync(entry.TransactionId, entry.ItemHash, default));
        Assert.False(File.Exists(original));
        Assert.Equal("original", File.ReadAllText(saved));
        Assert.Equal("replacement", File.ReadAllText(entry.QuarantinePath));
    }

    [Fact]
    public async Task RestoreRejectsAncestorJunctionInsertedAfterFenceCheck()
    {
        var parent = Directory.CreateDirectory(Path.Combine(_root, "original-parent")).FullName;
        var outside = Directory.CreateDirectory(Path.Combine(_root, "outside")).FullName;
        var original = Path.Combine(parent, "original.dat");
        File.WriteAllText(original, "restore-me");
        var vault = new QuarantineVaultService(_store, _vaultRoot);
        var entry = await Move(vault, original, "restore_race");
        var fence = new RestoreRaceFence(() =>
        {
            Directory.Move(parent, parent + ".saved");
            QuarantineVaultTests.CreateJunction(parent, outside);
        });
        var restoring = new QuarantineVaultService(_store, _vaultRoot, pathFence: fence);
        Assert.False(await restoring.RestoreFromQuarantineAsync(entry.TransactionId, entry.ItemHash, default));
        Assert.False(File.Exists(Path.Combine(outside, "original.dat")));
        Assert.Equal("restore-me", File.ReadAllText(entry.QuarantinePath));
    }

    [Fact]
    public async Task PostRenameLedgerFailureKeepsCompletedOutcomeAndRecoverableIntent()
    {
        var original = Path.Combine(_root, "post-rename.dat");
        File.WriteAllText(original, "recover-me");
        var options = ReviewTargetIdentity.CaptureOptions([original]);
        var signature = ReviewSignatureCodec.Compute("storage", ExecutorAction.QuarantineVault, [original], null, options);
        var order = new SignedCleanupOrder("storage", "storage", "card", ExecutorAction.QuarantineVault,
            [original], [original], null, options, signature, 1);
        var vault = new QuarantineVaultService(_store, _vaultRoot);
        var executor = new V4CleanupExecutor(_store, vault);
        ExecuteSql("CREATE TRIGGER fail_commit BEFORE UPDATE OF state ON quarantine_ledger WHEN NEW.state = 'Quarantined' BEGIN SELECT RAISE(FAIL, 'post-rename DB fault'); END;");
        var report = await executor.ExecuteOrdersAsync([order], false, null, default);
        var outcome = Assert.Single(report.ItemOutcomes);
        Assert.Equal(CleanupDisposition.Quarantined, outcome.Disposition);
        Assert.Contains("post-rename DB fault", outcome.AuditError);
        Assert.False(File.Exists(original));
        Assert.True(report.MovedToQuarantineBytes > 0);
        ExecuteSql("DROP TRIGGER fail_commit;");
        var recovered = Assert.Single(await vault.ListActiveEntriesAsync(null, default));
        Assert.Equal("recover-me", File.ReadAllText(recovered.QuarantinePath));
        Assert.True(await vault.RestoreFromQuarantineAsync(recovered.TransactionId, recovered.ItemHash, default));
    }

    [Fact]
    public void ExistingLedgerSchemaGainsNullableIdentityWithoutLosingRows()
    {
        ExecuteSql("ALTER TABLE quarantine_ledger DROP COLUMN target_identity;");
        ExecuteSql("INSERT INTO quarantine_ledger VALUES ('legacy', 'item', '12345678', 'C:\\old', 'C:\\vault', 7, 'QuarantineVault', 'legacy', '2026-01-01T00:00:00Z', '2026-01-08T00:00:00Z', 'Quarantined');");
        _store.InitializeSchema();
        _store.InitializeSchema();
        using var connection = _store.OpenConnection();
        using var command = connection.CreateCommand();
        command.CommandText = "SELECT allocated_bytes, target_identity FROM quarantine_ledger WHERE txn_id = 'legacy';";
        using var reader = command.ExecuteReader();
        Assert.True(reader.Read());
        Assert.Equal(7, reader.GetInt64(0));
        Assert.True(reader.IsDBNull(1));
    }

    private static Task<QuarantineEntryRecord> Move(QuarantineVaultService vault, string path, string transaction) =>
        vault.MoveToQuarantineAsync(path, transaction, ExecutorAction.QuarantineVault,
            ReviewSignatureCodec.Compute("storage", ExecutorAction.QuarantineVault, [path]), default);

    private void SeedVolume(string key, string drive, long pending)
    {
        using var connection = _store.OpenConnection();
        using var command = connection.CreateCommand();
        command.CommandText = """
            INSERT INTO volumes (vol_serial, drive_letter, fs_type, total_capacity_bytes, total_used_bytes,
                free_bytes, deduped_mft_allocated_bytes, system_reserved_bytes, quarantine_pending_bytes, scanned_at_utc)
            VALUES ($key, $drive, 'NTFS', 100, 20, 80, 20, 0, $pending, '2026-01-01T00:00:00Z');
            """;
        command.Parameters.AddWithValue("$key", key);
        command.Parameters.AddWithValue("$drive", drive);
        command.Parameters.AddWithValue("$pending", pending);
        command.ExecuteNonQuery();
    }

    private long ReadPending(string key)
    {
        using var connection = _store.OpenConnection();
        using var command = connection.CreateCommand();
        command.CommandText = "SELECT quarantine_pending_bytes FROM volumes WHERE vol_serial = $key;";
        command.Parameters.AddWithValue("$key", key);
        return Convert.ToInt64(command.ExecuteScalar());
    }

    private void ExecuteSql(string sql)
    {
        using var connection = _store.OpenConnection();
        using var command = connection.CreateCommand();
        command.CommandText = sql;
        command.ExecuteNonQuery();
    }

    private sealed class RestoreRaceFence(Action afterCheck) : IExecutionPathFence
    {
        private readonly ExecutionPathFence _inner = new();
        public PathFenceResult Evaluate(string rawPath, ExecutorAction action) => _inner.Evaluate(rawPath, action);
        public PathFenceResult CheckAncestorsOnly(string rawPath)
        {
            var result = _inner.CheckAncestorsOnly(rawPath);
            afterCheck();
            return result;
        }
        public PathFenceResult CheckProtectedDescendants(string path, ExecutorAction action, CancellationToken ct = default) =>
            _inner.CheckProtectedDescendants(path, action, ct);
        public string? GetProtectedDescendantReason(string path, uint attrs, uint tag) => _inner.GetProtectedDescendantReason(path, attrs, tag);
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CreateHardLinkW(string link, string existing, IntPtr securityAttributes);

    public void Dispose()
    {
        SqliteCatalogStore.ClearConnectionPools();
        SafeFileOperations.SafeDeleteNoReparse(_root);
    }
}
