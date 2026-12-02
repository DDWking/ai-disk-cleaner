using System.IO;
using System.Text.Json;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Storage;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using UninstallTools.Uninstaller;

namespace AiDiskCleaner.Core.Execution;

/// <summary>
/// Outcome returned by <see cref="INativeUninstallHandler"/>. Any leftover directories returned here
/// are routed by <see cref="V4CleanupExecutor"/> exclusively into the 7-day QuarantineVault, never blind DirectDelete.
/// </summary>
public sealed record NativeUninstallResult(
    bool Succeeded,
    string DetailMessage,
    IReadOnlyList<string> LeftoverDirectories);

/// <summary>
/// Injectable uninstall delegate for ExecutorAction.NativeUninstall.
/// </summary>
public interface INativeUninstallHandler
{
    Task<NativeUninstallResult> UninstallAsync(
        SignedCleanupOrder order,
        bool dryRunOnly,
        IReadOnlySet<string> keptPaths,
        CancellationToken ct);
}

/// <summary>
/// Default NativeUninstall adapter integrating <see cref="BcuUninstallService"/> and quiet uninstall metadata.
/// Enforces unambiguous app identity matching, runs Gate 3 path fence + Gate 4 lock preflight on the resolved
/// installation location even for name-only uninstalls, excludes shared vendor/multi-app directories from leftovers,
/// and NEVER calls <see cref="BcuUninstallService.DeleteLeftovers"/> — returning only verified leftover paths
/// so V4CleanupExecutor stages them exclusively into QuarantineVault.
/// </summary>
public sealed class BcuNativeUninstallAdapter : INativeUninstallHandler
{
    private readonly IExecutionPathFence _pathFence;
    private readonly ILockDetector _lockDetector;

    public BcuNativeUninstallAdapter(
        IExecutionPathFence? pathFence = null,
        ILockDetector? lockDetector = null)
    {
        _pathFence = pathFence ?? new ExecutionPathFence();
        _lockDetector = lockDetector ?? new RestartManagerLockDetector();
    }

    public async Task<NativeUninstallResult> UninstallAsync(
        SignedCleanupOrder order,
        bool dryRunOnly,
        IReadOnlySet<string> keptPaths,
        CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();

        if (!TryParseUninstallOptions(order.ActionOptionsJson, out var displayName, out var publisher, out var version, out var parseError))
        {
            return new NativeUninstallResult(false, parseError, Array.Empty<string>());
        }

        var normalizedTargets = ReviewSignatureCodec.NormalizeAndSortPaths(order.SelectedSubsetPaths);
        var apps = await Task.Run(() => BcuUninstallService.ListApps(progress: null, ct), ct).ConfigureAwait(false);

        var (matched, matchError) = ResolveUnambiguousApp(apps, displayName, publisher, version, normalizedTargets);
        if (matched is null)
        {
            return new NativeUninstallResult(
                Succeeded: false,
                DetailMessage: matchError,
                LeftoverDirectories: Array.Empty<string>());
        }

        if (!matched.CanUninstall || matched.Entry is null || matched.IsProtected || matched.SystemComponent || matched.InboxComponent)
        {
            return new NativeUninstallResult(
                Succeeded: false,
                DetailMessage: $"Application '{matched.Name}' is protected or inbox/system component and cannot be uninstalled.",
                LeftoverDirectories: Array.Empty<string>());
        }

        if (keptPaths.Count > 0 && (string.IsNullOrWhiteSpace(matched.InstallLocation) ||
            !Path.IsPathFullyQualified(matched.InstallLocation) ||
            PersistentKeepPolicy.FindOverlap(keptPaths, matched.InstallLocation) is not null))
        {
            return new NativeUninstallResult(false, "Installation path is unknown or overlaps a saved Keep path.", []);
        }

        // Preflight resolved installation path with Gate 3 & Gate 4 (covers name-only uninstalls too!)
        if (!string.IsNullOrWhiteSpace(matched.InstallLocation) && Directory.Exists(matched.InstallLocation))
        {
            var fence = _pathFence.Evaluate(matched.InstallLocation, ExecutorAction.NativeUninstall);
            if (!fence.IsAllowed)
            {
                return new NativeUninstallResult(
                    Succeeded: false,
                    DetailMessage: $"Resolved install path blocked by Gate 3 fence: {fence.Reason}",
                    LeftoverDirectories: Array.Empty<string>());
            }

            var lockCheck = _lockDetector.CheckLocks(fence.CanonicalPath, ct);
            if (lockCheck.IsLocked)
            {
                return new NativeUninstallResult(
                    Succeeded: false,
                    DetailMessage: $"Resolved install path is locked by active process(es): {string.Join(", ", lockCheck.LockingProcesses)}",
                    LeftoverDirectories: Array.Empty<string>());
            }
        }

        if (dryRunOnly)
        {
            return new NativeUninstallResult(
                Succeeded: true,
                DetailMessage: $"Dry-run verified BCU uninstaller for '{matched.Name}' ({matched.InstallLocation}).",
                LeftoverDirectories: Array.Empty<string>());
        }

        using var uninstallTask = BcuUninstallService.StartUninstall(new[] { matched });
        using var cancelReg = ct.Register(() => uninstallTask.Aborted = true);
        while (!uninstallTask.Finished)
        {
            ct.ThrowIfCancellationRequested();
            await Task.Delay(250, ct).ConfigureAwait(false);
        }

        var entryStatus = uninstallTask.AllUninstallersList.FirstOrDefault()?.CurrentStatus ?? UninstallStatus.Failed;
        if (entryStatus != UninstallStatus.Completed)
        {
            return new NativeUninstallResult(
                Succeeded: false,
                DetailMessage: $"BCU uninstaller for '{matched.Name}' finished with status {entryStatus}.",
                LeftoverDirectories: Array.Empty<string>());
        }

        // Collect ONLY BCU-verified safe leftover directories (NEVER blindly add shared InstallLocation, NEVER call DeleteLeftovers)
        var allEntries = apps
            .Where(static a => a.Entry is not null)
            .Select(static a => a.Entry!)
            .ToList();

        var leftovers = await Task.Run(
            () => BcuUninstallService.FindLeftovers(new[] { matched.Entry }, allEntries, progress: null, ct),
            ct).ConfigureAwait(false);

        var otherInstallPaths = CollectOtherInstalledLocations(apps, matched);
        var safeLeftoverDirs = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        foreach (var junk in leftovers)
        {
            if (!junk.Safe || string.IsNullOrWhiteSpace(junk.Path) || !Directory.Exists(junk.Path))
            {
                continue;
            }

            string normalizedJunk;
            try
            {
                normalizedJunk = ReviewSignatureCodec.NormalizeCanonicalPath(junk.Path);
            }
            catch
            {
                continue;
            }

            // Exclude any directory overlapping with another installed product's InstallLocation
            if (OverlapsAnyOtherApp(normalizedJunk, otherInstallPaths))
            {
                continue;
            }

            safeLeftoverDirs.Add(normalizedJunk);
        }

        return new NativeUninstallResult(
            Succeeded: true,
            DetailMessage: $"Uninstalled '{matched.Name}' via BCU; discovered {safeLeftoverDirs.Count} isolated leftover directory(ies) for QuarantineVault staging.",
            LeftoverDirectories: safeLeftoverDirs.OrderBy(static p => p, StringComparer.OrdinalIgnoreCase).ToArray());
    }

    private static (AppUninstallItem? App, string Error) ResolveUnambiguousApp(
        IReadOnlyList<AppUninstallItem> apps,
        string? displayName,
        string? publisher,
        string? version,
        IReadOnlyList<string> normalizedTargets)
    {
        IEnumerable<AppUninstallItem> candidates = apps;

        // 1. If selected installation paths are supplied, ALWAYS constrain candidates by InstallLocation first!
        if (normalizedTargets.Count > 0)
        {
            candidates = candidates.Where(a =>
            {
                if (string.IsNullOrWhiteSpace(a.InstallLocation))
                {
                    return false;
                }

                try
                {
                    var normInstall = ReviewSignatureCodec.NormalizeCanonicalPath(a.InstallLocation);
                    return normalizedTargets.Any(t => string.Equals(normInstall, t, StringComparison.OrdinalIgnoreCase));
                }
                catch
                {
                    return false;
                }
            });
        }

        // 2. Narrow by exact displayName / publisher / version when supplied
        if (!string.IsNullOrWhiteSpace(displayName))
        {
            candidates = candidates.Where(a => string.Equals(a.Name, displayName, StringComparison.OrdinalIgnoreCase));
        }

        if (!string.IsNullOrWhiteSpace(publisher))
        {
            candidates = candidates.Where(a => string.Equals(a.Publisher, publisher, StringComparison.OrdinalIgnoreCase));
        }

        if (!string.IsNullOrWhiteSpace(version))
        {
            candidates = candidates.Where(a => string.Equals(a.Version, version, StringComparison.OrdinalIgnoreCase));
        }

        var list = candidates.ToList();
        if (list.Count == 0)
        {
            return (null, "No matching uninstallable application found via BCU.");
        }

        if (list.Count > 1)
        {
            return (null, $"Ambiguous application match ({list.Count} side-by-side installations match); supply exact InstallLocation or version.");
        }

        return (list[0], string.Empty);
    }

    private static List<string> CollectOtherInstalledLocations(IReadOnlyList<AppUninstallItem> allApps, AppUninstallItem target)
    {
        var others = new List<string>();
        foreach (var app in allApps)
        {
            if (ReferenceEquals(app, target) || string.IsNullOrWhiteSpace(app.InstallLocation))
            {
                continue;
            }

            try
            {
                others.Add(ReviewSignatureCodec.NormalizeCanonicalPath(app.InstallLocation));
            }
            catch
            {
                // Ignore malformed install paths
            }
        }

        return others;
    }

    private static bool OverlapsAnyOtherApp(string candidateDir, IReadOnlyList<string> otherInstallLocations)
    {
        var candidatePrefix = candidateDir.TrimEnd('\\') + "\\";
        foreach (var other in otherInstallLocations)
        {
            if (string.Equals(candidateDir, other, StringComparison.OrdinalIgnoreCase))
            {
                return true;
            }

            // Candidate is an ancestor of another installed app (shared vendor folder!)
            if (other.StartsWith(candidatePrefix, StringComparison.OrdinalIgnoreCase))
            {
                return true;
            }

            // Candidate lives inside another installed app
            var otherPrefix = other.TrimEnd('\\') + "\\";
            if (candidateDir.StartsWith(otherPrefix, StringComparison.OrdinalIgnoreCase))
            {
                return true;
            }
        }

        return false;
    }

    private static bool TryParseUninstallOptions(
        string? optionsJson,
        out string? displayName,
        out string? publisher,
        out string? version,
        out string error)
    {
        displayName = null;
        publisher = null;
        version = null;
        error = string.Empty;

        if (string.IsNullOrWhiteSpace(optionsJson))
        {
            return true;
        }

        try
        {
            using var doc = JsonDocument.Parse(optionsJson);
            if (doc.RootElement.ValueKind != JsonValueKind.Object)
            {
                error = "NativeUninstall ActionOptionsJson must be a JSON object.";
                return false;
            }

            var root = doc.RootElement;
            if (root.TryGetProperty("displayName", out var nameProp) && nameProp.ValueKind == JsonValueKind.String)
            {
                displayName = nameProp.GetString();
            }

            if (root.TryGetProperty("publisher", out var pubProp) && pubProp.ValueKind == JsonValueKind.String)
            {
                publisher = pubProp.GetString();
            }

            if (root.TryGetProperty("version", out var verProp) && verProp.ValueKind == JsonValueKind.String)
            {
                version = verProp.GetString();
            }

            return true;
        }
        catch (JsonException ex)
        {
            error = "Invalid NativeUninstall ActionOptionsJson: " + ex.Message;
            return false;
        }
    }
}
