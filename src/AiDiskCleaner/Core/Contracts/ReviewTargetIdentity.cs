using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using AiDiskCleaner.Native;
using Microsoft.Win32.SafeHandles;

namespace AiDiskCleaner.Core.Contracts;

public static class ReviewTargetIdentity
{
    public static string NormalizeCanonicalPath(string rawPath)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(rawPath);
        var path = rawPath.Trim().Replace('/', '\\');
        if (path.StartsWith(@"\\?\", StringComparison.Ordinal)) path = path[4..];
        if (!Path.IsPathFullyQualified(path) || path.Split('\\').Any(segment => segment == ".."))
            throw new ArgumentException("An absolute path without traversal is required.", nameof(rawPath));
        var full = Path.GetFullPath(path);
        var root = Path.GetPathRoot(full) ?? string.Empty;
        if (full.Length > root.Length) full = full.TrimEnd('\\');
        return full.Length >= 2 && full[1] == ':' ? char.ToUpperInvariant(full[0]) + full[1..] : full;
    }

    public static IReadOnlyList<string> NormalizeAndSortPaths(IEnumerable<string> paths) =>
        Array.AsReadOnly(paths.Select(NormalizeCanonicalPath).Distinct(StringComparer.OrdinalIgnoreCase)
            .OrderBy(p => p, StringComparer.OrdinalIgnoreCase).ToArray());

    public static bool IsStrictOrEqualPathSubset(IEnumerable<string> candidateSubsetPaths, IEnumerable<string> approvedPaths)
    {
        var approved = NormalizeAndSortPaths(approvedPaths);
        var selected = NormalizeAndSortPaths(candidateSubsetPaths);
        return approved.Count > 0 && selected.Count > 0 && selected.All(path => approved.Any(root =>
            path.Equals(root, StringComparison.OrdinalIgnoreCase) ||
            path.StartsWith(root.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase)));
    }

    public static bool ValidateSelection(string scanId, IReadOnlyList<string> approved, IReadOnlyList<string> selected)
    {
        try
        {
            return !string.IsNullOrWhiteSpace(scanId) && selected.Count > 0 &&
                selected.All(path => string.Equals(path, NormalizeCanonicalPath(path), StringComparison.OrdinalIgnoreCase)) &&
                approved.All(path => string.Equals(path, NormalizeCanonicalPath(path), StringComparison.OrdinalIgnoreCase)) &&
                IsStrictOrEqualPathSubset(selected, approved);
        }
        catch (ArgumentException) { return false; }
        catch (NotSupportedException) { return false; }
    }

    public static string CaptureOptions(IEnumerable<string> paths)
    {
        var reviewedTargets = new Dictionary<string, string>();
        foreach (var path in ReviewTargetIdentity.NormalizeAndSortPaths(paths))
        {
            if (ReadIdentity(path) is { } id)
            {
                reviewedTargets[PathKey(path)] = id;
            }
        }

        return reviewedTargets.Count == 0 ? "{}" : JsonSerializer.Serialize(new { reviewedTargets });
    }

    public static bool VerifyTarget(string options, string canonicalPath)
    {
        using var handle = V4ScanNative.OpenMetadataHandle(canonicalPath);
        return VerifyTarget(options, canonicalPath, handle);
    }

    public static bool VerifyTarget(string options, string canonicalPath, SafeFileHandle handle)
    {
        if (string.IsNullOrWhiteSpace(options)) return false;
        using var json = JsonDocument.Parse(options);
        return json.RootElement.ValueKind == JsonValueKind.Object &&
               json.RootElement.TryGetProperty("reviewedTargets", out var targets) &&
               targets.ValueKind == JsonValueKind.Object &&
               targets.TryGetProperty(PathKey(canonicalPath), out var expected) &&
               expected.ValueKind == JsonValueKind.String &&
               ReadIdentity(handle) is { } current &&
               string.Equals(expected.GetString(), current, StringComparison.Ordinal);
    }

    private static string PathKey(string canonicalPath) =>
        Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(canonicalPath.ToUpperInvariant())));

    private static string? ReadIdentity(string path)
    {
        if (path.Length < 3 || !char.IsAsciiLetter(path[0]) || path[1] != ':' || path[2] != System.IO.Path.DirectorySeparatorChar) return null;
        using var handle = V4ScanNative.OpenMetadataHandle(path);
        return ReadIdentity(handle);
    }

    internal static string? ReadIdentity(SafeFileHandle handle)
    {
        if (handle.IsInvalid || !V4ScanNative.GetFileIdInfo(handle, V4ScanNative.FileIdInfoClass, out var id,
                (uint)Marshal.SizeOf<V4ScanNative.FileIdInfo>()) || (id.FileId.Low == 0 && id.FileId.High == 0))
        {
            return null;
        }

        return $"{id.VolumeSerialNumber:X16}:{id.FileId.High:X16}{id.FileId.Low:X16}";
    }
}
