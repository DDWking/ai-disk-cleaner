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
/// Canonical 9-state execution action enum bound into SHA-256 ReviewSignature locks.
/// </summary>
public enum ExecutorAction
{
    DirectDelete,         // T1 deterministic regenerable cache default (Reclaimable Now)
    RecycleBin,           // System Recycle Bin (Reclaimable After Purge; mutually exclusive with emptying)
    QuarantineVault,      // T2 orphan/backup default: 7-day same-volume zero-copy quarantine (QuarantinePending)
    CompactOs,            // WOF compact.exe /c /exe:lzx|xpress4k (undo via compact /u /exe)
    NativeUninstall,      // BCU / Appx / Package-manager uninstall
    NativeCommand,        // Whitelisted native maintenance command (DISM, uv cache prune, hf cache prune, etc.)
    RegistryBackupClean,  // V2 opt-in: reg export backup + remove broken uninstall key (MVP read-only)
    SafeRelocate,         // V2: ENV/official path migration or 7-gate mklink /J
    SkipAndRememberKeep,  // Persist user Keep policy memory; 0 bytes mutated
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
/// 5-term physical volume reconciliation ledger:
/// TotalUsed == DedupedMftAllocated + SystemReserved + QuarantinePending + UnindexedGap.
/// </summary>
public sealed record VolumeReconciliation(
    string VolumeSerial,
    string DriveLetter,
    long TotalCapacityBytes,
    long TotalUsedBytes,
    long FreeBytes,
    long DedupedMftAllocatedBytes,
    long SystemReservedBytes,
    long QuarantinePendingBytes,
    long HardlinkInflationSavedBytes = 0,
    long CloudPlaceholderLogicalBytes = 0)
{
    public long AccountedBytes => DedupedMftAllocatedBytes + SystemReservedBytes + QuarantinePendingBytes;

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
/// DP6: Isolated zero-history red-team plan reviewer issuing SHA-256 tamper-proof ReviewSignatures.
/// </summary>
public interface IPlanReviewer : INamed
{
    string ComputeReviewSignature(
        string scanId,
        ExecutorAction action,
        IReadOnlyList<string> canonicalPaths,
        string? canonicalCommand,
        string actionOptionsJson);
}

/// <summary>
/// DP7: Exclusive execution authority accepting only signature-locked cleanup orders.
/// </summary>
public interface ICleanupExecutor : INamed
{
    bool SupportsAction(ExecutorAction action);
}
