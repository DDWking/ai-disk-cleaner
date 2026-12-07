using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.Core.Agent;

internal sealed class WindowsPathOverlapIndex
{
    private static readonly StringComparer Comparer = StringComparer.OrdinalIgnoreCase;
    private readonly string[] _keys;

    public WindowsPathOverlapIndex(IEnumerable<string> paths)
    {
        _keys = paths.Where(static p => !string.IsNullOrWhiteSpace(p)).Select(Key).Distinct(Comparer).Order(Comparer).ToArray();
    }

    public bool ContainsOrHasDescendant(string path) => HasExactOrDescendant(Key(path));

    public bool Overlaps(string path)
    {
        var key = Key(path);
        if (HasExactOrDescendant(key)) return true;
        for (int end = key.LastIndexOf(System.IO.Path.DirectorySeparatorChar, key.Length - 2); end >= 0; end = key.LastIndexOf(System.IO.Path.DirectorySeparatorChar, end - 1))
        {
            if (Array.BinarySearch(_keys, key[..(end + 1)], Comparer) >= 0) return true;
            if (end == 0) break;
        }
        return false;
    }

    private bool HasExactOrDescendant(string key)
    {
        int i = Array.BinarySearch(_keys, key, Comparer);
        if (i >= 0) return true;
        int next = ~i;
        return next < _keys.Length && _keys[next].StartsWith(key, StringComparison.OrdinalIgnoreCase);
    }

    // Including the separator makes every subtree contiguous in sort order, even beside similarly named siblings.
    private static string Key(string path) => ReviewTargetIdentity.NormalizeCanonicalPath(path).TrimEnd(System.IO.Path.DirectorySeparatorChar) + System.IO.Path.DirectorySeparatorChar;
}
