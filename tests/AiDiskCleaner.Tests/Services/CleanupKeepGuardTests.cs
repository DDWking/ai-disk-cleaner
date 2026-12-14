using System.Text.Json;
using AiDiskCleaner.Services;
using Xunit;

namespace AiDiskCleaner.Tests.Services;

public sealed class CleanupKeepGuardTests : IDisposable
{
    private readonly string _root = Directory.CreateTempSubdirectory("dsh-keep-check-").FullName;
    private string ListFile => Path.Combine(_root, "keep-list.json");

    [Fact]
    public void ProtectsNewKeepsAcrossInstancesWithoutMatchingSiblingPrefixes()
    {
        var cache = new PersistentKeepStore(ListFile);
        var parent = Path.Combine(_root, "sample");
        var child = Path.Combine(parent, "data");
        Assert.False(CleanupKeepGuard.IncludesKeptItem([parent], cache));
        new PersistentKeepStore(ListFile).Add(child);
        Assert.True(CleanupKeepGuard.IncludesKeptItem([parent], cache));
        Assert.True(CleanupKeepGuard.IncludesKeptItem([child.ToUpperInvariant()], cache));
        Assert.True(CleanupKeepGuard.IncludesKeptItem([Path.Combine(child, "notes.txt")], cache));
        Assert.False(CleanupKeepGuard.IncludesKeptItem([child + "2"], cache));
        CleanupKeepGuard.ReloadForEdit(cache);
        cache.Add(Path.Combine(_root, "other"));
        Assert.True(new PersistentKeepStore(ListFile).IsKept(child));
    }

    [Fact]
    public void InvalidKeepFileStopsCleanupAndCannotBeReplacedWithEmptyCache()
    {
        var cache = new PersistentKeepStore(ListFile);
        File.WriteAllText(ListFile, "[");
        Assert.Throws<JsonException>(() => CleanupKeepGuard.IncludesKeptItem([_root], cache));
        Assert.Throws<JsonException>(() => CleanupKeepGuard.ReloadForEdit(cache));
        Assert.Equal("[", File.ReadAllText(ListFile));
    }

    public void Dispose() => Directory.Delete(_root, recursive: true);
}
