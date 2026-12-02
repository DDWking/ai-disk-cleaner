using System.Diagnostics;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using AiDiskCleaner.Core.Storage;
using Xunit;

namespace AiDiskCleaner.Tests.Execution;

public sealed class QuarantineVaultTests : IDisposable
{
    private readonly string _tempRoot;
    private readonly string _vaultRoot;
    private readonly string _dbPath;
    private readonly SqliteCatalogStore _store;

    public QuarantineVaultTests()
    {
        _tempRoot = Path.Combine(Path.GetTempPath(), "AiDiskCleaner_T4Vault_" + Guid.NewGuid().ToString("N"));
        _vaultRoot = Path.Combine(_tempRoot, "Vault");
        _dbPath = Path.Combine(_tempRoot, "catalog.db");
        Directory.CreateDirectory(_tempRoot);
        Directory.CreateDirectory(_vaultRoot);

        _store = new SqliteCatalogStore(_dbPath);
        _store.InitializeSchema();
    }

    public void Dispose()
    {
        SqliteCatalogStore.ClearConnectionPools();
        if (Directory.Exists(_tempRoot))
        {
            SafeFileOperations.SafeDeleteNoReparse(_tempRoot);
        }
    }

    [Fact]
    public async Task QuarantineVault_FullLifecycle_AtomicMove_ManifestAndLedger_Restore_ReQuarantine_Purge()
    {
        var vault = new QuarantineVaultService(_store, vaultRootOverride: _vaultRoot);
        var driveLetter = Path.GetPathRoot(_tempRoot)![..2];

        // Seed a test folder with nested files
        var targetDir = Path.Combine(_tempRoot, "Workspace", "OrphanCache");
        Directory.CreateDirectory(Path.Combine(targetDir, "nested"));
        var fileA = Path.Combine(targetDir, "payload.bin");
        var fileB = Path.Combine(targetDir, "nested", "notes.txt");
        await File.WriteAllBytesAsync(fileA, new byte[8192]);
        await File.WriteAllTextAsync(fileB, "recoverable-content-v4", Encoding.UTF8);

        var sig = ReviewSignatureCodec.Compute(
            "scan_vault_01",
            ExecutorAction.QuarantineVault,
            new[] { targetDir });

        // 1. Atomic same-volume move to QuarantineVault
        var entry = await vault.MoveToQuarantineAsync(
            targetDir,
            "txn_lifecycle_01",
            ExecutorAction.QuarantineVault,
            sig,
            CancellationToken.None);

        Assert.False(Directory.Exists(targetDir));
        Assert.True(Directory.Exists(entry.QuarantinePath));
        Assert.True(File.Exists(Path.Combine(entry.QuarantinePath, "nested", "notes.txt")));
        Assert.Equal("Quarantined", entry.State);
        Assert.True(entry.AllocatedBytes > 0);
        Assert.True(entry.ExpiresAtUtc > entry.QuarantinedAtUtc.AddDays(6));

        // 2. Verify self-contained manifest.json exists with complete recovery metadata
        var manifestPath = Path.Combine(_vaultRoot, "txn_lifecycle_01", "manifest.json");
        Assert.True(File.Exists(manifestPath));
        using (var manifestDoc = JsonDocument.Parse(await File.ReadAllTextAsync(manifestPath)))
        {
            var items = manifestDoc.RootElement.GetProperty("items");
            Assert.Equal(1, items.GetArrayLength());
            var item0 = items[0];
            Assert.Equal(entry.ItemHash, item0.GetProperty("itemHash").GetString());
            Assert.Equal(ReviewSignatureCodec.NormalizeCanonicalPath(targetDir), item0.GetProperty("originalPath").GetString());
            Assert.Equal(sig, item0.GetProperty("reviewSignature").GetString());
            Assert.Equal("Quarantined", item0.GetProperty("state").GetString());
        }

        // 3. Verify SQLite quarantine_ledger + ListActiveEntriesAsync + GetPendingQuarantineBytesAsync
        var active = await vault.ListActiveEntriesAsync(driveLetter, CancellationToken.None);
        Assert.Single(active);
        Assert.Equal(entry.ItemHash, active[0].ItemHash);

        var pendingBytes = await vault.GetPendingQuarantineBytesAsync(driveLetter, CancellationToken.None);
        Assert.Equal(entry.AllocatedBytes, pendingBytes);

        // Delete parent folder to prove RestoreFromQuarantineAsync recreates missing parents!
        Directory.Delete(Path.Combine(_tempRoot, "Workspace"), recursive: false);
        Assert.False(Directory.Exists(Path.Combine(_tempRoot, "Workspace")));

        // 4. 1-click atomic restore
        var restored = await vault.RestoreFromQuarantineAsync(entry.TransactionId, entry.ItemHash, CancellationToken.None);
        Assert.True(restored);
        Assert.True(Directory.Exists(targetDir));
        Assert.Equal("recoverable-content-v4", await File.ReadAllTextAsync(fileB, Encoding.UTF8));
        Assert.False(Directory.Exists(entry.QuarantinePath));
        Assert.Empty(await vault.ListActiveEntriesAsync(driveLetter, CancellationToken.None));
        Assert.Equal(0L, await vault.GetPendingQuarantineBytesAsync(driveLetter, CancellationToken.None));

        // 5. Re-quarantine and purge selected
        var entry2 = await vault.MoveToQuarantineAsync(
            targetDir,
            "txn_lifecycle_02",
            ExecutorAction.QuarantineVault,
            sig,
            CancellationToken.None);

        Assert.False(Directory.Exists(targetDir));
        Assert.True(Directory.Exists(entry2.QuarantinePath));

        var reclaimed = await vault.PurgeExpiredOrSelectedAsync(
            new[] { (entry2.TransactionId, entry2.ItemHash) },
            purgeAllExpired: false,
            CancellationToken.None);

        Assert.Equal(entry2.AllocatedBytes, reclaimed);
        Assert.False(Directory.Exists(entry2.QuarantinePath));
        Assert.Empty(await vault.ListActiveEntriesAsync(driveLetter, CancellationToken.None));
        Assert.Equal(0L, await vault.GetPendingQuarantineBytesAsync(driveLetter, CancellationToken.None));
    }

    [Fact]
    public async Task RestoreFromQuarantine_RefusesDestructiveOverwrite_WhenOriginalPathReappeared()
    {
        var vault = new QuarantineVaultService(_store, vaultRootOverride: _vaultRoot);
        var originalFile = Path.Combine(_tempRoot, "config.dat");
        await File.WriteAllTextAsync(originalFile, "old-quarantined-data");

        var sig = ReviewSignatureCodec.Compute("scan_restore_guard", ExecutorAction.QuarantineVault, new[] { originalFile });
        var entry = await vault.MoveToQuarantineAsync(originalFile, "txn_conflict_01", ExecutorAction.QuarantineVault, sig, CancellationToken.None);

        // Simulate user/app recreating a brand-new file at OriginalPath before restore
        await File.WriteAllTextAsync(originalFile, "brand-new-data-must-not-be-overwritten");

        var restored = await vault.RestoreFromQuarantineAsync(entry.TransactionId, entry.ItemHash, CancellationToken.None);
        Assert.False(restored);
        Assert.Equal("brand-new-data-must-not-be-overwritten", await File.ReadAllTextAsync(originalFile));
        Assert.True(File.Exists(entry.QuarantinePath));
        Assert.Equal("old-quarantined-data", await File.ReadAllTextAsync(entry.QuarantinePath));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task ReopenVault_RecoversInterruptedRestore(bool renameCompleted)
    {
        var vault = new QuarantineVaultService(_store, vaultRootOverride: _vaultRoot);
        var original = Path.Combine(_tempRoot, "resume.txt");
        await File.WriteAllTextAsync(original, "restore this content");
        var signature = ReviewSignatureCodec.Compute("resume", ExecutorAction.QuarantineVault, new[] { original });
        var entry = await vault.MoveToQuarantineAsync(original, "txn_resume", ExecutorAction.QuarantineVault, signature, CancellationToken.None);

        // Simulate process exit on either side of the atomic rename, before the final ledger update.
        using (var conn = _store.OpenConnection())
        using (var cmd = conn.CreateCommand())
        {
            cmd.CommandText = "UPDATE quarantine_ledger SET state = 'Restoring' WHERE txn_id = $txn AND item_hash = $hash";
            cmd.Parameters.AddWithValue("$txn", entry.TransactionId);
            cmd.Parameters.AddWithValue("$hash", entry.ItemHash);
            Assert.Equal(1, cmd.ExecuteNonQuery());
        }
        if (renameCompleted)
        {
            File.Move(entry.QuarantinePath, original);
            Directory.Delete(Path.GetDirectoryName(entry.QuarantinePath)!);
        }

        var reopened = new QuarantineVaultService(_store, vaultRootOverride: _vaultRoot);
        var active = await reopened.ListActiveEntriesAsync(null, CancellationToken.None);
        if (renameCompleted)
        {
            Assert.Empty(active);
        }
        else
        {
            Assert.Equal(entry.ItemHash, Assert.Single(active).ItemHash);
            Assert.True(await reopened.RestoreFromQuarantineAsync(entry.TransactionId, entry.ItemHash, CancellationToken.None));
        }
        Assert.Equal("restore this content", await File.ReadAllTextAsync(original));
        using var manifest = JsonDocument.Parse(await File.ReadAllTextAsync(Path.Combine(_vaultRoot, entry.TransactionId, "manifest.json")));
        Assert.Equal("Restored", manifest.RootElement.GetProperty("items")[0].GetProperty("state").GetString());
    }

    [Fact]
    public async Task ReopenVault_DropsAbandonedStagingIntentAndPreservesOtherManifestItems()
    {
        const string txn = "txn_abandoned";
        var vault = new QuarantineVaultService(_store, vaultRootOverride: _vaultRoot);
        async Task<QuarantineEntryRecord> Stage(string name)
        {
            var path = Path.Combine(_tempRoot, name);
            await File.WriteAllTextAsync(path, name);
            var signature = ReviewSignatureCodec.Compute("abandon", ExecutorAction.QuarantineVault, new[] { path });
            return await vault.MoveToQuarantineAsync(path, txn, ExecutorAction.QuarantineVault, signature, CancellationToken.None);
        }
        var committed = await Stage("committed.txt");
        var abandoned = await Stage("abandoned.txt");

        // Recreate the on-disk snapshot just before the second item's rename.
        File.Move(abandoned.QuarantinePath, abandoned.OriginalPath);
        using var conn = _store.OpenConnection();
        using var cmd = conn.CreateCommand();
        cmd.CommandText = "UPDATE quarantine_ledger SET state = 'Staging' WHERE txn_id = $txn AND item_hash = $hash";
        cmd.Parameters.AddWithValue("$txn", txn);
        cmd.Parameters.AddWithValue("$hash", abandoned.ItemHash);
        Assert.Equal(1, cmd.ExecuteNonQuery());
        var manifestPath = Path.Combine(_vaultRoot, txn, "manifest.json");
        var manifest = JsonNode.Parse(await File.ReadAllTextAsync(manifestPath))!;
        var stagedItem = manifest["items"]!.AsArray().Single(item => (string?)item!["itemHash"] == abandoned.ItemHash)!;
        stagedItem["state"] = "Staging";
        await File.WriteAllTextAsync(manifestPath, manifest.ToJsonString());

        var reopened = new QuarantineVaultService(_store, vaultRootOverride: _vaultRoot);
        var active = Assert.Single(await reopened.ListActiveEntriesAsync(null, CancellationToken.None));
        Assert.Equal(committed.ItemHash, active.ItemHash);
        cmd.CommandText = "SELECT COUNT(*) FROM quarantine_ledger WHERE txn_id = $txn AND item_hash = $hash";
        Assert.Equal(0L, cmd.ExecuteScalar());
        using var recovered = JsonDocument.Parse(await File.ReadAllTextAsync(manifestPath));
        var remaining = Assert.Single(recovered.RootElement.GetProperty("items").EnumerateArray());
        Assert.Equal(committed.ItemHash, remaining.GetProperty("itemHash").GetString());
        Assert.Equal("Quarantined", remaining.GetProperty("state").GetString());
        Assert.True(await reopened.RestoreFromQuarantineAsync(txn, committed.ItemHash, CancellationToken.None));
        Assert.Equal("committed.txt", await File.ReadAllTextAsync(committed.OriginalPath));
        Assert.Equal("abandoned.txt", await File.ReadAllTextAsync(abandoned.OriginalPath));
    }

    [Fact]
    public async Task ListDuringMove_PreservesLiveStagingIntent()
    {
        var writer = new QuarantineVaultService(_store, vaultRootOverride: _vaultRoot);
        var reader = new QuarantineVaultService(_store, vaultRootOverride: _vaultRoot);
        var original = Path.Combine(_tempRoot, "in-flight.txt");
        await File.WriteAllTextAsync(original, "still recoverable");
        var signature = ReviewSignatureCodec.Compute("in_flight", ExecutorAction.QuarantineVault, new[] { original });
        const string txn = "txn_in_flight";
        var txnDir = Path.Combine(_vaultRoot, txn).ToUpperInvariant();
        var manifestKey = @"Local\AiDiskCleaner_Manifest_" + Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(txnDir)), 0, 12);

        // Hold the manifest write to expose the interval between the durable intent and the actual rename.
        using var manifestLock = new Mutex(true, manifestKey);
        var move = Task.Run(() => writer.MoveToQuarantineAsync(original, txn, ExecutorAction.QuarantineVault, signature, CancellationToken.None));
        Task<IReadOnlyList<QuarantineEntryRecord>> read;
        try
        {
            using var conn = _store.OpenConnection();
            using var cmd = conn.CreateCommand();
            cmd.CommandText = "SELECT state FROM quarantine_ledger WHERE txn_id = $txn";
            cmd.Parameters.AddWithValue("$txn", txn);
            Assert.True(SpinWait.SpinUntil(() => Equals("Staging", cmd.ExecuteScalar()), TimeSpan.FromSeconds(5)));
            read = reader.ListActiveEntriesAsync(null, CancellationToken.None);
        }
        finally
        {
            manifestLock.ReleaseMutex();
            await move;
        }
        await read;
        var entry = Assert.Single(await reader.ListActiveEntriesAsync(null, CancellationToken.None));
        Assert.True(await reader.RestoreFromQuarantineAsync(txn, entry.ItemHash, CancellationToken.None));
        Assert.Equal("still recoverable", await File.ReadAllTextAsync(original));
    }

    [Fact]
    public async Task ConcurrentPurges_ReportTheSamePayloadOnlyOnce()
    {
        var first = new QuarantineVaultService(_store, vaultRootOverride: _vaultRoot);
        var second = new QuarantineVaultService(_store, vaultRootOverride: _vaultRoot);
        var original = Directory.CreateDirectory(Path.Combine(_tempRoot, "cache")).FullName;
        for (int i = 0; i < 32; i++)
        {
            await File.WriteAllBytesAsync(Path.Combine(original, i + ".bin"), new byte[8192]);
        }
        var signature = ReviewSignatureCodec.Compute("purge", ExecutorAction.QuarantineVault, new[] { original });
        var entry = await first.MoveToQuarantineAsync(original, "txn_double_purge", ExecutorAction.QuarantineVault, signature, CancellationToken.None);
        var selection = new[] { (entry.TransactionId, entry.ItemHash) };
        using var connection = _store.OpenConnection();
        using var command = connection.CreateCommand();
        command.CommandText = """
            CREATE TRIGGER detect_double_claim BEFORE UPDATE OF state ON quarantine_ledger
            WHEN OLD.state = 'Purging' AND NEW.state = 'Purging'
            BEGIN SELECT RAISE(ABORT, 'Two workers claimed the same live purge'); END;
            """;
        command.ExecuteNonQuery();

        using var start = new Barrier(2);
        Task<long> Purge(QuarantineVaultService vault) => Task.Run(() =>
        {
            Assert.True(start.SignalAndWait(TimeSpan.FromSeconds(5)));
            return vault.PurgeExpiredOrSelectedAsync(selection, false, CancellationToken.None);
        });
        var reclaimed = await Task.WhenAll(Purge(first), Purge(second));

        Assert.True(entry.AllocatedBytes > 0);
        Assert.Equal(new[] { 0L, entry.AllocatedBytes }, reclaimed.Order().ToArray());
        Assert.Empty(await first.ListActiveEntriesAsync(null, CancellationToken.None));
    }

    [Fact]
    public async Task PurgeExpiredOrSelected_PurgesExpiredEntries_AndNeverRecursesIntoChildJunction()
    {
        var vault = new QuarantineVaultService(
            _store,
            vaultRootOverride: _vaultRoot,
            retentionPeriod: TimeSpan.FromMilliseconds(20));

        var preciousDir = Path.Combine(_tempRoot, "PreciousTarget");
        Directory.CreateDirectory(preciousDir);
        var preciousFile = Path.Combine(preciousDir, "do-not-touch.txt");
        await File.WriteAllTextAsync(preciousFile, "precious-data");

        var dirtyDir = Path.Combine(_tempRoot, "DirtyCacheWithJunction");
        Directory.CreateDirectory(dirtyDir);
        await File.WriteAllTextAsync(Path.Combine(dirtyDir, "cache.tmp"), "throwaway-cache");
        var childJunction = Path.Combine(dirtyDir, "linked_precious");
        CreateJunction(childJunction, preciousDir);

        var sig = ReviewSignatureCodec.Compute("scan_purge_junc", ExecutorAction.QuarantineVault, new[] { dirtyDir });
        var entry = await vault.MoveToQuarantineAsync(dirtyDir, "txn_expire_01", ExecutorAction.QuarantineVault, sig, CancellationToken.None);

        await Task.Delay(50);

        var reclaimed = await vault.PurgeExpiredOrSelectedAsync(targets: null, purgeAllExpired: true, CancellationToken.None);
        Assert.True(reclaimed > 0);
        Assert.False(Directory.Exists(entry.QuarantinePath));

        // CRITICAL: External target of child junction MUST remain 100% untouched!
        Assert.True(File.Exists(preciousFile));
        Assert.Equal("precious-data", await File.ReadAllTextAsync(preciousFile));
    }

    [Theory]
    [InlineData(".")]
    [InlineData("..")]
    [InlineData("../escape")]
    [InlineData("txn..bad")]
    [InlineData("txn\\bad")]
    [InlineData("txn:stream")]
    public async Task QuarantineVault_RejectsUnsafeTransactionIdTraversal(string badTxnId)
    {
        var vault = new QuarantineVaultService(_store, vaultRootOverride: _vaultRoot);
        var file = Path.Combine(_tempRoot, "normal.tmp");
        await File.WriteAllTextAsync(file, "data");
        var sig = ReviewSignatureCodec.Compute("scan_badtxn", ExecutorAction.QuarantineVault, new[] { file });

        await Assert.ThrowsAsync<ArgumentException>(() =>
            vault.MoveToQuarantineAsync(file, badTxnId, ExecutorAction.QuarantineVault, sig, CancellationToken.None));
        Assert.True(File.Exists(file));
    }

    [Fact]
    public async Task QuarantineVault_PreservesPriorManifestItemsOnCorruptJson_AndDeduplicatesHardlinks()
    {
        var vault = new QuarantineVaultService(_store, vaultRootOverride: _vaultRoot);
        var dir = Path.Combine(_tempRoot, "HardlinkDir");
        Directory.CreateDirectory(dir);
        var file1 = Path.Combine(dir, "link1.bin");
        var file2 = Path.Combine(dir, "link2.bin");
        await File.WriteAllBytesAsync(file1, new byte[4097]); // > 4KB cluster -> 8192 NTFS allocation

        // Create an NTFS hard link inside the same directory
        var psi = new ProcessStartInfo
        {
            FileName = "cmd.exe",
            UseShellExecute = false,
            CreateNoWindow = true,
        };
        psi.ArgumentList.Add("/c");
        psi.ArgumentList.Add("mklink");
        psi.ArgumentList.Add("/H");
        psi.ArgumentList.Add(file2);
        psi.ArgumentList.Add(file1);
        using (var proc = Process.Start(psi)!)
        {
            proc.WaitForExit(10_000);
        }

        var singleAlloc = SafeFileOperations.SafeMeasureAllocatedBytes(file1);
        var dirAlloc = SafeFileOperations.SafeMeasureAllocatedBytes(dir);
        Assert.True(singleAlloc >= 8192);
        Assert.Equal(singleAlloc, dirAlloc); // Deduplicated hard link counted once!

        var sig1 = ReviewSignatureCodec.Compute("scan_corrupt", ExecutorAction.QuarantineVault, new[] { dir });
        var e1 = await vault.MoveToQuarantineAsync(dir, "txn_shared_01", ExecutorAction.QuarantineVault, sig1, CancellationToken.None);

        // Corrupt manifest.json, then quarantine a second item in the same transaction
        var manifestPath = Path.Combine(_vaultRoot, "txn_shared_01", "manifest.json");
        await File.WriteAllTextAsync(manifestPath, "{corrupted-json");

        var otherFile = Path.Combine(_tempRoot, "second.tmp");
        await File.WriteAllTextAsync(otherFile, "second-item");
        var sig2 = ReviewSignatureCodec.Compute("scan_corrupt", ExecutorAction.QuarantineVault, new[] { otherFile });
        var e2 = await vault.MoveToQuarantineAsync(otherFile, "txn_shared_01", ExecutorAction.QuarantineVault, sig2, CancellationToken.None);

        // Rebuilt manifest MUST preserve BOTH items from durable ledger!
        using var doc = JsonDocument.Parse(await File.ReadAllTextAsync(manifestPath));
        var items = doc.RootElement.GetProperty("items");
        Assert.Equal(2, items.GetArrayLength());
        var hashes = items.EnumerateArray().Select(i => i.GetProperty("itemHash").GetString()).ToHashSet();
        Assert.Contains(e1.ItemHash, hashes);
        Assert.Contains(e2.ItemHash, hashes);
    }

    internal static void CreateJunction(string junctionPath, string targetPath)
    {
        var psi = new ProcessStartInfo
        {
            FileName = "cmd.exe",
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        };
        psi.ArgumentList.Add("/c");
        psi.ArgumentList.Add("mklink");
        psi.ArgumentList.Add("/J");
        psi.ArgumentList.Add(junctionPath);
        psi.ArgumentList.Add(targetPath);

        using var proc = Process.Start(psi) ?? throw new InvalidOperationException("Failed to start cmd.exe for mklink /J.");
        proc.WaitForExit(10_000);
        if (proc.ExitCode != 0)
        {
            var err = proc.StandardError.ReadToEnd();
            throw new IOException($"mklink /J failed with exit {proc.ExitCode}: {err}");
        }
    }
}
