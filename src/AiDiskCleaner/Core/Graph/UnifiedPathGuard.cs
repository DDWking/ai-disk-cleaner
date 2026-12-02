using System.IO;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.Core.Graph;

/// <summary>
/// DP1 single authoritative path safety guard unifying all legacy path blacklists,
/// reparse/junction protection, CFAPI cloud placeholder protection, and Tier-4 secret/DB hard stops.
/// Pure, deterministic, and side-effect free (never performs disk I/O).
/// </summary>
public sealed class UnifiedPathGuard : IUnifiedPathGuard
{
    public const uint FileAttributeDirectory = 0x00000010;
    public const uint FileAttributeReparsePoint = 0x00000400;
    public const uint FileAttributeRecallOnOpen = 0x00040000;
    public const uint FileAttributeUnpinned = 0x00100000;
    public const uint FileAttributeRecallOnDataAccess = 0x00400000;

    public const uint IoReparseTagWof = 0x80000017;
    public const uint IoReparseTagOneDrive = 0x80000021;
    public const uint IoReparseTagCloudMask = 0xFFFF0000;
    public const uint IoReparseTagCloudPrefix = 0x90000000;

    public static UnifiedPathGuard Default { get; } = new();

    public string Name => nameof(UnifiedPathGuard);
    public string DisplayName => "Unified Path Guard (DP1)";

    private static readonly HashSet<string> RootSpecialManagedBuckets = new(StringComparer.OrdinalIgnoreCase)
    {
        "$recycle.bin",
        "system volume information",
        "windows.old",
        ".aidiskcleaner.quarantine",
    };

    private static readonly HashSet<string> RootBlockDeleteOnlyContainers = new(StringComparer.OrdinalIgnoreCase)
    {
        "users",
        "program files",
        "program files (x86)",
        "programdata",
        "windows",
        "perflogs",
    };

    private static readonly HashSet<string> UserProfileBlockDeleteOnlyDirs = new(StringComparer.OrdinalIgnoreCase)
    {
        "appdata",
        "desktop",
        "documents",
        "downloads",
        "pictures",
        "videos",
        "music",
        "onedrive",
        "favorites",
        "contacts",
        "saved games",
    };

    private static readonly HashSet<string> AppDataSubContainers = new(StringComparer.OrdinalIgnoreCase)
    {
        "local",
        "roaming",
        "locallow",
    };

    private static readonly HashSet<string> RootSystemHardStopEntries = new(StringComparer.OrdinalIgnoreCase)
    {
        "pagefile.sys",
        "hiberfil.sys",
        "swapfile.sys",
        "bootmgr",
        "bootnxt",
        "ntldr",
        "ntdetect.com",
        "dumpstack.log.tmp",
        "bootsect.bak",
        "recovery",
        "boot",
        "efi",
        "msocache",
        "config.msi",
        "$winreagent",
        "$windows.~bt",
        "$windows.~ws",
    };

    private static readonly HashSet<string> WindowsHardStopSubdirs = new(StringComparer.OrdinalIgnoreCase)
    {
        "winsxs",
        "system32",
        "syswow64",
        "sysarm64",
        "installer",
        "servicing",
        "assembly",
        "boot",
        "systemapps",
        "systemresources",
        "security",
        "fonts",
        "inf",
        "policydefinitions",
        "globalization",
        "driverstore",
    };

    private static readonly HashSet<string> AnywhereSystemHardStopSegments = new(StringComparer.OrdinalIgnoreCase)
    {
        "windowsapps",
        "driverstore",
        "riot vanguard",
        "easyanticheat",
        "battleye",
    };

    private static readonly HashSet<string> AnywhereSecretSubtreeSegments = new(StringComparer.OrdinalIgnoreCase)
    {
        ".ssh",
        ".gnupg",
        ".aws",
        ".kube",
    };

    private static readonly HashSet<string> SecretLeafFileNames = new(StringComparer.OrdinalIgnoreCase)
    {
        ".netrc",
        ".npmrc",
        ".pypirc",
        "id_rsa",
        "id_ed25519",
        "id_ecdsa",
        "id_dsa",
        "login data",
        "login data for account",
        "login data-journal",
        "cookies",
        "cookies-journal",
        "web data",
        "web data-journal",
        "local state",
        "logins.json",
        "key4.db",
        "cookies.sqlite",
        "cert9.db",
    };

    private static readonly HashSet<string> WeChatAnchorSegments = new(StringComparer.OrdinalIgnoreCase)
    {
        "xwechat_files",
        "wechat files",
        "xwechat",
    };

    private static readonly HashSet<string> QqAnchorSegments = new(StringComparer.OrdinalIgnoreCase)
    {
        "tencent files",
        "nt_qq",
        "qq",
    };

    public PathGuardVerdict Evaluate(
        string canonicalPath,
        uint fileAttributes = 0,
        uint reparseTag = 0,
        bool hasReparseAncestor = false)
    {
        if (!TryNormalizeLocalWindowsPath(canonicalPath, out var normalized, out var segments, out var invalidReason))
        {
            return new PathGuardVerdict(
                CanonicalPath: canonicalPath ?? string.Empty,
                Policy: PathGuardPolicy.BlockSubtree,
                MinimumRiskTier: RiskTier.T4SystemHardStop,
                MinimumContentTier: ContentInspectionTier.Tier4HardDeny,
                Reason: invalidReason,
                CanPenetrateChildren: false,
                CanDirectDelete: false,
                CanQuarantine: false);
        }

        // 1. CFAPI / OneDrive cloud placeholder check (MUST run before generic reparse point check
        //    because cloud placeholders also carry FILE_ATTRIBUTE_REPARSE_POINT 0x400).
        if (IsCloudPlaceholder(fileAttributes, reparseTag))
        {
            return new PathGuardVerdict(
                CanonicalPath: normalized,
                Policy: PathGuardPolicy.BlockedCloudPlaceholder,
                MinimumRiskTier: RiskTier.T3ProtectedAsset,
                MinimumContentTier: ContentInspectionTier.Tier4HardDeny,
                Reason: "Cloud placeholder (OneDrive/CFAPI) blocked to prevent cloud-synced deletion and hydration.",
                CanPenetrateChildren: false,
                CanDirectDelete: false,
                CanQuarantine: false);
        }

        // 2. Reparse point / junction / symlink check (exempting non-cloud WOF-compressed regular files).
        if (hasReparseAncestor)
        {
            return new PathGuardVerdict(
                CanonicalPath: normalized,
                Policy: PathGuardPolicy.BlockedReparsePoint,
                MinimumRiskTier: RiskTier.T4SystemHardStop,
                MinimumContentTier: ContentInspectionTier.Tier4HardDeny,
                Reason: "Path resides under a reparse point / junction / symlink ancestor; traversal and deletion blocked.",
                CanPenetrateChildren: false,
                CanDirectDelete: false,
                CanQuarantine: false);
        }

        if (IsBlockedReparsePoint(fileAttributes, reparseTag))
        {
            return new PathGuardVerdict(
                CanonicalPath: normalized,
                Policy: PathGuardPolicy.BlockedReparsePoint,
                MinimumRiskTier: RiskTier.T4SystemHardStop,
                MinimumContentTier: ContentInspectionTier.Tier4HardDeny,
                Reason: "Target is a non-WOF reparse point (junction, symlink, or mount point); blocked against link escape.",
                CanPenetrateChildren: false,
                CanDirectDelete: false,
                CanQuarantine: false);
        }

        // 3. Drive root (e.g. C:\, D:\) -> BlockDeleteOnly (must penetrate children).
        if (segments.Length == 1)
        {
            return BlockDeleteOnly(
                normalized,
                RiskTier.T4SystemHardStop,
                "Volume root cannot be deleted or quarantined; penetrate children instead.");
        }

        var topSegment = segments[1];

        // 4. Special OS / Vault managed buckets ($Recycle.Bin, System Volume Information, Windows.old, .AiDiskCleaner.Quarantine).
        if (RootSpecialManagedBuckets.Contains(topSegment))
        {
            var isSvi = topSegment.Equals("system volume information", StringComparison.OrdinalIgnoreCase);
            return new PathGuardVerdict(
                CanonicalPath: normalized,
                Policy: PathGuardPolicy.SpecialManagedBucket,
                MinimumRiskTier: isSvi ? RiskTier.T4SystemHardStop : RiskTier.T3ProtectedAsset,
                MinimumContentTier: isSvi ? ContentInspectionTier.Tier4HardDeny : ContentInspectionTier.Tier0MetadataOnly,
                Reason: $"Special managed bucket '{topSegment}' must only be managed via dedicated OS/Vault APIs.",
                CanPenetrateChildren: false,
                CanDirectDelete: false,
                CanQuarantine: false);
        }

        // 5. BlockSubtree: secrets, credentials, DPAPI, browser auth DBs, and IM chat databases (Tier4HardDeny).
        if (TryMatchSecretOrProtectedDb(segments, out var secretReason))
        {
            return new PathGuardVerdict(
                CanonicalPath: normalized,
                Policy: PathGuardPolicy.BlockSubtree,
                MinimumRiskTier: RiskTier.T4SystemHardStop,
                MinimumContentTier: ContentInspectionTier.Tier4HardDeny,
                Reason: secretReason,
                CanPenetrateChildren: false,
                CanDirectDelete: false,
                CanQuarantine: false);
        }

        // 6. BlockSubtree: OS critical subtrees & NTFS root metadata (T4SystemHardStop).
        if (TryMatchSystemHardStop(segments, out var systemReason))
        {
            return new PathGuardVerdict(
                CanonicalPath: normalized,
                Policy: PathGuardPolicy.BlockSubtree,
                MinimumRiskTier: RiskTier.T4SystemHardStop,
                MinimumContentTier: ContentInspectionTier.Tier0MetadataOnly,
                Reason: systemReason,
                CanPenetrateChildren: false,
                CanDirectDelete: false,
                CanQuarantine: false);
        }

        // 7. BlockDeleteOnly containers (cannot delete/quarantine container whole, MUST penetrate children).
        if (TryMatchBlockDeleteOnlyContainer(segments, out var containerRisk, out var containerReason))
        {
            return BlockDeleteOnly(normalized, containerRisk, containerReason);
        }

        // 8. Allowed leaf / standard path.
        return new PathGuardVerdict(
            CanonicalPath: normalized,
            Policy: PathGuardPolicy.Allowed,
            MinimumRiskTier: RiskTier.T1SafeRegenerable,
            MinimumContentTier: ContentInspectionTier.Tier0MetadataOnly,
            Reason: "Path is allowed for rule evaluation and tier-gated handling.",
            CanPenetrateChildren: true,
            CanDirectDelete: true,
            CanQuarantine: true);
    }

    public static bool IsCloudPlaceholder(uint fileAttributes, uint reparseTag)
    {
        if ((fileAttributes & (FileAttributeRecallOnDataAccess | FileAttributeRecallOnOpen | FileAttributeUnpinned)) != 0)
        {
            return true;
        }

        if (reparseTag != 0)
        {
            if ((reparseTag & IoReparseTagCloudMask) == IoReparseTagCloudPrefix)
            {
                return true;
            }

            if (reparseTag == IoReparseTagOneDrive)
            {
                return true;
            }
        }

        return false;
    }

    public static bool IsBlockedReparsePoint(uint fileAttributes, uint reparseTag)
    {
        bool isDirectory = (fileAttributes & FileAttributeDirectory) != 0;
        bool hasReparseAttr = (fileAttributes & FileAttributeReparsePoint) != 0;

        if (!hasReparseAttr && reparseTag == 0)
        {
            return false;
        }

        // WOF (0x80000017) transparent compression on a regular (non-directory, non-cloud) file is safe.
        if (reparseTag == IoReparseTagWof && !isDirectory && !IsCloudPlaceholder(fileAttributes, reparseTag))
        {
            return false;
        }

        return true;
    }

    internal static bool TryNormalizeLocalWindowsPath(
        string? rawPath,
        out string normalized,
        out string[] segments,
        out string errorReason)
    {
        normalized = string.Empty;
        segments = Array.Empty<string>();
        errorReason = string.Empty;

        if (string.IsNullOrWhiteSpace(rawPath))
        {
            errorReason = "Path is null or empty.";
            return false;
        }

        var trimmed = rawPath.Trim().Replace('/', '\\');

        // Reject device namespaces (\\.\, \??\) and UNC paths (\\server\share) except \\?\X:\ extended-length local paths.
        if (trimmed.StartsWith(@"\\?\", StringComparison.Ordinal))
        {
            trimmed = trimmed[4..];
            if (trimmed.StartsWith("UNC\\", StringComparison.OrdinalIgnoreCase))
            {
                errorReason = "Network UNC paths are outside local volume authority.";
                return false;
            }
        }
        else if (trimmed.StartsWith(@"\\", StringComparison.Ordinal) || trimmed.StartsWith(@"\??\", StringComparison.Ordinal))
        {
            errorReason = "Device or UNC network paths are blocked.";
            return false;
        }

        // Must be Windows drive-rooted (e.g. C:\ or C:)
        if (trimmed.Length < 2 || !char.IsAsciiLetter(trimmed[0]) || trimmed[1] != ':')
        {
            errorReason = "Non-drive-rooted or relative paths are blocked.";
            return false;
        }

        // Reject drive-relative paths like "C:foo" (must be "C:" or "C:\...")
        if (trimmed.Length >= 3 && trimmed[2] != '\\')
        {
            errorReason = "Drive-relative paths are blocked.";
            return false;
        }

        if (trimmed.Length == 2)
        {
            trimmed += "\\";
        }

        // Reject raw parent-traversal segments before GetFullPath so attempts like C:\Temp\..\Windows are caught cleanly.
        var rawParts = trimmed.Split('\\', StringSplitOptions.RemoveEmptyEntries);
        foreach (var part in rawParts)
        {
            if (part is "." or "..")
            {
                errorReason = "Path traversal segments ('.' or '..') are blocked.";
                return false;
            }
        }

        try
        {
            normalized = ReviewSignatureCodec.NormalizeCanonicalPath(trimmed);
        }
        catch (Exception ex) when (ex is ArgumentException or NotSupportedException or PathTooLongException)
        {
            errorReason = $"Malformed Windows path: {ex.Message}";
            return false;
        }

        segments = normalized.Split('\\', StringSplitOptions.RemoveEmptyEntries);
        if (segments.Length == 0 || segments[0].Length != 2 || segments[0][1] != ':')
        {
            errorReason = "Unable to parse drive root segment.";
            return false;
        }

        return true;
    }

    private static bool TryMatchSecretOrProtectedDb(string[] segments, out string reason)
    {
        reason = string.Empty;

        // 1. Anywhere secret directories: .ssh, .gnupg, .aws, .kube
        for (int i = 1; i < segments.Length; i++)
        {
            var seg = segments[i];
            if (AnywhereSecretSubtreeSegments.Contains(seg))
            {
                reason = $"Protected credential/key subtree '{seg}' is strictly off-limits (Tier-4 hard deny).";
                return true;
            }

            // .config\gh (GitHub CLI auth tokens)
            if (i + 1 < segments.Length
                && seg.Equals(".config", StringComparison.OrdinalIgnoreCase)
                && segments[i + 1].Equals("gh", StringComparison.OrdinalIgnoreCase))
            {
                reason = "Protected CLI credential subtree '.config\\gh' is strictly off-limits (Tier-4 hard deny).";
                return true;
            }

            // Microsoft\Protect (DPAPI), Microsoft\Credentials, Microsoft\Vault, Microsoft\Crypto
            if (i + 1 < segments.Length
                && seg.Equals("microsoft", StringComparison.OrdinalIgnoreCase)
                && (segments[i + 1].Equals("protect", StringComparison.OrdinalIgnoreCase)
                    || segments[i + 1].Equals("credentials", StringComparison.OrdinalIgnoreCase)
                    || segments[i + 1].Equals("vault", StringComparison.OrdinalIgnoreCase)
                    || segments[i + 1].Equals("crypto", StringComparison.OrdinalIgnoreCase)))
            {
                reason = $"Windows DPAPI/credential store 'Microsoft\\{segments[i + 1]}' is strictly off-limits (Tier-4 hard deny).";
                return true;
            }
        }

        // 2. QQ NT protected chat DB & messages (nt_msg, nt_db anywhere; Msg*.db under Tencent Files / QQ)
        bool underQq = false;
        for (int i = 1; i < segments.Length; i++)
        {
            var seg = segments[i];
            if (seg.Equals("nt_msg", StringComparison.OrdinalIgnoreCase)
                || seg.Equals("nt_db", StringComparison.OrdinalIgnoreCase))
            {
                reason = $"QQ protected chat database/message subtree '{seg}' is strictly off-limits (Tier-4 hard deny).";
                return true;
            }

            if (QqAnchorSegments.Contains(seg))
            {
                underQq = true;
            }
        }

        var leaf = segments[^1];
        if (underQq
            && leaf.StartsWith("msg", StringComparison.OrdinalIgnoreCase)
            && leaf.EndsWith(".db", StringComparison.OrdinalIgnoreCase))
        {
            reason = $"QQ chat database '{leaf}' is strictly off-limits (Tier-4 hard deny).";
            return true;
        }

        // 3. WeChat 3.x & 4.x protected chat databases & message subtrees (db_storage, msg\*, Msg\*)
        int wechatAnchorIndex = -1;
        for (int i = 1; i < segments.Length; i++)
        {
            if (WeChatAnchorSegments.Contains(segments[i]))
            {
                wechatAnchorIndex = i;
                break;
            }
        }

        if (wechatAnchorIndex >= 0)
        {
            for (int i = wechatAnchorIndex + 1; i < segments.Length; i++)
            {
                var seg = segments[i];
                if (seg.Equals("db_storage", StringComparison.OrdinalIgnoreCase))
                {
                    reason = "WeChat encrypted database subtree 'db_storage' is strictly off-limits (Tier-4 hard deny).";
                    return true;
                }

                if (seg.Equals("msg", StringComparison.OrdinalIgnoreCase))
                {
                    reason = "WeChat message & media subtree 'msg' is strictly off-limits (Tier-4 hard deny).";
                    return true;
                }
            }
        }

        // 4. Sensitive leaf credential / browser authentication database files
        if (SecretLeafFileNames.Contains(leaf))
        {
            reason = $"Protected credential or browser authentication database '{leaf}' is strictly off-limits (Tier-4 hard deny).";
            return true;
        }

        // .env / .env.local / .env.production (exclude .env.example / .env.sample / .env.template)
        if (leaf.Equals(".env", StringComparison.OrdinalIgnoreCase)
            || (leaf.StartsWith(".env.", StringComparison.OrdinalIgnoreCase)
                && !leaf.EndsWith(".example", StringComparison.OrdinalIgnoreCase)
                && !leaf.EndsWith(".sample", StringComparison.OrdinalIgnoreCase)
                && !leaf.EndsWith(".template", StringComparison.OrdinalIgnoreCase)))
        {
            reason = $"Environment secret file '{leaf}' is strictly off-limits (Tier-4 hard deny).";
            return true;
        }

        return false;
    }

    private static bool TryMatchSystemHardStop(string[] segments, out string reason)
    {
        reason = string.Empty;
        var top = segments[1];

        // Root NTFS metadata ($MFT, $LogFile, $Extend, etc.; $Recycle.Bin already handled as SpecialManagedBucket)
        if (top.StartsWith('$'))
        {
            reason = $"NTFS/OS root metadata '{top}' is strictly off-limits.";
            return true;
        }

        // Root system files & boot/recovery folders
        if (RootSystemHardStopEntries.Contains(top))
        {
            reason = $"System root component '{top}' is strictly off-limits.";
            return true;
        }

        // Windows\<critical> (WinSxS, System32, SysWOW64, Installer, Servicing, Assembly, etc.)
        if (top.Equals("windows", StringComparison.OrdinalIgnoreCase) && segments.Length >= 3)
        {
            if (WindowsHardStopSubdirs.Contains(segments[2]))
            {
                reason = $"Windows critical subtree 'Windows\\{segments[2]}' is strictly off-limits.";
                return true;
            }
        }

        // ProgramData\Package Cache & ProgramData\Microsoft\Windows Defender
        if (top.Equals("programdata", StringComparison.OrdinalIgnoreCase) && segments.Length >= 3)
        {
            if (segments[2].Equals("package cache", StringComparison.OrdinalIgnoreCase))
            {
                reason = "Windows installer 'ProgramData\\Package Cache' is required for repair/uninstall and strictly off-limits.";
                return true;
            }

            if (segments.Length >= 4
                && segments[2].Equals("microsoft", StringComparison.OrdinalIgnoreCase)
                && segments[3].Equals("windows defender", StringComparison.OrdinalIgnoreCase))
            {
                reason = "Tamper-protected 'Windows Defender' subtree is strictly off-limits.";
                return true;
            }
        }

        // Anywhere hard-stop segments (WindowsApps, DriverStore, anti-cheat drivers)
        for (int i = 1; i < segments.Length; i++)
        {
            if (AnywhereSystemHardStopSegments.Contains(segments[i]))
            {
                reason = $"Protected system/security subtree '{segments[i]}' is strictly off-limits.";
                return true;
            }
        }

        return false;
    }

    private static bool TryMatchBlockDeleteOnlyContainer(
        string[] segments,
        out RiskTier minimumRiskTier,
        out string reason)
    {
        minimumRiskTier = RiskTier.T4SystemHardStop;
        reason = string.Empty;

        var top = segments[1];

        // Depth 2: X:\Users, X:\Program Files, X:\Program Files (x86), X:\ProgramData, X:\Windows, X:\PerfLogs
        if (segments.Length == 2 && RootBlockDeleteOnlyContainers.Contains(top))
        {
            reason = $"Root container '{top}' cannot be deleted whole; scanner and rules must penetrate children.";
            return true;
        }

        // X:\Windows\SoftwareDistribution (container only; Download child is allowed)
        if (segments.Length == 3
            && top.Equals("windows", StringComparison.OrdinalIgnoreCase)
            && segments[2].Equals("softwaredistribution", StringComparison.OrdinalIgnoreCase))
        {
            reason = "Container 'Windows\\SoftwareDistribution' cannot be deleted whole; inspect 'Download' child instead.";
            return true;
        }

        if (top.Equals("users", StringComparison.OrdinalIgnoreCase))
        {
            // Depth 3: X:\Users\<user>
            if (segments.Length == 3)
            {
                minimumRiskTier = RiskTier.T3ProtectedAsset;
                reason = "User profile root cannot be deleted whole; scanner and rules must penetrate children.";
                return true;
            }

            // Depth 4: X:\Users\<user>\AppData, Desktop, Documents, Downloads, Pictures, Videos, Music, OneDrive
            if (segments.Length == 4 && UserProfileBlockDeleteOnlyDirs.Contains(segments[3]))
            {
                minimumRiskTier = segments[3].Equals("appdata", StringComparison.OrdinalIgnoreCase)
                    ? RiskTier.T4SystemHardStop
                    : RiskTier.T3ProtectedAsset;
                reason = $"User container '{segments[3]}' cannot be deleted whole; penetrate children instead.";
                return true;
            }

            // Depth 5: X:\Users\<user>\AppData\{Local,Roaming,LocalLow}
            if (segments.Length == 5
                && segments[3].Equals("appdata", StringComparison.OrdinalIgnoreCase)
                && AppDataSubContainers.Contains(segments[4]))
            {
                minimumRiskTier = RiskTier.T4SystemHardStop;
                reason = $"AppData container 'AppData\\{segments[4]}' cannot be deleted whole; penetrate children instead.";
                return true;
            }

            // Depth 6: X:\Users\<user>\AppData\Local\Packages (UWP container root)
            if (segments.Length == 6
                && segments[3].Equals("appdata", StringComparison.OrdinalIgnoreCase)
                && segments[4].Equals("local", StringComparison.OrdinalIgnoreCase)
                && segments[5].Equals("packages", StringComparison.OrdinalIgnoreCase))
            {
                minimumRiskTier = RiskTier.T4SystemHardStop;
                reason = "UWP container 'AppData\\Local\\Packages' cannot be deleted whole; penetrate children instead.";
                return true;
            }
        }

        return false;
    }

    private static PathGuardVerdict BlockDeleteOnly(string normalizedPath, RiskTier minimumRiskTier, string reason)
    {
        return new PathGuardVerdict(
            CanonicalPath: normalizedPath,
            Policy: PathGuardPolicy.BlockDeleteOnly,
            MinimumRiskTier: minimumRiskTier,
            MinimumContentTier: ContentInspectionTier.Tier0MetadataOnly,
            Reason: reason,
            CanPenetrateChildren: true,
            CanDirectDelete: false,
            CanQuarantine: false);
    }
}
