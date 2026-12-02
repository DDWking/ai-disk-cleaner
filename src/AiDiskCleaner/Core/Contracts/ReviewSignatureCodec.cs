using System.IO;
using System.Security.Cryptography;
using System.Text;

namespace AiDiskCleaner.Core.Contracts;

/// <summary>
/// Canonical Windows path normalizer &amp; deterministic SHA-256 ReviewSignature codec shared by
/// DP1 (offline T1 rule cards), DP6 (red-team plan reviewer), and DP7 (hash-locked executor).
/// </summary>
public static class ReviewSignatureCodec
{
    private const string DomainTag = "AiDiskCleaner.ReviewLock.v4";

    public static string NormalizeCanonicalPath(string rawPath)
    {
        if (string.IsNullOrWhiteSpace(rawPath))
        {
            throw new ArgumentException("Path cannot be empty.", nameof(rawPath));
        }

        var trimmed = rawPath.Trim().Replace('/', '\\');
        if (trimmed.StartsWith(@"\\?\", StringComparison.Ordinal))
        {
            trimmed = trimmed[4..];
        }

        var full = Path.GetFullPath(trimmed);
        var root = Path.GetPathRoot(full) ?? string.Empty;
        if (full.Length > root.Length)
        {
            full = full.TrimEnd('\\');
        }

        if (full.Length >= 2 && full[1] == ':')
        {
            full = char.ToUpperInvariant(full[0]) + full[1..];
        }

        return full;
    }

    public static IReadOnlyList<string> NormalizeAndSortPaths(IEnumerable<string> paths)
    {
        return paths
            .Where(static p => !string.IsNullOrWhiteSpace(p))
            .Select(NormalizeCanonicalPath)
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .OrderBy(static p => p.ToUpperInvariant(), StringComparer.Ordinal)
            .ToArray();
    }

    public static bool IsStrictOrEqualPathSubset(
        IEnumerable<string> candidateSubsetPaths,
        IEnumerable<string> approvedPaths)
    {
        var approved = NormalizeAndSortPaths(approvedPaths);
        var subset = NormalizeAndSortPaths(candidateSubsetPaths);
        if (subset.Count == 0 || approved.Count == 0)
        {
            return false;
        }

        var approvedSet = new HashSet<string>(approved, StringComparer.OrdinalIgnoreCase);
        foreach (var item in subset)
        {
            if (approvedSet.Contains(item))
            {
                continue;
            }

            // Allow selecting a direct file/subfolder strictly inside an approved directory target,
            // never an ancestor or sibling outside approved roots.
            var insideApprovedRoot = approved.Any(root =>
                item.StartsWith(root.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase));
            if (!insideApprovedRoot)
            {
                return false;
            }
        }

        return true;
    }

    public static string Compute(
        string scanId,
        ExecutorAction action,
        IEnumerable<string> canonicalPaths,
        string? canonicalCommand = null,
        string? actionOptionsJson = null)
    {
        if (string.IsNullOrWhiteSpace(scanId))
        {
            throw new ArgumentException("scanId is required.", nameof(scanId));
        }

        var sortedPaths = NormalizeAndSortPaths(canonicalPaths);
        var sb = new StringBuilder(256);
        sb.Append(DomainTag).Append('\n');
        sb.Append("scan:").Append(scanId.Trim()).Append('\n');
        sb.Append("action:").Append(action.ToString()).Append('\n');
        sb.Append("cmd:").Append((canonicalCommand ?? string.Empty).Trim()).Append('\n');
        sb.Append("opts:").Append(string.IsNullOrWhiteSpace(actionOptionsJson) ? "{}" : actionOptionsJson.Trim()).Append('\n');
        sb.Append("paths:").Append(sortedPaths.Count).Append('\n');
        foreach (var path in sortedPaths)
        {
            sb.Append(path.ToUpperInvariant()).Append('\n');
        }

        var bytes = Encoding.UTF8.GetBytes(sb.ToString());
        var digest = SHA256.HashData(bytes);
        return "v4sig_" + Convert.ToHexString(digest).ToLowerInvariant();
    }

    public static bool Verify(
        string? candidateSignature,
        string scanId,
        ExecutorAction action,
        IEnumerable<string> approvedCanonicalPaths,
        string? canonicalCommand = null,
        string? actionOptionsJson = null)
    {
        if (string.IsNullOrWhiteSpace(candidateSignature))
        {
            return false;
        }

        var expected = Compute(scanId, action, approvedCanonicalPaths, canonicalCommand, actionOptionsJson);
        var left = Encoding.ASCII.GetBytes(candidateSignature.Trim());
        var right = Encoding.ASCII.GetBytes(expected);
        return left.Length == right.Length && CryptographicOperations.FixedTimeEquals(left, right);
    }
}
