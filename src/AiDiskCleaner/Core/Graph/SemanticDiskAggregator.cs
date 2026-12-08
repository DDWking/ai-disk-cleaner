using System.Globalization;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using AiDiskCleaner.Core.Firewall;
using AiDiskCleaner.Core.Scan;
using AiDiskCleaner.Core.Storage;
using AiDiskCleaner.Services;

namespace AiDiskCleaner.Core.Graph;

/// <summary>Assigns physical slots before packing their owning paths into review units.</summary>
public sealed class SemanticDiskAggregator
{
    private const long MiB = 1024L * 1024;
    private static readonly StringComparer Paths = StringComparer.OrdinalIgnoreCase;
    private readonly RulePackEvaluator _rules;
    private readonly IUnifiedPathGuard _guard;
    private readonly DependencyEdgeExtractor _edges;
    private readonly bool _hasVirtualDiskContext;
    private readonly IReadOnlyList<ResolvedDynamicPath> _dynamicPaths;

    public SemanticDiskAggregator(RulePackEvaluator ruleEvaluator, DependencyEdgeExtractor? dependencyEdgeExtractor = null,
        IUnifiedPathGuard? pathGuard = null, IReadOnlyList<ResolvedDynamicPath>? dynamicPaths = null)
    {
        _rules = ruleEvaluator ?? throw new ArgumentNullException(nameof(ruleEvaluator));
        _guard = pathGuard ?? UnifiedPathGuard.Default;
        _hasVirtualDiskContext = dependencyEdgeExtractor is not null;
        _edges = dependencyEdgeExtractor ?? new DependencyEdgeExtractor(new SnapshotWslProvider([]));
        _dynamicPaths = dynamicPaths ?? [];
    }

    public static async Task<SemanticDiskAggregator> CreateDefaultAsync(CancellationToken ct = default)
    {
        var (rules, paths) = await RulePackEvaluator.CreateWithDynamicPathsAsync(enableCliProbes: true, ct: ct).ConfigureAwait(false);
        var registrations = new RegistryWslDistroProvider().GetRegisteredDistros();
        var edges = new DependencyEdgeExtractor(new SnapshotWslProvider(registrations));
        return new SemanticDiskAggregator(rules, edges, dynamicPaths: paths);
    }

    /// <summary>Partitions the arenas using the optional canonical keep set returned by <see cref="PersistentKeepPolicy.ReadPaths"/>.</summary>
    public SemanticAggregationResult Aggregate(string scanId, IReadOnlyList<ScanArena> arenas,
        IReadOnlyList<LiveAnchorRecord> anchors, IReadOnlyList<VolumeReconciliation>? volumeSummaries = null,
        IReadOnlySet<string>? persistentKeepPaths = null, int? maxAiUnits = null, CancellationToken ct = default,
        AdaptiveAggregationPolicy? policy = null)
    {
        using var op = AppLog.Begin("Aggregate");
        try
        {
            ArgumentException.ThrowIfNullOrWhiteSpace(scanId);
            ct.ThrowIfCancellationRequested();
            bool explicitCeiling = policy is null && maxAiUnits.HasValue;
            int capped = Math.Clamp(maxAiUnits ?? 300, 10, 1200);
            var effectivePolicy = policy ?? (explicitCeiling
                ? new AdaptiveAggregationPolicy(TargetUnknownCoverageRatio: 1.0, SoftMaxUnits: capped, HardCeilingUnits: capped)
                : new AdaptiveAggregationPolicy());
            if (!double.IsFinite(effectivePolicy.TargetUnknownCoverageRatio) || effectivePolicy.TargetUnknownCoverageRatio is < 0 or > 1
                || effectivePolicy.MinFloorBytes < 0 || effectivePolicy.MaxFloorBytes < effectivePolicy.MinFloorBytes
                || effectivePolicy.SoftMaxUnits < 1 || effectivePolicy.HardCeilingUnits < 2 || effectivePolicy.MaxOverflowSamplePaths < 1)
                throw new ArgumentOutOfRangeException(nameof(policy));
            var keeps = new HashSet<string>((persistentKeepPaths ?? Enumerable.Empty<string>()).Select(ReviewTargetIdentity.NormalizeCanonicalPath), Paths);
            var keepAncestors = new HashSet<string>(Paths);
            foreach (string path in keeps)
                for (string? parent = Path.GetDirectoryName(path); parent is not null && keepAncestors.Add(parent); parent = Path.GetDirectoryName(parent)) { }
            var active = anchors.Where(a => !a.IsGhostRegistry).OrderByDescending(a => a.IsRunning)
                .ThenBy(a => a.Kind).ThenBy(a => a.DisplayName, StringComparer.Ordinal).ThenBy(a => a.AnchorId, StringComparer.Ordinal).ToArray();
            var ghosts = anchors.Where(a => a.IsGhostRegistry).OrderBy(a => a.AnchorId, StringComparer.Ordinal).ToArray();
            var installs = new Dictionary<string, LiveAnchorRecord>(Paths);
            var stems = new Dictionary<string, LiveAnchorRecord>(Paths);
            foreach (var anchor in active)
            {
                AddStem(anchor.DisplayName);
                if (UnifiedPathGuard.TryNormalizeLocalWindowsPath(anchor.InstallPath, out var install, out _, out _)) AddRoot(install);
                if (UnifiedPathGuard.TryNormalizeLocalWindowsPath(anchor.ExecutablePath, out var exe, out _, out _))
                {
                    if (Path.GetDirectoryName(exe) is { } parent) AddRoot(parent);
                    AddStem(Path.GetFileNameWithoutExtension(exe));
                }
                void AddStem(string name) { if (AppStem(name) is { } stem) stems.TryAdd(stem, anchor); }
                void AddRoot(string path) { installs.TryAdd(path, anchor); AddStem(Path.GetFileName(path)); }
            }

            var volumes = arenas.OrderBy(a => a.VolumeSerial, Paths).ThenBy(a => a.RootCanonicalPath, Paths)
                .Select(a => new Volume(a, ct)).ToArray();
            var parts = new List<Part>();
            foreach (var volume in volumes)
            {
                Discover(volume, keeps, keepAncestors, installs, stems, ct);
                volume.ClaimInPriorityOrder();
                parts.AddRange(volume.Parts);
            }

            var zoneBytes = new long[4];
            foreach (var part in parts) zoneBytes[(int)part.Zone] += part.Bytes;
            var accounting = new ZoneAccountingSummary(zoneBytes[0], zoneBytes[1], zoneBytes[2], zoneBytes[3],
                volumes.Sum(v => v.Arena.DedupedMftAllocatedBytes));
            if (!accounting.IsExactClosed) throw new InvalidDataException("分区总字节数与物理扫描结果不符。");

            long totalUnknownBytes = zoneBytes[(int)DiskZoneKind.Zone2SemanticAiCandidate] + zoneBytes[(int)DiskZoneKind.Zone3MicroOrphanCluster];
            long computedFloor = totalUnknownBytes <= 0 ? effectivePolicy.MinFloorBytes
                : Math.Clamp((long)(totalUnknownBytes * 0.0005), effectivePolicy.MinFloorBytes, effectivePolicy.MaxFloorBytes);
            var units = GroupUnits(parts.Where(p => p.Zone >= DiskZoneKind.Zone2SemanticAiCandidate && (p.HasOwnedEntries || p.Volume.HasAiAlias(p))));
            int rawCount = units.Count;
            units = SelectUnits(units, effectivePolicy, totalUnknownBytes, computedFloor, explicitCeiling, out int overflowMerged);
            foreach (var group in units)
                foreach (var part in group.Parts) part.Group = group;
            foreach (var volume in volumes) volume.CollectOwnedMetadata(_hasVirtualDiskContext);

            var cards = parts
                .Where(p => p.Kind == Kind.Cache && p.FileCount > 0 && p.Bytes > 0)
                .GroupBy(p => $"{p.Volume.Arena.VolumeSerial.ToUpperInvariant()}\n{p.Match!.Rule.Id.ToLowerInvariant()}", StringComparer.Ordinal)
                .Select(g => BuildGroupedCard(scanId, g.ToArray()))
                .OfType<DecisionCardV2>()
                .OrderByDescending(c => c.TotalAllocatedBytes)
                .ThenBy(c => c.CardId, StringComparer.Ordinal)
                .ToList();
            var protectedItems = new List<KeptTrustItem>();
            var recordedAt = DateTimeOffset.UtcNow;
            foreach (var part in parts.OrderBy(p => p.Path, Paths))
            {
                if ((part.Kind == Kind.Hard && part.FileCount > 0) || part.Kind is Kind.Keep or Kind.Protected)
                {
                    bool userKeep = part.Kind == Kind.Keep;
                    protectedItems.Add(new KeptTrustItem(part.Path, Leaf(part.Path), part.Bytes,
                        userKeep ? "你已将此位置设为保留。" : "此位置包含受保护的系统或应用数据。",
                        userKeep ? "用户保留记录" : "本地保护规则", recordedAt,
                        part.Kind == Kind.Protected && !part.ProtectsSubtree ? KeepPathScope.EntityOnly : KeepPathScope.Subtree));
                }
            }

            var output = FreezeUnits(units, active, effectivePolicy.MaxOverflowSamplePaths, ct);
            long directBytes = 0, overflowBytes = 0;
            int directCount = 0, overflowCount = 0;
            foreach (var unit in output)
            {
                if (unit.IsOverflowSummary) { overflowBytes += unit.AllocatedBytes; overflowCount++; }
                else { directBytes += unit.AllocatedBytes; directCount++; }
            }
            var coverage = new AggregationCoverageMetrics(totalUnknownBytes, directBytes, overflowBytes,
                totalUnknownBytes <= 0 ? 1.0 : (double)directBytes / totalUnknownBytes, computedFloor, rawCount, directCount, overflowCount);
            op.Done($"cards={cards.Count} aiUnits={output.Count}/{rawCount} overflow={overflowMerged} protected={protectedItems.Count}", cards.Count);
            return new SemanticAggregationResult(scanId, accounting, cards, protectedItems, output, active, ghosts,
                MachineSummary(arenas, volumeSummaries ?? [], accounting, active), rawCount, overflowMerged, coverage, EffectiveRules: _rules);
        }
        catch (OperationCanceledException)
        {
            op.Canceled();
            throw;
        }
    }

    private enum Kind { Hard, Keep, Protected, Cache, Active, ActiveChild, Project, App, Directory, Loose, Stray }

    // Manual Keep can mask discovery; deletion authorization must inspect the original index without that override.
    internal static bool HasIndependentTreeProtection(ScanArena arena, string path, IReadOnlyList<LiveAnchorRecord> anchors,
        RulePackEvaluator? effectiveRules = null, CancellationToken ct = default)
    {
        ct.ThrowIfCancellationRequested();
        var target = InMemoryVolumeScanService.ResolveNodeByPath(arena, path);
        if (target is null) return true;
        var live = LiveAnchorMap.Build(anchors.Where(a => !a.IsGhostRegistry).ToArray());
        var roots = LiveAnchorMap.EnumerateCanonicalLocalRoots(anchors);
        if (new AiDiskCleaner.Core.Agent.WindowsPathOverlapIndex(roots).ContainsOrHasDescendant(path)) return true;
        var rules = effectiveRules ?? RulePackEvaluator.Default;
        var namesByParent = new Dictionary<int, HashSet<string>>();
        int selected = checked((int)target.NodeId);
        // An ancestor's entity-only rule permits safe children; a subtree rule or hard boundary does not.
        for (int parent = arena.GetParentNodeIdx(selected); parent >= 0; parent = arena.GetParentNodeIdx(parent))
        {
            ct.ThrowIfCancellationRequested();
            if (Blocked(parent, ancestor: true)) return true;
        }
        var pending = new Stack<int>();
        pending.Push(selected);
        while (pending.TryPop(out int node))
        {
            ct.ThrowIfCancellationRequested();
            if (Blocked(node, ancestor: false)) return true;
            for (int child = arena.GetFirstChild(node); child >= 0; child = arena.GetNextSibling(child))
            {
                ct.ThrowIfCancellationRequested();
                pending.Push(child);
            }
        }
        return false;

        bool Blocked(int node, bool ancestor)
        {
            string canonical = arena.GetCanonicalPath(node);
            var guard = UnifiedPathGuard.Default.Evaluate(canonical, arena.GetNodeAttributes(node), arena.GetNodeReparseTag(node));
            if (guard.Policy is PathGuardPolicy.BlockSubtree or PathGuardPolicy.BlockedReparsePoint or
                PathGuardPolicy.BlockedCloudPlaceholder or PathGuardPolicy.SpecialManagedBucket ||
                arena.IsReparsePointNode(node) || arena.IsCloudPlaceholderNode(node) || arena.IsSystemMetaNode(node) || arena.IsQuarantineNode(node)) return true;
            bool active = live.TryMatchPath(canonical, out var activeAnchor);
            var match = rules.Evaluate(canonical, Names(arena.GetParentNodeIdx(node)), Names(node),
                allowDiskMarkerProbe: false, hasVerifiedAppContext: active);
            if (match is { IsProtectedSubMatch: true } or { EffectiveRiskTier: >= RiskTier.T3ProtectedAsset })
                return !ancestor || match.IsProtectedSubMatch || match.Rule.SafeSubs is not { Count: > 0 };
            return !ancestor && active && !LiveAnchorMap.AllowsCleanupInsideActiveAnchor(match, activeAnchor);
        }

        HashSet<string>? Names(int parent)
        {
            if (parent < 0) return null;
            if (namesByParent.TryGetValue(parent, out var cached)) return cached;
            var names = new HashSet<string>(Paths);
            for (int child = arena.GetFirstChild(parent); child >= 0; child = arena.GetNextSibling(child))
            {
                ct.ThrowIfCancellationRequested();
                names.Add(arena.GetNodeName(child));
            }
            namesByParent.Add(parent, names);
            return names;
        }
    }

    // Parts describe namespace ownership. Only the physical winner increments Bytes and FileCount.
    private sealed class Part(Volume volume, int node, string path, Kind kind)
    {
        public readonly Volume Volume = volume;
        public readonly int Node = node;
        public readonly string Path = path;
        public readonly Kind Kind = kind;
        public RuleEvaluationMatch? Match;
        public LiveAnchorRecord? Anchor;
        public Part? AppInstall;
        public HashSet<Part>? SpecialAliasOwners;
        public string? Stem, AppContainer, ProjectMarker;
        public readonly List<int> Files = [];
        public readonly List<(string Path, long Bytes)> Targets = [];
        public int DirCount, FileCount;
        public long Bytes, Shared, Oldest, Newest;
        public bool UnknownExclusive, HasSpecial, HasEmptyDirectory;
        public bool HasOwnedEntries => FileCount > 0 || HasEmptyDirectory;
        public DiskZoneKind Zone;
        public Group? Group;
        public bool ProtectsSubtree => Kind == Kind.Keep || (Kind == Kind.Protected &&
            (Match!.IsProtectedSubMatch || Match.Rule.SafeSubs is not { Count: > 0 }));
        public SemanticUnitDomain Domain => Zone == DiskZoneKind.Zone3MicroOrphanCluster ? SemanticUnitDomain.MicroOrphanCluster : Kind switch
        {
            Kind.ActiveChild => SemanticUnitDomain.ActiveAppUnmatchedSubdir,
            Kind.Project => SemanticUnitDomain.DevEnvAndVirtualDisk,
            Kind.App => SemanticUnitDomain.AppDataOrphan,
            Kind.Loose when HasSpecial => SemanticUnitDomain.DevEnvAndVirtualDisk,
            _ => SemanticUnitDomain.UserCustomAndLargeFiles,
        };
        public void ObserveTime(long ticks)
        {
            if (ticks <= 0) return;
            if (Oldest == 0 || ticks < Oldest) Oldest = ticks;
            Newest = Math.Max(Newest, ticks);
        }
    }

    private readonly record struct Frame(int Node, string Path, HashSet<string>? Siblings, Part? Known, Part? Boundary,
        bool HasAppContext = false, bool CacheBlocked = false);

    private void Discover(Volume v, HashSet<string> keeps, HashSet<string> keepAncestors, Dictionary<string, LiveAnchorRecord> installs,
        Dictionary<string, LiveAnchorRecord> stems, CancellationToken ct)
    {
        var a = v.Arena;
        int root = a.RootNodeIdx;
        if (root < 0) return;
        var looseByParent = new Dictionary<int, Part>();
        var stack = new Stack<Frame>();
        stack.Push(new Frame(root, a.RootCanonicalPath, null, null, null));
        while (stack.TryPop(out var f))
        {
            ct.ThrowIfCancellationRequested();
            int n = f.Node;
            bool dir = a.IsDirectoryNode(n);
            var guard = _guard.Evaluate(f.Path, a.GetNodeAttributes(n), a.GetNodeReparseTag(n), hasReparseAncestor: false);
            if (guard.Policy is PathGuardPolicy.BlockSubtree or PathGuardPolicy.SpecialManagedBucket
                or PathGuardPolicy.BlockedReparsePoint or PathGuardPolicy.BlockedCloudPlaceholder
                || (dir && a.IsReparsePointNode(n)) || a.IsCloudPlaceholderNode(n) || a.IsSystemMetaNode(n) || a.IsQuarantineNode(n))
            {
                v.Owner[n] = v.Add(n, f.Path, Kind.Hard);
                continue; // Already indexed descendants are accounted by slot, without visiting their paths.
            }

            HashSet<string>? names = null;
            string? marker = null;
            bool hasChildDirectory = false;
            for (int c = a.GetFirstChild(n); c >= 0; c = a.GetNextSibling(c))
            {
                string name = a.GetNodeName(c);
                (names ??= new(Paths)).Add(name);
                bool childDir = a.IsDirectoryNode(c);
                hasChildDirectory |= childDir;
                if (DependencyEdgeExtractor.IsRepositoryMarker(name) || (!childDir && DependencyEdgeExtractor.IsProjectMarker(name)))
                {
                    if (marker is null || Paths.Compare(name, marker) < 0) marker = name;
                }
            }

            var known = f.Known;
            LiveAnchorRecord? activeAnchor = installs.TryGetValue(f.Path, out var directInstall)
                ? directInstall
                : (f.Boundary?.Kind is Kind.Active or Kind.ActiveChild ? f.Boundary.Anchor : null);
            if (activeAnchor is not null && known?.Kind == Kind.Cache
                && !LiveAnchorMap.AllowsCleanupInsideActiveAnchor(known.Match, activeAnchor))
            {
                known = null;
            }
            bool hasAppContext = f.HasAppContext || installs.ContainsKey(f.Path);
            bool cacheBlocked = f.CacheBlocked;
            bool executionBlocked = ExecutionPathFence.EvaluateStaticHardFence(f.Path) is not null;
            bool kept = keeps.Contains(f.Path) || (!dir && keepAncestors.Contains(f.Path))
                || (n == root && keeps.Any(k => f.Path.StartsWith(k.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase)));
            if (kept && known?.Kind != Kind.Keep) known = v.Add(n, f.Path, Kind.Keep);
            if (known?.ProtectsSubtree != true)
            {
                var match = _rules.Evaluate(f.Path, f.Siblings, names, allowDiskMarkerProbe: false, hasVerifiedAppContext: hasAppContext);
                bool generated = match is not null && !v.ContainsRepository[n]
                    && RulePackEvaluator.IsVerifiedBuildOutput(match.Rule, match.MatchedMarkerName);
                if (match is not null && (match.DirectDeleteEligible || match.IsSafeSubMatch)
                    && (v.ContainsRepository[n] || (v.ContainsProject[n] && !generated))) cacheBlocked = true;
                if (cacheBlocked && !generated)
                {
                    if (known?.Kind == Kind.Cache || known is { Kind: Kind.Protected, ProtectsSubtree: false }) known = null;
                    if (match is { IsProtectedSubMatch: false }) match = null;
                }
                if (executionBlocked && known?.Kind == Kind.Cache) known = null;
                Kind? kind = match switch
                {
                    { IsProtectedSubMatch: true } or { EffectiveRiskTier: >= RiskTier.T3ProtectedAsset } => Kind.Protected,
                    { DirectDeleteEligible: true } when guard.CanDirectDelete && !executionBlocked
                        && (activeAnchor is null || LiveAnchorMap.AllowsCleanupInsideActiveAnchor(match, activeAnchor)) => Kind.Cache,
                    _ => null,
                };
                if (match is not null && kind is null && known?.Kind == Kind.Cache) known = null;
                if (kind.HasValue && match is not null && (known?.Match is not { } previous || known.Kind != kind.Value
                    || previous.Rule.Id != match.Rule.Id || previous.IsProtectedSubMatch != match.IsProtectedSubMatch))
                {
                    known = v.Add(n, f.Path, kind.Value);
                    known.Match = match;
                }
            }

            var boundary = f.Boundary;
            if (dir && known is null && guard.Policy != PathGuardPolicy.BlockDeleteOnly)
            {
                if (marker is not null && boundary?.Kind != Kind.Project)
                {
                    boundary = v.Add(n, f.Path, Kind.Project);
                    boundary.ProjectMarker = marker;
                }
                else if (installs.TryGetValue(f.Path, out var anchor))
                {
                    boundary = v.Add(n, f.Path, Kind.Active);
                    boundary.Anchor = anchor;
                }
                else if (boundary?.Kind == Kind.Active)
                {
                    var install = boundary;
                    boundary = v.Add(n, f.Path, Kind.ActiveChild);
                    boundary.AppInstall = install;
                    boundary.Anchor = install.Anchor;
                }
                else if (boundary?.Kind is not (Kind.ActiveChild or Kind.App or Kind.Project))
                {
                    var segments = f.Path.Split('\\', StringSplitOptions.RemoveEmptyEntries);
                    string? container = AppContainer(segments);
                    int depth = segments.Length >= 3 && Paths.Equals(segments[1], "Users") ? segments.Length - 3 : segments.Length - 1;
                    Kind? kind = marker is not null ? Kind.Project : container is not null ? Kind.App
                        : boundary is null && (depth >= 3 || !hasChildDirectory) ? Kind.Directory : null;
                    if (kind.HasValue)
                    {
                        boundary = v.Add(n, f.Path, kind.Value);
                        boundary.ProjectMarker = marker;
                        boundary.AppContainer = container;
                        if (kind != Kind.Project && AppStem(Leaf(f.Path)) is { } stem)
                        {
                            boundary.Stem = stem;
                            boundary.Anchor = stems.GetValueOrDefault(stem);
                        }
                    }
                }
            }

            Part? owner = known ?? boundary;
            if (!dir && known is null)
            {
                string ext = Path.GetExtension(f.Path);
                bool significant = Special(ext) || a.GetSlotAllocatedBytes(a.GetFileSlot(n)) >= 50 * MiB;
                if (boundary?.Kind == Kind.ActiveChild && Binary(ext)) owner = boundary.AppInstall;
                else if (boundary is null || (boundary.Kind == Kind.Active && significant && !Binary(ext)))
                {
                    int parent = a.GetParentNodeIdx(n);
                    if (!significant) owner = v.Strays;
                    else if (!looseByParent.TryGetValue(parent, out owner))
                    {
                        owner = v.Add(parent, a.GetCanonicalPath(parent), Kind.Loose);
                        owner.Anchor = boundary?.Anchor;
                        looseByParent.Add(parent, owner);
                    }
                }
            }
            v.Owner[n] = owner;
            if (!guard.CanDirectDelete || executionBlocked || keepAncestors.Contains(f.Path)) v.UnsafeWhole[n] = true;
            if (dir && owner is not null)
            {
                if (n != owner.Node) owner.DirCount++;
                if (a.GetFirstChild(n) < 0 && a.GetRollupExclusiveFreeableBytes(n).HasValue) owner.HasEmptyDirectory = true;
                owner.ObserveTime(a.GetNodeMtimeUtcTicks(n));
                // An unreadable directory with no uncertain child has its own blocked-subtree flag.
                if (a.GetRollupExclusiveFreeableBytes(n) is null)
                {
                    int c = a.GetFirstChild(n);
                    while (c >= 0 && a.GetRollupExclusiveFreeableBytes(c).HasValue) c = a.GetNextSibling(c);
                    if (c < 0) { owner.UnknownExclusive = true; v.UnsafeWhole[n] = true; }
                }
            }
            for (int c = a.GetFirstChild(n); c >= 0; c = a.GetNextSibling(c))
                stack.Push(new Frame(c, Path.Join(f.Path, a.GetNodeName(c)), names, known, boundary, hasAppContext, cacheBlocked));
        }
    }

    private static string? AppContainer(string[] s)
    {
        if (s.Length >= 4 && Paths.Equals(s[^3], "AppData") &&
            (Paths.Equals(s[^2], "Local") || Paths.Equals(s[^2], "Roaming") || Paths.Equals(s[^2], "LocalLow"))) return "AppData";
        if (s.Length >= 5 && Paths.Equals(s[^4], "AppData") && Paths.Equals(s[^3], "Local") && Paths.Equals(s[^2], "Packages")) return "AppData";
        if (s.Length == 3 && (Paths.Equals(s[1], "ProgramData") || Paths.Equals(s[1], "Program Files") || Paths.Equals(s[1], "Program Files (x86)"))) return s[1];
        return null;
    }

    private static string? AppStem(string name)
    {
        string stem = string.Concat(name.Where(char.IsLetterOrDigit)).ToLowerInvariant();
        return stem is "" or "temp" or "tmp" or "cache" or "caches" or "data" or "logs" or "log" or "shared" or "common" or "bin" ? null : stem;
    }

    private static bool Binary(string ext) => ext.ToLowerInvariant() is ".exe" or ".dll" or ".sys" or ".com" or ".ocx" or ".pyd";
    private static bool Special(string ext) => ext.ToLowerInvariant() is ".vhdx" or ".dmp" or ".iso" or ".gguf";
    private static string Leaf(string path) => Path.GetFileName(Path.TrimEndingDirectorySeparator(path)) is { Length: > 0 } name ? name : path;

    private sealed class Volume
    {
        public readonly ScanArena Arena;
        public readonly Part?[] Owner;
        public readonly bool[] UnsafeWhole;
        public readonly bool[] ContainsRepository, ContainsProject;
        public readonly List<Part> Parts = [];
        public readonly Part Strays;
        private readonly bool[] _claimedSlots;
        private readonly int[] _representative;
        private readonly CancellationToken _ct;

        public Volume(ScanArena arena, CancellationToken ct)
        {
            Arena = arena;
            _ct = ct;
            if (arena.RootNodeIdx >= 0) _ = arena.GetRollupAllocatedBytes(arena.RootNodeIdx); // Lazy, also reconciles fresh synthetic arenas.
            Owner = new Part?[arena.NodeCount];
            UnsafeWhole = new bool[arena.NodeCount];
            ContainsRepository = new bool[arena.NodeCount];
            ContainsProject = new bool[arena.NodeCount];
            for (int n = arena.NodeCount - 1; n >= 0; n--)
            {
                string name = arena.GetNodeName(n);
                ContainsRepository[n] |= DependencyEdgeExtractor.IsRepositoryMarker(name);
                ContainsProject[n] |= ContainsRepository[n] || (!arena.IsDirectoryNode(n) && DependencyEdgeExtractor.IsProjectMarker(name));
                int parent = arena.GetParentNodeIdx(n);
                if (parent < 0) continue;
                ContainsRepository[parent] |= ContainsRepository[n];
                ContainsProject[parent] |= ContainsProject[n];
            }
            _claimedSlots = new bool[arena.FileSlotCount];
            _representative = new int[arena.FileSlotCount];
            Strays = Add(arena.RootNodeIdx, arena.RootCanonicalPath, Kind.Stray);
        }

        public Part Add(int node, string path, Kind kind)
        {
            var part = new Part(this, node, path, kind);
            Parts.Add(part);
            return part;
        }

        public void ClaimInPriorityOrder()
        {
            // AddTreeLink appends children after parents. Propagate pruned ownership without resolving a descendant path.
            for (int n = 0; n < Arena.NodeCount; n++)
            {
                if ((n & 4095) == 0) _ct.ThrowIfCancellationRequested();
                int parent = Arena.GetParentNodeIdx(n);
                if (parent >= 0 && Owner[parent] is { Kind: Kind.Hard } hard) Owner[n] = hard;
                if (Arena.IsDirectoryNode(n) || Arena.IsSystemMetaNode(n) || Arena.IsQuarantineNode(n)) continue;
                (Owner[n] ??= Strays).Files.Add(n);
            }

            var ordered = Parts.OrderBy(p => p.Kind).ThenBy(p => p.Path, Paths).ThenBy(p => p.Path, StringComparer.Ordinal).ToArray();
            foreach (var part in ordered.Where(p => p.Kind <= Kind.Active))
                Claim(part, part.Kind == Kind.Hard ? DiskZoneKind.Zone0SystemHardProtected : DiskZoneKind.Zone1DeterministicKnown);

            // Removing a small installed branch can also shrink a second branch sharing one of its files.
            var branches = ordered.Where(p => p.Kind == Kind.ActiveChild).ToList();
            while (branches.Count > 0)
            {
                var small = branches.Where(p => Remaining(p).Bytes < 20 * MiB).ToHashSet();
                if (small.Count == 0) break;
                foreach (var part in branches.Where(small.Contains)) Claim(part, DiskZoneKind.Zone1DeterministicKnown);
                branches.RemoveAll(small.Contains);
            }
            // Decide candidate boundaries against the same post-Zone-1 snapshot. Two aliases may later rejoin one review unit.
            var candidates = ordered.Where(p => p.Kind is Kind.Project or Kind.App or Kind.Directory or Kind.Loose).ToArray();
            foreach (var part in candidates)
            {
                var remaining = Remaining(part);
                part.Zone = part.Kind is Kind.Project or Kind.Loose || part.Anchor is not null || remaining.Bytes >= 5 * MiB || remaining.Special
                    ? DiskZoneKind.Zone2SemanticAiCandidate : DiskZoneKind.Zone3MicroOrphanCluster;
            }
            foreach (var part in branches) Claim(part, DiskZoneKind.Zone2SemanticAiCandidate);
            foreach (var part in candidates.Where(p => p.Zone == DiskZoneKind.Zone2SemanticAiCandidate)) Claim(part, part.Zone);
            foreach (var part in ordered.Where(p => p.Kind == Kind.Stray || p.Zone == DiskZoneKind.Zone3MicroOrphanCluster))
                Claim(part, DiskZoneKind.Zone3MicroOrphanCluster);
        }

        private (long Bytes, bool Special) Remaining(Part part)
        {
            long bytes = 0;
            bool special = false;
            HashSet<int>? multi = null;
            foreach (int n in part.Files)
            {
                int slot = Arena.GetFileSlot(n);
                if (_claimedSlots[slot]) continue;
                if (!special) special = Special(Path.GetExtension(Arena.GetNodeName(n)));
                if (Arena.GetSlotObservedLinks(slot) <= 1 || (multi ??= []).Add(slot)) bytes += Arena.GetSlotAllocatedBytes(slot);
            }
            return (bytes, special);
        }

        private void Claim(Part part, DiskZoneKind zone)
        {
            _ct.ThrowIfCancellationRequested();
            part.Zone = zone;
            foreach (int n in part.Files)
            {
                int slot = Arena.GetFileSlot(n);
                bool ai = zone >= DiskZoneKind.Zone2SemanticAiCandidate;
                bool special = ai && Special(Path.GetExtension(Arena.GetNodeName(n)));
                if (_claimedSlots[slot])
                {
                    int previous = _representative[slot];
                    if (ai && Owner[previous] == part)
                    {
                        bool previousSpecial = Special(Path.GetExtension(Arena.GetNodeName(previous)));
                        if (special != previousSpecial ? special : Paths.Compare(Arena.GetCanonicalPath(n), Arena.GetCanonicalPath(previous)) < 0)
                            _representative[slot] = n;
                        part.HasSpecial |= special;
                    }
                    else if (special) (part.SpecialAliasOwners ??= []).Add(Owner[previous]!);
                    continue;
                }
                _claimedSlots[slot] = true;
                _representative[slot] = n;
                part.FileCount++;
                part.Bytes += Arena.GetSlotAllocatedBytes(slot);
                part.HasSpecial |= special;
            }
        }

        public bool HasAiAlias(Part p) => p.Files.Any(n => Owner[_representative[Arena.GetFileSlot(n)]]!.Zone >= DiskZoneKind.Zone2SemanticAiCandidate);

        public void CollectOwnedMetadata(bool includeVirtualDisks)
        {
            // Count namespace links inside the final review target, including links reunited by cross-drive packing or overflow.
            var localLinks = new Dictionary<int, int>();
            foreach (var part in Parts)
            {
                if (part.Kind != Kind.Cache && part.Group is null) continue;
                foreach (int n in part.Files)
                {
                    int slot = Arena.GetFileSlot(n);
                    var winner = Owner[_representative[slot]]!;
                    bool owned = part == winner || (part.Group is not null && part.Group == winner.Group);
                    if (!owned) UnsafeWhole[n] = true;
                    if (!owned || Arena.GetSlotObservedLinks(slot) <= 1) continue;
                    localLinks[slot] = localLinks.GetValueOrDefault(slot) + 1;
                    if (part.Group is not { } group || n == _representative[slot]) continue;
                    string name = Arena.GetNodeName(n);
                    string ext = Path.GetExtension(name).ToLowerInvariant();
                    if (Special(ext)) group.SpecialAliases.Add(new(Arena.GetCanonicalPath(n), name, ext,
                        Arena.GetSlotAllocatedBytes(slot), Arena.GetNodeMtimeUtcTicks(n), true));
                    if (includeVirtualDisks && ext == ".vhdx") group.VirtualDisks.Add(Arena.BuildNodeRecord(n, n, Arena.GetParentNodeIdx(n)));
                }
            }
            for (int slot = 0; slot < _claimedSlots.Length; slot++)
            {
                if ((slot & 4095) == 0) _ct.ThrowIfCancellationRequested();
                if (!_claimedSlots[slot]) continue;
                int n = _representative[slot];
                var part = Owner[n]!;
                var group = part.Group;
                if (part.Kind != Kind.Cache && group is null) continue;
                long bytes = Arena.GetSlotAllocatedBytes(slot);
                bool known = Arena.IsSlotLinkCountKnown(slot);
                if (!known) part.UnknownExclusive = true;
                if (Arena.GetSlotObservedLinks(slot) > 1 || Arena.GetRollupHardlinkSharedBytes(n) > 0)
                {
                    int expected = known ? Arena.BuildPersistenceRow(n).LinkCount : Arena.GetSlotObservedLinks(slot);
                    if (localLinks.GetValueOrDefault(slot, 1) < expected) part.Shared += bytes;
                }
                if (group is null) continue;
                long ticks = Arena.GetNodeMtimeUtcTicks(n);
                part.ObserveTime(ticks);
                string name = Arena.GetNodeName(n);
                string extension = Path.GetExtension(name).ToLowerInvariant();
                string label = extension.Length == 0 ? "无扩展名" : extension;
                group.Extensions[label] = group.Extensions.GetValueOrDefault(label) + bytes;
                if (includeVirtualDisks && extension == ".vhdx") group.VirtualDisks.Add(Arena.BuildNodeRecord(n, n, Arena.GetParentNodeIdx(n)));
                if (bytes >= 50 * MiB || Special(extension))
                    group.Significant.Add(new LooseLargeFileEntry(Arena.GetCanonicalPath(n), name, extension, bytes, ticks, Special(extension)));
            }

            // PrimaryPath names the semantic boundary. Only homogeneous subtrees may be deletion targets or AI members.
            for (int n = Arena.NodeCount - 1; n >= 0; n--)
            {
                int parent = Arena.GetParentNodeIdx(n);
                if (parent >= 0 && (UnsafeWhole[n] || Owner[n] != Owner[parent])) UnsafeWhole[parent] = true;
            }
            for (int n = 0; n < Arena.NodeCount; n++)
            {
                if (UnsafeWhole[n] || Owner[n] is not { } part || (part.Group is null && (part.Kind != Kind.Cache || part.FileCount == 0))) continue;
                int parent = Arena.GetParentNodeIdx(n);
                if (parent < 0 || Owner[parent] != part || UnsafeWhole[parent])
                    part.Targets.Add((Arena.GetCanonicalPath(n), Arena.GetRollupAllocatedBytes(n)));
            }
        }
    }

    private static readonly string[] BannedUiTokens =
        ["DP1", "DP6", "Wave-0", "RulePackEvaluator", "UnifiedPathGuard", "T1SafeRegenerable", "DirectDelete", "RecycleBin", "SHA-256"];

    private static readonly string[] ChineseCacheKeywords =
        ["缓存", "日志", "临时", "产物", "更新", "存储", "安装包"];

    private static DecisionCardV2? BuildGroupedCard(string scanId, IReadOnlyList<Part> group)
    {
        var first = group[0];
        var rule = first.Match!.Rule;
        string[] paths = ReviewTargetIdentity.NormalizeAndSortPaths(group.SelectMany(p => p.Targets.Select(t => t.Path))
            .Where(p => ExecutionPathFence.EvaluateStaticHardFence(p) is null)).ToArray();
        if (paths.Length == 0) return null;

        string fallbackTitle = first.Match.ComponentRole switch
        {
            EntityComponentRole.BuildArtifact => "清理构建产物",
            EntityComponentRole.LogsCrashDumps => "清理诊断记录",
            EntityComponentRole.TempStaging => "清理临时文件",
            EntityComponentRole.UpdaterInstaller => "清理更新暂存文件",
            _ when rule.Category == "browser" => "清理浏览器缓存",
            _ => "清理可重建缓存",
        };
        string title = FormatChineseRuleTitle(rule.DisplayName, fallbackTitle);
        string subtitle = paths.Length == 1 ? Leaf(first.Path) : $"{paths.Length} 处目录";
        string impact = SanitizeChineseCopy(rule.SideEffects) is { Length: > 0 } safeImpact
            ? safeImpact
            : "清理后，这些本地缓存文件将被移除。";
        string cost = first.Match.ComponentRole switch
        {
            EntityComponentRole.BuildArtifact => "下次构建会重新生成文件，构建时间可能变长。",
            EntityComponentRole.LogsCrashDumps => "旧记录无法恢复，新的诊断记录会继续生成。",
            _ => "下次使用时可能要重新下载或生成文件，首次加载会慢一些。",
        };

        long totalBytes = group.Sum(p => p.Bytes);
        long sharedBytes = group.Sum(p => p.Shared);
        bool unknownExclusive = group.Any(p => p.UnknownExclusive);
        long? exclusive = unknownExclusive ? null : Math.Max(0L, totalBytes - sharedBytes);
        if (exclusive.HasValue && exclusive.Value <= 0) return null;
        string bullet = group.Count == 1
            ? "目录位置和文件特征符合本地清理规则。"
            : $"符合本地「{title}」规则，共包含 {group.Count} 处缓存目录。";

        string options = ReviewTargetIdentity.CaptureOptions(paths);
        var cardId = scanId + ":" + rule.Id + ":" + paths[0];
        return new DecisionCardV2(CardId: cardId, ScanId: scanId, EntityId: "cache_" + cardId, Title: title,
            EntitySubtitle: subtitle, Tier: RiskTier.T1SafeRegenerable, TargetPaths: paths, TotalAllocatedBytes: totalBytes,
            ExclusiveFreeableBytes: exclusive, ReclaimableNowBytes: 0, ReclaimableAfterPurgeBytes: exclusive ?? 0,
            HardlinkSharedBytes: sharedBytes, CloudPlaceholderBytes: 0, LifecycleStatus: EntityLifecycleStatus.StandaloneDataset,
            EvidenceBullets: [bullet], RelatedEdges: [], DeleteConsequenceSummary: impact,
            RecreationCostSummary: cost, UncertaintyDisclosure: exclusive.HasValue ? null : "部分文件的链接数量未知，实际释放空间待确认。",
            RecommendedAction: ExecutorAction.RecycleBin,
            AvailableActions: [new(ExecutorAction.RecycleBin, "移入回收站", true, 0, exclusive ?? 0, impact),
                new(ExecutorAction.SkipAndRememberKeep, "保留", false, 0, 0, "保留这些文件。")],
            IsSelectedInBasket: false, IsDeterministicOfflineRule: true, SourceRuleId: rule.Id,
            PassedRedTeamReview: true, ActionOptionsJson: options);
    }

    private static string FormatChineseRuleTitle(string? displayName, string fallbackTitle)
    {
        string cleaned = ScrubBannedTokens(displayName).Trim();
        if (cleaned.Length == 0) return fallbackTitle;

        bool hasCacheWord = ChineseCacheKeywords.Any(k => cleaned.Contains(k, StringComparison.Ordinal));
        if (!hasCacheWord)
        {
            bool endsAscii = char.IsAsciiLetterOrDigit(cleaned[^1]);
            string separator = endsAscii && cleaned.Length + 3 <= 16 ? " " : string.Empty;
            string withCache = cleaned + separator + "缓存";
            if (withCache.Length <= 16)
            {
                return ContainsHan(withCache) ? withCache : fallbackTitle;
            }

            string trimmedPrefix = TruncateSafeWordBoundary(cleaned, endsAscii ? 13 : 14);
            if (trimmedPrefix.Length == 0)
            {
                trimmedPrefix = TruncateSafeWordBoundary(cleaned, 14);
            }

            string candidate = trimmedPrefix.Length == 0
                ? string.Empty
                : trimmedPrefix + (char.IsAsciiLetterOrDigit(trimmedPrefix[^1]) && trimmedPrefix.Length + 3 <= 16 ? " " : string.Empty) + "缓存";
            return candidate.Length > 0 && ContainsHan(candidate) ? candidate : fallbackTitle;
        }

        if (cleaned.Length <= 16)
        {
            return ContainsHan(cleaned) ? cleaned : fallbackTitle;
        }

        string shortened = TruncateSafeWordBoundary(cleaned, 16);
        return shortened.Length > 0 && ContainsHan(shortened) ? shortened : fallbackTitle;
    }

    private static string TruncateSafeWordBoundary(string text, int maxLength)
    {
        if (text.Length <= maxLength) return text.TrimEnd(' ', '/', '-', '·');
        int cut = maxLength;
        if (cut < text.Length && char.IsAsciiLetterOrDigit(text[cut]))
        {
            while (cut > 0 && char.IsAsciiLetterOrDigit(text[cut - 1]))
            {
                cut--;
            }
        }
        return text[..cut].TrimEnd(' ', '/', '-', '·');
    }

    private static bool ContainsHan(string text) => text.Any(c => c is >= '\u4e00' and <= '\u9fff');

    private static string? SanitizeChineseCopy(string? text)
    {
        if (string.IsNullOrWhiteSpace(text)) return null;
        string cleaned = ScrubBannedTokens(text).Trim();
        return cleaned.Length > 0 && cleaned.Any(c => c is >= '\u3400' and <= '\u9fff') ? cleaned : null;
    }

    private static string ScrubBannedTokens(string? text)
    {
        if (string.IsNullOrWhiteSpace(text)) return string.Empty;
        if (BannedUiTokens.Any(t => text.Contains(t, StringComparison.OrdinalIgnoreCase))) return string.Empty;
        return text;
    }

    private static string ContainerOf(Part p) => p.Kind == Kind.Stray ? p.Path : Path.GetDirectoryName(p.Path) ?? p.Path;

    private sealed class Group
    {
        public readonly Part[] Parts;
        public readonly DiskZoneKind Zone;
        public readonly SemanticUnitDomain Domain;
        public readonly string PrimaryPath, Id;
        public readonly long Bytes;
        public readonly bool Priority;
        public readonly Dictionary<string, long> Extensions = new(Paths);
        public readonly List<LooseLargeFileEntry> Significant = [];
        public readonly List<LooseLargeFileEntry> SpecialAliases = [];
        public readonly List<ScannedNodeRecord> VirtualDisks = [];

        public Group(IEnumerable<Part> members, bool overflow = false)
        {
            Parts = members.OrderBy(p => p.Path, Paths).ThenBy(p => p.Volume.Arena.VolumeSerial, Paths).ThenBy(p => p.Kind).ToArray();
            var first = Parts[0];
            Zone = first.Zone;
            Domain = overflow ? SemanticUnitDomain.OverflowSummary : Parts.Any(p => p.Domain == SemanticUnitDomain.ActiveAppUnmatchedSubdir)
                ? SemanticUnitDomain.ActiveAppUnmatchedSubdir : Parts.Any(p => p.Domain == SemanticUnitDomain.AppDataOrphan)
                ? SemanticUnitDomain.AppDataOrphan : first.Domain;
            PrimaryPath = Zone == DiskZoneKind.Zone3MicroOrphanCluster ? ContainerOf(first) : first.Path;
            Bytes = Parts.Sum(p => p.Bytes);
            Priority = Bytes >= 100 * MiB || Parts.Any(p => p.HasSpecial || p.SpecialAliasOwners?.Overlaps(Parts) == true);
            // This first constituent is unique even when a loose-file and a micro unit share a display path.
            string identity = $"{Zone}\n{Domain}\n{first.Volume.Arena.VolumeSerial}\n{first.Kind}\n{first.Path}";
            Id = "unit_" + Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(identity)).AsSpan(0, 12));
        }
    }

    private static List<Group> GroupUnits(IEnumerable<Part> source)
    {
        var parts = source.ToArray();
        var groups = parts.Where(p => p.Zone == DiskZoneKind.Zone3MicroOrphanCluster)
            .GroupBy(p => p.Volume.Arena.VolumeSerial + "\n" + ContainerOf(p), Paths).Select(g => new Group(g)).ToList();
        var candidates = parts.Where(p => p.Zone == DiskZoneKind.Zone2SemanticAiCandidate).ToArray();
        groups.AddRange(candidates.Where(p => p.Anchor is not null).GroupBy(p => p.Anchor!.AnchorId, Paths).Select(g => new Group(g)));
        foreach (var sameStem in candidates.Where(p => p.Anchor is null).GroupBy(p => p.Stem, Paths))
        {
            bool linked = sameStem.Key is not null && (sameStem.Select(p => p.Volume.Arena.VolumeSerial).Distinct(Paths).Skip(1).Any()
                || (sameStem.Any(p => Paths.Equals(p.AppContainer, "AppData")) && sameStem.Any(p => Paths.Equals(p.AppContainer, "ProgramData"))));
            if (linked) groups.Add(new Group(sameStem));
            else groups.AddRange(sameStem.Select(p => new Group([p])));
        }
        return groups.Where(g => g.Parts.Any(p => p.HasOwnedEntries)).ToList();
    }

    private static List<Group> SelectUnits(List<Group> units, AdaptiveAggregationPolicy policy, long totalUnknownBytes,
        long computedFloor, bool explicitCeiling, out int merged)
    {
        merged = 0;
        int limit = policy.HardCeilingUnits;
        if (units.Count <= limit && (explicitCeiling || units.Count <= policy.SoftMaxUnits)) return units;
        var ranked = units.OrderByDescending(u => u.Priority).ThenByDescending(u => u.Bytes)
            .ThenBy(u => u.PrimaryPath, Paths).ThenBy(u => u.Id, StringComparer.Ordinal).ToArray();
        int desiredKeep = ranked.Length;
        if (!explicitCeiling)
        {
            desiredKeep = 0;
            long directBytes = 0;
            // Preserve small drives, priority items, above-floor units, and coverage target without bloating sub-floor shards.
            while (desiredKeep < ranked.Length && (desiredKeep < policy.SoftMaxUnits
                || ranked[desiredKeep].Priority
                || directBytes < totalUnknownBytes * policy.TargetUnknownCoverageRatio
                || (desiredKeep < 600 && ranked[desiredKeep].Bytes >= computedFloor)))
                directBytes += ranked[desiredKeep++].Bytes;
        }
        var keys = new HashSet<(string Serial, SemanticUnitDomain Domain)>();
        int keep = ranked.Length;
        while (keep > 0 && (keep > desiredKeep || keep + keys.Count > limit))
        {
            var unit = ranked[--keep];
            foreach (var p in unit.Parts) keys.Add((p.Volume.Arena.VolumeSerial, unit.Domain));
        }
        var result = new List<Group>(Math.Min(ranked.Length, limit));
        int zoneKeep = Math.Min(desiredKeep, limit - 1);
        if (ranked.Skip(zoneKeep).Any(u => u.Zone != ranked[^1].Zone)) zoneKeep = Math.Min(desiredKeep, limit - 2);
        if (keys.Count > limit || (!explicitCeiling && keep < zoneKeep))
        {
            // When domain summaries crowd out direct review, reserve one slot per physical zone instead.
            keep = zoneKeep;
            result.AddRange(ranked.Skip(keep).SelectMany(u => u.Parts).GroupBy(p => p.Zone).Select(g => new Group(g, overflow: true)));
        }
        else
        {
            var tail = ranked.Skip(keep).SelectMany(u => u.Parts.Select(p => (Part: p, u.Domain)));
            result.AddRange(tail.GroupBy(x => (x.Part.Volume.Arena.VolumeSerial, x.Domain)).Select(g => new Group(g.Select(x => x.Part), overflow: true)));
        }
        merged = ranked.Length - keep;
        result.AddRange(ranked.Take(keep));
        return result;
    }

    private IReadOnlyList<SemanticUnit> FreezeUnits(List<Group> groups, LiveAnchorRecord[] active, int maxOverflowSamplePaths, CancellationToken ct)
    {
        var ids = new Dictionary<string, string>(Paths);
        var seeds = new Dictionary<string, LogicalEntitySeed>(StringComparer.Ordinal);
        var members = new Dictionary<Group, string[]>();
        var completeMembers = new Dictionary<Group, string[]>();
        foreach (var group in groups)
        {
            ct.ThrowIfCancellationRequested();
            var paths = new SortedSet<string>(Paths);
            var weights = group.Domain == SemanticUnitDomain.OverflowSummary ? new Dictionary<string, long>(Paths) : null;
            foreach (var part in group.Parts)
                foreach (var target in part.Targets)
                {
                    paths.Add(target.Path);
                    if (weights is not null) weights[target.Path] = Math.Max(weights.GetValueOrDefault(target.Path), target.Bytes);
                }
            foreach (string path in paths) ids[path] = group.Id;
            if (weights is not null && paths.Count > maxOverflowSamplePaths) completeMembers[group] = paths.ToArray();
            members[group] = weights is null ? paths.ToArray() : weights.OrderByDescending(t => t.Value).ThenBy(t => t.Key, Paths)
                .Take(maxOverflowSamplePaths).Select(t => t.Key).ToArray();
            if (group.Domain != SemanticUnitDomain.OverflowSummary && group.Parts.FirstOrDefault(p => p.Anchor is not null)?.Anchor is { } anchor)
                seeds[group.Id] = new LogicalEntitySeed { EntityId = group.Id, Kind = "app", DisplayName = anchor.DisplayName, PrimaryAnchor = anchor };
        }
        // Supply only observed path/anchor bindings. Passing config files to Extract would let it open them on disk.
        var disks = groups.SelectMany(g => g.VirtualDisks).OrderBy(n => n.CanonicalPath, Paths).ToArray();
        var extracted = _edges.Extract(disks, new Dictionary<string, ScannedNodeRecord>(), new Dictionary<string, PathGuardVerdict>(),
            active, _dynamicPaths, ids, new Dictionary<string, RuleEvaluationMatch>(), seeds, ct: ct);
        var bySource = extracted.Edges.ToLookup(e => e.SourceEntityId, StringComparer.Ordinal);
        long nextEdge = extracted.Edges.Count + 1L;
        var units = new List<SemanticUnit>(groups.Count);
        foreach (var g in groups.OrderBy(g => g.PrimaryPath, Paths).ThenBy(g => g.Id, StringComparer.Ordinal))
        {
            ct.ThrowIfCancellationRequested();
            var edges = bySource[g.Id].ToList();
            foreach (var p in g.Parts)
            {
                if (p.ProjectMarker is { } marker) edges.Add(new(nextEdge++, g.Id, null, Path.Join(p.Path, marker),
                    DependencyEdgeKind.GitOrAdjacentMarker, "目录内有项目标记文件或目录。", true));
                if (p.Shared > 0) edges.Add(new(nextEdge++, g.Id, null, p.Path, DependencyEdgeKind.HardlinkPoolShare,
                    "部分文件在此范围之外仍有硬链接。", true));
            }
            long shared = g.Parts.Sum(p => p.Shared);
            long? exclusive = g.Parts.Any(p => p.UnknownExclusive) ? null : g.Bytes - shared;
            var extensions = g.Extensions.OrderByDescending(kv => kv.Value).ThenBy(kv => kv.Key, Paths).Take(3)
                .Select(kv => (kv.Key, g.Bytes == 0 ? 0d : (double)kv.Value / g.Bytes)).ToArray();
            var sorted = g.Significant.OrderByDescending(f => f.AllocatedBytes).ThenBy(f => f.CanonicalPath, Paths).ToArray();
            var large = sorted.Where(f => f.AllocatedBytes >= 50 * MiB).ToArray();
            var omitted = large.Skip(5).ToArray();
            var specials = sorted.Where(f => f.IsSpecialExtension).Concat(g.SpecialAliases).OrderByDescending(f => f.AllocatedBytes)
                .ThenBy(f => f.CanonicalPath, Paths).ToArray();
            string? omittedSummary = omitted.Length == 0 ? null : string.Join("、", omitted.GroupBy(f => f.Extension, Paths)
                .OrderByDescending(x => x.Sum(f => f.AllocatedBytes)).ThenBy(x => x.Key, Paths).Take(3)
                .Select(x => $"{(x.Key.Length == 0 ? "无扩展名" : x.Key)} {x.Count()} 个"));
            var dependencies = new List<string>();
            if (specials.Length > 16) dependencies.Add($"另有 {specials.Length - 16} 个特殊扩展名文件未逐项列出。");
            dependencies.AddRange(edges.Select(e => e.Kind switch
            {
                DependencyEdgeKind.GitOrAdjacentMarker => "项目标记 " + e.TargetPath,
                DependencyEdgeKind.HardlinkPoolShare => "其他路径仍共享文件 " + e.TargetPath,
                DependencyEdgeKind.LiveProcessOrLock => "运行中的应用正在使用 " + e.TargetPath,
                DependencyEdgeKind.ConfigPointer => e.BlocksDeletion ? "已配置的虚拟磁盘 " + e.TargetPath : "发现虚拟磁盘路径 " + e.TargetPath,
                DependencyEdgeKind.EnvOrToolchainBinding => "开发工具指向 " + e.TargetPath,
                _ => "应用关联 " + e.TargetPath,
            }).Distinct(Paths).OrderBy(s => s, StringComparer.Ordinal));
            var anchor = seeds.GetValueOrDefault(g.Id)?.PrimaryAnchor;
            bool overflow = g.Domain == SemanticUnitDomain.OverflowSummary;
            string status = overflow ? "按目录汇总，应用关联见明细" : anchor is null ? "未发现关联的活动应用" : "关联已安装应用「" + anchor.DisplayName + "」";
            int dirs = g.Parts.Sum(p => p.DirCount + (p.Zone == DiskZoneKind.Zone3MicroOrphanCluster && p.Kind != Kind.Stray && p.Path != ContainerOf(p) ? 1 : 0));
            var dossier = new FolderDossier(g.PrimaryPath, g.Bytes, exclusive, g.Parts.Sum(p => p.FileCount), dirs,
                g.Parts.Where(p => p.Oldest > 0).Select(p => p.Oldest).DefaultIfEmpty().Min(), g.Parts.Max(p => p.Newest),
                extensions, status, dependencies, large.Take(5).ToArray(), specials.Take(16).ToArray(), omitted.Length,
                omitted.Sum(f => f.AllocatedBytes), omittedSummary);
            string name = overflow ? "其余目录汇总" : g.Zone == DiskZoneKind.Zone3MicroOrphanCluster ? "零散文件汇总" : anchor?.DisplayName ?? Leaf(g.PrimaryPath);
            var lifecycle = anchor?.IsRunning == true ? EntityLifecycleStatus.RunningActive : anchor is not null ? EntityLifecycleStatus.ActiveInstalled
                : g.Domain is SemanticUnitDomain.DevEnvAndVirtualDisk or SemanticUnitDomain.UserCustomAndLargeFiles ? EntityLifecycleStatus.StandaloneDataset : EntityLifecycleStatus.OrphanLeftover;
            units.Add(new SemanticUnit(g.Id, g.Zone, g.Domain, name, g.PrimaryPath, members[g],
                g.Parts.Select(p => p.Volume.Arena.VolumeSerial).Distinct(Paths).OrderBy(s => s, Paths).ToArray(),
                g.Bytes, exclusive, shared, 0, lifecycle, anchor, edges, dossier, overflow,
                CompleteMemberPaths: completeMembers.GetValueOrDefault(g)));
        }
        return units;
    }

    private static string MachineSummary(IReadOnlyList<ScanArena> arenas, IReadOnlyList<VolumeReconciliation> summaries,
        ZoneAccountingSummary z, IReadOnlyList<LiveAnchorRecord> active)
    {
        var lines = new List<string> { "磁盘概况（字节）" };
        foreach (var arena in arenas.OrderBy(a => a.DriveLetter, Paths).ThenBy(a => a.VolumeSerial, Paths))
        {
            var v = summaries.FirstOrDefault(s => Paths.Equals(s.VolumeSerial, arena.VolumeSerial));
            lines.Add(v is null ? $"{arena.DriveLetter} 容量、已用和可用空间未知" : FormattableString.Invariant($"{arena.DriveLetter} | 容量: {v.TotalCapacityBytes}，已用: {v.TotalUsedBytes}，可用: {v.FreeBytes}"));
        }
        lines.Add(FormattableString.Invariant($"0 区 | 系统保护: {z.Zone0ProtectedBytes}，1 区 | 规则与活动应用: {z.Zone1KnownRuleAndActiveBytes}，2 区 | 待分析目录: {z.Zone2AiCandidateBytes}，3 区 | 零散文件: {z.Zone3MicroClusterBytes}"));
        var apps = active.Select(a => OutboundSanitizer.SanitizeUntrustedSegment(a.DisplayName)).OrderBy(s => s, StringComparer.Ordinal).Distinct(Paths).ToArray();
        lines.Add(apps.Length == 0 ? "未发现活动应用" : "活动应用（" + apps.Length.ToString(CultureInfo.InvariantCulture) + " 个） " + string.Join("、", apps));
        return string.Join('\n', lines);
    }

    private sealed class SnapshotWslProvider(IReadOnlyList<WslDistroRegistration> registrations) : IWslDistroProvider
    {
        public IReadOnlyList<WslDistroRegistration> GetRegisteredDistros() => registrations;
    }
}
