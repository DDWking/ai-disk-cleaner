using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Graph;
using AiDiskCleaner.Services;
using Microsoft.Win32.SafeHandles;

namespace AiDiskCleaner.Core.Execution;

/// <summary>
/// Result of Gate 3 hard-fence evaluation on a target path, its ancestor chain, or its descendants.
/// </summary>
public sealed record PathFenceResult(
    bool IsAllowed,
    string CanonicalPath,
    string Reason)
{
    public static PathFenceResult Allow(string canonicalPath)
        => new(true, canonicalPath, "Allowed");

    public static PathFenceResult Block(string canonicalPath, string reason)
        => new(false, canonicalPath, reason);
}

/// <summary>
/// Gate 3 hard fence enforcing system root blacklists, mapped network drive rejection,
/// ancestor &amp; target reparse-point non-traversal, protected descendant scanning,
/// and CFAPI cloud placeholder protection.
/// </summary>
public interface IExecutionPathFence
{
    PathFenceResult Evaluate(string rawPath, ExecutorAction action);
    PathFenceResult CheckAncestorsOnly(string rawPath);
    PathFenceResult CheckProtectedDescendants(string canonicalDir, ExecutorAction action, CancellationToken ct = default);
    string? GetProtectedDescendantReason(string path, uint attributes, uint reparseTag);
}

/// <summary>
/// Default DP7 path fence combining strict OS/user-root protection, legacy <see cref="ProtectedPaths"/>
/// hard blocks, local fixed/removable drive checks, live filesystem ancestor reparse-point walking,
/// protected descendant preflight, CFAPI cloud attribute checks, and optional Track 2
/// <see cref="IUnifiedPathGuard"/> delegation.
/// </summary>
public sealed class ExecutionPathFence : IExecutionPathFence
{
    private const string QuarantineVaultDirName = ".AiDiskCleaner.Quarantine";

    private static readonly HashSet<string> BlockedDriveRootContainers = new(StringComparer.OrdinalIgnoreCase)
    {
        "Windows",
        "Program Files",
        "Program Files (x86)",
        "ProgramData",
        "Users",
        "Documents and Settings",
        "Recovery",
        "Boot",
        "EFI",
        "System Volume Information",
        "$Recycle.Bin",
        "Windows.old",
        "PerfLogs",
        "MSOCache",
        "Config.Msi",
        "$WinREAgent",
        "$Windows.~BT",
        "$Windows.~WS",
    };

    private static readonly HashSet<string> BlockedSubtreeTopFolders = new(StringComparer.OrdinalIgnoreCase)
    {
        "Windows",
        "System32",
        "SysWOW64",
        "WinSxS",
        "System Volume Information",
        "$Recycle.Bin",
        "Recovery",
        "Boot",
        "EFI",
        "Config.Msi",
        "Windows.old",
        "MSOCache",
        "$WinREAgent",
    };

    private static readonly HashSet<string> BlockedSensitiveAnySegment = new(StringComparer.OrdinalIgnoreCase)
    {
        ".ssh",
        ".gnupg",
        "System32",
        "SysWOW64",
        "WinSxS",
        "WindowsApps",
        "Windows.old",
        "$Recycle.Bin",
        "System Volume Information",
        QuarantineVaultDirName,
    };

    private static readonly HashSet<string> BlockedUserRootFolders = new(StringComparer.OrdinalIgnoreCase)
    {
        "AppData",
        "Desktop",
        "Documents",
        "Downloads",
        "Pictures",
        "Videos",
        "Music",
        "Favorites",
        "Contacts",
        "OneDrive",
        "NTUSER.DAT",
    };

    private static readonly HashSet<string> BlockedAppDataContainers = new(StringComparer.OrdinalIgnoreCase)
    {
        "Local",
        "LocalLow",
        "Roaming",
    };

    private readonly IUnifiedPathGuard _unifiedPathGuard;

    public ExecutionPathFence(IUnifiedPathGuard? unifiedPathGuard = null)
    {
        _unifiedPathGuard = unifiedPathGuard ?? UnifiedPathGuard.Default;
    }

    public PathFenceResult Evaluate(string rawPath, ExecutorAction action)
    {
        if (!TryValidateAndCanonicalize(rawPath, out var canonical, out var syntaxError))
        {
            return PathFenceResult.Block(rawPath ?? string.Empty, syntaxError);
        }

        // Reject mapped network drives, CD-ROM, and non-local volumes
        var driveRoot = canonical[..3];
        if (!ExecutionNative.IsLocalFixedOrRemovableDrive(driveRoot))
        {
            return PathFenceResult.Block(canonical, $"Non-local or unsupported drive '{driveRoot}' (mapped network shares are blocked).");
        }

        // Static hard-fence rules (drive roots, OS trees, ProtectedPaths hard blocks, Users, AppData, .ssh, etc.)
        var staticReason = EvaluateStaticHardFence(canonical);
        if (staticReason is not null)
        {
            return PathFenceResult.Block(canonical, staticReason);
        }

        // Live ancestor reparse & cloud walk from drive root down to immediate parent
        var ancestorCheck = WalkAncestors(canonical);
        if (!ancestorCheck.IsAllowed)
        {
            return ancestorCheck;
        }

        // Live target attribute & reparse/cloud check
        uint targetAttrs = 0;
        uint targetReparseTag = 0;
        if (ExecutionNative.TryGetAttributes(canonical, out var attrs, out var err))
        {
            targetAttrs = attrs;
            if ((attrs & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0)
            {
                ExecutionNative.TryGetReparseTag(canonical, out targetReparseTag);
                if (ExecutionNative.IsCloudReparseTag(targetReparseTag))
                {
                    return PathFenceResult.Block(canonical, "Target is a CFAPI/OneDrive cloud reparse placeholder.");
                }

                return PathFenceResult.Block(canonical, "Target is a reparse point (junction, symlink, or mount point).");
            }

            if (ExecutionNative.IsCloudPlaceholderAttributes(attrs))
            {
                return PathFenceResult.Block(canonical, "Target has CFAPI cloud placeholder attributes (0x400000 / 0x40000).");
            }
        }
        else if (err is not (ExecutionNative.ERROR_FILE_NOT_FOUND or ExecutionNative.ERROR_PATH_NOT_FOUND))
        {
            return PathFenceResult.Block(canonical, $"Cannot inspect target path attributes (Win32 {err}).");
        }

        var verdict = _unifiedPathGuard.Evaluate(canonical, targetAttrs, targetReparseTag);
        if (verdict.Policy != PathGuardPolicy.Allowed)
        {
            return PathFenceResult.Block(canonical, $"UnifiedPathGuard blocked ({verdict.Policy}): {verdict.Reason}");
        }

        if (action == ExecutorAction.DirectDelete && !verdict.CanDirectDelete)
        {
            return PathFenceResult.Block(canonical, $"UnifiedPathGuard forbids DirectDelete: {verdict.Reason}");
        }

        if (action == ExecutorAction.QuarantineVault && !verdict.CanQuarantine)
        {
            return PathFenceResult.Block(canonical, $"UnifiedPathGuard forbids QuarantineVault: {verdict.Reason}");
        }

        return PathFenceResult.Allow(canonical);
    }

    public PathFenceResult CheckAncestorsOnly(string rawPath)
    {
        if (!TryValidateAndCanonicalize(rawPath, out var canonical, out var syntaxError))
        {
            return PathFenceResult.Block(rawPath ?? string.Empty, syntaxError);
        }

        var driveRoot = canonical[..3];
        if (!ExecutionNative.IsLocalFixedOrRemovableDrive(driveRoot))
        {
            return PathFenceResult.Block(canonical, $"Non-local or unsupported drive '{driveRoot}'.");
        }

        var staticReason = EvaluateStaticHardFence(canonical);
        if (staticReason is not null)
        {
            return PathFenceResult.Block(canonical, staticReason);
        }

        return WalkAncestors(canonical);
    }

    public PathFenceResult CheckProtectedDescendants(string canonicalDir, ExecutorAction action, CancellationToken ct = default)
    {
        ct.ThrowIfCancellationRequested();
        if (!ExecutionNative.TryGetAttributes(canonicalDir, out var rootAttrs, out var attrError))
        {
            return PathFenceResult.Block(canonicalDir, $"Cannot inspect directory attributes (Win32 {attrError}).");
        }

        if ((rootAttrs & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0 || ExecutionNative.IsCloudPlaceholderAttributes(rootAttrs))
        {
            return PathFenceResult.Block(canonicalDir, "Target is a reparse point or cloud placeholder.");
        }

        if ((rootAttrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) == 0)
        {
            return PathFenceResult.Allow(canonicalDir);
        }

        var dirs = new Stack<string>();
        dirs.Push(ExecutionNative.ToExtendedPath(canonicalDir));

        while (dirs.Count > 0)
        {
            ct.ThrowIfCancellationRequested();
            var extDir = dirs.Pop();
            var pattern = extDir.EndsWith('\\') ? extDir + "*" : extDir + @"\*";
            var handle = ExecutionNative.FindFirstFileW(pattern, out var data);
            if (handle == ExecutionNative.INVALID_HANDLE_VALUE)
            {
                var err = Marshal.GetLastWin32Error();
                if (err != ExecutionNative.ERROR_FILE_NOT_FOUND && err != ExecutionNative.ERROR_NO_MORE_FILES)
                {
                    return PathFenceResult.Block(
                        canonicalDir,
                        $"Cannot enumerate '{ExecutionNative.StripExtendedPrefix(extDir)}' (Win32 {err}).");
                }

                continue;
            }

            try
            {
                do
                {
                    ct.ThrowIfCancellationRequested();
                    var name = data.cFileName;
                    if (name == "." || name == "..")
                    {
                        continue;
                    }

                    var childExt = extDir.EndsWith('\\') ? extDir + name : extDir + "\\" + name;
                    var childCanonical = ExecutionNative.StripExtendedPrefix(childExt);
                    var childAttrs = data.dwFileAttributes;

                    var reason = GetProtectedDescendantReason(childCanonical, childAttrs, data.dwReserved0);
                    if (reason is not null)
                    {
                        return PathFenceResult.Block(canonicalDir, $"Directory contains protected descendant '{childCanonical}': {reason}");
                    }

                    // Recurse only into real non-reparse directories (never follow child junctions/symlinks)
                    if ((childAttrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) != 0 &&
                        (childAttrs & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) == 0)
                    {
                        dirs.Push(childExt);
                    }
                }
                while (ExecutionNative.FindNextFileW(handle, out data));
                var endError = Marshal.GetLastWin32Error();
                if (endError != ExecutionNative.ERROR_NO_MORE_FILES)
                {
                    return PathFenceResult.Block(canonicalDir, $"Incomplete enumeration of '{ExecutionNative.StripExtendedPrefix(extDir)}' (Win32 {endError}).");
                }
            }
            finally
            {
                ExecutionNative.FindClose(handle);
            }
        }

        return PathFenceResult.Allow(canonicalDir);
    }

    public string? GetProtectedDescendantReason(string path, uint attributes, uint reparseTag)
    {
        if (ExecutionNative.IsCloudPlaceholderAttributes(attributes) ||
            (attributes & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0 && ExecutionNative.IsCloudReparseTag(reparseTag))
        {
            return "Cloud placeholder.";
        }

        // Plain child links may be unlinked without following them. Their names still obey the same policy as files.
        var staticReason = EvaluateStaticHardFence(path);
        if (staticReason is not null) return staticReason;
        var verdict = _unifiedPathGuard.Evaluate(path, attributes & ~ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT);
        return verdict.Policy != PathGuardPolicy.Allowed ? verdict.Reason : null;
    }

    internal static bool TryValidateAndCanonicalize(string? rawPath, out string canonical, out string error)
    {
        canonical = string.Empty;
        error = string.Empty;

        if (string.IsNullOrWhiteSpace(rawPath))
        {
            error = "Path is empty.";
            return false;
        }

        var trimmed = rawPath.Trim();
        var normalizedSlashes = trimmed.Replace('/', '\\');

        // Strip recognized Win32 extended local-drive prefix (\\?\C:\...) BEFORE wildcard '?' validation
        string withoutExt;
        if (normalizedSlashes.StartsWith(@"\\?\", StringComparison.Ordinal))
        {
            var afterPrefix = normalizedSlashes[4..];
            if (afterPrefix.Length < 3 || !char.IsAsciiLetter(afterPrefix[0]) || afterPrefix[1] != ':' || afterPrefix[2] != '\\')
            {
                error = "Non-drive extended device or UNC namespace paths are blocked.";
                return false;
            }

            withoutExt = afterPrefix;
        }
        else
        {
            withoutExt = normalizedSlashes;
        }

        // Reject control characters and wildcards on the remaining local path
        foreach (var ch in withoutExt)
        {
            if (char.IsControl(ch) || ch is '*' or '?')
            {
                error = "Path contains forbidden control or wildcard characters.";
                return false;
            }
        }

        if (withoutExt.StartsWith(@"\\", StringComparison.Ordinal))
        {
            error = "UNC and device namespace paths are blocked.";
            return false;
        }

        if (withoutExt.Length < 3 || !char.IsAsciiLetter(withoutExt[0]) || withoutExt[1] != ':' || withoutExt[2] != '\\')
        {
            error = "Path must be a fully qualified local drive path (e.g. C:\\...).";
            return false;
        }

        // Reject alternate data streams (colon anywhere after drive specifier)
        if (withoutExt.IndexOf(':', 2) >= 0)
        {
            error = "Alternate data stream paths are blocked.";
            return false;
        }

        // Reject explicit parent-directory traversal segments
        var rawSegments = withoutExt.Split('\\', StringSplitOptions.RemoveEmptyEntries);
        foreach (var seg in rawSegments)
        {
            if (seg == "..")
            {
                error = "Relative parent traversal ('..') segments are forbidden.";
                return false;
            }
        }

        try
        {
            canonical = ReviewSignatureCodec.NormalizeCanonicalPath(withoutExt);
        }
        catch (Exception ex) when (ex is ArgumentException or NotSupportedException or PathTooLongException)
        {
            error = "Invalid Windows path: " + ex.Message;
            return false;
        }

        if (canonical.Length < 3 || !char.IsAsciiLetter(canonical[0]) || canonical[1] != ':' || canonical[2] != '\\')
        {
            error = "Normalized path is not a local drive path.";
            return false;
        }

        return true;
    }

    internal static string? EvaluateStaticHardFence(string canonical)
    {
        var segments = canonical.Split('\\', StringSplitOptions.RemoveEmptyEntries);

        // Drive root (e.g. "C:\")
        if (segments.Length <= 1)
        {
            return "Drive root cannot be targeted for cleanup.";
        }

        // Preserve all existing hard blocks enforced by ProtectedPaths.Classify
        // (root boot files, pagefile/hiberfil/swapfile, WindowsApps, Windows.old, SysWOW64, etc.)
        var legacyGuard = ProtectedPaths.Classify(canonical);
        if (legacyGuard.Guard == PathGuard.Blocked)
        {
            return $"Blocked by ProtectedPaths hard policy ({legacyGuard.Tech}).";
        }

        var top = segments[1];

        // NTFS system metadata directly under drive root ($MFT, $Recycle.Bin, $Extend, ...)
        if (segments.Length == 2 && top.StartsWith('$'))
        {
            return $"NTFS root metadata entry '{top}' is protected.";
        }

        // Entire OS subtrees blocked at any depth (Windows, System32, WinSxS, Recovery, $Recycle.Bin, Windows.old, ...)
        if (BlockedSubtreeTopFolders.Contains(top))
        {
            return $"Protected OS subtree '{top}' is blocked.";
        }

        // Top-level system/program/user containers themselves cannot be deleted whole
        if (segments.Length == 2 && BlockedDriveRootContainers.Contains(top))
        {
            return $"Protected root container '{top}' cannot be targeted whole.";
        }

        // Sensitive segments blocked anywhere in the path (.ssh, .gnupg, System32, WinSxS, WindowsApps, .AiDiskCleaner.Quarantine, ...)
        for (var i = 1; i < segments.Length; i++)
        {
            if (BlockedSensitiveAnySegment.Contains(segments[i]))
            {
                return $"Protected path segment '{segments[i]}' is blocked.";
            }
        }

        // ProgramData critical subtrees
        if (segments.Length >= 3 && top.Equals("ProgramData", StringComparison.OrdinalIgnoreCase))
        {
            if (segments[2].Equals("Package Cache", StringComparison.OrdinalIgnoreCase))
            {
                return "Protected subtree 'ProgramData\\Package Cache' is blocked.";
            }

            if (segments.Length >= 4 &&
                segments[2].Equals("Microsoft", StringComparison.OrdinalIgnoreCase) &&
                (segments[3].Equals("Crypto", StringComparison.OrdinalIgnoreCase) ||
                 segments[3].Equals("Protect", StringComparison.OrdinalIgnoreCase)))
            {
                return $"Protected DPAPI/Crypto subtree 'ProgramData\\Microsoft\\{segments[3]}' is blocked.";
            }
        }

        // Users\<u> and critical user profile containers
        if (top.Equals("Users", StringComparison.OrdinalIgnoreCase))
        {
            // C:\Users\<u>
            if (segments.Length == 3)
            {
                return "User profile root directory cannot be targeted.";
            }

            if (segments.Length == 4 && BlockedUserRootFolders.Contains(segments[3]))
            {
                return $"Protected user root container '{segments[3]}' cannot be targeted whole.";
            }

            if (segments.Length >= 4 && segments[3].Equals("AppData", StringComparison.OrdinalIgnoreCase))
            {
                // C:\Users\<u>\AppData\{Local|LocalLow|Roaming}
                if (segments.Length == 5 && BlockedAppDataContainers.Contains(segments[4]))
                {
                    return $"Protected AppData container 'AppData\\{segments[4]}' cannot be targeted whole.";
                }

                // C:\Users\<u>\AppData\Local\Temp (container itself cannot be deleted whole; children inside Temp are allowed)
                if (segments.Length == 6 &&
                    segments[4].Equals("Local", StringComparison.OrdinalIgnoreCase) &&
                    segments[5].Equals("Temp", StringComparison.OrdinalIgnoreCase))
                {
                    return "Protected Temp container directory itself cannot be deleted whole.";
                }

                // Sensitive DPAPI / Credentials / Vault subtrees inside AppData
                if (segments.Length >= 7 &&
                    segments[5].Equals("Microsoft", StringComparison.OrdinalIgnoreCase) &&
                    (segments[6].Equals("Protect", StringComparison.OrdinalIgnoreCase) ||
                     segments[6].Equals("Credentials", StringComparison.OrdinalIgnoreCase) ||
                     segments[6].Equals("Crypto", StringComparison.OrdinalIgnoreCase) ||
                     segments[6].Equals("Vault", StringComparison.OrdinalIgnoreCase)))
                {
                    return $"Protected Windows credential subtree 'Microsoft\\{segments[6]}' is blocked.";
                }
            }
        }

        return null;
    }

    internal static PathFenceResult WalkAncestors(string canonical)
    {
        var segments = canonical.Split('\\', StringSplitOptions.RemoveEmptyEntries);
        if (segments.Length <= 2)
        {
            return PathFenceResult.Allow(canonical);
        }

        var current = segments[0]; // e.g. "C:"
        for (var i = 1; i < segments.Length - 1; i++)
        {
            current = current + "\\" + segments[i];
            if (!ExecutionNative.TryGetAttributes(current, out var attrs, out var err))
            {
                if (err is not (ExecutionNative.ERROR_FILE_NOT_FOUND or ExecutionNative.ERROR_PATH_NOT_FOUND))
                {
                    return PathFenceResult.Block(canonical, $"Cannot inspect ancestor '{current}' (Win32 {err}).");
                }

                continue;
            }

            if ((attrs & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0)
            {
                return PathFenceResult.Block(
                    canonical,
                    $"Ancestor directory '{current}' is a reparse point (junction/symlink escape blocked).");
            }

            if (ExecutionNative.IsCloudPlaceholderAttributes(attrs))
            {
                return PathFenceResult.Block(
                    canonical,
                    $"Ancestor directory '{current}' is a CFAPI cloud placeholder.");
            }
        }

        return PathFenceResult.Allow(canonical);
    }
}

/// <summary>
/// Allocation accounting summary supporting hard-link deduplication and exclusive reclaimable calculation.
/// </summary>
public readonly record struct AllocationMeasurement(
    long DedupedAllocatedBytes,
    long ExclusiveFreeableBytes);

/// <summary>
/// Reparse-safe, handle-anchored, cloud-safe filesystem measurement, deletion, and enumeration utilities.
/// NEVER recurses into child junctions/symlinks, pins open directory handles without FILE_SHARE_DELETE
/// during traversal to block TOCTOU directory-to-junction swaps, and NEVER hydrates CFAPI placeholders.
/// </summary>
public static class SafeFileOperations
{
    private sealed class AnchoredDirFrame : IDisposable
    {
        public string ExtendedPath { get; }
        public string VerifiedFinalPath { get; }
        public uint Attributes { get; }
        public SafeFileHandle Handle { get; }
        public Queue<string> PendingChildDirs { get; } = new();
        public bool Enumerated { get; set; }

        public AnchoredDirFrame(string extendedPath, string verifiedFinalPath, uint attributes, SafeFileHandle handle)
        {
            ExtendedPath = extendedPath;
            VerifiedFinalPath = verifiedFinalPath;
            Attributes = attributes;
            Handle = handle;
        }

        public void Dispose() => Handle.Dispose();
    }

    /// <summary>
    /// Recursively deletes a file or directory tree WITHOUT ever traversing into child reparse points
    /// and while holding verified directory handles (without FILE_SHARE_DELETE) on every active ancestor
    /// in the traversal stack to prevent TOCTOU directory-to-junction substitution.
    /// </summary>
    public static void SafeDeleteNoReparse(string canonicalPath, CancellationToken ct = default, IExecutionPathFence? pathFence = null)
    {
        ct.ThrowIfCancellationRequested();
        var extendedRoot = ExecutionNative.ToExtendedPath(canonicalPath);
        if (pathFence is not null)
        {
            var verdict = pathFence.Evaluate(canonicalPath, ExecutorAction.DirectDelete);
            if (!verdict.IsAllowed) throw new IOException(verdict.Reason);
        }

        if (!ExecutionNative.TryGetAttributes(canonicalPath, out var rootAttrs, out var err))
        {
            if (err is ExecutionNative.ERROR_FILE_NOT_FOUND or ExecutionNative.ERROR_PATH_NOT_FOUND)
            {
                return;
            }

            throw new IOException($"Failed to inspect '{canonicalPath}': Win32 error {err}.", new Win32Exception(err));
        }

        if (ExecutionNative.IsCloudPlaceholderAttributes(rootAttrs))
        {
            throw new IOException($"Refused to delete CFAPI cloud placeholder '{canonicalPath}'.");
        }

        if ((rootAttrs & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0)
        {
            if (pathFence is not null) throw new IOException($"Refused to delete reparse target '{canonicalPath}'.");
            UnlinkReparseEntry(extendedRoot, rootAttrs);
            return;
        }

        if ((rootAttrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) == 0)
        {
            DeleteRegularFile(extendedRoot);
            return;
        }

        // Open and anchor the root directory handle without FILE_SHARE_DELETE so it cannot be swapped mid-delete.
        var rootFrame = OpenAnchoredDirectory(extendedRoot, expectedParentFinalPath: null, expectedChildName: null);
        if (rootFrame is null)
        {
            return;
        }

        var stack = new Stack<AnchoredDirFrame>();
        stack.Push(rootFrame);

        try
        {
            while (stack.Count > 0)
            {
                ct.ThrowIfCancellationRequested();
                var current = stack.Peek();

                if (!current.Enumerated)
                {
                    current.Enumerated = true;
                    EnumerateAndDeleteImmediateChildren(current, ct, pathFence);
                }

                if (current.PendingChildDirs.Count > 0)
                {
                    var childName = current.PendingChildDirs.Dequeue();
                    var childExt = current.ExtendedPath.EndsWith('\\')
                        ? current.ExtendedPath + childName
                        : current.ExtendedPath + "\\" + childName;

                    var childFrame = OpenAnchoredDirectory(childExt, current.VerifiedFinalPath, childName);
                    if (childFrame is not null)
                    {
                        stack.Push(childFrame);
                    }

                    continue;
                }

                // All children deleted: release the anchor handle immediately before removing the empty directory.
                stack.Pop();
                var pathToRemove = current.ExtendedPath;
                var attrsToRemove = current.Attributes;
                current.Dispose();
                RemoveRegularDirectory(pathToRemove, attrsToRemove);
            }
        }
        finally
        {
            while (stack.Count > 0)
            {
                stack.Pop().Dispose();
            }
        }
    }

    /// <summary>
    /// Measures hard-link-deduplicated physical NTFS allocated bytes of a file or directory
    /// without following reparse points and without hydrating CFAPI cloud placeholders.
    /// </summary>
    public static long SafeMeasureAllocatedBytes(string canonicalPath, CancellationToken ct = default)
        => SafeMeasureAllocation(canonicalPath, ct).DedupedAllocatedBytes;

    /// <summary>
    /// Measures both hard-link-deduplicated allocated bytes and exclusive freeable bytes
    /// (counting only files whose entire link count is contained within <paramref name="canonicalPath"/>).
    /// </summary>
    public static AllocationMeasurement SafeMeasureAllocation(string canonicalPath, CancellationToken ct = default)
    {
        ct.ThrowIfCancellationRequested();
        if (!ExecutionNative.TryGetAttributes(canonicalPath, out var rootAttrs, out _))
        {
            return default;
        }

        if ((rootAttrs & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0 ||
            ExecutionNative.IsCloudPlaceholderAttributes(rootAttrs))
        {
            return default;
        }

        var extendedRoot = ExecutionNative.ToExtendedPath(canonicalPath);
        if ((rootAttrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) == 0)
        {
            long logical = 0;
            try
            {
                logical = new FileInfo(canonicalPath).Length;
            }
            catch
            {
                // fallback
            }

            ExecutionNative.TryGetPhysicalFileAllocation(
                extendedRoot,
                logical,
                out var alloc,
                out _,
                out _,
                out var links);

            return new AllocationMeasurement(alloc, links <= 1 ? alloc : 0L);
        }

        // Track (VolumeSerial, FileIndex) -> (AllocationBytes, LinkCount, SeenLinksInSubtree)
        var trackedFiles = new Dictionary<(uint VolSerial, ulong FileIndex), (long Alloc, uint LinkCount, int Seen)>();
        long untrackedFallbackBytes = 0;

        var dirs = new Stack<string>();
        dirs.Push(extendedRoot);

        while (dirs.Count > 0)
        {
            ct.ThrowIfCancellationRequested();
            var dir = dirs.Pop();
            var pattern = dir.EndsWith('\\') ? dir + "*" : dir + @"\*";
            var handle = ExecutionNative.FindFirstFileW(pattern, out var data);
            if (handle == ExecutionNative.INVALID_HANDLE_VALUE)
            {
                continue;
            }

            try
            {
                do
                {
                    ct.ThrowIfCancellationRequested();
                    var name = data.cFileName;
                    if (name == "." || name == "..")
                    {
                        continue;
                    }

                    var attrs = data.dwFileAttributes;
                    if ((attrs & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0 ||
                        ExecutionNative.IsCloudPlaceholderAttributes(attrs))
                    {
                        continue;
                    }

                    var child = dir.EndsWith('\\') ? dir + name : dir + "\\" + name;
                    if ((attrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) != 0)
                    {
                        dirs.Push(child);
                    }
                    else
                    {
                        var logical = ((long)data.nFileSizeHigh << 32) | data.nFileSizeLow;
                        if (ExecutionNative.TryGetPhysicalFileAllocation(
                                child,
                                logical,
                                out var alloc,
                                out var volSerial,
                                out var fileIndex,
                                out var linkCount) &&
                            (volSerial != 0 || fileIndex != 0))
                        {
                            var key = (volSerial, fileIndex);
                            if (trackedFiles.TryGetValue(key, out var existing))
                            {
                                trackedFiles[key] = (existing.Alloc, existing.LinkCount, existing.Seen + 1);
                            }
                            else
                            {
                                trackedFiles[key] = (alloc, linkCount, 1);
                            }
                        }
                        else
                        {
                            untrackedFallbackBytes += alloc;
                        }
                    }
                }
                while (ExecutionNative.FindNextFileW(handle, out data));
            }
            finally
            {
                ExecutionNative.FindClose(handle);
            }
        }

        long deduped = untrackedFallbackBytes;
        long exclusive = untrackedFallbackBytes;
        foreach (var entry in trackedFiles.Values)
        {
            deduped += entry.Alloc;
            if (entry.Seen >= entry.LinkCount)
            {
                exclusive += entry.Alloc;
            }
        }

        return new AllocationMeasurement(deduped, exclusive);
    }

    /// <summary>
    /// Streams all regular (non-reparse, non-cloud) file paths inside a target file or directory
    /// Signals incomplete inspection if enumeration fails or the file limit is exceeded.
    /// </summary>
    public static IReadOnlyList<string> CollectRegularFilesForLockProbe(
        string canonicalPath,
        int maxFiles,
        out bool incomplete,
        CancellationToken ct = default)
    {
        incomplete = false;
        var results = new List<string>();
        if (maxFiles <= 0 || !ExecutionNative.TryGetAttributes(canonicalPath, out var rootAttrs, out _))
        {
            incomplete = true;
            return results;
        }

        if ((rootAttrs & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0 ||
            ExecutionNative.IsCloudPlaceholderAttributes(rootAttrs))
        {
            incomplete = true;
            return results;
        }

        if ((rootAttrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) == 0)
        {
            results.Add(canonicalPath);
            return results;
        }

        var dirs = new Stack<string>();
        dirs.Push(ExecutionNative.ToExtendedPath(canonicalPath));

        while (dirs.Count > 0)
        {
            ct.ThrowIfCancellationRequested();
            var dir = dirs.Pop();
            var pattern = dir.EndsWith('\\') ? dir + "*" : dir + @"\*";
            var handle = ExecutionNative.FindFirstFileW(pattern, out var data);
            if (handle == ExecutionNative.INVALID_HANDLE_VALUE)
            {
                var error = Marshal.GetLastWin32Error();
                if (error is not (ExecutionNative.ERROR_FILE_NOT_FOUND or ExecutionNative.ERROR_NO_MORE_FILES))
                {
                    incomplete = true;
                    return results;
                }
                continue;
            }

            try
            {
                do
                {
                    ct.ThrowIfCancellationRequested();
                    var name = data.cFileName;
                    if (name == "." || name == "..")
                    {
                        continue;
                    }

                    var attrs = data.dwFileAttributes;
                    if ((attrs & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0 ||
                        ExecutionNative.IsCloudPlaceholderAttributes(attrs))
                    {
                        continue;
                    }

                    var child = dir.EndsWith('\\') ? dir + name : dir + "\\" + name;
                    if ((attrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) != 0)
                    {
                        dirs.Push(child);
                    }
                    else
                    {
                        if (results.Count >= maxFiles)
                        {
                            incomplete = true;
                            return results;
                        }

                        results.Add(ExecutionNative.StripExtendedPrefix(child));
                    }
                }
                while (ExecutionNative.FindNextFileW(handle, out data));
                if (Marshal.GetLastWin32Error() != ExecutionNative.ERROR_NO_MORE_FILES)
                {
                    incomplete = true;
                    return results;
                }
            }
            finally
            {
                ExecutionNative.FindClose(handle);
            }
        }

        return results;
    }

    private static AnchoredDirFrame? OpenAnchoredDirectory(
        string extendedDirPath,
        string? expectedParentFinalPath,
        string? expectedChildName)
    {
        // Omitting FILE_SHARE_DELETE pins this directory so another process cannot rename/delete/replace
        // it with a junction while we traverse and delete its children.
        const uint flags = ExecutionNative.FILE_FLAG_BACKUP_SEMANTICS
            | ExecutionNative.FILE_FLAG_OPEN_REPARSE_POINT
            | ExecutionNative.FILE_FLAG_OPEN_NO_RECALL;

        var handle = ExecutionNative.CreateFileW(
            extendedDirPath,
            ExecutionNative.FILE_READ_ATTRIBUTES,
            ExecutionNative.FILE_SHARE_READ | ExecutionNative.FILE_SHARE_WRITE,
            IntPtr.Zero,
            ExecutionNative.OPEN_EXISTING,
            flags,
            IntPtr.Zero);

        if (handle.IsInvalid)
        {
            var err = Marshal.GetLastWin32Error();
            handle.Dispose();
            if (err is ExecutionNative.ERROR_FILE_NOT_FOUND or ExecutionNative.ERROR_PATH_NOT_FOUND)
            {
                return null;
            }

            throw new IOException(
                $"Failed to anchor directory '{ExecutionNative.StripExtendedPrefix(extendedDirPath)}': Win32 error {err}.",
                new Win32Exception(err));
        }

        if (!ExecutionNative.GetFileInformationByHandle(handle, out var info))
        {
            var err = Marshal.GetLastWin32Error();
            handle.Dispose();
            throw new IOException(
                $"Failed to inspect anchored directory handle '{ExecutionNative.StripExtendedPrefix(extendedDirPath)}': Win32 error {err}.",
                new Win32Exception(err));
        }

        if ((info.dwFileAttributes & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0)
        {
            handle.Dispose();
            throw new IOException($"Refused to traverse changed reparse directory '{ExecutionNative.StripExtendedPrefix(extendedDirPath)}'.");
        }

        if (ExecutionNative.IsCloudPlaceholderAttributes(info.dwFileAttributes))
        {
            handle.Dispose();
            throw new IOException($"Refused to traverse CFAPI cloud placeholder directory '{ExecutionNative.StripExtendedPrefix(extendedDirPath)}'.");
        }

        if ((info.dwFileAttributes & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) == 0)
        {
            handle.Dispose();
            throw new IOException($"Expected a directory at '{ExecutionNative.StripExtendedPrefix(extendedDirPath)}'.");
        }

        if (!ExecutionNative.TryGetFinalPathName(handle, out var finalPath))
        {
            handle.Dispose();
            throw new IOException($"Failed to verify final path for directory '{ExecutionNative.StripExtendedPrefix(extendedDirPath)}'.");
        }

        // Verify the resolved final path is strictly the expected child of our already-pinned parent directory
        var expectedFinal = expectedParentFinalPath is null ? ExecutionNative.StripExtendedPrefix(extendedDirPath).TrimEnd('\\') : expectedParentFinalPath.TrimEnd('\\') + "\\" + expectedChildName;
        if (!string.Equals(finalPath, expectedFinal, StringComparison.OrdinalIgnoreCase))
        {
            handle.Dispose();
            throw new IOException($"Directory path mismatch during deletion (expected '{expectedFinal}', resolved '{finalPath}').");
        }

        return new AnchoredDirFrame(extendedDirPath, finalPath, info.dwFileAttributes, handle);
    }

    private static void EnumerateAndDeleteImmediateChildren(AnchoredDirFrame frame, CancellationToken ct, IExecutionPathFence? pathFence)
    {
        var searchPattern = frame.ExtendedPath.EndsWith('\\') ? frame.ExtendedPath + "*" : frame.ExtendedPath + @"\*";
        var findHandle = ExecutionNative.FindFirstFileW(searchPattern, out var data);
        if (findHandle == ExecutionNative.INVALID_HANDLE_VALUE)
        {
            var findErr = Marshal.GetLastWin32Error();
            if (findErr is ExecutionNative.ERROR_FILE_NOT_FOUND or ExecutionNative.ERROR_NO_MORE_FILES)
            {
                return;
            }

            throw new IOException(
                $"Failed to enumerate '{ExecutionNative.StripExtendedPrefix(frame.ExtendedPath)}': Win32 error {findErr}.",
                new Win32Exception(findErr));
        }

        try
        {
            do
            {
                ct.ThrowIfCancellationRequested();
                var name = data.cFileName;
                if (name == "." || name == "..")
                {
                    continue;
                }

                var childPath = frame.ExtendedPath.EndsWith('\\')
                    ? frame.ExtendedPath + name
                    : frame.ExtendedPath + "\\" + name;
                var childAttrs = data.dwFileAttributes;
                var reason = pathFence?.GetProtectedDescendantReason(ExecutionNative.StripExtendedPrefix(childPath), childAttrs, data.dwReserved0);
                if (reason is not null) throw new IOException($"Refused to delete protected descendant '{childPath}': {reason}");

                if ((childAttrs & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0)
                {
                    // CRITICAL: Unlink the junction/symlink itself — NEVER recurse into its target!
                    if (ExecutionNative.IsCloudReparseTag(data.dwReserved0))
                    {
                        throw new IOException($"Refused to delete cloud placeholder entry '{ExecutionNative.StripExtendedPrefix(childPath)}'.");
                    }

                    UnlinkReparseEntry(childPath, childAttrs);
                }
                else if (ExecutionNative.IsCloudPlaceholderAttributes(childAttrs))
                {
                    throw new IOException($"Refused to delete CFAPI cloud placeholder '{ExecutionNative.StripExtendedPrefix(childPath)}'.");
                }
                else if ((childAttrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) != 0)
                {
                    frame.PendingChildDirs.Enqueue(name);
                }
                else
                {
                    DeleteRegularFile(childPath);
                }
            }
            while (ExecutionNative.FindNextFileW(findHandle, out data));

            var lastErr = Marshal.GetLastWin32Error();
            if (lastErr != ExecutionNative.ERROR_NO_MORE_FILES && lastErr != ExecutionNative.ERROR_SUCCESS)
            {
                throw new IOException(
                    $"Directory enumeration failed for '{ExecutionNative.StripExtendedPrefix(frame.ExtendedPath)}': Win32 error {lastErr}.",
                    new Win32Exception(lastErr));
            }
        }
        finally
        {
            ExecutionNative.FindClose(findHandle);
        }
    }

    private static void UnlinkReparseEntry(string extendedPath, uint attrs)
    {
        if ((attrs & ExecutionNative.FILE_ATTRIBUTE_READONLY) != 0)
        {
            ExecutionNative.SetFileAttributesW(extendedPath, attrs & ~ExecutionNative.FILE_ATTRIBUTE_READONLY);
        }

        bool ok = (attrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) != 0
            ? ExecutionNative.RemoveDirectoryW(extendedPath)
            : ExecutionNative.DeleteFileW(extendedPath);

        if (!ok)
        {
            var err = Marshal.GetLastWin32Error();
            if (err is not (ExecutionNative.ERROR_FILE_NOT_FOUND or ExecutionNative.ERROR_PATH_NOT_FOUND))
            {
                throw new IOException(
                    $"Failed to unlink reparse entry '{ExecutionNative.StripExtendedPrefix(extendedPath)}': Win32 error {err}.",
                    new Win32Exception(err));
            }
        }
    }

    private static void DeleteRegularFile(string extendedPath)
    {
        using var handle = ExecutionNative.CreateFileW(extendedPath, ExecutionNative.DELETE_ACCESS | ExecutionNative.FILE_READ_ATTRIBUTES,
            ExecutionNative.FILE_SHARE_READ | ExecutionNative.FILE_SHARE_WRITE, IntPtr.Zero, ExecutionNative.OPEN_EXISTING,
            ExecutionNative.FILE_FLAG_OPEN_NO_RECALL | ExecutionNative.FILE_FLAG_OPEN_REPARSE_POINT, IntPtr.Zero);
        if (handle.IsInvalid)
        {
            var err = Marshal.GetLastWin32Error();
            if (err is ExecutionNative.ERROR_FILE_NOT_FOUND or ExecutionNative.ERROR_PATH_NOT_FOUND) return;
            throw new IOException($"Cannot open '{extendedPath}' for deletion.", new Win32Exception(err));
        }

        if (!ExecutionNative.GetFileInformationByHandle(handle, out var info) ||
            (info.dwFileAttributes & (ExecutionNative.FILE_ATTRIBUTE_DIRECTORY | ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT)) != 0 ||
            ExecutionNative.IsCloudPlaceholderAttributes(info.dwFileAttributes) ||
            !ExecutionNative.TryGetFinalPathName(handle, out var finalPath) ||
            !string.Equals(finalPath, ExecutionNative.StripExtendedPrefix(extendedPath), StringComparison.OrdinalIgnoreCase))
        {
            throw new IOException($"Cannot verify regular file identity at '{extendedPath}'.");
        }

        // NTFS attributes are shared by all hard links. Ignore readonly only for the approved link's disposition.
        var readOnly = (info.dwFileAttributes & ExecutionNative.FILE_ATTRIBUTE_READONLY) != 0;
        var flags = readOnly ? ExecutionNative.FileDispositionDelete | ExecutionNative.FileDispositionIgnoreReadonlyAttribute : ExecutionNative.FileDispositionDelete;
        var infoClass = readOnly ? ExecutionNative.FileDispositionInfoEx : ExecutionNative.FileDispositionInfo;
        if (!ExecutionNative.SetFileInformationByHandle(handle, infoClass, in flags, sizeof(uint)))
            throw new IOException($"Cannot delete '{extendedPath}'.", new Win32Exception(Marshal.GetLastWin32Error()));
    }

    private static void RemoveRegularDirectory(string extendedPath, uint attrs)
    {
        if ((attrs & ExecutionNative.FILE_ATTRIBUTE_READONLY) != 0)
        {
            ExecutionNative.SetFileAttributesW(extendedPath, attrs & ~ExecutionNative.FILE_ATTRIBUTE_READONLY);
        }

        if (!ExecutionNative.RemoveDirectoryW(extendedPath))
        {
            var err = Marshal.GetLastWin32Error();
            if (err is not (ExecutionNative.ERROR_FILE_NOT_FOUND or ExecutionNative.ERROR_PATH_NOT_FOUND))
            {
                throw new IOException(
                    $"Failed to remove directory '{ExecutionNative.StripExtendedPrefix(extendedPath)}': Win32 error {err}.",
                    new Win32Exception(err));
            }
        }
    }
}
