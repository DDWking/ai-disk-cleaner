using System.Globalization;
using System.Collections.Concurrent;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Storage;
using AiDiskCleaner.Services;
using Microsoft.Data.Sqlite;

namespace AiDiskCleaner.Core.Execution;

/// <summary>
/// Injectable Recycle Bin mover enforcing guaranteed recycle-only semantics (never silent permanent delete).
/// </summary>
public interface IRecycleBinService
{
    void SendToRecycleBin(string canonicalPath);
}

/// <summary>
/// Guaranteed Recycle Bin implementation using <see cref="ShellRecycleOperation"/>
/// (<c>IFileOperation</c> + <c>FOFX_RECYCLEONDELETE</c> on Windows 8+, refusing permanent fallback if Recycle Bin
/// is disabled or full) with ABI-exact <c>SHFileOperationW</c> fallback on older OS builds.
/// </summary>
public sealed class Win32RecycleBinService : IRecycleBinService
{
    private readonly ShellRecycleOperation _shellRecycle = new();

    public void SendToRecycleBin(string canonicalPath)
    {
        var root = Path.GetPathRoot(canonicalPath);
        if (string.IsNullOrWhiteSpace(root))
        {
            throw new IOException($"Cannot resolve drive root for Recycle Bin target '{canonicalPath}'.");
        }

        var drive = new DriveInfo(root);
        if (!drive.IsReady || drive.DriveType is DriveType.Network or DriveType.NoRootDirectory or DriveType.Unknown)
        {
            throw new IOException($"Drive '{root}' does not support the Windows Recycle Bin ({drive.DriveType}).");
        }

        if (ShellRecycleOperation.RecycleRequiredFlagSupported)
        {
            var result = _shellRecycle.Recycle(canonicalPath);
            if (result.Status != RecycleShellStatus.Recycled)
            {
                throw new IOException($"Recycle Bin operation refused/failed ({result.Status}, 0x{result.HResult:X8}): {result.Message}");
            }

            return;
        }

        var (rc, aborted) = ExecutionNative.SendToRecycleBinNative(canonicalPath);
        if (rc != 0 || aborted)
        {
            throw new IOException($"SHFileOperationW failed (code 0x{rc:X8}, aborted={aborted}) for '{canonicalPath}'.");
        }
    }
}

/// <summary>
/// DP7 Hash-Locked 9-State Cleanup Executor.
/// Enforces all 5 safety gates:
///   Gate 1: Process HMAC approval verification &amp; single-scan batch integrity
///   Gate 2: Strict/equal subset-only shrinking (zero scope expansion, global NativeCommand narrowing guard)
///   Gate 3: Reparse ancestor, system root, mapped network drive, protected descendant, and CFAPI placeholder hard fence
///   Gate 4: Complete Win32 RestartManager (rstrtmgr.dll) handle lock preflight (never kills processes)
///   Gate 5: Batch-level Recycle Bin mutual exclusion with selected $Recycle.Bin purges
/// Journals mutation intent and preserves completed outcomes even if subsequent SQLite audit writes fail.
/// </summary>
public sealed class V4CleanupExecutor : IV4CleanupExecutor
{
    private readonly SqliteCatalogStore _catalogStore;
    private readonly IQuarantineVaultService _quarantineVault;
    private readonly IExecutionPathFence _pathFence;
    private readonly ILockDetector _lockDetector;
    private readonly INativeUninstallHandler _uninstallHandler;
    private readonly IProcessCommandRunner _commandRunner;
    private readonly IRecycleBinService _recycleBinService;
    private readonly bool _requireRegisteredApproval;
    private readonly ConcurrentDictionary<string, string> _approvedOrders = new(StringComparer.Ordinal);

    public string Name => nameof(V4CleanupExecutor);

    public V4CleanupExecutor(
        SqliteCatalogStore catalogStore,
        IQuarantineVaultService quarantineVault,
        IExecutionPathFence? pathFence = null,
        ILockDetector? lockDetector = null,
        INativeUninstallHandler? uninstallHandler = null,
        IProcessCommandRunner? commandRunner = null,
        IRecycleBinService? recycleBinService = null,
        bool requireRegisteredApproval = false)
    {
        _catalogStore = catalogStore ?? throw new ArgumentNullException(nameof(catalogStore));
        _quarantineVault = quarantineVault ?? throw new ArgumentNullException(nameof(quarantineVault));
        _pathFence = pathFence ?? new ExecutionPathFence();
        _lockDetector = lockDetector ?? new RestartManagerLockDetector();
        _uninstallHandler = uninstallHandler ?? new BcuNativeUninstallAdapter(_pathFence, _lockDetector);
        _commandRunner = commandRunner ?? new ProcessCommandRunner();
        _recycleBinService = recycleBinService ?? new Win32RecycleBinService();
        _requireRegisteredApproval = requireRegisteredApproval;
        _catalogStore.InitializeSchema();
    }

    /// <summary>Called by the trusted approval boundary before handing an order to an untrusted caller.</summary>
    public void RegisterApprovedOrder(SignedCleanupOrder order)
    {
        if (!ReviewSignatureCodec.Verify(order.ReviewSignature, order.ScanId, order.Action,
                order.ApprovedCanonicalPaths, order.CanonicalCommand, order.ActionOptionsJson))
            throw new ArgumentException("Only a current authenticated approval can be registered.", nameof(order));
        if (!_approvedOrders.TryAdd(order.OrderId, order.ReviewSignature) && _approvedOrders[order.OrderId] != order.ReviewSignature)
            throw new InvalidOperationException("An order approval cannot be replaced; issue a new order for a fresh review.");
    }

    public bool SupportsAction(ExecutorAction action) => action switch
    {
        ExecutorAction.DirectDelete => true,
        ExecutorAction.RecycleBin => true,
        ExecutorAction.QuarantineVault => true,
        ExecutorAction.CompactOs => true,
        ExecutorAction.NativeUninstall => true,
        ExecutorAction.NativeCommand => true,
        ExecutorAction.SkipAndRememberKeep => true,
        // V2 actions are intentionally disabled in MVP until live V2 handlers are installed
        ExecutorAction.RegistryBackupClean => false,
        ExecutorAction.SafeRelocate => false,
        _ => false,
    };

    public async Task<CleanupBatchReport> ExecuteOrdersAsync(
        IReadOnlyList<SignedCleanupOrder> orders,
        bool dryRunOnly,
        IProgress<string>? progress,
        CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(orders);
        using var op = AppLog.Begin("Cleanup");
        op.Stage("start", $"dryRun={dryRunOnly} orders={orders.Count}", orders.Count);
        ct.ThrowIfCancellationRequested();

        var executedAtUtc = DateTimeOffset.UtcNow;
        var transactionId = "txn_" + executedAtUtc.ToString("yyyyMMddHHmmss", CultureInfo.InvariantCulture) + "_" +
                            Convert.ToHexString(RandomNumberGenerator.GetBytes(4)).ToLowerInvariant();

        var distinctScans = orders
            .Select(static o => (o.ScanId ?? string.Empty).Trim())
            .Where(static s => s.Length > 0)
            .Distinct(StringComparer.Ordinal)
            .ToArray();
        var batchScanId = distinctScans.Length > 0 ? distinctScans[0] : "none";

        var targetDrives = ResolveTargetDrives(orders);
        var beforeFreeBytes = MeasureTotalFreeBytes(targetDrives);

        var outcomes = new List<CleanupItemOutcome>();
        long movedToQuarantineBytes = 0;

        // Validate single-scan batch provenance before mutating anything
        if (distinctScans.Length > 1)
        {
            foreach (var order in orders)
            {
                RecordOrderWideOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order,
                    CleanupDisposition.RejectedInvalidSignature,
                    "Batch rejected: orders span multiple distinct ScanIds; submit orders from one scan per batch.");
            }

            LogCompletion(0);
            return new CleanupBatchReport(
                TransactionId: transactionId,
                ScanId: "mixed_rejected",
                BeforeFreeBytes: beforeFreeBytes,
                AfterFreeBytes: beforeFreeBytes,
                MeasuredReclaimedNowBytes: 0,
                MovedToQuarantineBytes: 0,
                ItemOutcomes: outcomes.ToArray(),
                ExecutedAtUtc: DateTimeOffset.UtcNow);
        }

        // Gate 5: Batch Recycle Bin mutual exclusion
        var batchUsesRecycleBin = orders.Any(static o => o.Action == ExecutorAction.RecycleBin);
        var previewKeeps = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        int totalTargets = orders.Where(o => o.Action is ExecutorAction.DirectDelete or ExecutorAction.QuarantineVault or ExecutorAction.RecycleBin)
            .Sum(o => o.SelectedSubsetPaths.Count);
        int visitedTargets = 0;
        foreach (var order in orders.OrderByDescending(static o => o.Action == ExecutorAction.SkipAndRememberKeep))
        {
            ct.ThrowIfCancellationRequested();
            int targetOffset = visitedTargets;
            if (order.Action is ExecutorAction.DirectDelete or ExecutorAction.QuarantineVault or ExecutorAction.RecycleBin)
                visitedTargets += order.SelectedSubsetPaths.Count;
            progress?.Report($"Verifying order {order.OrderId} ({order.Action})...");

            // Gate 1: Authenticate the exact reviewed action, paths, command and identity-bearing options.
            if (!VerifySignatureSafe(order))
            {
                RecordOrderWideOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order,
                    CleanupDisposition.RejectedInvalidSignature,
                    "Gate 1 rejected: authenticated ReviewSignature verification failed (order tampered, unsigned or from an earlier process).");
                continue;
            }

            // Validate ActionOptionsJson is a JSON object (if non-empty)
            if (!IsValidActionOptionsObject(order.ActionOptionsJson, out var optionsError))
            {
                RecordOrderWideOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order,
                    CleanupDisposition.SkippedProtected,
                    optionsError);
                continue;
            }

            // Gate 2: Subset-only shrinking (never allow path scope expansion)
            var isPathlessAllowedAction =
                order.Action is ExecutorAction.NativeCommand or ExecutorAction.NativeUninstall or ExecutorAction.RegistryBackupClean &&
                order.ApprovedCanonicalPaths.Count == 0 &&
                order.SelectedSubsetPaths.Count == 0;

            if (!isPathlessAllowedAction && !VerifySubsetSafe(order))
            {
                RecordOrderWideOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order,
                    CleanupDisposition.RejectedScopeExpansion,
                    "Gate 2 rejected: SelectedSubsetPaths expands beyond signed ApprovedCanonicalPaths.");
                continue;
            }

            // Gate 2b: Global NativeCommand cannot honor narrowed path subsets (would still wipe entire tool cache)
            if (order.Action == ExecutorAction.NativeCommand &&
                order.ApprovedCanonicalPaths.Count > 0 &&
                !ArePathSetsEquivalent(order.SelectedSubsetPaths, order.ApprovedCanonicalPaths))
            {
                RecordOrderWideOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order,
                    CleanupDisposition.RejectedScopeExpansion,
                    "Gate 2 rejected: NativeCommand is a global maintenance command and cannot execute on a narrowed path subset.");
                continue;
            }

            // Gate 5: Refuse any selected $Recycle.Bin purge in the same batch as a RecycleBin action
            if (batchUsesRecycleBin && order.Action != ExecutorAction.RecycleBin && OrderTargetsRecycleBinPurge(order))
            {
                RecordOrderWideOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order,
                    CleanupDisposition.SkippedProtected,
                    "Gate 5 blocked: $Recycle.Bin purge is mutually exclusive with RecycleBin actions in the same batch.");
                continue;
            }

            // V2 action gate: RegistryBackupClean and SafeRelocate are blocked consistently (both dry-run & live) in MVP
            if (order.Action is ExecutorAction.RegistryBackupClean or ExecutorAction.SafeRelocate)
            {
                RecordOrderWideOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order,
                    CleanupDisposition.SkippedProtected,
                    $"Action '{order.Action}' is V2-gated in MVP (no live V2 handler installed).");
                continue;
            }

            var orderOutcomeStart = outcomes.Count;
            try
            {
                using var lease = await PersistentKeepPolicy.AcquireAsync(_catalogStore, ct).ConfigureAwait(false);
                if (order.Action == ExecutorAction.SkipAndRememberKeep)
                {
                    ExecuteSkipAndRememberKeep(transactionId, order, dryRunOnly, outcomes);
                    if (dryRunOnly) previewKeeps.UnionWith(ReviewSignatureCodec.NormalizeAndSortPaths(order.SelectedSubsetPaths));
                    continue;
                }

                var keptPaths = PersistentKeepPolicy.ReadPaths(_catalogStore);
                keptPaths.UnionWith(previewKeeps);
                if (order.Action != ExecutorAction.NativeCommand && keptPaths.Count > 0)
                {
                    var conflict = order.SelectedSubsetPaths.Select(p => PersistentKeepPolicy.FindOverlap(keptPaths, p)).FirstOrDefault(k => k is not null);
                    if (conflict is not null)
                    {
                        RecordOrderWideOutcomeAndAudit(outcomes, transactionId, order, CleanupDisposition.SkippedProtected,
                            $"Path protected by user Keep: {conflict}");
                        continue;
                    }
                }

                switch (order.Action)
                {
                    case ExecutorAction.NativeCommand:
                        await ExecuteNativeCommandAsync(transactionId, order, dryRunOnly, outcomes, keptPaths, ct).ConfigureAwait(false);
                        break;

                    case ExecutorAction.CompactOs:
                        await ExecuteCompactOsAsync(transactionId, order, dryRunOnly, outcomes, ct).ConfigureAwait(false);
                        break;

                    case ExecutorAction.NativeUninstall:
                        movedToQuarantineBytes += await ExecuteNativeUninstallAsync(
                            transactionId,
                            order,
                            dryRunOnly,
                            outcomes,
                            keptPaths,
                            ct).ConfigureAwait(false);
                        break;

                    case ExecutorAction.DirectDelete:
                    case ExecutorAction.QuarantineVault:
                    case ExecutorAction.RecycleBin:
                        movedToQuarantineBytes += await ExecuteFilesystemActionAsync(
                            transactionId,
                            order,
                            batchUsesRecycleBin,
                            dryRunOnly,
                            outcomes,
                            ct, progress, targetOffset, totalTargets).ConfigureAwait(false);
                        break;

                    default:
                        RecordOrderWideOutcomeAndAudit(
                            outcomes,
                            transactionId,
                            order,
                            CleanupDisposition.SkippedProtected,
                            $"Unsupported action '{order.Action}'.");
                        break;
                }
            }
            catch (SqliteException ex)
            {
                var reported = outcomes.Skip(orderOutcomeStart).Select(static outcome => outcome.CanonicalPath)
                    .ToHashSet(StringComparer.OrdinalIgnoreCase);
                var remaining = order.SelectedSubsetPaths.Where(path =>
                    !reported.Contains(ReviewSignatureCodec.NormalizeCanonicalPath(path))).ToArray();
                if (remaining.Length > 0 || order.SelectedSubsetPaths.Count == 0 && reported.Count == 0)
                    RecordOrderWideOutcomeAndAudit(outcomes, transactionId, order with { SelectedSubsetPaths = remaining },
                        CleanupDisposition.FailedIoError, "Catalog unavailable; remaining order work was not started: " + ex.Message);
            }
        }

        var afterFreeBytes = MeasureTotalFreeBytes(targetDrives);
        var measuredReclaimedNowBytes = dryRunOnly || targetDrives.Count == 0
            ? 0L
            : Math.Max(0L, afterFreeBytes - beforeFreeBytes);
        var finishedAtUtc = DateTimeOffset.UtcNow;

        LogCompletion(measuredReclaimedNowBytes);
        return new CleanupBatchReport(
            TransactionId: transactionId,
            ScanId: batchScanId,
            BeforeFreeBytes: beforeFreeBytes,
            AfterFreeBytes: afterFreeBytes,
            MeasuredReclaimedNowBytes: measuredReclaimedNowBytes,
            MovedToQuarantineBytes: movedToQuarantineBytes,
            ItemOutcomes: outcomes.ToArray(),
            ExecutedAtUtc: finishedAtUtc);

        void LogCompletion(long measuredReclaimedBytes)
        {
            int execCount = outcomes.Count(o => o.Disposition == CleanupDisposition.Executed);
            int quarCount = outcomes.Count(o => o.Disposition == CleanupDisposition.Quarantined);
            int lockCount = outcomes.Count(o => o.Disposition == CleanupDisposition.SkippedLocked);
            int protCount = outcomes.Count(o => o.Disposition == CleanupDisposition.SkippedProtected);
            int failCount = outcomes.Count(o => o.Disposition is CleanupDisposition.FailedIoError or
                CleanupDisposition.RejectedInvalidSignature or CleanupDisposition.RejectedScopeExpansion);
            op.Done($"txn={transactionId} dryRun={dryRunOnly} exec={execCount} quar={quarCount} lock={lockCount} prot={protCount} fail={failCount} reclaimed={measuredReclaimedBytes}", outcomes.Count);
        }
    }

    private void ExecuteSkipAndRememberKeep(
        string transactionId,
        SignedCleanupOrder order,
        bool dryRunOnly,
        List<CleanupItemOutcome> outcomes)
    {
        var note = ExtractNoteFromOptions(order.ActionOptionsJson) ?? "User selected SkipAndRememberKeep";
        var nowIso = DateTimeOffset.UtcNow.UtcDateTime.ToString("O", CultureInfo.InvariantCulture);

        foreach (var rawPath in order.SelectedSubsetPaths)
        {
            var canonical = ReviewSignatureCodec.NormalizeCanonicalPath(rawPath);
            if (!dryRunOnly)
            {
                var pathHash = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(canonical.ToUpperInvariant()))).ToLowerInvariant();
                using var conn = _catalogStore.OpenConnection();
                using var cmd = conn.CreateCommand();
                cmd.CommandText = """
                    INSERT INTO user_decisions (path_hash, canonical_path, decision, note, fingerprint, updated_at_utc)
                    VALUES ($hash, $path, 'Keep', $note, $sig, $updated)
                    ON CONFLICT(path_hash) DO UPDATE SET
                        canonical_path = excluded.canonical_path,
                        decision = 'Keep',
                        note = excluded.note,
                        fingerprint = excluded.fingerprint,
                        updated_at_utc = excluded.updated_at_utc;
                    """;
                cmd.Parameters.AddWithValue("$hash", pathHash);
                cmd.Parameters.AddWithValue("$path", canonical);
                cmd.Parameters.AddWithValue("$note", note);
                cmd.Parameters.AddWithValue("$sig", order.ReviewSignature);
                cmd.Parameters.AddWithValue("$updated", nowIso);
                cmd.ExecuteNonQuery();
            }

            RecordOutcomeAndAudit(
                outcomes,
                transactionId,
                order.ScanId,
                order.ReviewSignature,
                new CleanupItemOutcome(
                    CanonicalPath: canonical,
                    Action: ExecutorAction.SkipAndRememberKeep,
                    Disposition: dryRunOnly ? CleanupDisposition.DryRunVerified : CleanupDisposition.Executed,
                    EstimatedBytes: 0,
                    DetailMessage: dryRunOnly ? "Dry-run verified Keep decision." : "Recorded Keep decision in user_decisions (0 bytes deleted)."),
                measuredDeltaBytes: 0);
        }
    }

    private async Task ExecuteNativeCommandAsync(
        string transactionId,
        SignedCleanupOrder order,
        bool dryRunOnly,
        List<CleanupItemOutcome> outcomes,
        IReadOnlySet<string> keptPaths,
        CancellationToken ct)
    {
        var commandLabel = string.IsNullOrWhiteSpace(order.CanonicalCommand) ? order.CardId : order.CanonicalCommand.Trim();
        if (!NativeCommandValidator.TryValidateNativeCommand(order.CanonicalCommand, out var spec, out var rejectionReason) ||
            spec is null)
        {
            RecordOutcomeAndAudit(
                outcomes,
                transactionId,
                order.ScanId,
                order.ReviewSignature,
                new CleanupItemOutcome(
                    CanonicalPath: commandLabel,
                    Action: ExecutorAction.NativeCommand,
                    Disposition: CleanupDisposition.SkippedProtected,
                    EstimatedBytes: 0,
                    DetailMessage: rejectionReason),
                measuredDeltaBytes: 0);
            return;
        }

        if (!spec.IsReadOnlyProbe && keptPaths.Count != 0 && !await CanMaintainCacheAsync(spec, keptPaths, ct).ConfigureAwait(false))
        {
            RecordOrderWideOutcomeAndAudit(outcomes, transactionId, order, CleanupDisposition.SkippedProtected,
                "The cache root overlaps a saved Keep path or its location could not be verified.");
            return;
        }

        if (dryRunOnly)
        {
            RecordOutcomeAndAudit(
                outcomes,
                transactionId,
                order.ScanId,
                order.ReviewSignature,
                new CleanupItemOutcome(
                    CanonicalPath: commandLabel,
                    Action: ExecutorAction.NativeCommand,
                    Disposition: CleanupDisposition.DryRunVerified,
                    EstimatedBytes: order.EstimatedBytes,
                    DetailMessage: $"Dry-run verified whitelisted command: {spec.DisplaySummary}"),
                measuredDeltaBytes: 0);
            return;
        }

        var drives = ResolveCommandAffectedDrives(order.CanonicalCommand);
        var beforeFree = MeasureTotalFreeBytes(drives);

        try
        {
            if (!spec.IsReadOnlyProbe && !TryRecordMutationIntent(outcomes, transactionId, order, commandLabel, order.EstimatedBytes)) return;
            var result = await _commandRunner.RunAsync(spec, ct).ConfigureAwait(false);
            var afterFree = MeasureTotalFreeBytes(drives);
            var delta = !spec.IsReadOnlyProbe && result.ExitCode == 0 && drives.Count > 0
                ? Math.Max(0L, afterFree - beforeFree)
                : 0L;

            var disposition = result.ExitCode == 0 ? CleanupDisposition.Executed : CleanupDisposition.FailedIoError;
            var detail = result.ExitCode == 0
                ? $"Executed '{spec.DisplaySummary}' (exit 0)."
                : $"Command '{spec.DisplaySummary}' exited with code {result.ExitCode}: {TruncateSummary(result.StandardError)}";

            RecordOutcomeAndAudit(
                outcomes,
                transactionId,
                order.ScanId,
                order.ReviewSignature,
                new CleanupItemOutcome(
                    CanonicalPath: commandLabel,
                    Action: ExecutorAction.NativeCommand,
                    Disposition: disposition,
                    EstimatedBytes: order.EstimatedBytes,
                    DetailMessage: detail),
                measuredDeltaBytes: delta);
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            RecordOutcomeAndAudit(
                outcomes,
                transactionId,
                order.ScanId,
                order.ReviewSignature,
                new CleanupItemOutcome(
                    CanonicalPath: commandLabel,
                    Action: ExecutorAction.NativeCommand,
                    Disposition: CleanupDisposition.FailedIoError,
                    EstimatedBytes: 0,
                    DetailMessage: $"Command '{spec.DisplaySummary}' failed: {ex.Message}"),
                measuredDeltaBytes: 0);
        }
    }

    private async Task<bool> CanMaintainCacheAsync(ValidatedCommandSpec command, IReadOnlySet<string> keptPaths, CancellationToken ct)
    {
        var maintenanceArguments = command.ScriptPath is null ? command.Arguments : command.Arguments.Skip(1).ToArray();
        string[]? query = maintenanceArguments switch
        {
            ["cache", "prune"] => ["cache", "dir"],
            ["store", "prune"] => ["store", "path"],
            ["cache", "clean", "--force"] => ["config", "get", "cache"],
            ["clean", "-cache"] => ["env", "GOCACHE"],
            ["nuget", "locals", "temp", "--clear"] => ["nuget", "locals", "temp", "--list"],
            _ => null,
        };
        if (query is null) return false;
        try
        {
            var probe = command with { Arguments = command.ScriptPath is null ? query : new[] { command.ScriptPath }.Concat(query).ToArray(), IsReadOnlyProbe = true };
            var result = await _commandRunner.RunAsync(probe, ct).ConfigureAwait(false);
            var root = result.StandardOutput.Trim();
            if (query[0] == "nuget" && root.StartsWith("temp:", StringComparison.OrdinalIgnoreCase))
                root = root[5..].Trim();
            return result.ExitCode == 0 && !root.Contains('\n') && !root.Contains('\r') && Path.IsPathFullyQualified(root) &&
                PersistentKeepPolicy.FindOverlap(keptPaths, root) is null;
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            return false;
        }
    }

    private async Task ExecuteCompactOsAsync(
        string transactionId,
        SignedCleanupOrder order,
        bool dryRunOnly,
        List<CleanupItemOutcome> outcomes,
        CancellationToken ct)
    {
        var normalizedPaths = ReviewSignatureCodec.NormalizeAndSortPaths(order.SelectedSubsetPaths);
        if (!NativeCommandValidator.TryValidateCompactOs(order, normalizedPaths, _pathFence, out var spec, out var targetDir, out var rejectionReason) ||
            spec is null)
        {
            RecordOutcomeAndAudit(
                outcomes,
                transactionId,
                order.ScanId,
                order.ReviewSignature,
                new CleanupItemOutcome(
                    CanonicalPath: normalizedPaths.FirstOrDefault() ?? order.CanonicalCommand ?? order.CardId,
                    Action: ExecutorAction.CompactOs,
                    Disposition: CleanupDisposition.SkippedProtected,
                    EstimatedBytes: 0,
                    DetailMessage: rejectionReason),
                measuredDeltaBytes: 0);
            return;
        }

        // Gate 4: Handle lock preflight before compression
        var lockCheck = _lockDetector.CheckLocks(targetDir, ct);
        if (lockCheck.IsLocked)
        {
            RecordOutcomeAndAudit(
                outcomes,
                transactionId,
                order.ScanId,
                order.ReviewSignature,
                new CleanupItemOutcome(
                    CanonicalPath: targetDir,
                    Action: ExecutorAction.CompactOs,
                    Disposition: CleanupDisposition.SkippedLocked,
                    EstimatedBytes: 0,
                    DetailMessage: "Gate 4 skipped CompactOs: target has active process handles.",
                    LockingProcesses: lockCheck.LockingProcesses),
                measuredDeltaBytes: 0);
            return;
        }

        if (dryRunOnly)
        {
            RecordOutcomeAndAudit(
                outcomes,
                transactionId,
                order.ScanId,
                order.ReviewSignature,
                new CleanupItemOutcome(
                    CanonicalPath: targetDir,
                    Action: ExecutorAction.CompactOs,
                    Disposition: CleanupDisposition.DryRunVerified,
                    EstimatedBytes: order.EstimatedBytes,
                    DetailMessage: $"Dry-run verified: {spec.DisplaySummary}"),
                measuredDeltaBytes: 0);
            return;
        }

        var driveRoot = Path.GetPathRoot(targetDir);
        var beforeFree = driveRoot is not null ? MeasureSingleDriveFreeBytes(driveRoot) : 0L;

        try
        {
            if (!TryRecordMutationIntent(outcomes, transactionId, order, targetDir, order.EstimatedBytes)) return;
            var result = await _commandRunner.RunAsync(spec, ct).ConfigureAwait(false);
            var afterFree = driveRoot is not null ? MeasureSingleDriveFreeBytes(driveRoot) : 0L;
            var ok = result.ExitCode == 0;
            var delta = ok ? Math.Max(0L, afterFree - beforeFree) : 0L;

            RecordOutcomeAndAudit(
                outcomes,
                transactionId,
                order.ScanId,
                order.ReviewSignature,
                new CleanupItemOutcome(
                    CanonicalPath: targetDir,
                    Action: ExecutorAction.CompactOs,
                    Disposition: ok ? CleanupDisposition.Executed : CleanupDisposition.FailedIoError,
                    EstimatedBytes: order.EstimatedBytes,
                    DetailMessage: ok
                        ? $"Completed {spec.DisplaySummary}."
                        : $"compact.exe exited with code {result.ExitCode}: {TruncateSummary(result.StandardError)}"),
                measuredDeltaBytes: delta);
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            RecordOutcomeAndAudit(
                outcomes,
                transactionId,
                order.ScanId,
                order.ReviewSignature,
                new CleanupItemOutcome(
                    CanonicalPath: targetDir,
                    Action: ExecutorAction.CompactOs,
                    Disposition: CleanupDisposition.FailedIoError,
                    EstimatedBytes: 0,
                    DetailMessage: $"CompactOs failed: {ex.Message}"),
                measuredDeltaBytes: 0);
        }
    }

    private async Task<long> ExecuteNativeUninstallAsync(
        string transactionId,
        SignedCleanupOrder order,
        bool dryRunOnly,
        List<CleanupItemOutcome> outcomes,
        IReadOnlySet<string> keptPaths,
        CancellationToken ct)
    {
        var selectedPaths = ReviewSignatureCodec.NormalizeAndSortPaths(order.SelectedSubsetPaths);

        // Enforce Gate 3 & Gate 4 on any explicitly selected paths before invoking uninstaller
        foreach (var path in selectedPaths)
        {
            var fence = _pathFence.Evaluate(path, ExecutorAction.NativeUninstall);
            if (!fence.IsAllowed)
            {
                RecordOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order.ScanId,
                    order.ReviewSignature,
                    new CleanupItemOutcome(
                        CanonicalPath: fence.CanonicalPath,
                        Action: ExecutorAction.NativeUninstall,
                        Disposition: CleanupDisposition.SkippedProtected,
                        EstimatedBytes: 0,
                        DetailMessage: "Gate 3 blocked NativeUninstall target: " + fence.Reason),
                    measuredDeltaBytes: 0);
                return 0;
            }

            var lockCheck = _lockDetector.CheckLocks(fence.CanonicalPath, ct);
            if (lockCheck.IsLocked)
            {
                RecordOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order.ScanId,
                    order.ReviewSignature,
                    new CleanupItemOutcome(
                        CanonicalPath: fence.CanonicalPath,
                        Action: ExecutorAction.NativeUninstall,
                        Disposition: CleanupDisposition.SkippedLocked,
                        EstimatedBytes: 0,
                        DetailMessage: "Gate 4 skipped NativeUninstall: target files are locked by running process(es).",
                        LockingProcesses: lockCheck.LockingProcesses),
                    measuredDeltaBytes: 0);
                return 0;
            }
        }

        NativeUninstallResult uninstallResult;
        try
        {
            if (!dryRunOnly && !TryRecordMutationIntent(outcomes, transactionId, order,
                    selectedPaths.FirstOrDefault() ?? order.CardId, order.EstimatedBytes)) return 0;
            uninstallResult = await _uninstallHandler.UninstallAsync(order, dryRunOnly, keptPaths, ct).ConfigureAwait(false);
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            RecordOutcomeAndAudit(
                outcomes,
                transactionId,
                order.ScanId,
                order.ReviewSignature,
                new CleanupItemOutcome(
                    CanonicalPath: selectedPaths.FirstOrDefault() ?? order.CardId,
                    Action: ExecutorAction.NativeUninstall,
                    Disposition: CleanupDisposition.FailedIoError,
                    EstimatedBytes: 0,
                    DetailMessage: $"NativeUninstall handler error: {ex.Message}"),
                measuredDeltaBytes: 0);
            return 0;
        }

        RecordOutcomeAndAudit(
            outcomes,
            transactionId,
            order.ScanId,
            order.ReviewSignature,
            new CleanupItemOutcome(
                CanonicalPath: selectedPaths.FirstOrDefault() ?? order.CardId,
                Action: ExecutorAction.NativeUninstall,
                Disposition: !uninstallResult.Succeeded
                    ? CleanupDisposition.FailedIoError
                    : (dryRunOnly ? CleanupDisposition.DryRunVerified : CleanupDisposition.Executed),
                EstimatedBytes: order.EstimatedBytes,
                DetailMessage: uninstallResult.DetailMessage),
            measuredDeltaBytes: 0);

        if (!uninstallResult.Succeeded || dryRunOnly || uninstallResult.LeftoverDirectories.Count == 0)
        {
            return 0;
        }

        // Route ALL leftover directories exclusively to QuarantineVault (NEVER blind DirectDelete!)
        long quarantinedLeftovers = 0;
        foreach (var leftover in uninstallResult.LeftoverDirectories)
        {
            ct.ThrowIfCancellationRequested();
            var fence = _pathFence.Evaluate(leftover, ExecutorAction.QuarantineVault);
            var keep = fence.IsAllowed ? PersistentKeepPolicy.FindOverlap(keptPaths, fence.CanonicalPath) : null;
            if (!fence.IsAllowed || keep is not null)
            {
                RecordOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order.ScanId,
                    order.ReviewSignature,
                    new CleanupItemOutcome(
                        CanonicalPath: fence.CanonicalPath,
                        Action: ExecutorAction.QuarantineVault,
                        Disposition: CleanupDisposition.SkippedProtected,
                        EstimatedBytes: 0,
                        DetailMessage: keep is null ? "Gate 3 blocked uninstall leftover: " + fence.Reason : $"Leftover protected by user Keep: {keep}"),
                    measuredDeltaBytes: 0);
                continue;
            }

            if (!ExecutionNative.TryGetAttributes(fence.CanonicalPath, out _, out _))
            {
                continue;
            }

            var descFence = _pathFence.CheckProtectedDescendants(fence.CanonicalPath, ExecutorAction.QuarantineVault, ct);
            if (!descFence.IsAllowed)
            {
                RecordOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order.ScanId,
                    order.ReviewSignature,
                    new CleanupItemOutcome(
                        CanonicalPath: fence.CanonicalPath,
                        Action: ExecutorAction.QuarantineVault,
                        Disposition: CleanupDisposition.SkippedProtected,
                        EstimatedBytes: 0,
                        DetailMessage: "Gate 3 blocked uninstall leftover descendant: " + descFence.Reason),
                    measuredDeltaBytes: 0);
                continue;
            }

            var lockCheck = _lockDetector.CheckLocks(fence.CanonicalPath, ct);
            if (lockCheck.IsLocked)
            {
                RecordOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order.ScanId,
                    order.ReviewSignature,
                    new CleanupItemOutcome(
                        CanonicalPath: fence.CanonicalPath,
                        Action: ExecutorAction.QuarantineVault,
                        Disposition: CleanupDisposition.SkippedLocked,
                        EstimatedBytes: 0,
                        DetailMessage: "Gate 4 skipped locked uninstall leftover.",
                        LockingProcesses: lockCheck.LockingProcesses),
                    measuredDeltaBytes: 0);
                continue;
            }

            try
            {
                var entry = await _quarantineVault.MoveToQuarantineAsync(
                    fence.CanonicalPath,
                    transactionId,
                    ExecutorAction.NativeUninstall,
                    order.ReviewSignature,
                    ct).ConfigureAwait(false);

                quarantinedLeftovers += entry.AllocatedBytes;
                RecordOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order.ScanId,
                    order.ReviewSignature,
                    new CleanupItemOutcome(
                        CanonicalPath: fence.CanonicalPath,
                        Action: ExecutorAction.QuarantineVault,
                        Disposition: CleanupDisposition.Quarantined,
                        EstimatedBytes: entry.AllocatedBytes,
                        DetailMessage: $"Moved uninstall leftover to QuarantineVault ({entry.ItemHash})." +
                            (entry.PersistenceError is null ? string.Empty : " " + entry.PersistenceError))
                        { AuditError = entry.PersistenceError },
                    measuredDeltaBytes: 0);
            }
            catch (Exception ex) when (ex is not OperationCanceledException)
            {
                RecordOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order.ScanId,
                    order.ReviewSignature,
                    new CleanupItemOutcome(
                        CanonicalPath: fence.CanonicalPath,
                        Action: ExecutorAction.QuarantineVault,
                        Disposition: CleanupDisposition.FailedIoError,
                        EstimatedBytes: 0,
                        DetailMessage: $"Failed to quarantine uninstall leftover: {ex.Message}"),
                    measuredDeltaBytes: 0);
            }
        }

        return quarantinedLeftovers;
    }

    private async Task<long> ExecuteFilesystemActionAsync(
        string transactionId,
        SignedCleanupOrder order,
        bool batchUsesRecycleBin,
        bool dryRunOnly,
        List<CleanupItemOutcome> outcomes,
        CancellationToken ct,
        IProgress<string>? progress = null,
        int targetOffset = 0,
        int? totalTargets = null)
    {
        long movedToQuarantine = 0;
        int current = targetOffset;
        int total = totalTargets ?? order.SelectedSubsetPaths.Count;

        foreach (var rawPath in order.SelectedSubsetPaths)
        {
            ct.ThrowIfCancellationRequested();
            current++;

            // Gate 5 path check
            if (batchUsesRecycleBin && order.Action != ExecutorAction.RecycleBin && PathMentionsRecycleBin(rawPath))
            {
                RecordOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order.ScanId,
                    order.ReviewSignature,
                    new CleanupItemOutcome(
                        CanonicalPath: rawPath,
                        Action: order.Action,
                        Disposition: CleanupDisposition.SkippedProtected,
                        EstimatedBytes: 0,
                        DetailMessage: "Gate 5 blocked: $Recycle.Bin purge is mutually exclusive with RecycleBin in this batch."),
                    measuredDeltaBytes: 0);
                continue;
            }

            // Gate 3: Reparse ancestor, system root, mapped network drive & CFAPI cloud placeholder hard fence
            var fence = _pathFence.Evaluate(rawPath, order.Action);
            if (!fence.IsAllowed)
            {
                RecordOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order.ScanId,
                    order.ReviewSignature,
                    new CleanupItemOutcome(
                        CanonicalPath: fence.CanonicalPath,
                        Action: order.Action,
                        Disposition: CleanupDisposition.SkippedProtected,
                        EstimatedBytes: 0,
                        DetailMessage: "Gate 3 blocked: " + fence.Reason),
                    measuredDeltaBytes: 0);
                continue;
            }

            var canonical = fence.CanonicalPath;
            progress?.Report($"正在清理 ({current}/{total})：{Path.GetFileName(canonical)}…");

            if (!ExecutionNative.TryGetAttributes(canonical, out var targetAttrs, out var attrErr))
            {
                if (attrErr is ExecutionNative.ERROR_FILE_NOT_FOUND or ExecutionNative.ERROR_PATH_NOT_FOUND)
                {
                    RecordOutcomeAndAudit(
                        outcomes,
                        transactionId,
                        order.ScanId,
                        order.ReviewSignature,
                        new CleanupItemOutcome(
                            CanonicalPath: canonical,
                            Action: order.Action,
                            Disposition: dryRunOnly ? CleanupDisposition.DryRunVerified : CleanupDisposition.Executed,
                            EstimatedBytes: 0,
                            DetailMessage: "Target already absent on disk."),
                        measuredDeltaBytes: 0);
                    continue;
                }

                RecordOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order.ScanId,
                    order.ReviewSignature,
                    new CleanupItemOutcome(
                        CanonicalPath: canonical,
                        Action: order.Action,
                        Disposition: CleanupDisposition.FailedIoError,
                        EstimatedBytes: 0,
                        DetailMessage: $"Cannot inspect target attributes (Win32 error {attrErr})."),
                    measuredDeltaBytes: 0);
                continue;
            }

            // Gate 3b: Preflight protected descendants before mutating a whole directory
            if ((targetAttrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) != 0)
            {
                var descFence = _pathFence.CheckProtectedDescendants(canonical, order.Action, ct);
                if (!descFence.IsAllowed)
                {
                    RecordOutcomeAndAudit(
                        outcomes,
                        transactionId,
                        order.ScanId,
                        order.ReviewSignature,
                        new CleanupItemOutcome(
                            CanonicalPath: canonical,
                            Action: order.Action,
                            Disposition: CleanupDisposition.SkippedProtected,
                            EstimatedBytes: 0,
                            DetailMessage: "Gate 3 blocked descendant: " + descFence.Reason),
                        measuredDeltaBytes: 0);
                    continue;
                }
            }

            var measuredBytes = SafeFileOperations.SafeMeasureAllocatedBytes(canonical, ct);

            // Gate 4: Complete Win32 Restart Manager handle-lock preflight (NEVER kill user processes)
            var lockCheck = _lockDetector.CheckLocks(canonical, ct);
            if (lockCheck.IsLocked)
            {
                RecordOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order.ScanId,
                    order.ReviewSignature,
                    new CleanupItemOutcome(
                        CanonicalPath: canonical,
                        Action: order.Action,
                        Disposition: CleanupDisposition.SkippedLocked,
                        EstimatedBytes: measuredBytes,
                        DetailMessage: $"Gate 4 skipped locked target ({string.Join(", ", lockCheck.LockingProcesses)}).",
                        LockingProcesses: lockCheck.LockingProcesses),
                    measuredDeltaBytes: 0);
                continue;
            }

            if ((dryRunOnly || order.Action == ExecutorAction.RecycleBin) &&
                !ReviewTargetIdentity.VerifyTarget(order.ActionOptionsJson, canonical))
            {
                RecordOutcomeAndAudit(outcomes, transactionId, order.ScanId, order.ReviewSignature,
                    new CleanupItemOutcome(canonical, order.Action, CleanupDisposition.SkippedProtected, 0,
                        "Target identity changed or was not recorded. Review this path again."), measuredDeltaBytes: 0);
                continue;
            }

            if (dryRunOnly)
            {
                RecordOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order.ScanId,
                    order.ReviewSignature,
                    new CleanupItemOutcome(
                        CanonicalPath: canonical,
                        Action: order.Action,
                        Disposition: CleanupDisposition.DryRunVerified,
                        EstimatedBytes: measuredBytes,
                        DetailMessage: $"Dry-run verified for {order.Action} ({measuredBytes} bytes)."),
                    measuredDeltaBytes: 0);
                continue;
            }

            try
            {
                if (!TryRecordMutationIntent(outcomes, transactionId, order, canonical, measuredBytes)) continue;
                var driveRoot = Path.GetPathRoot(canonical);
                switch (order.Action)
                {
                    case ExecutorAction.DirectDelete:
                    {
                        var beforeFree = driveRoot is not null ? MeasureSingleDriveFreeBytes(driveRoot) : 0L;
                        SafeFileOperations.SafeDeleteNoReparse(canonical, ct, _pathFence, order.ActionOptionsJson);
                        var afterFree = driveRoot is not null ? MeasureSingleDriveFreeBytes(driveRoot) : 0L;
                        var itemDelta = Math.Max(0L, afterFree - beforeFree);

                        RecordOutcomeAndAudit(
                            outcomes,
                            transactionId,
                            order.ScanId,
                            order.ReviewSignature,
                            new CleanupItemOutcome(
                                CanonicalPath: canonical,
                                Action: ExecutorAction.DirectDelete,
                                Disposition: CleanupDisposition.Executed,
                                EstimatedBytes: measuredBytes,
                                DetailMessage: $"DirectDelete completed safely (handle-anchored & reparse-safe, {measuredBytes} bytes)."),
                            measuredDeltaBytes: itemDelta);
                        break;
                    }

                    case ExecutorAction.QuarantineVault:
                    {
                        var qEntry = await _quarantineVault.MoveApprovedToQuarantineAsync(
                            canonical,
                            transactionId,
                            order.Action,
                            order.ReviewSignature,
                            order.ActionOptionsJson,
                            ct).ConfigureAwait(false);
                        movedToQuarantine += qEntry.AllocatedBytes;
                        RecordOutcomeAndAudit(
                            outcomes,
                            transactionId,
                            order.ScanId,
                            order.ReviewSignature,
                            new CleanupItemOutcome(
                                CanonicalPath: canonical,
                                Action: ExecutorAction.QuarantineVault,
                                Disposition: CleanupDisposition.Quarantined,
                                EstimatedBytes: qEntry.AllocatedBytes,
                                DetailMessage: $"Moved atomically to QuarantineVault ({qEntry.ItemHash}, expires {qEntry.ExpiresAtUtc:O})." +
                                    (qEntry.PersistenceError is null ? string.Empty : " " + qEntry.PersistenceError))
                                { AuditError = qEntry.PersistenceError },
                            measuredDeltaBytes: 0);
                        break;
                    }

                    case ExecutorAction.RecycleBin:
                    {
                        _recycleBinService.SendToRecycleBin(canonical);
                        RecordOutcomeAndAudit(
                            outcomes,
                            transactionId,
                            order.ScanId,
                            order.ReviewSignature,
                            new CleanupItemOutcome(
                                CanonicalPath: canonical,
                                Action: ExecutorAction.RecycleBin,
                                Disposition: CleanupDisposition.Executed,
                                EstimatedBytes: measuredBytes,
                                DetailMessage: $"Moved to Windows Recycle Bin ({measuredBytes} bytes)."),
                            measuredDeltaBytes: 0);
                        break;
                    }
                }
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or SqliteException)
            {
                string detail = ex is UnauthorizedAccessException
                    ? ex.Message.Contains("changed", StringComparison.OrdinalIgnoreCase) || ex.Message.Contains("reviewed", StringComparison.OrdinalIgnoreCase)
                        ? $"{order.Action} blocked (target identity missing or changed since review): {ex.Message}"
                        : $"{order.Action} blocked (path fence or OS access denied): {ex.Message}"
                    : $"{order.Action} failed: {ex.Message}";
                RecordOutcomeAndAudit(
                    outcomes,
                    transactionId,
                    order.ScanId,
                    order.ReviewSignature,
                    new CleanupItemOutcome(
                        CanonicalPath: canonical,
                        Action: order.Action,
                        Disposition: ex is UnauthorizedAccessException ? CleanupDisposition.SkippedProtected : CleanupDisposition.FailedIoError,
                        EstimatedBytes: measuredBytes,
                        DetailMessage: detail),
                    measuredDeltaBytes: 0);
            }
        }

        return movedToQuarantine;
    }

    /// <summary>
    /// Preserve the observed disposition in memory even if durable audit storage has failed after mutation.
    /// </summary>
    private void RecordOutcomeAndAudit(
        List<CleanupItemOutcome> outcomes,
        string transactionId,
        string scanId,
        string reviewSignature,
        CleanupItemOutcome outcome,
        long measuredDeltaBytes)
    {
        outcomes.Add(outcome);

        try
        {
            WriteAudit(transactionId, scanId, reviewSignature, outcome, measuredDeltaBytes, outcome.Disposition.ToString());
        }
        catch (SqliteException ex)
        {
            var error = $"Audit persistence failed (SQLite {ex.SqliteErrorCode}/{ex.SqliteExtendedErrorCode}): {ex.Message}";
            outcomes[^1] = outcome with { AuditError = string.Join("; ", new[] { outcome.AuditError, error }.Where(static x => x is not null)),
                DetailMessage = outcome.DetailMessage + " " + error };
        }
    }

    private bool TryRecordMutationIntent(List<CleanupItemOutcome> outcomes, string transactionId,
        SignedCleanupOrder order, string path, long bytes)
    {
        var intent = new CleanupItemOutcome(path, order.Action, CleanupDisposition.FailedIoError, bytes, "Mutation not started.");
        try
        {
            WriteAudit(transactionId, order.ScanId, order.ReviewSignature, intent, 0, "MutationIntent");
            return true;
        }
        catch (SqliteException ex)
        {
            outcomes.Add(intent with { AuditError = ex.Message, DetailMessage = "Mutation refused: cannot persist audit intent. " + ex.Message });
            return false;
        }
    }

    private void WriteAudit(string transactionId, string scanId, string reviewSignature,
        CleanupItemOutcome outcome, long measuredDeltaBytes, string disposition)
    {
        var executedIso = DateTimeOffset.UtcNow.UtcDateTime.ToString("O", CultureInfo.InvariantCulture);
        using var conn = _catalogStore.OpenConnection();
        using var cmd = conn.CreateCommand();
        cmd.CommandText = """
            PRAGMA synchronous = FULL;
            INSERT INTO audit_log (
                txn_id, scan_id, action_kind, canonical_path,
                estimated_bytes, measured_delta_bytes, disposition,
                review_signature, executed_at_utc
            ) VALUES (
                $txnId, $scanId, $actionKind, $canonicalPath,
                $estimatedBytes, $measuredDelta, $disposition,
                $reviewSignature, $executedAtUtc
            );
            """;
        cmd.Parameters.AddWithValue("$txnId", transactionId);
        cmd.Parameters.AddWithValue("$scanId", string.IsNullOrWhiteSpace(scanId) ? "none" : scanId.Trim());
        cmd.Parameters.AddWithValue("$actionKind", outcome.Action.ToString());
        cmd.Parameters.AddWithValue("$canonicalPath", outcome.CanonicalPath);
        cmd.Parameters.AddWithValue("$estimatedBytes", outcome.EstimatedBytes);
        cmd.Parameters.AddWithValue("$measuredDelta", measuredDeltaBytes);
        cmd.Parameters.AddWithValue("$disposition", disposition);
        cmd.Parameters.AddWithValue("$reviewSignature", reviewSignature ?? string.Empty);
        cmd.Parameters.AddWithValue("$executedAtUtc", executedIso);
        cmd.ExecuteNonQuery();
    }

    private void RecordOrderWideOutcomeAndAudit(
        List<CleanupItemOutcome> outcomes,
        string transactionId,
        SignedCleanupOrder order,
        CleanupDisposition disposition,
        string reason)
    {
        var targets = order.SelectedSubsetPaths.Count > 0
            ? order.SelectedSubsetPaths
            : new[] { order.CanonicalCommand ?? order.CardId };

        foreach (var target in targets)
        {
            RecordOutcomeAndAudit(
                outcomes,
                transactionId,
                order.ScanId,
                order.ReviewSignature,
                new CleanupItemOutcome(
                    CanonicalPath: target,
                    Action: order.Action,
                    Disposition: disposition,
                    EstimatedBytes: 0,
                    DetailMessage: reason),
                measuredDeltaBytes: 0);
        }
    }

    private bool VerifySignatureSafe(SignedCleanupOrder order)
    {
        try
        {
            if (_requireRegisteredApproval && (!_approvedOrders.TryGetValue(order.OrderId, out var approved) ||
                !string.Equals(approved, order.ReviewSignature, StringComparison.Ordinal))) return false;
            return ReviewSignatureCodec.Verify(
                order.ReviewSignature,
                order.ScanId,
                order.Action,
                order.ApprovedCanonicalPaths,
                order.CanonicalCommand,
                order.ActionOptionsJson);
        }
        catch (Exception)
        {
            return false;
        }
    }

    private static bool VerifySubsetSafe(SignedCleanupOrder order)
    {
        try
        {
            foreach (var raw in order.SelectedSubsetPaths)
            {
                if (string.IsNullOrWhiteSpace(raw))
                {
                    return false;
                }

                var segs = raw.Replace('/', '\\').Split('\\', StringSplitOptions.RemoveEmptyEntries);
                if (segs.Any(static s => s == ".."))
                {
                    return false;
                }
            }

            return ReviewSignatureCodec.IsStrictOrEqualPathSubset(
                order.SelectedSubsetPaths,
                order.ApprovedCanonicalPaths);
        }
        catch (Exception)
        {
            return false;
        }
    }

    private static bool ArePathSetsEquivalent(
        IReadOnlyList<string> selectedPaths,
        IReadOnlyList<string> approvedPaths)
    {
        try
        {
            var left = ReviewSignatureCodec.NormalizeAndSortPaths(selectedPaths);
            var right = ReviewSignatureCodec.NormalizeAndSortPaths(approvedPaths);
            if (left.Count != right.Count)
            {
                return false;
            }

            for (var i = 0; i < left.Count; i++)
            {
                if (!string.Equals(left[i], right[i], StringComparison.OrdinalIgnoreCase))
                {
                    return false;
                }
            }

            return true;
        }
        catch
        {
            return false;
        }
    }

    private static bool IsValidActionOptionsObject(string? actionOptionsJson, out string error)
    {
        error = string.Empty;
        if (string.IsNullOrWhiteSpace(actionOptionsJson))
        {
            return true;
        }

        try
        {
            using var doc = JsonDocument.Parse(actionOptionsJson);
            if (doc.RootElement.ValueKind != JsonValueKind.Object)
            {
                error = $"ActionOptionsJson must be a JSON object (got {doc.RootElement.ValueKind}).";
                return false;
            }

            return true;
        }
        catch (JsonException ex)
        {
            error = "Invalid ActionOptionsJson: " + ex.Message;
            return false;
        }
    }

    private static bool OrderTargetsRecycleBinPurge(SignedCleanupOrder order)
    {
        // Evaluate ONLY the paths and command/options that will actually execute (not unselected ApprovedCanonicalPaths)
        if (order.SelectedSubsetPaths.Any(PathMentionsRecycleBin))
        {
            return true;
        }

        if (!string.IsNullOrWhiteSpace(order.CanonicalCommand) &&
            (order.CanonicalCommand.Contains("$Recycle.Bin", StringComparison.OrdinalIgnoreCase) ||
             order.CanonicalCommand.Contains("RecycleBin", StringComparison.OrdinalIgnoreCase) ||
             order.CanonicalCommand.Contains("Clear-RecycleBin", StringComparison.OrdinalIgnoreCase)))
        {
            return true;
        }

        if (!string.IsNullOrWhiteSpace(order.ActionOptionsJson) &&
            order.ActionOptionsJson.Contains("emptyRecycleBin", StringComparison.OrdinalIgnoreCase))
        {
            return true;
        }

        return false;
    }

    private static bool PathMentionsRecycleBin(string? path)
        => !string.IsNullOrWhiteSpace(path) &&
           path.Contains("$Recycle.Bin", StringComparison.OrdinalIgnoreCase);

    private static string? ExtractNoteFromOptions(string? actionOptionsJson)
    {
        if (string.IsNullOrWhiteSpace(actionOptionsJson))
        {
            return null;
        }

        try
        {
            using var doc = JsonDocument.Parse(actionOptionsJson);
            if (doc.RootElement.ValueKind == JsonValueKind.Object &&
                doc.RootElement.TryGetProperty("note", out var prop) &&
                prop.ValueKind == JsonValueKind.String)
            {
                return prop.GetString();
            }
        }
        catch (JsonException)
        {
        }

        return null;
    }

    private static IReadOnlyList<string> ResolveTargetDrives(IReadOnlyList<SignedCleanupOrder> orders)
    {
        var drives = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var order in orders)
        {
            foreach (var path in order.SelectedSubsetPaths)
            {
                TryAddDriveRoot(drives, path);
            }

            if (order.Action == ExecutorAction.NativeCommand && order.SelectedSubsetPaths.Count == 0)
            {
                foreach (var cmdDrive in ResolveCommandAffectedDrives(order.CanonicalCommand))
                {
                    drives.Add(cmdDrive);
                }
            }
        }

        return drives.ToArray();
    }

    private static IReadOnlyList<string> ResolveCommandAffectedDrives(string? canonicalCommand)
    {
        var drives = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        if (string.IsNullOrWhiteSpace(canonicalCommand))
        {
            return Array.Empty<string>();
        }

        var trimmed = canonicalCommand.Trim();
        if (trimmed.StartsWith("go ", StringComparison.OrdinalIgnoreCase))
        {
            TryAddDriveRoot(drives, Environment.GetEnvironmentVariable("GOCACHE"));
            TryAddDriveRoot(drives, Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData));
        }
        else if (trimmed.StartsWith("uv ", StringComparison.OrdinalIgnoreCase))
        {
            TryAddDriveRoot(drives, Environment.GetEnvironmentVariable("UV_CACHE_DIR"));
            TryAddDriveRoot(drives, Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData));
        }
        else if (trimmed.StartsWith("pnpm ", StringComparison.OrdinalIgnoreCase))
        {
            TryAddDriveRoot(drives, Environment.GetEnvironmentVariable("PNPM_HOME"));
            TryAddDriveRoot(drives, Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData));
        }
        else if (trimmed.StartsWith("npm ", StringComparison.OrdinalIgnoreCase))
        {
            TryAddDriveRoot(drives, Environment.GetEnvironmentVariable("NPM_CONFIG_CACHE"));
            TryAddDriveRoot(drives, Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData));
        }
        else if (trimmed.StartsWith("dotnet ", StringComparison.OrdinalIgnoreCase))
        {
            TryAddDriveRoot(drives, Environment.GetEnvironmentVariable("NUGET_PACKAGES"));
            TryAddDriveRoot(drives, Path.GetTempPath());
        }

        return drives.ToArray();
    }

    private static void TryAddDriveRoot(HashSet<string> drives, string? path)
    {
        if (string.IsNullOrWhiteSpace(path))
        {
            return;
        }

        try
        {
            var root = Path.GetPathRoot(path);
            if (!string.IsNullOrWhiteSpace(root) && root.Length >= 2 && root[1] == ':')
            {
                drives.Add(char.ToUpperInvariant(root[0]) + ":\\");
            }
        }
        catch
        {
            // Ignore malformed path
        }
    }

    private static long MeasureTotalFreeBytes(IReadOnlyList<string> driveRoots)
    {
        long total = 0;
        foreach (var root in driveRoots)
        {
            total += MeasureSingleDriveFreeBytes(root);
        }

        return total;
    }

    private static long MeasureSingleDriveFreeBytes(string driveRoot)
    {
        try
        {
            var info = new DriveInfo(driveRoot);
            return info.IsReady ? info.AvailableFreeSpace : 0L;
        }
        catch
        {
            return 0L;
        }
    }

    private static string TruncateSummary(string? text)
    {
        if (string.IsNullOrWhiteSpace(text))
        {
            return string.Empty;
        }

        var trimmed = text.Trim();
        return trimmed.Length <= 240 ? trimmed : trimmed[..240] + "...";
    }
}
