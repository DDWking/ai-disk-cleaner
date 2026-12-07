using System.Text.Json.Serialization;
using AiDiskCleaner.Core.Graph;

namespace AiDiskCleaner.Core.Contracts;

public sealed record CleanupProtectionContext(RulePackEvaluator EffectiveRules, IReadOnlyList<LiveAnchorRecord> ActiveAnchors);

/// <summary>Immutable reviewed target snapshot; execution may only narrow the approved paths.</summary>
public sealed record SignedCleanupOrder(
    string OrderId,
    string ScanId,
    string CardId,
    ExecutorAction Action,
    IReadOnlyList<string> ApprovedCanonicalPaths,
    IReadOnlyList<string> SelectedSubsetPaths,
    string ActionOptionsJson,
    long EstimatedBytes)
{
    [JsonIgnore]
    public CleanupProtectionContext? ProtectionContext { get; init; }
    private readonly IReadOnlyList<string> _approved = Array.AsReadOnly(ApprovedCanonicalPaths.ToArray());
    private readonly IReadOnlyList<string> _selected = Array.AsReadOnly(SelectedSubsetPaths.ToArray());
    public IReadOnlyList<string> ApprovedCanonicalPaths { get => _approved; init => _approved = Array.AsReadOnly(value.ToArray()); }
    public IReadOnlyList<string> SelectedSubsetPaths { get => _selected; init => _selected = Array.AsReadOnly(value.ToArray()); }
}

public enum CleanupDisposition
{
    Executed = 0,
    SkippedLocked = 2,
    SkippedProtected = 3,
    RejectedInvalidApproval = 4,
    RejectedScopeExpansion = 5,
    DryRunVerified = 6,
    FailedIoError = 7,
}

public sealed record CleanupItemOutcome(
    string CanonicalPath,
    ExecutorAction Action,
    CleanupDisposition Disposition,
    long EstimatedBytes,
    string DetailMessage,
    IReadOnlyList<string>? LockingProcesses = null)
{
    public string? AuditError { get; init; }
}

public sealed record CleanupBatchReport(
    string TransactionId,
    string ScanId,
    long BeforeFreeBytes,
    long AfterFreeBytes,
    long MeasuredReclaimedNowBytes,
    long MovedToRecycleBinBytes,
    IReadOnlyList<CleanupItemOutcome> ItemOutcomes,
    DateTimeOffset ExecutedAtUtc);

public interface IV4CleanupExecutor : ICleanupExecutor
{
    Task<CleanupBatchReport> ExecuteOrdersAsync(
        IReadOnlyList<SignedCleanupOrder> orders,
        bool dryRunOnly,
        IProgress<string>? progress,
        CancellationToken ct);
}
