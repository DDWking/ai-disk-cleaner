using System.Text.Json;

namespace AiDiskCleaner.Core.Contracts;

/// <summary>
/// Common observable identity contract shared by decoupled v4 subsystems (DP0-DP7).
/// </summary>
public interface INamed
{
    string Name { get; }
    string DisplayName => Name;
}

/// <summary>
/// Supported cleanup actions. Permanent deletion requires explicit user selection.
/// </summary>
public enum ExecutorAction
{
    DirectDelete = 0,
    RecycleBin = 1,
    SkipAndRememberKeep = 8,
}

/// <summary>
/// Responsibility tier determining default action and safety interlocks.
/// </summary>
public enum RiskTier
{
    T1SafeRegenerable = 1,
    T2ReviewConfirm = 2,
    T3ProtectedAsset = 3,
    T4SystemHardStop = 4,
}

/// <summary>
/// 5-tier content inspection policy with strict numeric precedence: Tier 4 > Tier 3 > Tier 2 > Tier 1 > Tier 0.
/// Any Tier 4 match physically blocks even Tier 1 magic-header reads (0-byte hard deny).
/// </summary>
public enum ContentInspectionTier
{
    Tier0MetadataOnly = 0,
    Tier1HeaderMagic = 1,
    Tier2SelectiveCensus = 2,
    Tier3StratifiedSample = 3,
    Tier4HardDeny = 4,
}

public static class ContentInspectionTierExtensions
{
    public static bool TakesPrecedenceOver(this ContentInspectionTier candidate, ContentInspectionTier other)
        => (int)candidate > (int)other;

    public static ContentInspectionTier ResolveStrictest(params ContentInspectionTier[] tiers)
    {
        var strictest = ContentInspectionTier.Tier0MetadataOnly;
        foreach (var tier in tiers)
        {
            if (tier.TakesPrecedenceOver(strictest))
            {
                strictest = tier;
            }
        }

        return strictest;
    }
}

/// <summary>
/// Physical volume reconciliation including the unindexed gap.
/// </summary>
public sealed record VolumeReconciliation(
    string VolumeSerial,
    string DriveLetter,
    long TotalCapacityBytes,
    long TotalUsedBytes,
    long FreeBytes,
    long DedupedMftAllocatedBytes,
    long SystemReservedBytes,
    long HardlinkInflationSavedBytes = 0,
    long CloudPlaceholderLogicalBytes = 0)
{
    public long AccountedBytes => DedupedMftAllocatedBytes + SystemReservedBytes;

    public long UnindexedGapBytes => TotalUsedBytes - AccountedBytes;

    public double GapRatio => TotalUsedBytes <= 0
        ? 0.0
        : (double)UnindexedGapBytes / TotalUsedBytes;

    /// <summary>
    /// Raises a warning when unexplained physical discrepancy exceeds 2% of total used space.
    /// </summary>
    public bool HasGapWarning => Math.Abs(GapRatio) > 0.02;
}

/// <summary>
/// Deterministic cross-path call/dependency edge kinds extracted by DP1 EntityGraph.
/// </summary>
public enum DependencyEdgeKind
{
    ConfigPointer,
    RegistryOrServiceLink,
    EnvOrToolchainBinding,
    HardlinkPoolShare,
    InstallerLineage,
    LiveProcessOrLock,
    GitOrAdjacentMarker,
}

/// <summary>
/// DP0: Physical volume scan and incremental catalog boundary.
/// </summary>
public interface IScanCatalog : INamed
{
    Task<VolumeReconciliation?> GetVolumeReconciliationAsync(string volumeSerial, CancellationToken ct);
}

/// <summary>
/// DP1: Declarative rules, logical entity clustering, and dependency graph boundary.
/// </summary>
public interface IEntityGraphEngine : INamed
{
    Task<int> BuildGraphAsync(string volumeSerial, CancellationToken ct);
}

/// <summary>
/// DP2: 5-tier content policy gate, charset normalization, PII redaction, and prompt-injection firewall.
/// </summary>
public interface IContentFirewall : INamed
{
    ContentInspectionTier ClassifyPath(string fullPath);
    string SanitizeOutbound(string rawText, string sessionNonce);
}

/// <summary>
/// DP3: Stateless single-protocol wire codec (OpenAI Completions, OpenAI Responses, Anthropic Messages, Gemini).
/// </summary>
public interface IProtocolAdapter : INamed
{
    string ProtocolKey { get; }
}

/// <summary>
/// DP4: Single-model unified transport with protocol auto-probing, retry/backoff, and DoH HTTP handling.
/// </summary>
public interface IModelTransport : INamed
{
    Task<bool> ProbeConnectivityAsync(CancellationToken ct);
}

/// <summary>
/// DP5: Read-only in-process tool exposed to the Pi-adapted Agent runtime.
/// Implementations must never hold filesystem write or deletion capabilities.
/// </summary>
public interface IAgentTool : INamed
{
    string Description { get; }
    string ParametersSchemaJson { get; }
    bool IsReadOnly => true;
    ValueTask<string> ExecuteReadOnlyAsync(JsonElement args, CancellationToken ct);
}

/// <summary>
/// DP6: Isolated zero-history red-team plan reviewer.
/// </summary>
public interface IPlanReviewer : INamed
{
}

/// <summary>
/// DP7: Exclusive execution authority validating approved target snapshots.
/// </summary>
public interface ICleanupExecutor : INamed
{
    bool SupportsAction(ExecutorAction action);
}
