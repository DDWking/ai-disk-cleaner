using System.Globalization;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using AiDiskCleaner.Core.Agent;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using AiDiskCleaner.Core.Firewall;
using AiDiskCleaner.Core.Scan;

namespace AiDiskCleaner.Core.Graph;

/// <summary>Compresses and partitions an existing scan without filesystem probes or changing zone ownership.</summary>
public static class DiskOutlineBuilder
{
    private const long MiB = 1024L * 1024;
    private static readonly StringComparer Paths = StringComparer.OrdinalIgnoreCase;

    public static IReadOnlyList<DiskOutlineNode> BuildCompressedOutline(SemanticAggregationResult aggregation, int maxNodes = 240)
    {
        long unknownTotal = aggregation.Coverage?.TotalUnknownBytes
            ?? aggregation.Accounting.Zone2AiCandidateBytes + aggregation.Accounting.Zone3MicroClusterBytes;
        return aggregation.AiUnits.OrderBy(IsOverflow).ThenByDescending(u => u.AllocatedBytes)
            .ThenBy(u => u.UnitId, StringComparer.Ordinal).Take(Math.Clamp(maxNodes, 10, 400))
            .Select(u => new DiskOutlineNode(u.UnitId, u.PrimaryPath, u.DisplayName, u.AllocatedBytes,
                unknownTotal <= 0 ? 0d : (double)u.AllocatedBytes / unknownTotal, u.Dossier.FileCount, u.Dossier.DirCount,
                string.Join(',', u.Dossier.TopExtensions.OrderByDescending(e => e.ByteShare).ThenBy(e => e.Extension, Paths)
                    .Take(3).Select(e => FormattableString.Invariant($"{Compact(OutboundSanitizer.SanitizeUntrustedSegment(e.Extension), 10)}:{e.ByteShare:P0}"))),
                Compact(OutboundSanitizer.SanitizeUntrustedSegment(u.MatchedAnchor?.DisplayName ?? (u.Domain switch
                {
                    SemanticUnitDomain.DevEnvAndVirtualDisk => "开发工程",
                    SemanticUnitDomain.AppDataOrphan => "应用残留",
                    _ => "未知",
                })), 20), CanExpand(u))).ToArray();
    }

    public static string FormatCompactOutline(IReadOnlyList<DiskOutlineNode> nodes, SemanticAggregationResult aggregation)
    {
        var text = new StringBuilder("id bytes unknown% files/dirs (+expand) | path | ext | anchor\n");
        text.Append(FormattableString.Invariant($"units={aggregation.AiUnits.Count}; shown={nodes.Count}; unknown={FormatBytes(aggregation.Coverage?.TotalUnknownBytes ?? aggregation.Accounting.Zone2AiCandidateBytes + aggregation.Accounting.Zone3MicroClusterBytes)}\n"));
        foreach (var node in nodes)
        {
            string prefix = FormattableString.Invariant($"{node.NodeId} {FormatBytes(node.AllocatedBytes)} {node.UnknownByteShare:P0} {node.FileCount}/{node.ChildDirCount}{(node.CanExpand ? "+" : "-")}");
            // Keep real unit IDs intact; bound variable display text to a 96-character line at the default window size.
            int room = Math.Max(0, 96 - prefix.Length - 3);
            string detail = $"{Compact(OutboundSanitizer.SanitizeUntrustedSegment(node.Path), Math.Max(0, room - 23))} | {Compact(OutboundSanitizer.SanitizeUntrustedSegment(node.TopExtSummary), 12)} | {Compact(OutboundSanitizer.SanitizeUntrustedSegment(node.AnchorTag), 5)}";
            text.Append(prefix).Append(" | ").Append(Compact(detail, room)).Append('\n');
        }
        return text.ToString();
    }

    public static AppliedPartitionPlanResult ApplyPartitionPlan(SemanticAggregationResult aggregation,
        IReadOnlyDictionary<string, ScanArena> liveArenas, DiskPartitionPlan plan, IReadOnlySet<string>? blockedPaths = null,
        int maxTotalUnits = 1200, int maxExpansions = 24)
    {
        if (plan.FellBackToDeterministic || plan.Directives.Count == 0)
            return new(aggregation.AiUnits, [], [], 0, 0);

        var trees = new WindowsPathOverlapIndex(NormalizedPaths(
            aggregation.ProtectedItems.Where(k => k.Scope == KeepPathScope.Subtree).Select(k => k.CanonicalPath)
                .Concat(aggregation.OfflineT1Cards.SelectMany(c => c.TargetPaths))
                .Concat(blockedPaths ?? Enumerable.Empty<string>())
                .Concat(aggregation.AiUnits.Where(u => u.Zone < DiskZoneKind.Zone2SemanticAiCandidate).SelectMany(u => u.MemberPaths))));
        var entities = new WindowsPathOverlapIndex(NormalizedPaths(
            aggregation.ProtectedItems.Where(k => k.Scope == KeepPathScope.EntityOnly).Select(k => k.CanonicalPath)));
        var arenas = liveArenas.Values.Distinct().OrderByDescending(a => a.RootCanonicalPath.Length)
            .ThenBy(a => a.RootCanonicalPath, Paths).ThenBy(a => a.VolumeSerial, Paths).ToArray();
        var lookup = aggregation.AiUnits.ToDictionary(u => u.UnitId, StringComparer.Ordinal);
        var directives = new Dictionary<string, PartitionDirective>(StringComparer.Ordinal);
        foreach (var directive in plan.Directives)
        {
            if (directive is null || string.IsNullOrWhiteSpace(directive.NodeId) || directives.ContainsKey(directive.NodeId)
                || !Enum.IsDefined(directive.Kind) || !lookup.TryGetValue(directive.NodeId, out var unit)
                || IsOverflow(unit) || unit.Zone is not (DiskZoneKind.Zone2SemanticAiCandidate or DiskZoneKind.Zone3MicroOrphanCluster)
                || unit.MemberPaths.Count == 0 || !SafePath(unit.PrimaryPath) || unit.MemberPaths.Any(p => !SafePath(p))) continue;
            string? tag = NormalizeBatchTag(directive.BatchTag);
            if (directive.Kind == PartitionDirectiveKind.GroupBatch && tag is null) continue;
            if (directive.Kind is PartitionDirectiveKind.SkipKeep or PartitionDirectiveKind.ExpandSubtree && !SafeSnapshot(unit)) continue;
            directives.Add(directive.NodeId, directive with { BatchTag = tag });
        }

        var units = new List<SemanticUnit>();
        var kept = new List<KeptTrustItem>();
        var overlap = new SortedSet<string>(Paths);
        var ids = new HashSet<string>(lookup.Keys, StringComparer.Ordinal);
        int total = aggregation.AiUnits.Count, skipped = 0, expanded = 0;
        foreach (var unit in aggregation.AiUnits)
        {
            if (!directives.TryGetValue(unit.UnitId, out var directive)) { units.Add(unit); continue; }
            switch (directive.Kind)
            {
                case PartitionDirectiveKind.SkipKeep:
                    string reason = string.IsNullOrWhiteSpace(directive.ReasonZh) ? "全局分块规划已标记为保留。" : directive.ReasonZh.Trim();
                    string[] members = NormalizedPaths(unit.CompleteMemberPaths ?? unit.MemberPaths).Distinct(Paths).Order(Paths).ToArray();
                    overlap.UnionWith(members);
                    // No wall-clock read in this pure transformation; the consumer can timestamp persistence.
                    if (unit.MemberPaths.Count > 16 || unit.Domain == SemanticUnitDomain.MicroOrphanCluster)
                        kept.Add(new(unit.PrimaryPath, unit.DisplayName, unit.AllocatedBytes, reason, "全局分块规划",
                            DateTimeOffset.UnixEpoch, KeepPathScope.EntityOnly));
                    else
                        foreach (string path in members)
                            kept.Add(new(path, unit.DisplayName, members.Length == 1 ? unit.AllocatedBytes : 0, reason,
                                "全局分块规划", DateTimeOffset.UnixEpoch, KeepPathScope.Subtree));
                    skipped++;
                    total--;
                    continue;
                case PartitionDirectiveKind.GroupBatch:
                    units.Add(unit with { PlannerBatchTag = directive.BatchTag });
                    continue;
                case PartitionDirectiveKind.ExpandSubtree when expanded < maxExpansions && total < maxTotalUnits && CanExpand(unit):
                    if (TryExpand(unit, arenas, directive.BatchTag ?? unit.PlannerBatchTag) is { } children
                        && (long)total + children.Count - 1 <= maxTotalUnits && children.All(c => !ids.Contains(c.UnitId)))
                    {
                        units.AddRange(children);
                        foreach (var child in children) ids.Add(child.UnitId);
                        total += children.Count - 1;
                        expanded++;
                        continue;
                    }
                    break;
            }
            units.Add(unit);
        }
        return new(units, kept, overlap.ToArray(), skipped, expanded);

        bool SafePath(string path)
        {
            if (!ExecutionPathFence.TryValidateAndCanonicalize(path, out string canonical, out _)
                || canonical.Any(c => c is '<' or '>' or '"' or '|')
                || canonical.Split('\\').Any(s => s.EndsWith('.') || s.EndsWith(' '))
                || UnifiedPathGuard.Default.Evaluate(path).Policy != PathGuardPolicy.Allowed
                || ExecutionPathFence.EvaluateStaticHardFence(canonical) is not null) return false;
            return !trees.Overlaps(canonical) && !entities.ContainsOrHasDescendant(canonical);
        }

        bool SafeSnapshot(SemanticUnit unit)
        {
            var visited = new HashSet<(ScanArena Arena, int Node)>();
            foreach (string path in NormalizedPaths(unit.MemberPaths.Prepend(unit.PrimaryPath)))
            {
                var arena = FindArena(path, arenas);
                if (arena is null) continue;
                if (InMemoryVolumeScanService.ResolveNodeByPath(arena, path) is not { } root) return false;
                for (int ancestor = arena.GetParentNodeIdx((int)root.NodeId); ancestor >= 0; ancestor = arena.GetParentNodeIdx(ancestor))
                    if (arena.IsReparsePointNode(ancestor) || arena.IsCloudPlaceholderNode(ancestor)
                        || arena.IsSystemMetaNode(ancestor) || arena.IsQuarantineNode(ancestor)) return false;
                foreach (int node in Descendants(arena, [(int)root.NodeId]))
                {
                    if (!visited.Add((arena, node))) continue;
                    if (arena.IsQuarantineNode(node) || arena.IsSystemMetaNode(node) || arena.IsCloudPlaceholderNode(node)
                        || (arena.IsDirectoryNode(node) && arena.IsReparsePointNode(node))
                        || !SafePath(arena.GetCanonicalPath(node))
                        || UnifiedPathGuard.Default.Evaluate(arena.GetCanonicalPath(node), arena.GetNodeAttributes(node),
                            arena.GetNodeReparseTag(node)).Policy != PathGuardPolicy.Allowed) return false;
                }
            }
            return true;
        }
    }

    private static IReadOnlyList<SemanticUnit>? TryExpand(SemanticUnit unit, ScanArena[] arenas, string? batchTag)
    {
        string[] members = NormalizedPaths(unit.MemberPaths).Distinct(Paths).Order(Paths).ToArray();
        if (unit.VolumeSerials.Distinct(Paths).Count() != 1 || members.Select(p => p[..2]).Distinct(Paths).Count() != 1)
            return null;
        var arena = FindArena(ReviewTargetIdentity.NormalizeCanonicalPath(unit.PrimaryPath), arenas);
        if (arena is null || !Paths.Equals(arena.VolumeSerial, unit.VolumeSerials[0])) return null;
        var roots = new List<int>();
        var memberIndex = new HashSet<string>(members, Paths);
        foreach (string path in members)
        {
            for (string? ancestor = Path.GetDirectoryName(path); ancestor is not null; ancestor = Path.GetDirectoryName(ancestor))
                if (memberIndex.Contains(ancestor)) return null;
            if (FindArena(path, arenas) != arena || InMemoryVolumeScanService.ResolveNodeByPath(arena, path) is not { } node) return null;
            int n = (int)node.NodeId;
            if (node.IsDirectory && arena.GetFirstChild(n) >= 0) roots.AddRange(Children(arena, n));
            else roots.Add(n);
        }

        int dominant = roots.Where(n => arena.IsDirectoryNode(n) && Children(arena, n).Any(arena.IsDirectoryNode)
                && unit.AllocatedBytes > 0 && arena.GetRollupAllocatedBytes(n) >= unit.AllocatedBytes * 0.8)
            .OrderByDescending(arena.GetRollupAllocatedBytes).ThenBy(arena.GetCanonicalPath, Paths).DefaultIfEmpty(-1).First();
        if (dominant >= 0)
        {
            roots.Remove(dominant);
            roots.AddRange(Children(arena, dominant));
        }

        var groups = roots.Where(n => arena.IsDirectoryNode(n) && arena.GetRollupAllocatedBytes(n) > 0)
            .OrderBy(arena.GetCanonicalPath, Paths).Select(n => new[] { n }).ToList();
        var remainder = roots.Where(n => !arena.IsDirectoryNode(n) || arena.GetRollupAllocatedBytes(n) == 0)
            .OrderBy(arena.GetCanonicalPath, Paths).ToArray();
        if (remainder.Length > 0) groups.Add(remainder);
        if (groups.Count < 2) return null;

        var owners = new Dictionary<int, int>();
        var result = new List<SemanticUnit>(groups.Count);
        for (int group = 0; group < groups.Count; group++)
        {
            var nodes = Descendants(arena, groups[group]).ToArray();
            foreach (int n in nodes.Where(n => !arena.IsDirectoryNode(n)))
            {
                int slot = arena.GetFileSlot(n);
                if (owners.TryGetValue(slot, out int previous) && previous != group) return null;
                owners[slot] = group;
            }
            result.Add(BuildChild(unit, arena, groups[group], nodes, batchTag));
        }
        return result.Count(c => c.AllocatedBytes > 0) >= 2 && result.Sum(c => c.AllocatedBytes) == unit.AllocatedBytes ? result : null;
    }

    private static SemanticUnit BuildChild(SemanticUnit parent, ScanArena arena, int[] roots, int[] nodes, string? batchTag)
    {
        string[] members = roots.Select(arena.GetCanonicalPath).Order(Paths).ToArray();
        string primary = members[0];
        string identity = parent.UnitId + "\n" + arena.VolumeSerial.ToUpperInvariant() + "\n" + string.Join('\n', members.Select(p => p.ToUpperInvariant()));
        string id = "unit_exp_" + Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(identity)).AsSpan(0, 12));
        long bytes = 0, shared = 0;
        bool exclusiveKnown = roots.All(n => arena.GetRollupExclusiveFreeableBytes(n).HasValue);
        var extensions = new Dictionary<string, long>(Paths);
        var significant = new List<LooseLargeFileEntry>();
        var specials = new List<LooseLargeFileEntry>();
        var files = nodes.Where(n => !arena.IsDirectoryNode(n)).GroupBy(arena.GetFileSlot).ToArray();
        foreach (var file in files)
        {
            int n = file.OrderByDescending(n => Special(Path.GetExtension(arena.GetNodeName(n))))
                .ThenBy(arena.GetCanonicalPath, Paths).First();
            long size = arena.GetSlotAllocatedBytes(file.Key);
            bytes += size;
            bool known = arena.IsSlotLinkCountKnown(file.Key);
            exclusiveKnown &= known;
            int expected = known ? arena.BuildPersistenceRow(n).LinkCount : arena.GetSlotObservedLinks(file.Key);
            if (file.Count() < expected) shared += size;
            string ext = Path.GetExtension(arena.GetNodeName(n)).ToLowerInvariant();
            string label = ext.Length == 0 ? "无扩展名" : ext;
            extensions[label] = extensions.GetValueOrDefault(label) + size;
            if (size >= 50 * MiB) significant.Add(Entry(n));
            foreach (int alias in file)
                if (Special(Path.GetExtension(arena.GetNodeName(alias)))) specials.Add(Entry(alias));
        }
        long? exclusive = exclusiveKnown ? bytes - shared : null;
        var large = significant.OrderByDescending(f => f.AllocatedBytes).ThenBy(f => f.CanonicalPath, Paths).ToArray();
        var omitted = large.Skip(5).ToArray();
        var specialFiles = specials.OrderByDescending(f => f.AllocatedBytes).ThenBy(f => f.CanonicalPath, Paths).ToArray();
        var dependencies = parent.Dossier.DependencySummaries.ToList();
        if (specialFiles.Length > 16) dependencies.Add($"另有 {specialFiles.Length - 16} 个特殊扩展名文件未逐项列出。");
        int dirs = nodes.Count(arena.IsDirectoryNode) - (roots.Length == 1 && arena.IsDirectoryNode(roots[0]) ? 1 : 0);
        var dossier = new FolderDossier(primary, bytes, exclusive, files.Length, dirs,
            nodes.Select(arena.GetNodeMtimeUtcTicks).Where(t => t > 0).DefaultIfEmpty().Min(),
            nodes.Select(arena.GetNodeMtimeUtcTicks).DefaultIfEmpty().Max(),
            extensions.OrderByDescending(e => e.Value).ThenBy(e => e.Key, Paths).Take(3)
                .Select(e => (e.Key, bytes == 0 ? 0d : (double)e.Value / bytes)).ToArray(),
            parent.Dossier.AnchorStatusSummary, dependencies, large.Take(5).ToArray(), specialFiles.Take(16).ToArray(),
            omitted.Length, omitted.Sum(f => f.AllocatedBytes), omitted.Length == 0 ? null : string.Join("、",
                omitted.GroupBy(f => f.Extension, Paths).OrderByDescending(g => g.Sum(f => f.AllocatedBytes)).ThenBy(g => g.Key, Paths)
                    .Take(3).Select(g => $"{(g.Key.Length == 0 ? "无扩展名" : g.Key)} {g.Count()} 个")));
        return parent with
        {
            UnitId = id, DisplayName = roots.Length == 1 ? Path.GetFileName(primary) : parent.DisplayName + "（零散文件）",
            PrimaryPath = primary, MemberPaths = members, VolumeSerials = [arena.VolumeSerial], AllocatedBytes = bytes,
            ExclusiveFreeableBytes = exclusive, HardlinkSharedBytes = shared, CloudPlaceholderBytes = 0,
            RelatedEdges = parent.RelatedEdges.Select(e => e with { SourceEntityId = id }).ToArray(),
            Dossier = dossier, PlannerBatchTag = batchTag,
        };

        LooseLargeFileEntry Entry(int n)
        {
            string name = arena.GetNodeName(n), ext = Path.GetExtension(name).ToLowerInvariant();
            return new(arena.GetCanonicalPath(n), name, ext, arena.GetSlotAllocatedBytes(arena.GetFileSlot(n)), arena.GetNodeMtimeUtcTicks(n), Special(ext));
        }
    }

    private static ScanArena? FindArena(string path, ScanArena[] arenas) => arenas.FirstOrDefault(a =>
        Paths.Equals(path, a.RootCanonicalPath) || path.StartsWith(a.RootCanonicalPath.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase));

    private static IEnumerable<int> Children(ScanArena arena, int node)
    {
        for (int child = arena.GetFirstChild(node); child >= 0; child = arena.GetNextSibling(child)) yield return child;
    }

    private static IEnumerable<int> Descendants(ScanArena arena, IEnumerable<int> roots)
    {
        var stack = new Stack<int>(roots);
        while (stack.TryPop(out int node))
        {
            yield return node;
            foreach (int child in Children(arena, node)) stack.Push(child);
        }
    }

    private static IEnumerable<string> NormalizedPaths(IEnumerable<string> paths)
    {
        foreach (string path in paths)
            if (ExecutionPathFence.TryValidateAndCanonicalize(path, out string canonical, out _)) yield return canonical;
    }

    private static bool IsOverflow(SemanticUnit unit) => unit.IsOverflowSummary || unit.Domain == SemanticUnitDomain.OverflowSummary;
    private static bool CanExpand(SemanticUnit unit) => !IsOverflow(unit) && unit.Domain != SemanticUnitDomain.MicroOrphanCluster && unit.Dossier.DirCount > 0;
    private static bool Special(string ext) => ext.ToLowerInvariant() is ".vhdx" or ".dmp" or ".iso" or ".gguf";

    private static string? NormalizeBatchTag(string? tag)
    {
        if (string.IsNullOrWhiteSpace(tag)) return null;
        string normalized = string.Concat(tag.Trim().Where(c => char.IsLetterOrDigit(c) || c is '-' or '_' or '.' or ' '));
        normalized = normalized[..Math.Min(normalized.Length, 32)].Trim();
        return normalized.Length == 0 ? null : normalized;
    }

    private static string Compact(string text, int limit)
    {
        if (limit <= 0) return string.Empty;
        string value = string.Concat(text.Take(limit + 1).Select(c => char.IsControl(c) || char.IsWhiteSpace(c) ? ' ' : c));
        return value.Length <= limit ? value : value[..(limit - 1)] + "…";
    }

    private static string FormatBytes(long bytes) => bytes >= 1024L * MiB ? (bytes / (1024d * MiB)).ToString("0.#", CultureInfo.InvariantCulture) + "G"
        : bytes >= MiB ? (bytes / (double)MiB).ToString("0.#", CultureInfo.InvariantCulture) + "M"
        : bytes >= 1024 ? (bytes / 1024d).ToString("0.#", CultureInfo.InvariantCulture) + "K" : bytes.ToString(CultureInfo.InvariantCulture);
}
