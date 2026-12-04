using System.IO;
using System.Security.Cryptography;
using System.Text;

namespace AiDiskCleaner.Core.Contracts;

/// <summary>
/// Canonical Windows path normalizer &amp; process-authenticated ReviewSignature codec shared by
/// DP1 (offline T1 rule cards), DP6 (red-team plan reviewer), and DP7 (hash-locked executor).
/// </summary>
public static class ReviewSignatureCodec
{
    private const string DomainTag = "AiDiskCleaner.ReviewLock.v4";
    // Only the in-process reviewer may issue approvals; persisted cards require a fresh review after restart.
    private static readonly byte[] ApprovalKey = RandomNumberGenerator.GetBytes(32);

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
        // Length framing prevents fields containing newlines from impersonating other signed fields.
        var payload = System.Text.Json.JsonSerializer.Serialize(new
        {
            domain = DomainTag,
            scan = scanId.Trim(),
            action = action.ToString(),
            command = (canonicalCommand ?? string.Empty).Trim(),
            options = string.IsNullOrWhiteSpace(actionOptionsJson) ? "{}" : actionOptionsJson.Trim(),
            paths = sortedPaths.Select(static path => path.ToUpperInvariant()).ToArray(),
        });
        var digest = HMACSHA256.HashData(ApprovalKey, Encoding.UTF8.GetBytes(payload));
        return "v4seal_" + Convert.ToHexString(digest).ToLowerInvariant();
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
