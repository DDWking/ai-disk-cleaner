namespace AiDiskCleaner.Core.Contracts;

/// <summary>
/// Hash-locked cleanup execution order submitted from the user's staged basket to DP7 V4CleanupExecutor.
/// SelectedSubsetPaths must be a non-expanding subset of ApprovedCanonicalPaths.
/// </summary>
public sealed record SignedCleanupOrder(
    string OrderId,
    string ScanId,
    string CardId,
    ExecutorAction Action,
    IReadOnlyList<string> ApprovedCanonicalPaths,
    IReadOnlyList<string> SelectedSubsetPaths,
    string? CanonicalCommand,
    string ActionOptionsJson,
    string ReviewSignature,
    long EstimatedBytes);

/// <summary>
/// Per-target execution outcome recorded in SQLite audit_log.
/// </summary>
public enum CleanupDisposition
{
    Executed = 0,
    Quarantined = 1,
    SkippedLocked = 2,
    SkippedProtected = 3,
    RejectedInvalidSignature = 4,
    RejectedScopeExpansion = 5,
    DryRunVerified = 6,
    FailedIoError = 7,
}

/// <summary>
/// Detailed execution result for a single path or native command target.
/// </summary>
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

/// <summary>
/// Transaction-level report reconciling DriveInfo physical free-space delta before and after execution.
/// </summary>
public sealed record CleanupBatchReport(
    string TransactionId,
    string ScanId,
    long BeforeFreeBytes,
    long AfterFreeBytes,
    long MeasuredReclaimedNowBytes,
    long MovedToQuarantineBytes,
    IReadOnlyList<CleanupItemOutcome> ItemOutcomes,
    DateTimeOffset ExecutedAtUtc);

/// <summary>
/// Ledger item inside a same-volume 7-day zero-copy Quarantine Vault (&lt;Drive&gt;:\.AiDiskCleaner.Quarantine\&lt;txn_id&gt;\).
/// </summary>
public sealed record QuarantineEntryRecord(
    string TransactionId,
    string ItemHash,
    string VolumeSerial,
    string OriginalPath,
    string QuarantinePath,
    long AllocatedBytes,
    ExecutorAction OriginAction,
    string ReviewSignature,
    DateTimeOffset QuarantinedAtUtc,
    DateTimeOffset ExpiresAtUtc,
    string State)
{
    public string? TargetIdentity { get; init; }
    public string? PersistenceError { get; init; }
}

/// <summary>
/// Same-volume atomic zero-copy quarantine service with 1-click restore and expiration purge.
/// </summary>
public interface IQuarantineVaultService : INamed
{
    Task<QuarantineEntryRecord> MoveToQuarantineAsync(
        string originalPath,
        string transactionId,
        ExecutorAction originAction,
        string reviewSignature,
        CancellationToken ct);

    Task<QuarantineEntryRecord> MoveApprovedToQuarantineAsync(
        string originalPath, string transactionId, ExecutorAction originAction,
        string reviewSignature, string actionOptionsJson, CancellationToken ct)
        => throw new UnauthorizedAccessException("This vault does not support retained-handle approval verification.");

    Task<bool> RestoreFromQuarantineAsync(
        string transactionId,
        string itemHash,
        CancellationToken ct);

    Task<long> PurgeExpiredOrSelectedAsync(
        IReadOnlyList<(string TransactionId, string ItemHash)>? targets,
        bool purgeAllExpired,
        CancellationToken ct);

    Task<IReadOnlyList<QuarantineEntryRecord>> ListActiveEntriesAsync(
        string? driveLetter,
        CancellationToken ct);

    Task<long> GetPendingQuarantineBytesAsync(
        string driveLetter,
        CancellationToken ct);
}

/// <summary>
/// DP7 hash-locked 9-state cleanup executor implemented by Track 4.
/// </summary>
public interface IV4CleanupExecutor : ICleanupExecutor
{
    Task<CleanupBatchReport> ExecuteOrdersAsync(
        IReadOnlyList<SignedCleanupOrder> orders,
        bool dryRunOnly,
        IProgress<string>? progress,
        CancellationToken ct);
}
