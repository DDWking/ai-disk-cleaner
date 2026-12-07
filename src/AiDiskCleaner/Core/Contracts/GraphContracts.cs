namespace AiDiskCleaner.Core.Contracts;

/// <summary>
/// Canonical guard disposition unifying all path safety blacklists and reparse/cloud blocks.
/// </summary>
public enum PathGuardPolicy
{
    Allowed = 0,
    BlockDeleteOnly = 1,       // Container may NOT be deleted whole, but scanner/rules MUST penetrate children
    BlockSubtree = 2,          // Entire subtree off-limits to cleanup (WinSxS, Installer, .ssh, DPAPI, etc.)
    SpecialManagedBucket = 3,  // Managed only via dedicated OS APIs ($Recycle.Bin, System Volume Information, Windows.old)
    BlockedReparsePoint = 4,   // Junction / symlink / mount point or path under a reparse ancestor
    BlockedCloudPlaceholder = 5, // OneDrive / CFAPI placeholder (0 B local or hydration hazard)
}

/// <summary>
/// Deterministic evaluation returned by UnifiedPathGuard.
/// </summary>
public sealed record PathGuardVerdict(
    string CanonicalPath,
    PathGuardPolicy Policy,
    RiskTier MinimumRiskTier,
    ContentInspectionTier MinimumContentTier,
    string Reason,
    bool CanPenetrateChildren,
    bool CanDirectDelete,
    bool CanRecycle);

/// <summary>
/// Single source of truth for path safety across scanning, graph rules, AI tools, and execution.
/// </summary>
public interface IUnifiedPathGuard : INamed
{
    PathGuardVerdict Evaluate(
        string canonicalPath,
        uint fileAttributes = 0,
        uint reparseTag = 0,
        bool hasReparseAncestor = false);
}

/// <summary>
/// Lifecycle classification of a clustered LogicalEntity.
/// </summary>
public enum EntityLifecycleStatus
{
    ActiveInstalled = 0,
    RunningActive = 1,
    DormantInstalled = 2,
    OrphanLeftover = 3,
    GhostRegistryBroken = 4,
    StandaloneDataset = 5,
    SystemComponent = 6,
}

/// <summary>
/// Functional role of an individual directory/file member belonging to a LogicalEntity.
/// </summary>
public enum EntityComponentRole
{
    Binary = 0,
    AppCache = 1,
    TempStaging = 2,
    LogsCrashDumps = 3,
    UpdaterInstaller = 4,
    UserDataOrChat = 5,
    ConfigState = 6,
    ModelWeights = 7,
    VirtualDiskOrContainer = 8,
    BuildArtifact = 9,
    PackageStore = 10,
}

/// <summary>
/// Physical folder/file member linked to a LogicalEntity across one or more drives.
/// </summary>
public sealed record EntityMemberNode(
    string EntityId,
    string VolumeSerial,
    string CanonicalPath,
    EntityComponentRole Role,
    long AllocatedBytes,
    long? ExclusiveFreeableBytes,
    long LastModifiedUtcTicks,
    bool IsDeletableCache);

/// <summary>
/// Directed cross-path dependency or call relationship between entities and paths.
/// </summary>
public sealed record DependencyEdgeRecord(
    long EdgeId,
    string SourceEntityId,
    string? TargetEntityId,
    string TargetPath,
    DependencyEdgeKind Kind,
    string Evidence,
    bool BlocksDeletion);

/// <summary>
/// Cross-drive logical entity aggregating binaries, caches, configs, data dirs, and dependency edges.
/// </summary>
public sealed record LogicalEntityRecord(
    string EntityId,
    string Kind,
    string DisplayName,
    string? Publisher,
    string? Version,
    EntityLifecycleStatus Status,
    RiskTier RiskTier,
    long TotalAllocatedBytes,
    long? ExclusiveFreeableBytes,
    int OrphanScore,
    string? MatchedRuleId,
    LiveAnchorRecord? PrimaryAnchor,
    IReadOnlyList<EntityMemberNode> Members,
    IReadOnlyList<DependencyEdgeRecord> OutgoingEdges,
    IReadOnlyList<DependencyEdgeRecord> IncomingEdges);

/// <summary>
/// Explicit action option surfaced on Layer 4 of DecisionCardV2 with dual-KPI byte accounting.
/// </summary>
public sealed record DecisionCardActionOption(
    ExecutorAction Action,
    string Label,
    bool IsRecommendedDefault,
    long ReclaimableNowBytes,
    long ReclaimableAfterPurgeBytes,
    string ImpactNote);

/// <summary>
/// 5-layer transparent DecisionCardV2 (zero hidden risk tooltips, zero 40/60-char truncation, 0 pre-checked).
/// </summary>
public sealed record DecisionCardV2(
    string CardId,
    string ScanId,
    string EntityId,
    string Title,
    string EntitySubtitle,
    RiskTier Tier,
    IReadOnlyList<string> TargetPaths,
    long TotalAllocatedBytes,
    long? ExclusiveFreeableBytes,
    long ReclaimableNowBytes,
    long ReclaimableAfterPurgeBytes,
    long HardlinkSharedBytes,
    long CloudPlaceholderBytes,
    EntityLifecycleStatus LifecycleStatus,
    IReadOnlyList<string> EvidenceBullets,
    IReadOnlyList<DependencyEdgeRecord> RelatedEdges,
    string DeleteConsequenceSummary,
    string RecreationCostSummary,
    string? UncertaintyDisclosure,
    ExecutorAction RecommendedAction,
    IReadOnlyList<DecisionCardActionOption> AvailableActions,
    bool IsSelectedInBasket,
    bool IsDeterministicOfflineRule,
    string? SourceRuleId,
    bool PassedRedTeamReview,
    string? RedTeamVerdictNote = null,
    string ActionOptionsJson = "{}")
{
    private readonly IReadOnlyList<string> _targets = Array.AsReadOnly(TargetPaths.ToArray());
    public IReadOnlyList<string> TargetPaths { get => _targets; init => _targets = Array.AsReadOnly(value.ToArray()); }
}

/// <summary>
/// Item explicitly protected and surfaced in the "Kept Trust List" (避坑保留榜) to prove safety restraint.
/// </summary>
public sealed record KeptTrustItem(
    string CanonicalPath,
    string DisplayName,
    long AllocatedBytes,
    string ReasonProtected,
    string SourceJudge,
    DateTimeOffset RecordedAtUtc,
    KeepPathScope Scope = KeepPathScope.Subtree);

/// <summary>EntityOnly retains the named path and its enclosing directories while allowing independently assessed children.</summary>
public enum KeepPathScope { Subtree, EntityOnly }

/// <summary>
/// Complete output of DP1 EntityGraphEngine ready for immediate Offline UI rendering and AI exploration.
/// </summary>
public sealed record EntityGraphSnapshot(
    string ScanId,
    IReadOnlyList<LogicalEntityRecord> Entities,
    IReadOnlyList<DecisionCardV2> OfflineT1Cards,
    IReadOnlyList<KeptTrustItem> ProtectedItems,
    IReadOnlyList<LiveAnchorRecord> GhostRegistryItems);

/// <summary>
/// DP1 full entity clustering, dependency edge extraction, offline T1 card emission, and Keep memory contract.
/// </summary>
public interface IV4EntityGraphService : IEntityGraphEngine
{
    Task<EntityGraphSnapshot> BuildSnapshotAsync(
        string scanId,
        IReadOnlyList<VolumeScanSnapshot> volumes,
        IReadOnlyList<LiveAnchorRecord> anchors,
        CancellationToken ct,
        IProgress<string>? progress = null);

    Task<string> BuildLayerAContextAsync(
        string scanId,
        int maxFolderCollapseDepth,
        CancellationToken ct);

    Task RecordUserKeepDecisionAsync(
        string canonicalPath,
        string? note,
        CancellationToken ct);

    Task<IReadOnlySet<string>> GetUserKeptPathsAsync(CancellationToken ct);
}
