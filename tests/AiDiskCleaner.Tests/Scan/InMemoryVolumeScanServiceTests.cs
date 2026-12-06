using System.Diagnostics;
using System.IO;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Scan;
using AiDiskCleaner.Core.Storage;
using Microsoft.Data.Sqlite;
using Xunit;
using Xunit.Abstractions;

namespace AiDiskCleaner.Tests.Scan;

public sealed class InMemoryVolumeScanServiceTests : IDisposable
{
    private const long MiB = 1024L * 1024;
    private readonly string _root = Directory.CreateTempSubdirectory("AiDiskCleaner_InMemoryScan_").FullName;
    private readonly ITestOutputHelper _output;

    public InMemoryVolumeScanServiceTests(ITestOutputHelper output) => _output = output;

    public void Dispose()
    {
        SqliteCatalogStore.ClearConnectionPools();
        if (Directory.Exists(_root)) Directory.Delete(_root, recursive: true);
    }

    [Fact]
    public void InitializeSchemaCreatesOnlyFourTablesAndSetsVersionFour()
    {
        var store = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        store.InitializeSchema();

        using var conn = store.OpenConnection();
        using var tables = conn.CreateCommand();
        tables.CommandText = "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%';";
        using var reader = tables.ExecuteReader();
        var actual = new List<string>();
        while (reader.Read()) actual.Add(reader.GetString(0));
        Assert.Equal(new[] { "audit_log", "quarantine_ledger", "user_decisions", "volumes" }, actual.OrderBy(x => x));

        using var version = conn.CreateCommand();
        version.CommandText = "PRAGMA user_version;";
        Assert.Equal(4L, (long)version.ExecuteScalar()!);
    }

    [Fact]
    public async Task TempDirectoryScanKeepsArenaInMemoryAndPersistsOneVolumeSummary()
    {
        string scanRoot = Directory.CreateDirectory(Path.Combine(_root, "scan")).FullName;
        string nested = Directory.CreateDirectory(Path.Combine(scanRoot, "nested")).FullName;
        File.WriteAllBytes(Path.Combine(scanRoot, "large.bin"), new byte[128 * 1024]);
        File.WriteAllBytes(Path.Combine(scanRoot, "alpha.bin"), new byte[16 * 1024]);
        File.WriteAllBytes(Path.Combine(scanRoot, "beta.bin"), new byte[16 * 1024]);
        File.WriteAllBytes(Path.Combine(nested, "inside.bin"), new byte[32 * 1024]);

        var store = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
        var service = new InMemoryVolumeScanService(store);
        InMemoryVolumeScanResult result = await service.ScanVolumeWithArenaAsync(scanRoot);
        ScanArena arena = result.Arena;

        Assert.Equal(ScanTierMode.NtQueryDirectoryFallback, result.Snapshot.TierMode);
        Assert.True(arena.NodeCount >= 6);
        Assert.True(arena.FileSlotCount >= 5);
        Assert.True(service.TryGetLiveArena(result.Snapshot.Reconciliation.VolumeSerial, out var resident));
        Assert.Same(arena, resident);
        Assert.InRange(result.Snapshot.RootAndTopNodes.Count, 1, 65);

        var children = InMemoryVolumeScanService.GetChildren(arena, arena.RootNodeIdx);
        Assert.Equal(children.OrderByDescending(n => n.AllocatedBytes)
            .ThenBy(n => n.Name, StringComparer.OrdinalIgnoreCase).Select(n => n.NodeId), children.Select(n => n.NodeId));
        var rootRecord = arena.BuildNodeRecord(arena.RootNodeIdx, arena.RootNodeIdx, null);
        Assert.Equal(children.Sum(n => n.AllocatedBytes), rootRecord.AllocatedBytes);
        Assert.Equal(arena.DedupedMftAllocatedBytes, result.Snapshot.Reconciliation.DedupedMftAllocatedBytes);

        string largePath = Path.Combine(scanRoot, "large.bin");
        var resolved = InMemoryVolumeScanService.ResolveNodeByPath(arena, largePath.ToUpperInvariant());
        Assert.NotNull(resolved);
        Assert.Equal("large.bin", resolved!.Name);
        Assert.Equal("large.bin", (await service.GetNodeByPathAsync(largePath, CancellationToken.None))!.Name);
        Assert.Contains(await service.QueryNodesAsync(result.Snapshot.Reconciliation.VolumeSerial,
            Path.Combine(scanRoot, "nested"), 1, 0, CancellationToken.None), n => n.Name == "inside.bin");
        Assert.Equal(children.Take(2).Select(n => n.NodeId),
            (await service.GetChildrenAsync(result.Snapshot.Reconciliation.VolumeSerial, null, 2, CancellationToken.None)).Select(n => n.NodeId));

        var reloaded = new InMemoryVolumeScanService(store);
        Assert.Equal(result.Snapshot.Reconciliation,
            await reloaded.GetVolumeReconciliationAsync(result.Snapshot.Reconciliation.VolumeSerial, CancellationToken.None));
        using var conn = store.OpenConnection();
        using var count = conn.CreateCommand();
        count.CommandText = "SELECT COUNT(*) FROM volumes;";
        Assert.Equal(1L, (long)count.ExecuteScalar()!);
    }

    [Fact]
    public async Task ScanningSecondScopedRootEvictsPreviousLiveArena()
    {
        string firstRoot = Directory.CreateDirectory(Path.Combine(_root, "first")).FullName;
        string secondRoot = Directory.CreateDirectory(Path.Combine(_root, "second")).FullName;
        File.WriteAllBytes(Path.Combine(firstRoot, "a.bin"), new byte[8 * 1024]);
        File.WriteAllBytes(Path.Combine(secondRoot, "b.bin"), new byte[8 * 1024]);

        var service = new InMemoryVolumeScanService();
        var first = await service.ScanVolumeWithArenaAsync(firstRoot);
        Assert.Equal(1, service.LiveArenaCount);
        Assert.True(service.TryGetLiveArena(first.Snapshot.Reconciliation.VolumeSerial, out _));

        var second = await service.ScanVolumeWithArenaAsync(secondRoot);
        Assert.Equal(1, service.LiveArenaCount);
        Assert.True(service.TryGetLiveArena(second.Snapshot.Reconciliation.VolumeSerial, out _));
        Assert.False(service.TryGetLiveArena(first.Snapshot.Reconciliation.VolumeSerial, out _));
    }

    [Fact]
    public void VerifyContinuousMftCoverage_AcceptsContiguousMultiExtentRuns()
    {
        var runs = new (long Vcn, long Lcn, long Clusters)[]
        {
            (0L, 1000L, 4L),
            (4L, 5000L, 4L),
        };

        InMemoryVolumeScanService.VerifyContinuousMftCoverage(runs, 8L * 4096L, 4096);
    }

    [Fact]
    public void VerifyContinuousMftCoverage_ThrowsOnVcnGap()
    {
        var runs = new (long Vcn, long Lcn, long Clusters)[]
        {
            (0L, 1000L, 3L),
            (4L, 5000L, 4L),
        };

        var ex = Assert.Throws<IOException>(() =>
            InMemoryVolumeScanService.VerifyContinuousMftCoverage(runs, 8L * 4096L, 4096));
        Assert.Contains("VCN gap", ex.Message, StringComparison.Ordinal);
    }

    [Fact]
    public void VerifyContinuousMftCoverage_ThrowsOnTruncatedCoverage()
    {
        var runs = new (long Vcn, long Lcn, long Clusters)[]
        {
            (0L, 1000L, 5L),
        };

        var ex = Assert.Throws<IOException>(() =>
            InMemoryVolumeScanService.VerifyContinuousMftCoverage(runs, 8L * 4096L, 4096));
        Assert.Contains("required clusters", ex.Message, StringComparison.Ordinal);
    }

    [Fact]
    public void BuildArenaFromParsedMft_throws_OperationCanceledException_when_token_canceled()
    {
        var records = new ParsedMftRecord?[64];
        records[5] = new ParsedMftRecord { RecordNumber = 5, SequenceNumber = 1, IsDirectory = true };
        using var cts = new CancellationTokenSource();
        cts.Cancel();

        Assert.Throws<OperationCanceledException>(() => InMemoryVolumeScanService.BuildArenaFromParsedMft(
            records, records.Length, "T-CANCEL", "Z:", @"Z:\", cts.Token));
    }

    [Fact]
    public async Task RealCDriveMftBenchmark()
    {
        if (!string.Equals(Environment.GetEnvironmentVariable("DASHAOHUO_RUN_REAL_C_BENCH"), "1", StringComparison.Ordinal)) return;

        string temp = Directory.CreateTempSubdirectory("AiDiskCleaner_RealMft_").FullName;
        try
        {
            var store = new SqliteCatalogStore(Path.Combine(temp, "catalog.db"));
            var service = new InMemoryVolumeScanService(store);
            using var process = Process.GetCurrentProcess();
            process.Refresh();
            double workingSetBefore = process.WorkingSet64 / (double)MiB;
            var scanTimer = Stopwatch.StartNew();
            InMemoryVolumeScanResult result = await service.ScanVolumeWithArenaAsync("C:\\");
            scanTimer.Stop();
            process.Refresh();
            double workingSetAfter = process.WorkingSet64 / (double)MiB;
            double peakWorkingSet = process.PeakWorkingSet64 / (double)MiB;
            double managedHeapPreGc = GC.GetTotalMemory(false) / (double)MiB;

            var childrenTimer = Stopwatch.StartNew();
            _ = InMemoryVolumeScanService.GetChildren(result.Arena, result.Arena.RootNodeIdx);
            childrenTimer.Stop();
            string probePath = Directory.Exists(@"C:\Windows\System32")
                ? @"C:\Windows\System32"
                : result.Arena.RootCanonicalPath;
            var pathTimer = Stopwatch.StartNew();
            _ = InMemoryVolumeScanService.ResolveNodeByPath(result.Arena, probePath);
            pathTimer.Stop();

            double managedHeapPostGc = GC.GetTotalMemory(true) / (double)MiB;
            GC.KeepAlive(result.Arena);

            var reconciliation = result.Snapshot.Reconciliation;
            _output.WriteLine($"TierMode={result.Snapshot.TierMode}; FileSystemType={result.Snapshot.FileSystemType}; " +
                $"ElapsedMs={scanTimer.Elapsed.TotalMilliseconds:F2}; NodeCount={result.Arena.NodeCount}; FileSlotCount={result.Arena.FileSlotCount}; " +
                $"WorkingSetBeforeMB={workingSetBefore:F2}; WorkingSetAfterMB={workingSetAfter:F2}; PeakWorkingSetMB={peakWorkingSet:F2}; " +
                $"ManagedHeapPreGcMB={managedHeapPreGc:F2}; ManagedHeapPostGcMB={managedHeapPostGc:F2}; " +
                $"GetChildrenMs={childrenTimer.Elapsed.TotalMilliseconds:F3}; ResolvePathMs={pathTimer.Elapsed.TotalMilliseconds:F3}; " +
                $"BlockedSubtreesCount={result.Snapshot.BlockedSubtrees.Count}; TotalUsedGB={reconciliation.TotalUsedBytes / (double)MiB / 1024:F3}; " +
                $"DedupedMftGB={reconciliation.DedupedMftAllocatedBytes / (double)MiB / 1024:F3}; " +
                $"SystemReservedGB={reconciliation.SystemReservedBytes / (double)MiB / 1024:F3}; " +
                $"QuarantinePendingGB={reconciliation.QuarantinePendingBytes / (double)MiB / 1024:F3}; " +
                $"UnindexedGapGB={reconciliation.UnindexedGapBytes / (double)MiB / 1024:F3}; GapRatioPct={reconciliation.GapRatio * 100:F2}");

            Assert.Equal(ScanTierMode.MftPrivileged, result.Snapshot.TierMode);
            Assert.Empty(result.Snapshot.BlockedSubtrees);
            Assert.True(result.Arena.NodeCount > 10_000);
            Assert.True(childrenTimer.Elapsed.TotalMilliseconds < 5.0);
        }
        finally
        {
            SqliteCatalogStore.ClearConnectionPools();
            if (Directory.Exists(temp)) Directory.Delete(temp, recursive: true);
        }
    }
}
