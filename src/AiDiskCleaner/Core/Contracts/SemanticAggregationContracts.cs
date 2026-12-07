using System.Threading.Channels;
using AiDiskCleaner.Core.Firewall;
using AiDiskCleaner.Core.Graph;

namespace AiDiskCleaner.Core.Contracts;

/// <summary>
/// Exclusive 4-zone physical disk partition (Zone 0 > Zone 1 > Zone 2 > Zone 3).
/// Every physical file (volumeSerial, fileSlot) belongs to AT MOST ONE zone so
/// Zone0 + Zone1 + Zone2 + Zone3 == 100% of indexed physical allocated bytes (0 double counting).
/// </summary>
public enum DiskZoneKind
{
    Zone0SystemHardProtected = 0,
    Zone1DeterministicKnown = 1,
    Zone2SemanticAiCandidate = 2,
    Zone3MicroOrphanCluster = 3,
}

/// <summary>
/// Domain grouping used by FastDiskAiAnalyzer to form coherent 8-15 unit packs.
/// </summary>
public enum SemanticUnitDomain
{
    AppDataOrphan = 0,
    ActiveAppUnmatchedSubdir = 1,
    DevEnvAndVirtualDisk = 2,
    UserCustomAndLargeFiles = 3,
    MicroOrphanCluster = 4,
    OverflowSummary = 5,
}

/// <summary>
/// Per-zone deduplicated physical byte accounting.
/// </summary>
public sealed record ZoneAccountingSummary(
    long Zone0ProtectedBytes,
    long Zone1KnownRuleAndActiveBytes,
    long Zone2AiCandidateBytes,
    long Zone3MicroClusterBytes,
    long TotalIndexedAllocatedBytes)
{
    public long AccountedSumBytes =>
        Zone0ProtectedBytes + Zone1KnownRuleAndActiveBytes + Zone2AiCandidateBytes + Zone3MicroClusterBytes;

    public bool IsExactClosed => AccountedSumBytes == TotalIndexedAllocatedBytes;
}

/// <summary>
/// Explicit loose large file (>= 50 MB) or special high-impact extension (.vhdx/.dmp/.iso/.gguf)
/// surfaced inside FolderDossier regardless of directory depth.
/// </summary>
public sealed record LooseLargeFileEntry(
    string CanonicalPath,
    string FileName,
    string Extension,
    long AllocatedBytes,
    long MtimeUtcTicks,
    bool IsSpecialExtension);

/// <summary>
/// Compact pre-packed ~6-line FolderDossier derived directly from in-memory ScanArena
/// so AI lanes can adjudicate 80%+ of units on Turn 1 without extra tool calls.
/// </summary>
public sealed record FolderDossier(
    string PrimaryPath,
    long AllocatedBytes,
    long? ExclusiveFreeableBytes,
    int FileCount,
    int DirCount,
    long OldestMtimeUtcTicks,
    long NewestMtimeUtcTicks,
    IReadOnlyList<(string Extension, double ByteShare)> TopExtensions,
    string AnchorStatusSummary,
    IReadOnlyList<string> DependencySummaries,
    IReadOnlyList<LooseLargeFileEntry> TopLargeFiles,
    IReadOnlyList<LooseLargeFileEntry> SpecialExtensionFiles,
    int OmittedLargeFileCount,
    long OmittedLargeFileBytes,
    string? OmittedLargeFileByExtSummary)
{
    /// <summary>Formats a compact ~6-line plain text dossier block for LLM pack prompts.</summary>
    public string FormatCompactLines()
    {
        var lines = new List<string>(8)
        {
            $"路径: {OutboundSanitizer.SanitizeUntrustedSegment(PrimaryPath)}",
            $"占用: {FormatBytes(AllocatedBytes)} (净可省: {(ExclusiveFreeableBytes.HasValue ? FormatBytes(ExclusiveFreeableBytes.Value) : "未知")}) | 文件: {FileCount:N0} | 子目录: {DirCount:N0}",
            $"时间跨度: {FormatDate(OldestMtimeUtcTicks)} ~ {FormatDate(NewestMtimeUtcTicks)} | 锚点状态: {OutboundSanitizer.SanitizeUntrustedSegment(AnchorStatusSummary)}",
        };
        if (TopExtensions.Count > 0)
        {
            lines.Add("主要扩展名: " + string.Join(", ", TopExtensions.Select(e => $"{OutboundSanitizer.SanitizeUntrustedSegment(e.Extension)}({e.ByteShare * 100:F0}%)")));
        }
        if (DependencySummaries.Count > 0)
        {
            lines.Add("关联依赖: " + string.Join("; ", DependencySummaries.Take(4).Select(OutboundSanitizer.SanitizeUntrustedSegment)));
        }
        if (TopLargeFiles.Count > 0 || SpecialExtensionFiles.Count > 0 || OmittedLargeFileCount > 0)
        {
            var merged = TopLargeFiles
                .Concat(SpecialExtensionFiles)
                .GroupBy(f => f.CanonicalPath, StringComparer.OrdinalIgnoreCase)
                .Select(g => g.First())
                .OrderByDescending(f => f.AllocatedBytes)
                .Take(8)
                .Select(f => $"{OutboundSanitizer.SanitizeUntrustedSegment(f.FileName)}({FormatBytes(f.AllocatedBytes)}{(f.IsSpecialExtension ? ",特殊大文件" : string.Empty)})");
            string suffix = OmittedLargeFileCount > 0
                ? $" | 其余大文件: +{OmittedLargeFileCount}个 ({FormatBytes(OmittedLargeFileBytes)}{(string.IsNullOrWhiteSpace(OmittedLargeFileByExtSummary) ? string.Empty : " " + OutboundSanitizer.SanitizeUntrustedSegment(OmittedLargeFileByExtSummary))})"
                : string.Empty;
            lines.Add("显著文件: " + string.Join(", ", merged) + suffix);
        }
        return string.Join('\n', lines);
    }

    private static string FormatBytes(long bytes)
    {
        if (bytes >= 1024L * 1024 * 1024) return $"{bytes / (1024.0 * 1024 * 1024):F2} GB";
        if (bytes >= 1024L * 1024) return $"{bytes / (1024.0 * 1024):F1} MB";
        if (bytes >= 1024L) return $"{bytes / 1024.0:F0} KB";
        return $"{bytes} B";
    }

    private static string FormatDate(long utcTicks) =>
        utcTicks <= 0 ? "未知" : new DateTimeOffset(utcTicks, TimeSpan.Zero).ToString("yyyy-MM-dd");
}

/// <summary>
/// Atomic unit in Zone 2 or Zone 3 queued for fast batched AI adjudication under an adaptive budget.
/// MemberPaths are cross-drive merged paths exclusively owned by this unit (never overlapping Zone 0/1).
/// </summary>
public sealed record SemanticUnit(
    string UnitId,
    DiskZoneKind Zone,
    SemanticUnitDomain Domain,
    string DisplayName,
    string PrimaryPath,
    IReadOnlyList<string> MemberPaths,
    IReadOnlyList<string> VolumeSerials,
    long AllocatedBytes,
    long? ExclusiveFreeableBytes,
    long HardlinkSharedBytes,
    long CloudPlaceholderBytes,
    EntityLifecycleStatus LifecycleStatus,
    LiveAnchorRecord? MatchedAnchor,
    IReadOnlyList<DependencyEdgeRecord> RelatedEdges,
    FolderDossier Dossier,
    bool IsOverflowSummary = false,
    string? PlannerBatchTag = null,
    IReadOnlyList<string>? CompleteMemberPaths = null);

public enum PartitionDirectiveKind { SkipKeep = 0, InspectUnit = 1, ExpandSubtree = 2, GroupBatch = 3 }

public sealed record DiskOutlineNode(
    string NodeId, string Path, string DisplayName, long AllocatedBytes, double UnknownByteShare,
    int FileCount, int ChildDirCount, string TopExtSummary, string AnchorTag, bool CanExpand);

public sealed record PartitionDirective(string NodeId, PartitionDirectiveKind Kind, string? BatchTag, string? ReasonZh);

public sealed record DiskPartitionPlan(
    IReadOnlyList<PartitionDirective> Directives, UnifiedTokenUsage Usage,
    bool FellBackToDeterministic, string? FallbackReason = null);

public interface IDiskPartitionPlanner : INamed
{
    Task<DiskPartitionPlan> PlanAsync(
        SingleModelConfig modelConfig,
        SemanticAggregationResult aggregation,
        IReadOnlyList<DiskOutlineNode> outline,
        string compactOutlineText,
        CancellationToken ct);
}

public sealed record AppliedPartitionPlanResult(
    IReadOnlyList<SemanticUnit> Units, IReadOnlyList<KeptTrustItem> PlannerKeptItems,
    IReadOnlyList<string> PlannerKeepOverlapPaths, int SkippedUnitCount, int ExpandedDirectoryCount);

public sealed record AdaptiveAggregationPolicy(
    double TargetUnknownCoverageRatio = 0.985,
    long MinFloorBytes = 5L * 1024 * 1024,
    long MaxFloorBytes = 50L * 1024 * 1024,
    int SoftMaxUnits = 120,
    int HardCeilingUnits = 1200,
    int MaxOverflowSamplePaths = 64);

public sealed record AggregationCoverageMetrics(
    long TotalUnknownBytes,
    long DirectlyReviewedBytes,
    long OverflowBytes,
    double DirectCoverageRatio,
    long ComputedFloorBytes,
    int RawCandidateCount,
    int DirectUnitCount,
    int OverflowUnitCount);

/// <summary>
/// Complete closed output of SemanticDiskAggregator ready for immediate offline UI display
/// and fast high-concurrency AI adjudication.
/// </summary>
public sealed record SemanticAggregationResult(
    string ScanId,
    ZoneAccountingSummary Accounting,
    IReadOnlyList<DecisionCardV2> OfflineT1Cards,
    IReadOnlyList<KeptTrustItem> ProtectedItems,
    IReadOnlyList<SemanticUnit> AiUnits,
    IReadOnlyList<LiveAnchorRecord> ActiveAnchors,
    IReadOnlyList<LiveAnchorRecord> GhostRegistryItems,
    string MachineSummaryBlock1a,
    int RawZone2And3CountBeforeCap,
    int OverflowMergedCount,
    AggregationCoverageMetrics? Coverage = null,
    RulePackEvaluator? EffectiveRules = null);

/// <summary>
/// Candidate verdict submitted by an AI exploration pack via commit_verdicts_batch.
/// </summary>
public sealed record BatchedAiVerdictProposal(
    string UnitId,
    string Decision,
    string TitleZh,
    string ImpactSummaryZh,
    string RecreationCostZh,
    string? UncertaintyNoteZh,
    ExecutorAction RecommendedAction,
    IReadOnlyList<string> TargetPaths,
    IReadOnlyList<string> EvidenceBulletsZh);

/// <summary>
/// Single-unit red-team review disposition returned inside BatchedReviewResult.
/// </summary>
public sealed record BatchedUnitReviewVerdict(
    string UnitId,
    bool Approved,
    RiskTier FinalTier,
    ExecutorAction VerifiedAction,
    IReadOnlyList<string> VerifiedCanonicalPaths,
    string VerdictReasonZh);

/// <summary>
/// Result of zero-history batched red-team review for one domain pack (1 LLM call per pack).
/// </summary>
public sealed record BatchedReviewResult(
    string PackId,
    IReadOnlyList<BatchedUnitReviewVerdict> Verdicts,
    UnifiedTokenUsage Usage);

/// <summary>
/// Zero-history batched red-team reviewer contract.
/// </summary>
public interface IBatchedPlanReviewer : INamed
{
    Task<BatchedReviewResult> ReviewBatchAsync(
        SingleModelConfig modelConfig,
        string packId,
        IReadOnlyList<BatchedAiVerdictProposal> proposals,
        IReadOnlyDictionary<string, SemanticUnit> unitLookup,
        CancellationToken ct);
}

/// <summary>
/// Aggregated output of FastDiskAiAnalyzer including live streaming and overlap revocations.
/// </summary>
public sealed record FastAiAnalysisResult(
    string ScanId,
    IReadOnlyList<DecisionCardV2> ApprovedCards,
    IReadOnlyList<KeptTrustItem> KeptItems,
    IReadOnlyList<string> RevokedCardIds,
    UnifiedTokenUsage TotalUsage,
    int TotalPacks,
    int CompletedPacks,
    int PeakObservedConcurrency,
    long FirstCardLatencyMs,
    long TotalElapsedMs,
    bool PlannerTriggered = false,
    bool PlannerFellBack = false,
    long PlannerElapsedMs = 0,
    int PlannerSkippedUnits = 0,
    int PlannerExpandedDirs = 0,
    IReadOnlyList<string>? ProtectedSubtreePaths = null,
    IReadOnlyList<string>? ProtectedEntityPaths = null);

/// <summary>
/// High-concurrency Chinese AI disk analysis contract (Slice 3).
/// </summary>
public interface IFastDiskAiAnalyzer : INamed
{
    Task<FastAiAnalysisResult> AnalyzeAsync(
        SingleModelConfig modelConfig,
        SemanticAggregationResult aggregation,
        IReadOnlyDictionary<string, AiDiskCleaner.Core.Scan.ScanArena> liveArenas,
        ChannelWriter<AgentUiEvent>? uiEvents,
        CancellationToken ct);
}
