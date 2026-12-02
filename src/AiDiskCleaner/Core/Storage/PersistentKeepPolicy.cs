using System.IO;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.Core.Storage;

internal static class PersistentKeepPolicy
{
    // The exclusive OS handle survives awaits, works across CLI/UI processes and releases on a crash.
    internal static async Task<FileStream> AcquireAsync(SqliteCatalogStore store, CancellationToken ct)
    {
        while (true)
        {
            ct.ThrowIfCancellationRequested();
            try { return File.Open(store.KeepLockPath, FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None); }
            catch (IOException ex) when ((ex.HResult & 0xffff) is 32 or 33)
            {
                await Task.Delay(50, ct).ConfigureAwait(false);
            }
        }
    }

    internal static HashSet<string> ReadPaths(SqliteCatalogStore store)
    {
        using var conn = store.OpenConnection();
        using var cmd = conn.CreateCommand();
        cmd.CommandText = "SELECT canonical_path FROM user_decisions WHERE LOWER(decision) = 'keep';";
        using var reader = cmd.ExecuteReader();
        var paths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        while (reader.Read()) paths.Add(ReviewSignatureCodec.NormalizeCanonicalPath(reader.GetString(0)));
        return paths;
    }

    internal static string? FindOverlap(IEnumerable<string> keptPaths, string target)
    {
        var path = ReviewSignatureCodec.NormalizeCanonicalPath(target).TrimEnd('\\');
        return keptPaths.FirstOrDefault(kept =>
        {
            var k = kept.TrimEnd('\\');
            return path.Equals(k, StringComparison.OrdinalIgnoreCase) ||
                path.StartsWith(k + "\\", StringComparison.OrdinalIgnoreCase) ||
                k.StartsWith(path + "\\", StringComparison.OrdinalIgnoreCase);
        });
    }
}
