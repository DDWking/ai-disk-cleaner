using System.IO;
using System.Text.RegularExpressions;
using AiDiskCleaner.Core.Contracts;
using Microsoft.Win32;

namespace AiDiskCleaner.Core.Graph;

/// <summary>
/// Registered WSL distribution entry discovered from HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss.
/// </summary>
public sealed record WslDistroRegistration(
    string DistroName,
    string BasePath,
    int Version = 2);

/// <summary>
/// Abstraction over WSL Lxss registry inspection for deterministic unit tests and production reads.
/// </summary>
public interface IWslDistroProvider
{
    IReadOnlyList<WslDistroRegistration> GetRegisteredDistros();
}

/// <summary>
/// Production Windows Registry reader for HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss.
/// Strictly read-only; fails open with an empty list if WSL is not installed or inaccessible.
/// </summary>
public sealed class RegistryWslDistroProvider : IWslDistroProvider
{
    private const string LxssSubKeyPath = @"Software\Microsoft\Windows\CurrentVersion\Lxss";

    public IReadOnlyList<WslDistroRegistration> GetRegisteredDistros()
    {
        if (!OperatingSystem.IsWindows())
        {
            return Array.Empty<WslDistroRegistration>();
        }

        var results = new List<WslDistroRegistration>();
        try
        {
            using var lxssKey = Registry.CurrentUser.OpenSubKey(LxssSubKeyPath, writable: false);
            if (lxssKey is null)
            {
                return results;
            }

            foreach (var subKeyName in lxssKey.GetSubKeyNames())
            {
                using var distroKey = lxssKey.OpenSubKey(subKeyName, writable: false);
                if (distroKey is null)
                {
                    continue;
                }

                var name = distroKey.GetValue("DistributionName") as string;
                var rawBasePath = distroKey.GetValue("BasePath") as string;
                var versionObj = distroKey.GetValue("Version");
                int version = versionObj is int v ? v : 2;

                if (string.IsNullOrWhiteSpace(name) || string.IsNullOrWhiteSpace(rawBasePath))
                {
                    continue;
                }

                if (UnifiedPathGuard.TryNormalizeLocalWindowsPath(rawBasePath, out var normalizedBase, out _, out _))
                {
                    results.Add(new WslDistroRegistration(name.Trim(), normalizedBase, version));
                }
            }
        }
        catch
        {
            // Non-fatal: WSL may not be configured on this machine.
        }

        return results;
    }
}

/// <summary>
/// Output of deterministic dependency edge extraction across all 7 DependencyEdgeKind channels,
/// plus structural diagnostics (Git worktrees, dangling WSL .vhdx, broken Python .venv, cross-drive config pointers).
/// </summary>
public sealed record DependencyExtractionResult(
    IReadOnlyList<DependencyEdgeRecord> Edges,
    IReadOnlySet<string> GitWorktreeRoots,
    IReadOnlySet<string> LiveWslVhdxPaths,
    IReadOnlySet<string> DanglingVhdxPaths,
    IReadOnlySet<string> BrokenPythonVenvPaths,
    IReadOnlySet<string> LivePythonVenvPaths,
    IReadOnlyDictionary<string, IReadOnlyList<string>> CrossDriveConfigTargetsByEntity);

/// <summary>
/// Extracts all deterministic cross-path &amp; cross-drive dependency edges for DP1 EntityGraphEngine:
/// 1) ConfigPointer (WeChat 3ebffe94.ini / xwechat config, Steam libraryfolders.vdf, Git worktree .git file, WSL Lxss .vhdx)
/// 2) RegistryOrServiceLink (LiveAnchorRecord InstallPath / ExecutablePath)
/// 3) EnvOrToolchainBinding (.venv\pyvenv.cfg live vs broken Python executable + active ENV/CLI cache roots)
/// 4) HardlinkPoolShare (HardlinkSharedBytes &gt; 0 / LinkCount &gt; 1 / ExclusiveFreeableBytes &lt; AllocatedBytes)
/// 5) InstallerLineage (*-updater / installer packages linked to installed app anchors)
/// 6) LiveProcessOrLock (running process match joined through installed anchors with BlocksDeletion = true)
/// 7) GitOrAdjacentMarker (nextTo / contains sibling project marker verification)
/// </summary>
public sealed class DependencyEdgeExtractor
{
    internal static bool IsRepositoryMarker(string name) => name.Equals(".git", StringComparison.OrdinalIgnoreCase)
        || name.Equals(".hg", StringComparison.OrdinalIgnoreCase) || name.Equals(".svn", StringComparison.OrdinalIgnoreCase);

    internal static bool IsProjectMarker(string name) => IsRepositoryMarker(name)
        || name.Equals("package.json", StringComparison.OrdinalIgnoreCase) || name.Equals("Cargo.toml", StringComparison.OrdinalIgnoreCase)
        || name.Equals("pyproject.toml", StringComparison.OrdinalIgnoreCase) || name.Equals("pom.xml", StringComparison.OrdinalIgnoreCase)
        || name.Equals("build.sbt", StringComparison.OrdinalIgnoreCase) || name.Equals("CMakeLists.txt", StringComparison.OrdinalIgnoreCase)
        || name.EndsWith(".sln", StringComparison.OrdinalIgnoreCase) || name.EndsWith(".slnx", StringComparison.OrdinalIgnoreCase)
        || name.EndsWith(".csproj", StringComparison.OrdinalIgnoreCase) || name.EndsWith(".fsproj", StringComparison.OrdinalIgnoreCase)
        || name.EndsWith(".vbproj", StringComparison.OrdinalIgnoreCase);

    private const int MaxConfigReadBytes = 128 * 1024;

    private static readonly Regex SteamVdfPathRegex = new(
        "\"path\"\\s+\"([^\"]+)\"",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant | RegexOptions.Compiled);

    private static readonly Regex WindowsDrivePathRegex = new(
        @"[A-Za-z]:\\(?:[^<>:""/|?*\r\n]+\\)*[^<>:""/|?*\r\n]*",
        RegexOptions.CultureInvariant | RegexOptions.Compiled);

    private readonly IWslDistroProvider _wslDistroProvider;
    private readonly Func<string, bool> _fileExistsProbe;
    private readonly IUnifiedPathGuard _pathGuard;

    public DependencyEdgeExtractor(
        IWslDistroProvider? wslDistroProvider = null,
        Func<string, bool>? pathExistsProbe = null,
        IUnifiedPathGuard? pathGuard = null)
    {
        _wslDistroProvider = wslDistroProvider ?? new RegistryWslDistroProvider();
        _fileExistsProbe = pathExistsProbe ?? File.Exists;
        _pathGuard = pathGuard ?? UnifiedPathGuard.Default;
    }

    public DependencyExtractionResult Extract(
        IReadOnlyList<ScannedNodeRecord> allNodes,
        IReadOnlyDictionary<string, ScannedNodeRecord> nodesByPath,
        IReadOnlyDictionary<string, PathGuardVerdict> guardVerdictsByPath,
        IReadOnlyList<LiveAnchorRecord> anchors,
        IReadOnlyList<ResolvedDynamicPath> dynamicPaths,
        IReadOnlyDictionary<string, string> entityIdByPath,
        IReadOnlyDictionary<string, RuleEvaluationMatch> ruleMatchesByPath,
        IReadOnlyDictionary<string, LogicalEntitySeed> entitiesById,
        IReadOnlySet<string>? gitWorktreeCandidates = null,
        CancellationToken ct = default,
        Action? visitNode = null)
    {
        ct.ThrowIfCancellationRequested();
        var edges = new List<DependencyEdgeRecord>();
        var edgeDedup = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        long nextEdgeId = 1;

        var gitWorktreeRoots = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var liveWslVhdxPaths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var danglingVhdxPaths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var brokenVenvs = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var liveVenvs = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var configTargetsByEntity = new Dictionary<string, List<string>>(StringComparer.OrdinalIgnoreCase);

        bool CanSafelyReadConfigPath(string filePath, ScannedNodeRecord? knownNode)
        {
            if (knownNode is not null
                && (knownNode.IsCloudPlaceholder
                    || knownNode.IsReparsePoint
                    || UnifiedPathGuard.IsCloudPlaceholder(knownNode.FileAttributes, knownNode.ReparseTag)
                    || UnifiedPathGuard.IsBlockedReparsePoint(knownNode.FileAttributes, knownNode.ReparseTag)))
            {
                return false;
            }

            if (guardVerdictsByPath.TryGetValue(filePath, out var verdict))
            {
                if (verdict.Policy is PathGuardPolicy.BlockedCloudPlaceholder
                    or PathGuardPolicy.BlockedReparsePoint
                    or PathGuardPolicy.BlockSubtree
                    or PathGuardPolicy.SpecialManagedBucket
                    || verdict.MinimumContentTier == ContentInspectionTier.Tier4HardDeny)
                {
                    return false;
                }
            }
            else
            {
                var eval = _pathGuard.Evaluate(filePath);
                if (eval.Policy is PathGuardPolicy.BlockedCloudPlaceholder
                    or PathGuardPolicy.BlockedReparsePoint
                    or PathGuardPolicy.BlockSubtree
                    or PathGuardPolicy.SpecialManagedBucket
                    || eval.MinimumContentTier == ContentInspectionTier.Tier4HardDeny)
                {
                    return false;
                }
            }

            var parentDir = Path.GetDirectoryName(filePath);
            if (!string.IsNullOrWhiteSpace(parentDir)
                && guardVerdictsByPath.TryGetValue(parentDir, out var parentVerdict)
                && parentVerdict.Policy is PathGuardPolicy.BlockedCloudPlaceholder
                    or PathGuardPolicy.BlockedReparsePoint
                    or PathGuardPolicy.BlockSubtree
                    or PathGuardPolicy.SpecialManagedBucket)
            {
                return false;
            }

            // Also inspect live disk attributes before reading to prevent CFAPI hydration or junction escape.
            if (File.Exists(filePath))
            {
                try
                {
                    var attrs = (uint)File.GetAttributes(filePath);
                    if (UnifiedPathGuard.IsCloudPlaceholder(attrs, 0)
                        || (attrs & UnifiedPathGuard.FileAttributeReparsePoint) != 0)
                    {
                        return false;
                    }
                }
                catch
                {
                    return false;
                }
            }

            return true;
        }

        void AddEdge(
            string sourceEntityId,
            string? targetEntityId,
            string targetPath,
            DependencyEdgeKind kind,
            string evidence,
            bool blocksDeletion)
        {
            if (string.IsNullOrWhiteSpace(sourceEntityId) || string.IsNullOrWhiteSpace(targetPath))
            {
                return;
            }

            if (UnifiedPathGuard.TryNormalizeLocalWindowsPath(targetPath, out var normTarget, out _, out _))
            {
                targetPath = normTarget;
            }

            var key = $"{sourceEntityId}|{targetEntityId ?? string.Empty}|{targetPath}|{kind}";
            if (!edgeDedup.Add(key))
            {
                return;
            }

            edges.Add(new DependencyEdgeRecord(
                EdgeId: nextEdgeId++,
                SourceEntityId: sourceEntityId,
                TargetEntityId: targetEntityId,
                TargetPath: targetPath,
                Kind: kind,
                Evidence: evidence,
                BlocksDeletion: blocksDeletion));
        }

        string? ResolveEntityForPath(string canonicalPath)
        {
            if (entityIdByPath.TryGetValue(canonicalPath, out var exact))
            {
                return exact;
            }

            var cur = canonicalPath;
            while (!string.IsNullOrEmpty(cur))
            {
                var parent = Path.GetDirectoryName(cur);
                if (string.IsNullOrEmpty(parent) || parent.Equals(cur, StringComparison.OrdinalIgnoreCase))
                {
                    break;
                }

                if (entityIdByPath.TryGetValue(parent, out var ancestorEntity))
                {
                    return ancestorEntity;
                }

                cur = parent;
            }

            return null;
        }

        void RecordConfigTarget(string sourceEntityId, string targetPath)
        {
            if (!configTargetsByEntity.TryGetValue(sourceEntityId, out var list))
            {
                list = new List<string>();
                configTargetsByEntity[sourceEntityId] = list;
            }

            if (!list.Contains(targetPath, StringComparer.OrdinalIgnoreCase))
            {
                list.Add(targetPath);
            }
        }

        // Pre-normalize WSL Lxss registrations.
        var wslDistros = _wslDistroProvider.GetRegisteredDistros();
        var normalizedWslDistros = new List<(string Name, string BasePath)>();
        foreach (var d in wslDistros)
        {
            if (UnifiedPathGuard.TryNormalizeLocalWindowsPath(d.BasePath, out var normBase, out _, out _))
            {
                normalizedWslDistros.Add((d.DistroName, normBase));
            }
        }

        bool hasDockerAnchor = anchors.Any(a =>
            !a.IsGhostRegistry
            && a.DisplayName.Contains("Docker", StringComparison.OrdinalIgnoreCase));

        // 1. ConfigPointer (WeChat 3ebffe94.ini / xwechat config, Steam libraryfolders.vdf, Git worktree .git file, WSL .vhdx)
        var inspectedGitFiles = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var inspectedPyVenvCfgs = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        foreach (var node in allNodes)
        {
            ct.ThrowIfCancellationRequested();
            visitNode?.Invoke();
            var path = node.CanonicalPath;
            var name = node.Name;

            // 1a. WeChat 3.x 3ebffe94.ini or xwechat config pointer
            if (!node.IsDirectory
                && (name.Equals("3ebffe94.ini", StringComparison.OrdinalIgnoreCase)
                    || IsWeChatConfigFile(path, name))
                && CanSafelyReadConfigPath(path, node))
            {
                var targets = TryParseWeChatConfigTargets(path);
                var sourceEntity = ResolveEntityForPath(path);
                foreach (var target in targets)
                {
                    var src = sourceEntity ?? FindEntityByRulePrefix(entitiesById, "im.wechat");
                    if (src is null)
                    {
                        continue;
                    }

                    var targetEntity = ResolveEntityForPath(target);
                    RecordConfigTarget(src, target);
                    AddEdge(
                        src,
                        targetEntity,
                        target,
                        DependencyEdgeKind.ConfigPointer,
                        $"WeChat config '{name}' redirects user data root to '{target}'.",
                        blocksDeletion: true);
                }
            }

            // 1b. Steam libraryfolders.vdf
            if (!node.IsDirectory
                && name.Equals("libraryfolders.vdf", StringComparison.OrdinalIgnoreCase)
                && CanSafelyReadConfigPath(path, node))
            {
                var libPaths = TryParseSteamLibraryFolders(path);
                var sourceEntity = ResolveEntityForPath(path);
                foreach (var libPath in libPaths)
                {
                    var src = sourceEntity ?? FindEntityByRulePrefix(entitiesById, "game.steam");
                    if (src is null)
                    {
                        continue;
                    }

                    var targetEntity = ResolveEntityForPath(libPath);
                    RecordConfigTarget(src, libPath);
                    AddEdge(
                        src,
                        targetEntity,
                        libPath,
                        DependencyEdgeKind.ConfigPointer,
                        $"Steam libraryfolders.vdf binds game library at '{libPath}'.",
                        blocksDeletion: true);
                }
            }

            // 1c. Git worktree .git regular file (gitdir: <path>) — strictly guarded against blocked/cloud/reparse dirs
            if (!node.IsDirectory && name.Equals(".git", StringComparison.OrdinalIgnoreCase))
            {
                if (inspectedGitFiles.Add(path) && CanSafelyReadConfigPath(path, node))
                {
                    ProcessGitWorktreeFile(path, ResolveEntityForPath(path));
                }
            }
            else if (node.IsDirectory
                     && (gitWorktreeCandidates is null || gitWorktreeCandidates.Contains(path))
                     && CanSafelyReadConfigPath(path, node))
            {
                var candidateGitFile = Path.Combine(path, ".git");
                nodesByPath.TryGetValue(candidateGitFile, out var childGitNode);
                if (CanSafelyReadConfigPath(candidateGitFile, childGitNode)
                    && File.Exists(candidateGitFile)
                    && inspectedGitFiles.Add(candidateGitFile))
                {
                    ProcessGitWorktreeFile(candidateGitFile, ResolveEntityForPath(path));
                }
            }

            // 1d. WSL / Docker .vhdx live vs dangling virtual disk (require WSL ownership context before marking orphan!)
            if (!node.IsDirectory && name.EndsWith(".vhdx", StringComparison.OrdinalIgnoreCase))
            {
                var sourceEntity = ResolveEntityForPath(path);
                var matchedDistro = normalizedWslDistros.FirstOrDefault(d =>
                    IsSameOrDescendantPath(path, d.BasePath));

                bool isDockerLiveDisk = hasDockerAnchor
                    && path.Contains(@"\Docker\wsl\", StringComparison.OrdinalIgnoreCase);

                if (!string.IsNullOrEmpty(matchedDistro.Name))
                {
                    liveWslVhdxPaths.Add(path);
                    if (sourceEntity is not null)
                    {
                        AddEdge(
                            sourceEntity,
                            sourceEntity,
                            path,
                            DependencyEdgeKind.ConfigPointer,
                            $"Live WSL2 distribution '{matchedDistro.Name}' (HKCU\\...\\Lxss BasePath='{matchedDistro.BasePath}') actively mounts '{path}'.",
                            blocksDeletion: true);
                    }
                }
                else if (isDockerLiveDisk)
                {
                    liveWslVhdxPaths.Add(path);
                    if (sourceEntity is not null)
                    {
                        AddEdge(
                            sourceEntity,
                            sourceEntity,
                            path,
                            DependencyEdgeKind.ConfigPointer,
                            $"Active Docker Desktop WSL2 virtual disk '{path}' is mounted by installed Docker Desktop.",
                            blocksDeletion: true);
                    }
                }
                else if (HasWslOrDockerVhdxOwnershipContext(path, name))
                {
                    danglingVhdxPaths.Add(path);
                    if (sourceEntity is not null)
                    {
                        AddEdge(
                            sourceEntity,
                            null,
                            path,
                            DependencyEdgeKind.ConfigPointer,
                            $"Dangling WSL/Docker virtual disk '{path}' has no matching active HKCU\\...\\Lxss registration (candidate orphan; quarantine only).",
                            blocksDeletion: false);
                    }
                }
                // Non-WSL .vhdx (e.g. Hyper-V VM disk D:\VMs\production.vhdx) stays protected StandaloneDataset!
            }

            // 3a. Python .venv/venv/env pyvenv.cfg executable check — strictly guarded before reading!
            if (!node.IsDirectory && name.Equals("pyvenv.cfg", StringComparison.OrdinalIgnoreCase))
            {
                if (inspectedPyVenvCfgs.Add(path) && CanSafelyReadConfigPath(path, node))
                {
                    ProcessPyVenvConfig(path, ResolveEntityForPath(path));
                }
            }
            else if (node.IsDirectory
                     && ruleMatchesByPath.TryGetValue(path, out var rMatch)
                     && rMatch.Rule.Id == "dev.build.python-venv"
                     && CanSafelyReadConfigPath(path, node))
            {
                var candidateCfg = Path.Combine(path, "pyvenv.cfg");
                nodesByPath.TryGetValue(candidateCfg, out var cfgNode);
                if (CanSafelyReadConfigPath(candidateCfg, cfgNode)
                    && File.Exists(candidateCfg)
                    && inspectedPyVenvCfgs.Add(candidateCfg))
                {
                    ProcessPyVenvConfig(candidateCfg, ResolveEntityForPath(path));
                }
            }

            // 4. HardlinkPoolShare edge (explicit 0 B / unknown-exclusivity warnings!)
            if (IsHardlinkShared(node) && ResolveEntityForPath(path) is { } hardlinkEntity)
            {
                bool unknownExclusivity = node.LinkCount > 1
                    && !node.ExclusiveFreeableBytes.HasValue
                    && node.HardlinkSharedBytes == 0;

                long exclusive = unknownExclusivity
                    ? 0L
                    : (node.ExclusiveFreeableBytes ?? Math.Max(0L, node.AllocatedBytes - node.HardlinkSharedBytes));
                long shared = node.HardlinkSharedBytes > 0
                    ? node.HardlinkSharedBytes
                    : Math.Max(0L, node.AllocatedBytes - exclusive);

                bool blocksDelete = (exclusive <= 0 && node.AllocatedBytes > 0) || unknownExclusivity;
                string evidence = unknownExclusivity
                    ? $"Hardlink pool share on '{path}': LinkCount={node.LinkCount}, Allocated={node.AllocatedBytes:N0} B, ExclusiveFreeable=unknown. Deleting one hardlink may free 0 B if peer links lie outside target."
                    : (exclusive <= 0 && node.AllocatedBytes > 0
                        ? $"Hardlink pool share on '{path}': Allocated={node.AllocatedBytes:N0} B, HardlinkShared={shared:N0} B, ExclusiveFreeable=0 B (LinkCount={node.LinkCount}). Deleting one hardlink frees 0 B of physical disk space!"
                        : $"Hardlink pool share on '{path}': Allocated={node.AllocatedBytes:N0} B, HardlinkShared={shared:N0} B, ExclusiveFreeable={exclusive:N0} B (LinkCount={node.LinkCount}). Only exclusive bytes are physically reclaimed.");

                AddEdge(
                    hardlinkEntity,
                    null,
                    path,
                    DependencyEdgeKind.HardlinkPoolShare,
                    evidence,
                    blocksDeletion: blocksDelete);
            }

            // 7. GitOrAdjacentMarker (from nextTo / contains structural markers verified on rule match)
            if (ruleMatchesByPath.TryGetValue(path, out var match)
                && !string.IsNullOrWhiteSpace(match.MatchedMarkerName)
                && ResolveEntityForPath(path) is { } markerEntity)
            {
                var markerParts = match.MatchedMarkerName.Split(':', 2);
                if (markerParts.Length == 2)
                {
                    var markerKind = markerParts[0];
                    var markerFile = markerParts[1];
                    var markerBaseDir = markerKind == "nextTo" ? Path.GetDirectoryName(path) : path;
                    if (!string.IsNullOrWhiteSpace(markerBaseDir))
                    {
                        var markerPath = Path.Combine(markerBaseDir, markerFile);
                        bool isGitMarker = markerFile.Equals(".git", StringComparison.OrdinalIgnoreCase);
                        AddEdge(
                            markerEntity,
                            null,
                            markerPath,
                            DependencyEdgeKind.GitOrAdjacentMarker,
                            $"Verified structural project marker ({match.MatchedMarkerName}) for '{match.Rule.Id}' at '{markerPath}'.",
                            blocksDeletion: isGitMarker);
                    }
                }
            }
        }

        // Helper for Git worktree .git file processing
        void ProcessGitWorktreeFile(string gitFilePath, string? sourceEntity)
        {
            var worktreeRoot = Path.GetDirectoryName(gitFilePath);
            if (string.IsNullOrWhiteSpace(worktreeRoot))
            {
                return;
            }

            var targetGitDir = TryParseGitWorktreeFile(gitFilePath, worktreeRoot);
            if (string.IsNullOrWhiteSpace(targetGitDir))
            {
                return;
            }

            gitWorktreeRoots.Add(worktreeRoot);
            var src = sourceEntity ?? ResolveEntityForPath(worktreeRoot);
            if (src is null)
            {
                return;
            }

            var targetEntity = ResolveEntityForPath(targetGitDir);
            AddEdge(
                src,
                targetEntity,
                targetGitDir,
                DependencyEdgeKind.ConfigPointer,
                $"Git worktree '{worktreeRoot}' .git file references gitdir '{targetGitDir}'. Per Mole safety guard, worktree staleness is indeterminable and root deletion is blocked.",
                blocksDeletion: true);

            AddEdge(
                src,
                targetEntity,
                gitFilePath,
                DependencyEdgeKind.GitOrAdjacentMarker,
                $"Git worktree metadata pointer file at '{gitFilePath}' protects active worktree.",
                blocksDeletion: true);
        }

        // Helper for .venv\pyvenv.cfg executable verification
        void ProcessPyVenvConfig(string cfgPath, string? sourceEntity)
        {
            var venvRoot = Path.GetDirectoryName(cfgPath);
            if (string.IsNullOrWhiteSpace(venvRoot))
            {
                return;
            }

            var parsed = TryParsePyVenvInterpreter(cfgPath);
            if (parsed is null)
            {
                // Missing, malformed, relative, or UNC network interpreter path -> treat as unknown (never probe network shares!).
                return;
            }

            var (targetDisplayPath, candidateExecutables) = parsed.Value;
            bool interpreterExists = candidateExecutables.Any(exe =>
                _fileExistsProbe(exe)
                || (nodesByPath.TryGetValue(exe, out var exeNode) && !exeNode.IsDirectory));

            var src = sourceEntity ?? ResolveEntityForPath(venvRoot);
            if (interpreterExists)
            {
                liveVenvs.Add(venvRoot);
                if (src is not null)
                {
                    AddEdge(
                        src,
                        ResolveEntityForPath(targetDisplayPath),
                        targetDisplayPath,
                        DependencyEdgeKind.EnvOrToolchainBinding,
                        $"Live Python virtual environment: pyvenv.cfg interpreter '{targetDisplayPath}' exists.",
                        blocksDeletion: false);
                }
            }
            else
            {
                brokenVenvs.Add(venvRoot);
                if (src is not null)
                {
                    AddEdge(
                        src,
                        null,
                        targetDisplayPath,
                        DependencyEdgeKind.EnvOrToolchainBinding,
                        $"Broken orphan Python virtual environment: pyvenv.cfg interpreter executable under '{targetDisplayPath}' is missing on disk.",
                        blocksDeletion: false);
                }
            }
        }

        // 2. RegistryOrServiceLink & 6. LiveProcessOrLock from LiveAnchorRecords
        //    Join running process anchors with installed application anchors sharing the same ExecutablePath / InstallPath
        //    so running "chrome" locks "browser.chrome" via its installed "Google Chrome" anchor!
        var installedAnchors = anchors
            .Where(static a => !a.IsGhostRegistry && a.Kind != AnchorKind.RunningProcess)
            .ToArray();

        // The graph already maps each canonical member path to its owner. A sorted key list makes
        // descendants a contiguous range; ancestors are exact lookups in that same map.
        var memberPaths = anchors.Count == 0 ? Array.Empty<string>() : entityIdByPath.Keys.ToArray();
        Array.Sort(memberPaths, StringComparer.OrdinalIgnoreCase);
        var anchoredSeeds = entitiesById.Values.Where(static s => s.PrimaryAnchor is not null ||
            s.Rule?.Anchors.RegistryUninstallPatterns is { Count: > 0 }).ToArray();

        foreach (var anchor in anchors)
        {
            ct.ThrowIfCancellationRequested();
            var matchedEntityIds = FindEntitiesForAnchor(anchor, installedAnchors, anchoredSeeds, entityIdByPath, memberPaths, ct);
            foreach (var entityId in matchedEntityIds)
            {
                var targetPath = ResolveAnchorTargetPath(anchor);
                if (anchor.Kind == AnchorKind.RunningProcess || anchor.IsRunning)
                {
                    AddEdge(
                        entityId,
                        entityId,
                        targetPath ?? anchor.DisplayName,
                        DependencyEdgeKind.LiveProcessOrLock,
                        $"Running process/active anchor '{anchor.DisplayName}' ({anchor.ExecutablePath ?? anchor.InstallPath ?? anchor.AnchorId}) actively locks or uses this entity.",
                        blocksDeletion: true);
                }

                if (anchor.Kind != AnchorKind.RunningProcess && !string.IsNullOrWhiteSpace(targetPath))
                {
                    AddEdge(
                        entityId,
                        entityId,
                        targetPath,
                        DependencyEdgeKind.RegistryOrServiceLink,
                        anchor.IsGhostRegistry
                            ? $"Ghost registry anchor '{anchor.DisplayName}' ({anchor.SourceKeyOrPath ?? anchor.AnchorId}) points to missing path '{targetPath}' (read-only in MVP)."
                            : $"Live {anchor.Kind} anchor '{anchor.DisplayName}' (v{anchor.Version ?? "?"}) registered at '{targetPath}'.",
                        blocksDeletion: !anchor.IsGhostRegistry);
                }
            }
        }

        // 3b. Active ENV / CLI cache root bindings
        foreach (var dynamicPath in dynamicPaths)
        {
            ct.ThrowIfCancellationRequested();
            var owningEntity = ResolveEntityForPath(dynamicPath.CanonicalPath);
            if (owningEntity is null)
            {
                continue;
            }

            AddEdge(
                owningEntity,
                owningEntity,
                dynamicPath.CanonicalPath,
                DependencyEdgeKind.EnvOrToolchainBinding,
                $"Active {dynamicPath.SourceKind} binding '{dynamicPath.Key}' ({dynamicPath.Ecosystem}) targets '{dynamicPath.CanonicalPath}'.",
                blocksDeletion: false);
        }

        // 5. InstallerLineage: link *-updater / installer packages to installed app anchors/entities
        foreach (var seed in entitiesById.Values)
        {
            ct.ThrowIfCancellationRequested();
            if (!seed.Kind.Equals("updater", StringComparison.OrdinalIgnoreCase))
            {
                continue;
            }

            var updaterStem = ExtractUpdaterAppStem(seed.DisplayName, seed.Members.Select(static m => m.CanonicalPath));
            if (string.IsNullOrWhiteSpace(updaterStem))
            {
                continue;
            }

            var parentAnchor = anchors.FirstOrDefault(a =>
                !a.IsGhostRegistry
                && MatchesAppStem(updaterStem, a.DisplayName, a.InstallPath, a.ExecutablePath));

            if (parentAnchor is not null)
            {
                var targetPath = ResolveAnchorTargetPath(parentAnchor) ?? parentAnchor.DisplayName;
                var targetEntityId = targetPath is not null ? ResolveEntityForPath(targetPath) : null;
                AddEdge(
                    seed.EntityId,
                    targetEntityId,
                    targetPath ?? parentAnchor.DisplayName,
                    DependencyEdgeKind.InstallerLineage,
                    $"Updater cache '{seed.DisplayName}' belongs to installed app '{parentAnchor.DisplayName}'; clearing pending updater packages does not touch installed binaries.",
                    blocksDeletion: false);
            }
        }

        var readonlyConfigTargets = configTargetsByEntity.ToDictionary(
            static kv => kv.Key,
            static kv => (IReadOnlyList<string>)kv.Value,
            StringComparer.OrdinalIgnoreCase);

        return new DependencyExtractionResult(
            Edges: edges,
            GitWorktreeRoots: gitWorktreeRoots,
            LiveWslVhdxPaths: liveWslVhdxPaths,
            DanglingVhdxPaths: danglingVhdxPaths,
            BrokenPythonVenvPaths: brokenVenvs,
            LivePythonVenvPaths: liveVenvs,
            CrossDriveConfigTargetsByEntity: readonlyConfigTargets);
    }

    internal static IReadOnlyList<string> TryParseWeChatConfigTargets(string configFilePath)
    {
        var content = TryReadBoundedText(configFilePath);
        if (string.IsNullOrWhiteSpace(content))
        {
            return Array.Empty<string>();
        }

        var results = new List<string>();
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var unescaped = content.Replace(@"\\", @"\");

        foreach (Match match in WindowsDrivePathRegex.Matches(unescaped))
        {
            var raw = match.Value.Trim().Trim('"', '\'', ';', ',', ')');
            if (UnifiedPathGuard.TryNormalizeLocalWindowsPath(raw, out var norm, out _, out _)
                && norm.Length > 3
                && seen.Add(norm))
            {
                results.Add(norm);
            }
        }

        return results;
    }

    internal static IReadOnlyList<string> TryParseSteamLibraryFolders(string vdfFilePath)
    {
        var content = TryReadBoundedText(vdfFilePath);
        if (string.IsNullOrWhiteSpace(content))
        {
            return Array.Empty<string>();
        }

        var results = new List<string>();
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        foreach (Match match in SteamVdfPathRegex.Matches(content))
        {
            var raw = match.Groups[1].Value.Replace(@"\\", @"\").Trim();
            if (UnifiedPathGuard.TryNormalizeLocalWindowsPath(raw, out var norm, out _, out _)
                && norm.Length > 3
                && seen.Add(norm))
            {
                results.Add(norm);
            }
        }

        return results;
    }

    internal static string? TryParseGitWorktreeFile(string gitFilePath, string worktreeRoot)
    {
        var content = TryReadBoundedText(gitFilePath);
        if (string.IsNullOrWhiteSpace(content))
        {
            return null;
        }

        foreach (var line in content.Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            if (!line.StartsWith("gitdir:", StringComparison.OrdinalIgnoreCase))
            {
                continue;
            }

            var rawTarget = line["gitdir:".Length..].Trim().Replace('/', '\\');
            if (string.IsNullOrWhiteSpace(rawTarget))
            {
                return null;
            }

            try
            {
                var combined = Path.IsPathRooted(rawTarget)
                    ? rawTarget
                    : Path.GetFullPath(Path.Combine(worktreeRoot, rawTarget));

                return UnifiedPathGuard.TryNormalizeLocalWindowsPath(combined, out var normalized, out _, out _)
                    ? normalized
                    : null;
            }
            catch
            {
                return null;
            }
        }

        return null;
    }

    /// <summary>
    /// Parses pyvenv.cfg and returns the canonical display path plus exact candidate Python interpreter executables.
    /// Rejects relative, UNC, and device paths (returns null) so local graph scans never probe network shares.
    /// </summary>
    internal static (string DisplayPath, IReadOnlyList<string> CandidateExecutables)? TryParsePyVenvInterpreter(string pyvenvCfgPath)
    {
        var content = TryReadBoundedText(pyvenvCfgPath);
        if (string.IsNullOrWhiteSpace(content))
        {
            return null;
        }

        string? homeRaw = null;
        string? exeRaw = null;

        foreach (var line in content.Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            var eq = line.IndexOf('=');
            if (eq <= 0 || eq >= line.Length - 1)
            {
                continue;
            }

            var key = line[..eq].Trim();
            var value = line[(eq + 1)..].Trim().Trim('"');
            if (key.Equals("home", StringComparison.OrdinalIgnoreCase))
            {
                homeRaw = value;
            }
            else if (key.Equals("executable", StringComparison.OrdinalIgnoreCase))
            {
                exeRaw = value;
            }
        }

        // Prefer explicit `executable = ...` when recorded in pyvenv.cfg.
        if (!string.IsNullOrWhiteSpace(exeRaw))
        {
            if (!UnifiedPathGuard.TryNormalizeLocalWindowsPath(exeRaw, out var normExe, out _, out _))
            {
                return null;
            }

            return (normExe, new[] { normExe });
        }

        if (!string.IsNullOrWhiteSpace(homeRaw))
        {
            if (!UnifiedPathGuard.TryNormalizeLocalWindowsPath(homeRaw, out var normHome, out _, out _))
            {
                return null;
            }

            // Verify an actual Python interpreter executable exists under `home` (not merely an empty leftover folder!).
            var candidates = new[]
            {
                Path.Combine(normHome, "python.exe"),
                Path.Combine(normHome, "python3.exe"),
                Path.Combine(normHome, "pythonw.exe"),
            };

            return (normHome, candidates);
        }

        return null;
    }

    internal static bool HasWslOrDockerVhdxOwnershipContext(string canonicalPath, string fileName)
    {
        if (fileName.Equals("ext4.vhdx", StringComparison.OrdinalIgnoreCase)
            || fileName.Equals("docker_data.vhdx", StringComparison.OrdinalIgnoreCase))
        {
            return true;
        }

        var segments = canonicalPath.Split('\\', StringSplitOptions.RemoveEmptyEntries);
        for (int i = 1; i < segments.Length - 1; i++)
        {
            var seg = segments[i];
            if (seg.Equals("wsl", StringComparison.OrdinalIgnoreCase)
                || seg.Equals("wslc", StringComparison.OrdinalIgnoreCase)
                || seg.Equals("lxss", StringComparison.OrdinalIgnoreCase)
                || seg.StartsWith("CanonicalGroupLimited.", StringComparison.OrdinalIgnoreCase)
                || seg.StartsWith("TheDebianProject.", StringComparison.OrdinalIgnoreCase)
                || seg.StartsWith("KaliLinux.", StringComparison.OrdinalIgnoreCase)
                || (seg.Equals("Docker", StringComparison.OrdinalIgnoreCase)
                    && i + 1 < segments.Length - 1
                    && segments[i + 1].Equals("wsl", StringComparison.OrdinalIgnoreCase)))
            {
                return true;
            }
        }

        return false;
    }

    private static bool IsWeChatConfigFile(string canonicalPath, string fileName)
    {
        if (!fileName.EndsWith(".ini", StringComparison.OrdinalIgnoreCase)
            && !fileName.Equals("global_config", StringComparison.OrdinalIgnoreCase)
            && !fileName.Equals("config.json", StringComparison.OrdinalIgnoreCase))
        {
            return false;
        }

        return canonicalPath.Contains(@"\Tencent\xwechat\", StringComparison.OrdinalIgnoreCase)
            || canonicalPath.Contains(@"\Tencent\WeChat\", StringComparison.OrdinalIgnoreCase)
            || canonicalPath.Contains(@"\WeChat Files\All Users\config\", StringComparison.OrdinalIgnoreCase);
    }

    private static bool IsHardlinkShared(ScannedNodeRecord node)
    {
        if (node.HardlinkSharedBytes > 0)
        {
            return true;
        }

        if (node.ExclusiveFreeableBytes.HasValue && node.ExclusiveFreeableBytes.Value < node.AllocatedBytes)
        {
            return true;
        }

        return !node.IsDirectory && node.LinkCount > 1;
    }

    private static string? FindEntityByRulePrefix(
        IReadOnlyDictionary<string, LogicalEntitySeed> entitiesById,
        string ruleIdPrefix)
    {
        return entitiesById.Values
            .FirstOrDefault(e => e.MatchedRuleId is not null
                                 && e.MatchedRuleId.StartsWith(ruleIdPrefix, StringComparison.OrdinalIgnoreCase))
            ?.EntityId;
    }

    private static IReadOnlyList<string> FindEntitiesForAnchor(
        LiveAnchorRecord anchor,
        IReadOnlyList<LiveAnchorRecord> installedAnchors,
        IReadOnlyList<LogicalEntitySeed> anchoredSeeds,
        IReadOnlyDictionary<string, string> entityIdByPath,
        string[] memberPaths,
        CancellationToken ct)
    {
        var matches = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var anchorPaths = new List<string>();
        var effectiveDisplayNames = new List<string> { anchor.DisplayName };

        if (!string.IsNullOrWhiteSpace(anchor.InstallPath)
            && UnifiedPathGuard.TryNormalizeLocalWindowsPath(anchor.InstallPath, out var normInstall, out _, out _))
        {
            anchorPaths.Add(normInstall);
        }

        string? normExePath = null;
        if (!string.IsNullOrWhiteSpace(anchor.ExecutablePath)
            && UnifiedPathGuard.TryNormalizeLocalWindowsPath(anchor.ExecutablePath, out var normExe, out _, out _))
        {
            normExePath = normExe;
            anchorPaths.Add(normExe);
            var exeDir = Path.GetDirectoryName(normExe);
            if (!string.IsNullOrWhiteSpace(exeDir))
            {
                anchorPaths.Add(exeDir);
            }
        }

        // Join running processes to installed application anchors that share the same ExecutablePath or InstallPath
        // (e.g., running process "chrome" at C:\Program Files\Google\Chrome\Application\chrome.exe -> "Google Chrome").
        if (anchor.Kind == AnchorKind.RunningProcess || anchor.IsRunning)
        {
            foreach (var installed in installedAnchors)
            {
                bool linkedByExe = !string.IsNullOrWhiteSpace(normExePath)
                    && !string.IsNullOrWhiteSpace(installed.ExecutablePath)
                    && UnifiedPathGuard.TryNormalizeLocalWindowsPath(installed.ExecutablePath, out var instExe, out _, out _)
                    && normExePath.Equals(instExe, StringComparison.OrdinalIgnoreCase);

                bool linkedByInstallDir = !string.IsNullOrWhiteSpace(normExePath)
                    && !string.IsNullOrWhiteSpace(installed.InstallPath)
                    && UnifiedPathGuard.TryNormalizeLocalWindowsPath(installed.InstallPath, out var instDir, out _, out _)
                    && IsSameOrDescendantPath(normExePath, instDir);

                if (linkedByExe || linkedByInstallDir)
                {
                    effectiveDisplayNames.Add(installed.DisplayName);
                    if (!string.IsNullOrWhiteSpace(installed.InstallPath)
                        && UnifiedPathGuard.TryNormalizeLocalWindowsPath(installed.InstallPath, out var normInstDir, out _, out _))
                    {
                        anchorPaths.Add(normInstDir);
                    }
                }
            }
        }

        foreach (var path in anchorPaths.Distinct(StringComparer.OrdinalIgnoreCase))
        {
            for (string? ancestor = path; ancestor is not null; ancestor = Path.GetDirectoryName(ancestor))
            {
                if (entityIdByPath.TryGetValue(ancestor, out var owner)) matches.Add(owner);
            }

            var prefix = path.TrimEnd('\\') + "\\";
            var start = Array.BinarySearch(memberPaths, prefix, StringComparer.OrdinalIgnoreCase);
            for (int i = start < 0 ? ~start : start; i < memberPaths.Length &&
                 memberPaths[i].StartsWith(prefix, StringComparison.OrdinalIgnoreCase); i++)
            {
                if ((i & 1023) == 0) ct.ThrowIfCancellationRequested();
                matches.Add(entityIdByPath[memberPaths[i]]);
            }
        }

        foreach (var seed in anchoredSeeds)
        {
            if (seed.PrimaryAnchor is not null
                && (seed.PrimaryAnchor.AnchorId.Equals(anchor.AnchorId, StringComparison.OrdinalIgnoreCase)
                    || effectiveDisplayNames.Any(dn => seed.PrimaryAnchor.DisplayName.Equals(dn, StringComparison.OrdinalIgnoreCase))))
            {
                matches.Add(seed.EntityId);
                continue;
            }

            if ((anchor.Kind == AnchorKind.RunningProcess || anchor.IsRunning)
                && seed.Rule?.Anchors.RegistryUninstallPatterns is { Count: > 0 })
            {
                var exeName = string.IsNullOrWhiteSpace(anchor.ExecutablePath)
                    ? string.Empty
                    : Path.GetFileNameWithoutExtension(anchor.ExecutablePath);

                foreach (var pattern in seed.Rule.Anchors.RegistryUninstallPatterns)
                {
                    if (effectiveDisplayNames.Any(dn => RulePackEvaluator.WildcardMatch(dn, pattern))
                        || (!string.IsNullOrEmpty(exeName) && RulePackEvaluator.WildcardMatch(exeName, pattern)))
                    {
                        matches.Add(seed.EntityId);
                        break;
                    }
                }
            }
        }

        return matches.ToArray();
    }

    private static string? ResolveAnchorTargetPath(LiveAnchorRecord anchor)
    {
        if (!string.IsNullOrWhiteSpace(anchor.InstallPath)
            && UnifiedPathGuard.TryNormalizeLocalWindowsPath(anchor.InstallPath, out var normInstall, out _, out _))
        {
            return normInstall;
        }

        if (!string.IsNullOrWhiteSpace(anchor.ExecutablePath)
            && UnifiedPathGuard.TryNormalizeLocalWindowsPath(anchor.ExecutablePath, out var normExe, out _, out _))
        {
            return normExe;
        }

        return null;
    }

    private static string? ExtractUpdaterAppStem(string displayName, IEnumerable<string> memberPaths)
    {
        foreach (var path in memberPaths)
        {
            var leaf = Path.GetFileName(path.TrimEnd('\\'));
            if (leaf.EndsWith("-updater", StringComparison.OrdinalIgnoreCase) && leaf.Length > "-updater".Length)
            {
                var stem = leaf[..^"-updater".Length].TrimStart('@');
                if (stem.EndsWith("-desktop", StringComparison.OrdinalIgnoreCase))
                {
                    stem = stem[..^"-desktop".Length];
                }

                return stem;
            }

            if (leaf.Equals("AutoUpdate", StringComparison.OrdinalIgnoreCase))
            {
                var parent = Path.GetFileName(Path.GetDirectoryName(path) ?? string.Empty);
                if (!string.IsNullOrWhiteSpace(parent))
                {
                    return parent;
                }
            }

            if (leaf.EndsWith("Installer", StringComparison.OrdinalIgnoreCase) && leaf.Length > "Installer".Length)
            {
                return leaf[..^"Installer".Length];
            }
        }

        return string.IsNullOrWhiteSpace(displayName) ? null : displayName;
    }

    private static bool MatchesAppStem(string stem, string displayName, string? installPath, string? executablePath)
    {
        if (string.IsNullOrWhiteSpace(stem) || stem.Length < 2)
        {
            return false;
        }

        var normalizedStem = NormalizeAlphaNum(stem);
        if (normalizedStem.Length < 2)
        {
            return false;
        }

        if (NormalizeAlphaNum(displayName).Contains(normalizedStem, StringComparison.OrdinalIgnoreCase))
        {
            return true;
        }

        if (!string.IsNullOrWhiteSpace(installPath)
            && NormalizeAlphaNum(installPath).Contains(normalizedStem, StringComparison.OrdinalIgnoreCase))
        {
            return true;
        }

        if (!string.IsNullOrWhiteSpace(executablePath)
            && NormalizeAlphaNum(executablePath).Contains(normalizedStem, StringComparison.OrdinalIgnoreCase))
        {
            return true;
        }

        return false;
    }

    private static string NormalizeAlphaNum(string input)
        => new string(input.Where(char.IsLetterOrDigit).ToArray()).ToLowerInvariant();

    private static bool IsSameOrDescendantPath(string candidate, string root)
    {
        if (candidate.Equals(root, StringComparison.OrdinalIgnoreCase))
        {
            return true;
        }

        return candidate.StartsWith(root.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase);
    }

    private static string? TryReadBoundedText(string filePath)
    {
        if (string.IsNullOrWhiteSpace(filePath) || !File.Exists(filePath))
        {
            return null;
        }

        try
        {
            var info = new FileInfo(filePath);
            if (!info.Exists || info.Length == 0 || info.Length > MaxConfigReadBytes)
            {
                return null;
            }

            return File.ReadAllText(filePath);
        }
        catch
        {
            return null;
        }
    }
}

/// <summary>
/// Internal mutable entity clustering accumulator used during DP1 graph construction before freezing into LogicalEntityRecord.
/// </summary>
public sealed class LogicalEntitySeed
{
    public required string EntityId { get; init; }
    public required string Kind { get; set; }
    public required string DisplayName { get; set; }
    public string? Publisher { get; set; }
    public string? Version { get; set; }
    public EntityLifecycleStatus Status { get; set; } = EntityLifecycleStatus.StandaloneDataset;
    public RiskTier RiskTier { get; set; } = RiskTier.T2ReviewConfirm;
    public int OrphanScore { get; set; }
    public string? MatchedRuleId { get; set; }
    public RuleDefinition? Rule { get; set; }
    public LiveAnchorRecord? PrimaryAnchor { get; set; }
    public List<EntityMemberNode> Members { get; } = new();
    public HashSet<string> MemberPathSet { get; } = new(StringComparer.OrdinalIgnoreCase);
}
