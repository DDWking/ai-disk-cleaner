using System.IO;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.Core.Firewall;

/// <summary>
/// Pure path-based DP2 policy classifier implementing strict precedence:
/// Tier 4 (Hard Deny) &gt; Tier 3 &gt; Tier 2 &gt; Tier 1 &gt; Tier 0.
/// </summary>
internal static class PathTierClassifier
{
    private static readonly HashSet<string> Tier4ExactSegments = new(StringComparer.OrdinalIgnoreCase)
    {
        // Credential & secret directories/files
        ".ssh",
        ".gnupg",
        ".aws",
        ".kube",
        ".azure",
        ".gcloud",
        ".npmrc",
        ".pypirc",
        ".netrc",
        ".git-credentials",
        ".env",
        "credentials.json",
        "application_default_credentials.json",

        // Browser credential & profile stores
        "Login Data",
        "Login Data-journal",
        "Login Data For Account",
        "Login Data For Account-journal",
        "Cookies",
        "Cookies-journal",
        "Web Data",
        "Web Data-journal",
        "History",
        "History-journal",
        "Local State",
        "IndexedDB",
        "Local Storage",
        "key4.db",
        "logins.json",
        "cookies.sqlite",

        // Windows registry hive / user hive
        "NTUSER.DAT",

        // IM databases
        "db_storage",
        "nt_msg",
        "nt_db",
    };

    private static readonly HashSet<string> Tier4Extensions = new(StringComparer.OrdinalIgnoreCase)
    {
        // Credential & key formats
        ".pem", ".key", ".pfx", ".p12", ".ppk", ".jks", ".kdbx", ".ovpn",

        // Personal documents & email archives
        ".doc", ".docx", ".docm", ".odt", ".rtf",
        ".xls", ".xlsx", ".xlsm", ".ods",
        ".ppt", ".pptx", ".pptm", ".odp",
        ".pdf", ".psd", ".ai",
        ".eml", ".pst", ".ost", ".mbox",

        // Images
        ".jpg", ".jpeg", ".png", ".gif", ".bmp", ".webp", ".heic", ".tif", ".tiff", ".raw", ".dng",

        // Videos
        ".mp4", ".mkv", ".avi", ".mov", ".wmv", ".flv", ".webm", ".m4v",

        // Audio
        ".mp3", ".wav", ".flac", ".aac", ".m4a", ".ogg",
    };

    private static readonly HashSet<string> WeChatRoots = new(StringComparer.OrdinalIgnoreCase)
    {
        "xwechat_files",
        "WeChat Files",
        "wechat",
    };

    private static readonly HashSet<string> RegistryHiveLeafNames = new(StringComparer.OrdinalIgnoreCase)
    {
        "SAM",
        "SECURITY",
        "SYSTEM",
    };

    private static readonly HashSet<string> Tier2ManifestNames = new(StringComparer.OrdinalIgnoreCase)
    {
        "package.json",
        "pyproject.toml",
        "Cargo.toml",
        "go.mod",
        "pyvenv.cfg",
        "CMakeLists.txt",
        "pom.xml",
        "build.gradle",
        "docker-compose.yml",
        "SquirrelSetup.log",
        "app-update.yml",
        "latest.yml",
        "version.json",
        "manifest.json",
        "requirements.txt",
    };

    private static readonly HashSet<string> Tier2ManifestExtensions = new(StringComparer.OrdinalIgnoreCase)
    {
        ".sln",
        ".csproj",
        ".manifest",
    };

    private static readonly HashSet<string> Tier3Extensions = new(StringComparer.OrdinalIgnoreCase)
    {
        ".log", ".txt", ".cfg", ".ini", ".conf", ".json", ".yaml", ".yml", ".toml", ".xml", ".zip",
    };

    private static readonly HashSet<string> Tier1Extensions = new(StringComparer.OrdinalIgnoreCase)
    {
        ".exe", ".dll", ".sys", ".ocx", ".dat", ".db", ".sqlite", ".sqlite3",
        ".vhdx", ".vhd", ".gguf", ".safetensors", ".parquet", ".lnk", ".7z", ".gz",
    };

    public static ContentInspectionTier ClassifyPath(string? fullPath)
    {
        return ClassifyPathDetailed(fullPath).Tier;
    }

    public static (ContentInspectionTier Tier, string? Reason) ClassifyPathDetailed(string? fullPath)
    {
        if (string.IsNullOrWhiteSpace(fullPath))
        {
            return (ContentInspectionTier.Tier4HardDeny, "TIER4_EMPTY_PATH");
        }

        var segments = SplitSegmentsNormalized(fullPath);
        if (segments.Length == 0)
        {
            return (ContentInspectionTier.Tier4HardDeny, "TIER4_INVALID_PATH");
        }

        // Strict precedence #1: Tier 4 Hard Deny ALWAYS runs first before Tier 3/2/1/0.
        if (TryMatchTier4(segments, out var tier4Reason))
        {
            return (ContentInspectionTier.Tier4HardDeny, tier4Reason);
        }

        var leaf = segments[^1];

        // Non-Tier-4 #2: Specific Tier 2 manifests (must precede Tier 3/1 extensions like .json/.log/.dat).
        if (IsTier2ManifestSegments(segments))
        {
            return (ContentInspectionTier.Tier2SelectiveCensus, null);
        }

        // Non-Tier-4 #3: Tier 3 general logs/configs/archives
        var ext = Path.GetExtension(leaf);
        if (!string.IsNullOrEmpty(ext) && Tier3Extensions.Contains(ext))
        {
            return (ContentInspectionTier.Tier3StratifiedSample, null);
        }

        // Non-Tier-4 #4: Tier 1 binaries/headers
        if (!string.IsNullOrEmpty(ext) && Tier1Extensions.Contains(ext))
        {
            return (ContentInspectionTier.Tier1HeaderMagic, null);
        }

        return (ContentInspectionTier.Tier0MetadataOnly, null);
    }

    public static bool IsTier2Manifest(string fullPath)
    {
        if (string.IsNullOrWhiteSpace(fullPath))
        {
            return false;
        }

        var segments = SplitSegmentsNormalized(fullPath);
        return segments.Length > 0 &&
               !TryMatchTier4(segments, out _) &&
               IsTier2ManifestSegments(segments);
    }

    public static bool TryValidateAndNormalizeLocalPath(
        string? rawPath,
        out string canonicalPath,
        out string? errorReason)
    {
        canonicalPath = string.Empty;
        errorReason = null;

        if (string.IsNullOrWhiteSpace(rawPath) || rawPath.IndexOf('\0') >= 0)
        {
            errorReason = "ERR_INVALID_PATH";
            return false;
        }

        var replaced = rawPath.Trim().Replace('/', '\\');

        // Reject UNC paths (\\server\share, //server/share, \\?\UNC\...)
        if (replaced.StartsWith(@"\\?\UNC\", StringComparison.OrdinalIgnoreCase))
        {
            errorReason = "ERR_INVALID_PATH";
            return false;
        }

        if (replaced.StartsWith(@"\\?\", StringComparison.Ordinal))
        {
            replaced = replaced[4..];
        }
        else if (replaced.StartsWith(@"\\", StringComparison.Ordinal))
        {
            errorReason = "ERR_INVALID_PATH";
            return false;
        }

        // Reject any explicit '..' traversal segment before Path.GetFullPath resolves it away
        var rawSegments = replaced.Split('\\', StringSplitOptions.RemoveEmptyEntries);
        foreach (var seg in rawSegments)
        {
            if (seg == "..")
            {
                errorReason = "ERR_INVALID_PATH";
                return false;
            }
        }

        // Require rooted Windows drive path (e.g., C:\...)
        if (replaced.Length < 2 || !char.IsAsciiLetter(replaced[0]) || replaced[1] != ':')
        {
            errorReason = "ERR_INVALID_PATH";
            return false;
        }

        try
        {
            var full = Path.GetFullPath(replaced);
            var root = Path.GetPathRoot(full) ?? string.Empty;
            if (full.Length > root.Length)
            {
                full = full.TrimEnd('\\');
            }

            if (full.Length >= 2 && full[1] == ':')
            {
                full = char.ToUpperInvariant(full[0]) + full[1..];
            }

            canonicalPath = full;
            return true;
        }
        catch
        {
            errorReason = "ERR_INVALID_PATH";
            return false;
        }
    }

    private static string[] SplitSegmentsNormalized(string rawPath)
    {
        var s = rawPath.Trim().Replace('/', '\\');
        if (s.StartsWith(@"\\?\UNC\", StringComparison.OrdinalIgnoreCase))
        {
            s = s[8..];
        }
        else if (s.StartsWith(@"\\?\", StringComparison.Ordinal))
        {
            s = s[4..];
        }

        return s.Split('\\', StringSplitOptions.RemoveEmptyEntries);
    }

    private static bool TryMatchTier4(string[] segments, out string? reason)
    {
        bool seenWeChatRoot = false;
        bool seenTencentFiles = false;

        for (int i = 0; i < segments.Length; i++)
        {
            var seg = segments[i];
            bool isDriveSegment = i == 0 && seg.Length == 2 && seg[1] == ':';
            if (isDriveSegment)
            {
                continue;
            }

            if (Tier4ExactSegments.Contains(seg) ||
                seg.StartsWith(".env.", StringComparison.OrdinalIgnoreCase) ||
                seg.StartsWith("NTUSER.DAT.", StringComparison.OrdinalIgnoreCase))
            {
                reason = "TIER4_CREDENTIAL_OR_STORE";
                return true;
            }

            var ext = Path.GetExtension(seg);
            if (!string.IsNullOrEmpty(ext) && Tier4Extensions.Contains(ext))
            {
                reason = "TIER4_SENSITIVE_EXTENSION";
                return true;
            }

            if (i + 1 < segments.Length)
            {
                var next = segments[i + 1];

                if (seg.Equals(".codex", StringComparison.OrdinalIgnoreCase) &&
                    next.Equals("auth.json", StringComparison.OrdinalIgnoreCase))
                {
                    reason = "TIER4_CREDENTIAL_PATH";
                    return true;
                }

                // .config\gh and .docker\config.json
                if (seg.Equals(".config", StringComparison.OrdinalIgnoreCase) &&
                    next.Equals("gh", StringComparison.OrdinalIgnoreCase))
                {
                    reason = "TIER4_CREDENTIAL_PATH";
                    return true;
                }

                if (seg.Equals(".docker", StringComparison.OrdinalIgnoreCase) &&
                    next.Equals("config.json", StringComparison.OrdinalIgnoreCase))
                {
                    reason = "TIER4_CREDENTIAL_PATH";
                    return true;
                }

                // Windows DPAPI: Microsoft\Protect, Microsoft\Credentials, Microsoft\Vault
                if (seg.Equals("Microsoft", StringComparison.OrdinalIgnoreCase) &&
                    (next.Equals("Protect", StringComparison.OrdinalIgnoreCase) ||
                     next.Equals("Credentials", StringComparison.OrdinalIgnoreCase) ||
                     next.Equals("Vault", StringComparison.OrdinalIgnoreCase)))
                {
                    reason = "TIER4_DPAPI_PATH";
                    return true;
                }

                // Registry hives under Windows\System32\config\ (including RegBack) or Windows\Repair\
                if ((seg.Equals("config", StringComparison.OrdinalIgnoreCase) ||
                     seg.Equals("RegBack", StringComparison.OrdinalIgnoreCase) ||
                     seg.Equals("Repair", StringComparison.OrdinalIgnoreCase)) &&
                    RegistryHiveLeafNames.Contains(next))
                {
                    if ((i >= 1 && segments[i - 1].Equals("System32", StringComparison.OrdinalIgnoreCase)) ||
                        (i >= 1 && segments[i - 1].Equals("Windows", StringComparison.OrdinalIgnoreCase)) ||
                        (i >= 1 && segments[i - 1].Equals("config", StringComparison.OrdinalIgnoreCase)))
                    {
                        reason = "TIER4_REGISTRY_HIVE";
                        return true;
                    }
                }
            }

            // WeChat msg\* under xwechat_files / WeChat Files / wechat
            if (seenWeChatRoot && seg.Equals("msg", StringComparison.OrdinalIgnoreCase))
            {
                reason = "TIER4_IM_WECHAT_MSG";
                return true;
            }

            // QQ Tencent Files\*\FileRecv\* and Tencent Files\*\Msg3.0*.db
            if (seenTencentFiles)
            {
                if (seg.Equals("FileRecv", StringComparison.OrdinalIgnoreCase))
                {
                    reason = "TIER4_IM_QQ_FILERECV";
                    return true;
                }

                if (seg.StartsWith("Msg3.0", StringComparison.OrdinalIgnoreCase) &&
                    seg.EndsWith(".db", StringComparison.OrdinalIgnoreCase))
                {
                    reason = "TIER4_IM_QQ_MSGDB";
                    return true;
                }
            }

            if (WeChatRoots.Contains(seg))
            {
                seenWeChatRoot = true;
            }

            if (seg.Equals("Tencent Files", StringComparison.OrdinalIgnoreCase))
            {
                seenTencentFiles = true;
            }
        }

        // Bare single-segment SAM / SECURITY / SYSTEM check
        if (segments.Length == 1 && RegistryHiveLeafNames.Contains(segments[0]))
        {
            reason = "TIER4_REGISTRY_HIVE";
            return true;
        }

        reason = null;
        return false;
    }

    private static bool IsTier2ManifestSegments(string[] segments)
    {
        var leaf = segments[^1];

        // Explicit .git/HEAD and .git/config only (never .git/objects or .git/logs)
        if (segments.Length >= 2 &&
            segments[^2].Equals(".git", StringComparison.OrdinalIgnoreCase) &&
            (leaf.Equals("HEAD", StringComparison.OrdinalIgnoreCase) ||
             leaf.Equals("config", StringComparison.OrdinalIgnoreCase)))
        {
            return true;
        }

        if (Tier2ManifestNames.Contains(leaf))
        {
            return true;
        }

        if (leaf.StartsWith("README", StringComparison.OrdinalIgnoreCase))
        {
            return true;
        }

        if (leaf.StartsWith("unins", StringComparison.OrdinalIgnoreCase) &&
            leaf.EndsWith(".dat", StringComparison.OrdinalIgnoreCase))
        {
            return true;
        }

        var ext = Path.GetExtension(leaf);
        return !string.IsNullOrEmpty(ext) && Tier2ManifestExtensions.Contains(ext);
    }
}
