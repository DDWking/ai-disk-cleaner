using System.ComponentModel;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Storage;
using Microsoft.Data.Sqlite;

namespace AiDiskCleaner.Core.Execution;

/// <summary>
/// DP7 same-volume 7-day zero-copy Quarantine Vault backed by atomic Win32 MoveFileExW
/// (MOVEFILE_WRITE_THROUGH only — never MOVEFILE_COPY_ALLOWED), pre-move intent journaling
/// (crash-recoverable Staging -> Quarantined transitions), atomic state claims for restore/purge,
/// physical non-reparse vault verification, cross-instance manifest serialization,
/// self-contained per-transaction manifest.json files, and SQLite quarantine_ledger rows.
/// </summary>
public sealed partial class QuarantineVaultService : IQuarantineVaultService
{
    public const string DefaultVaultFolderName = ".AiDiskCleaner.Quarantine";
    public static readonly TimeSpan DefaultRetentionPeriod = TimeSpan.FromDays(7);

    private static readonly JsonSerializerOptions ManifestJsonOptions = new()
    {
        WriteIndented = true,
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
    };

    private readonly SqliteCatalogStore _catalogStore;
    private readonly string? _vaultRootOverride;
    private readonly TimeSpan _retentionPeriod;
    private readonly IExecutionPathFence _pathFence;

    public string Name => nameof(QuarantineVaultService);

    public QuarantineVaultService(
        SqliteCatalogStore catalogStore,
        string? vaultRootOverride = null,
        TimeSpan? retentionPeriod = null,
        IExecutionPathFence? pathFence = null)
    {
        _catalogStore = catalogStore ?? throw new ArgumentNullException(nameof(catalogStore));
        _vaultRootOverride = string.IsNullOrWhiteSpace(vaultRootOverride)
            ? null
            : ReviewSignatureCodec.NormalizeCanonicalPath(vaultRootOverride);
        _retentionPeriod = retentionPeriod ?? DefaultRetentionPeriod;
        if (_retentionPeriod <= TimeSpan.Zero)
        {
            throw new ArgumentOutOfRangeException(nameof(retentionPeriod), "Retention period must be positive.");
        }

        _pathFence = pathFence ?? new ExecutionPathFence();
        _catalogStore.InitializeSchema();
        ReconcileUnfinishedStagingIntents();
    }

    public Task<QuarantineEntryRecord> MoveToQuarantineAsync(
        string originalPath,
        string transactionId,
        ExecutorAction originAction,
        string reviewSignature,
        CancellationToken ct)
        => MoveToQuarantineInternalAsync(originalPath, transactionId, originAction, reviewSignature, auditReason: null, ct);

    internal Task<QuarantineEntryRecord> MoveToQuarantineWithReasonAsync(
        string originalPath,
        string transactionId,
        ExecutorAction originAction,
        string reviewSignature,
        string? auditReason,
        CancellationToken ct)
        => MoveToQuarantineInternalAsync(originalPath, transactionId, originAction, reviewSignature, auditReason, ct);

    private Task<QuarantineEntryRecord> MoveToQuarantineInternalAsync(
        string originalPath,
        string transactionId,
        ExecutorAction originAction,
        string reviewSignature,
        string? auditReason,
        CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        ValidateSafeIdentifier(transactionId, nameof(transactionId));

        if (string.IsNullOrWhiteSpace(reviewSignature))
        {
            throw new ArgumentException("ReviewSignature is required for quarantine entries.", nameof(reviewSignature));
        }

        var fence = _pathFence.Evaluate(originalPath, ExecutorAction.QuarantineVault);
        if (!fence.IsAllowed)
        {
            throw new UnauthorizedAccessException($"Quarantine blocked by path fence: {fence.Reason}");
        }

        var canonicalOriginal = fence.CanonicalPath;
        if (!ExecutionNative.TryGetAttributes(canonicalOriginal, out var origAttrs, out var attrErr))
        {
            throw new FileNotFoundException(
                $"Quarantine target does not exist or cannot be accessed (Win32 error {attrErr}).",
                canonicalOriginal);
        }

        // Preflight protected descendants before moving a whole directory into quarantine
        if ((origAttrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) != 0)
        {
            var descFence = _pathFence.CheckProtectedDescendants(canonicalOriginal, ExecutorAction.QuarantineVault, ct);
            if (!descFence.IsAllowed)
            {
                throw new UnauthorizedAccessException($"Quarantine blocked by descendant fence: {descFence.Reason}");
            }
        }

        var driveRoot = Path.GetPathRoot(canonicalOriginal)
            ?? throw new IOException($"Cannot determine drive root for '{canonicalOriginal}'.");

        var vaultRoot = ResolveVaultRootForDrive(driveRoot);
        Directory.CreateDirectory(vaultRoot);

        // Verify the physical vault root chain contains NO reparse points and matches the source volume
        if (!VerifyPhysicalDirectoryChain(vaultRoot, out var verifiedVaultFinalRoot, out var vaultVerifyErr))
        {
            throw new IOException($"Quarantine vault directory failed physical verification: {vaultVerifyErr}");
        }

        var hasOrigVol = ExecutionNative.TryGetVolumeIdentity(canonicalOriginal, out var origVolRoot, out var origVolSerial);
        var hasVaultVol = ExecutionNative.TryGetVolumeIdentity(verifiedVaultFinalRoot, out var vaultVolRoot, out var vaultVolSerial);
        if (!hasOrigVol || !hasVaultVol ||
            !string.Equals(origVolRoot, vaultVolRoot, StringComparison.OrdinalIgnoreCase) ||
            !string.Equals(origVolSerial, vaultVolSerial, StringComparison.OrdinalIgnoreCase))
        {
            throw new IOException(
                $"Same-volume quarantine required: target '{canonicalOriginal}' ({origVolRoot} / {origVolSerial}) " +
                $"is on a different volume than vault '{vaultRoot}' ({vaultVolRoot} / {vaultVolSerial}).");
        }

        var allocation = SafeFileOperations.SafeMeasureAllocation(canonicalOriginal, ct);
        var allocatedBytes = allocation.DedupedAllocatedBytes;
        var itemHash = ComputeItemHash(canonicalOriginal);

        var txnDir = Path.Combine(verifiedVaultFinalRoot, transactionId);
        var itemContainerDir = Path.Combine(txnDir, itemHash);
        EnsureChildStrictlyInside(verifiedVaultFinalRoot, itemContainerDir);
        Directory.CreateDirectory(itemContainerDir);

        // Verify newly created txnDir & itemContainerDir physically (no reparse swap)
        if (!VerifyPhysicalDirectoryChain(itemContainerDir, out var verifiedItemContainer, out var containerVerifyErr) ||
            !IsStrictlyInsideFinalPath(verifiedVaultFinalRoot, verifiedItemContainer))
        {
            throw new IOException($"Quarantine container failed physical verification: {containerVerifyErr}");
        }

        var safeLeafName = SanitizeLeafName(Path.GetFileName(canonicalOriginal));
        var quarantinePayloadPath = Path.Combine(verifiedItemContainer, safeLeafName);

        var nowUtc = DateTimeOffset.UtcNow;
        var expiresAtUtc = nowUtc.Add(_retentionPeriod);
        var stagingRecord = new QuarantineEntryRecord(
            TransactionId: transactionId,
            ItemHash: itemHash,
            VolumeSerial: origVolSerial,
            OriginalPath: canonicalOriginal,
            QuarantinePath: quarantinePayloadPath,
            AllocatedBytes: allocatedBytes,
            OriginAction: originAction,
            ReviewSignature: reviewSignature.Trim(),
            QuarantinedAtUtc: nowUtc,
            ExpiresAtUtc: expiresAtUtc,
            State: "Staging");

        // Durable write-ahead intent: journal originalPath + destination BEFORE issuing MoveFileExW
        // so even a process crash right after the rename leaves full recovery metadata!
        using var operation = TransactionLock.Acquire(transactionId, ct);
        InsertLedgerRecord(stagingRecord);
        SyncTransactionManifest(txnDir, transactionId, auditReasonByItemHash: auditReason is not null
            ? new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase) { [itemHash] = auditReason }
            : null);

        var srcExt = ExecutionNative.ToExtendedPath(canonicalOriginal);
        var dstExt = ExecutionNative.ToExtendedPath(quarantinePayloadPath);

        // CRITICAL: MOVEFILE_WRITE_THROUGH (0x8) ONLY — NEVER MOVEFILE_COPY_ALLOWED!
        // Guarantees O(1) atomic NTFS metadata rename on the same volume and fails fast across volumes.
        if (!ExecutionNative.MoveFileExW(srcExt, dstExt, ExecutionNative.MOVEFILE_WRITE_THROUGH))
        {
            var moveErr = Marshal.GetLastWin32Error();
            DeleteStagingLedgerRecord(transactionId, itemHash);
            TryDeleteEmptyDirectory(verifiedItemContainer);
            SyncTransactionManifest(txnDir, transactionId, discardedItemHash: itemHash);
            throw new IOException(
                $"Atomic MoveFileExW failed moving '{canonicalOriginal}' into quarantine (Win32 error {moveErr}).",
                new Win32Exception(moveErr));
        }

        var committedRecord = stagingRecord with { State = "Quarantined" };
        // The intent already records both paths; recovery can finish a failed ledger write after the rename.
        UpdateLedgerState(transactionId, itemHash, origVolSerial, "Quarantined");
        SyncTransactionManifest(txnDir, transactionId, auditReasonByItemHash: auditReason is not null
            ? new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase) { [itemHash] = auditReason }
            : null);

        return Task.FromResult(committedRecord);
    }

    public Task<bool> RestoreFromQuarantineAsync(
        string transactionId,
        string itemHash,
        CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        ValidateSafeIdentifier(transactionId, nameof(transactionId));
        ValidateSafeIdentifier(itemHash, nameof(itemHash));

        ReconcileUnfinishedStagingIntents();

        using var operation = TransactionLock.Acquire(transactionId, ct);
        var entry = LoadLedgerEntry(transactionId, itemHash);
        if (entry is null || !string.Equals(entry.State, "Quarantined", StringComparison.Ordinal))
        {
            return Task.FromResult(false);
        }

        // Atomically claim the row (Quarantined -> Restoring) before touching disk to prevent concurrent restore/purge races
        if (!TryClaimLedgerState(transactionId, itemHash, expectedStates: new[] { "Quarantined" }, targetState: "Restoring"))
        {
            return Task.FromResult(false);
        }

        var restoredOk = false;
        try
        {
            if (!VerifyPhysicalPayloadInsideVault(entry, out var verifiedPayloadPath, out var verifiedTxnDir))
            {
                return Task.FromResult(false);
            }

            if (!ExecutionNative.TryGetAttributes(verifiedPayloadPath, out _, out _))
            {
                return Task.FromResult(false);
            }

            // Verify no ancestor of OriginalPath was turned into a junction/symlink since quarantine
            var ancestorCheck = _pathFence.CheckAncestorsOnly(entry.OriginalPath);
            if (!ancestorCheck.IsAllowed)
            {
                return Task.FromResult(false);
            }

            // Refuse destructive overwrite if OriginalPath already re-appeared on disk
            if (ExecutionNative.TryGetAttributes(entry.OriginalPath, out _, out _))
            {
                return Task.FromResult(false);
            }

            var parentDir = Path.GetDirectoryName(entry.OriginalPath);
            if (!string.IsNullOrWhiteSpace(parentDir) && !Directory.Exists(parentDir))
            {
                Directory.CreateDirectory(parentDir);
            }

            var srcExt = ExecutionNative.ToExtendedPath(verifiedPayloadPath);
            var dstExt = ExecutionNative.ToExtendedPath(entry.OriginalPath);

            // Atomic zero-copy move back; no MOVEFILE_REPLACE_EXISTING, no MOVEFILE_COPY_ALLOWED.
            if (!ExecutionNative.MoveFileExW(srcExt, dstExt, ExecutionNative.MOVEFILE_WRITE_THROUGH))
            {
                return Task.FromResult(false);
            }

            restoredOk = true;
            var itemContainerDir = Path.GetDirectoryName(verifiedPayloadPath);
            if (!string.IsNullOrWhiteSpace(itemContainerDir))
            {
                TryDeleteEmptyDirectory(itemContainerDir);
            }

            UpdateLedgerState(entry.TransactionId, entry.ItemHash, entry.VolumeSerial, "Restored");
            SyncTransactionManifest(verifiedTxnDir, entry.TransactionId);
            return Task.FromResult(true);
        }
        finally
        {
            if (!restoredOk)
            {
                // Release claim cleanly if move did not happen
                TryClaimLedgerState(transactionId, itemHash, expectedStates: new[] { "Restoring" }, targetState: "Quarantined");
            }
        }
    }

    public Task<long> PurgeExpiredOrSelectedAsync(
        IReadOnlyList<(string TransactionId, string ItemHash)>? targets,
        bool purgeAllExpired,
        CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        ReconcileUnfinishedStagingIntents();

        var targetSet = new HashSet<(string Txn, string Hash)>();
        if (targets is not null)
        {
            foreach (var (txn, hash) in targets)
            {
                ValidateSafeIdentifier(txn, nameof(targets));
                ValidateSafeIdentifier(hash, nameof(targets));
                targetSet.Add((txn, hash));
            }
        }

        var nowUtc = DateTimeOffset.UtcNow;
        // Include interrupted 'Purging' entries so a previously interrupted purge can cleanly resume!
        var candidates = LoadEntriesByStates("Quarantined", "Purging");
        long reclaimedBytes = 0;

        foreach (var candidate in candidates)
        {
            ct.ThrowIfCancellationRequested();

            var isSelected = targetSet.Contains((candidate.TransactionId, candidate.ItemHash));
            var isExpired = purgeAllExpired && candidate.ExpiresAtUtc <= nowUtc;
            if (!isSelected && !isExpired)
            {
                continue;
            }

            using var operation = TransactionLock.Acquire(candidate.TransactionId, ct);
            var entry = LoadLedgerEntry(candidate.TransactionId, candidate.ItemHash);
            if (entry?.State is not ("Quarantined" or "Purging"))
            {
                continue;
            }

            // Physical vault & volume verification: if drive is offline, mismatched serial, or reparse-tampered,
            // keep the entry active (do NOT mark Purged or claim reclaimed bytes!).
            if (!VerifyPhysicalPayloadInsideVault(entry, out var verifiedPayloadPath, out var verifiedTxnDir))
            {
                continue;
            }

            // Atomically claim entry (Quarantined/Purging -> Purging) BEFORE deleting any contents
            // so a partial tree can NEVER be restored mid-purge or raced by RestoreFromQuarantineAsync!
            if (!TryClaimLedgerState(
                    entry.TransactionId,
                    entry.ItemHash,
                    expectedStates: new[] { "Quarantined", "Purging" },
                    targetState: "Purging"))
            {
                continue;
            }

            SyncTransactionManifest(verifiedTxnDir, entry.TransactionId);

            long exclusiveReclaim = 0;
            if (ExecutionNative.TryGetAttributes(verifiedPayloadPath, out var payloadAttrs, out var attrErr))
            {
                bool isRegularFile = (payloadAttrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) == 0;
                try
                {
                    // Measure exclusive freeable bytes (respecting hard links surviving outside the vault)
                    var measurement = SafeFileOperations.SafeMeasureAllocation(verifiedPayloadPath, ct);
                    exclusiveReclaim = measurement.ExclusiveFreeableBytes;

                    // Safe handle-anchored non-reparse-traversing deletion
                    SafeFileOperations.SafeDeleteNoReparse(verifiedPayloadPath, ct);
                }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
                {
                    // Single locked/unreadable item must not abort purging the remaining selected/expired entries.
                    // If a single regular file failed to delete atomically, revert Purging -> Quarantined so it
                    // stays visible for retry or lossless restore; partial directory deletes stay Purging.
                    if (isRegularFile && ExecutionNative.TryGetAttributes(verifiedPayloadPath, out _, out _))
                    {
                        TryClaimLedgerState(
                            entry.TransactionId,
                            entry.ItemHash,
                            expectedStates: new[] { "Purging" },
                            targetState: "Quarantined");
                        SyncTransactionManifest(verifiedTxnDir, entry.TransactionId);
                    }

                    continue;
                }
            }
            else if (attrErr is not (ExecutionNative.ERROR_FILE_NOT_FOUND or ExecutionNative.ERROR_PATH_NOT_FOUND))
            {
                // Volume became inaccessible or permission denied: keep state 'Purging' / do NOT mark Purged!
                continue;
            }

            UpdateLedgerState(entry.TransactionId, entry.ItemHash, entry.VolumeSerial, "Purged");
            var itemContainerDir = Path.GetDirectoryName(verifiedPayloadPath);
            if (!string.IsNullOrWhiteSpace(itemContainerDir))
            {
                TryDeleteEmptyDirectory(itemContainerDir);
            }

            SyncTransactionManifest(verifiedTxnDir, entry.TransactionId);
            reclaimedBytes += exclusiveReclaim;
        }

        return Task.FromResult(reclaimedBytes);
    }

    public Task<IReadOnlyList<QuarantineEntryRecord>> ListActiveEntriesAsync(
        string? driveLetter,
        CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        ReconcileUnfinishedStagingIntents();

        // Surface both intact 'Quarantined' entries and interrupted/locked 'Purging' entries so UI can retry purge
        // (RestoreFromQuarantineAsync still strictly refuses any entry not in 'Quarantined' state!).
        var active = LoadEntriesByStates("Quarantined", "Purging");
        if (string.IsNullOrWhiteSpace(driveLetter))
        {
            return Task.FromResult<IReadOnlyList<QuarantineEntryRecord>>(active);
        }

        var prefix = NormalizeDrivePrefix(driveLetter);
        var filtered = active
            .Where(e => e.OriginalPath.StartsWith(prefix, StringComparison.OrdinalIgnoreCase))
            .ToArray();
        return Task.FromResult<IReadOnlyList<QuarantineEntryRecord>>(filtered);
    }

    public Task<long> GetPendingQuarantineBytesAsync(
        string driveLetter,
        CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        if (string.IsNullOrWhiteSpace(driveLetter))
        {
            throw new ArgumentException("Drive letter is required.", nameof(driveLetter));
        }

        ReconcileUnfinishedStagingIntents();

        var prefix = NormalizeDrivePrefix(driveLetter);
        // Surface both intact 'Quarantined' entries and interrupted/locked 'Purging' entries so UI can retry purge
        // (RestoreFromQuarantineAsync still strictly refuses any entry not in 'Quarantined' state!).
        var active = LoadEntriesByStates("Quarantined", "Purging");
        long sum = 0;
        foreach (var entry in active)
        {
            if (entry.OriginalPath.StartsWith(prefix, StringComparison.OrdinalIgnoreCase))
            {
                sum += entry.AllocatedBytes;
            }
        }

        return Task.FromResult(sum);
    }

    public string ResolveVaultRootForDrive(string driveLetterOrRoot)
    {
        if (!string.IsNullOrWhiteSpace(_vaultRootOverride))
        {
            return _vaultRootOverride;
        }

        var prefix = NormalizeDrivePrefix(driveLetterOrRoot);
        return Path.Combine(prefix, DefaultVaultFolderName);
    }

    private void ReconcileUnfinishedStagingIntents()
    {
        foreach (var candidate in LoadEntriesByStates("Staging", "Restoring"))
        {
            // A reader must never treat the gap between a live writer's intent and its rename as a crash.
            using var operation = TransactionLock.TryAcquire(candidate.TransactionId);
            if (operation is null)
            {
                continue;
            }

            var entry = LoadLedgerEntry(candidate.TransactionId, candidate.ItemHash);
            if (entry?.State is not ("Staging" or "Restoring") ||
                !VerifyPhysicalPayloadInsideVault(entry, out var payload, out var txnDir, allowMissingContainer: true))
            {
                continue;
            }

            if (ExecutionNative.TryGetAttributes(payload, out _, out var payloadError))
            {
                // Also keep the item restorable when a different item has reappeared at the source path.
                UpdateLedgerState(entry.TransactionId, entry.ItemHash, entry.VolumeSerial, "Quarantined");
            }
            else if (payloadError is not (ExecutionNative.ERROR_FILE_NOT_FOUND or ExecutionNative.ERROR_PATH_NOT_FOUND) ||
                     !ExecutionNative.TryGetAttributes(entry.OriginalPath, out _, out _))
            {
                continue;
            }
            else if (entry.State == "Restoring")
            {
                UpdateLedgerState(entry.TransactionId, entry.ItemHash, entry.VolumeSerial, "Restored");
            }
            else
            {
                DeleteStagingLedgerRecord(entry.TransactionId, entry.ItemHash);
                SyncTransactionManifest(txnDir, entry.TransactionId, discardedItemHash: entry.ItemHash);
                continue;
            }

            SyncTransactionManifest(txnDir, entry.TransactionId);
        }
    }

    private bool VerifyPhysicalPayloadInsideVault(
        QuarantineEntryRecord entry,
        out string verifiedPayloadPath,
        out string verifiedTxnDir,
        bool allowMissingContainer = false)
    {
        verifiedPayloadPath = string.Empty;
        verifiedTxnDir = string.Empty;

        try
        {
            var driveRoot = Path.GetPathRoot(entry.OriginalPath);
            if (string.IsNullOrWhiteSpace(driveRoot))
            {
                return false;
            }

            var expectedVaultRoot = ReviewSignatureCodec.NormalizeCanonicalPath(ResolveVaultRootForDrive(driveRoot));
            if (!Directory.Exists(expectedVaultRoot))
            {
                return false;
            }

            // Confirm the physical vault root is free of reparse points and lives on the exact recorded volume serial
            if (!VerifyPhysicalDirectoryChain(expectedVaultRoot, out var verifiedVaultFinalRoot, out _))
            {
                return false;
            }

            if (!ExecutionNative.TryGetVolumeIdentity(verifiedVaultFinalRoot, out _, out var liveVolSerial) ||
                !string.Equals(liveVolSerial, entry.VolumeSerial, StringComparison.OrdinalIgnoreCase))
            {
                return false;
            }

            var expectedTxnDir = Path.Combine(verifiedVaultFinalRoot, entry.TransactionId);
            var expectedItemContainer = Path.Combine(expectedTxnDir, entry.ItemHash);
            if (!VerifyPhysicalDirectoryChain(expectedTxnDir, out verifiedTxnDir, out _) ||
                !IsStrictlyInsideFinalPath(verifiedVaultFinalRoot, verifiedTxnDir))
            {
                return false;
            }

            var verifiedContainerFinal = Path.Combine(verifiedTxnDir, entry.ItemHash);
            if (ExecutionNative.TryGetAttributes(expectedItemContainer, out _, out var containerError))
            {
                if (!VerifyPhysicalDirectoryChain(expectedItemContainer, out verifiedContainerFinal, out _) ||
                    !IsStrictlyInsideFinalPath(verifiedTxnDir, verifiedContainerFinal))
                {
                    return false;
                }
            }
            else if (!allowMissingContainer || containerError is not (ExecutionNative.ERROR_FILE_NOT_FOUND or ExecutionNative.ERROR_PATH_NOT_FOUND))
            {
                return false;
            }

            var normalizedQuarantine = ReviewSignatureCodec.NormalizeCanonicalPath(entry.QuarantinePath);
            if (!string.Equals(Path.Combine(verifiedContainerFinal, SanitizeLeafName(Path.GetFileName(entry.OriginalPath))),
                    normalizedQuarantine, StringComparison.OrdinalIgnoreCase))
            {
                return false;
            }

            // Reject direct reparse point at the payload root itself
            if (ExecutionNative.TryGetAttributes(normalizedQuarantine, out var payloadAttrs, out _) &&
                (payloadAttrs & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0)
            {
                return false;
            }

            verifiedPayloadPath = normalizedQuarantine;
            return true;
        }
        catch
        {
            return false;
        }
    }

    private static bool VerifyPhysicalDirectoryChain(
        string directoryPath,
        out string verifiedFinalPath,
        out string error)
    {
        verifiedFinalPath = string.Empty;
        error = string.Empty;

        var normalized = ReviewSignatureCodec.NormalizeCanonicalPath(directoryPath);
        var segments = normalized.Split('\\', StringSplitOptions.RemoveEmptyEntries);
        if (segments.Length < 2)
        {
            error = "Vault directory must not be a drive root.";
            return false;
        }

        // Walk every component from Drive:\seg1 through directoryPath itself rejecting any ReparsePoint
        var current = segments[0];
        for (var i = 1; i < segments.Length; i++)
        {
            current = current + "\\" + segments[i];
            if (!ExecutionNative.TryGetAttributes(current, out var attrs, out var err))
            {
                error = $"Cannot inspect vault directory '{current}' (Win32 error {err}).";
                return false;
            }

            if ((attrs & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0)
            {
                error = $"Vault directory component '{current}' is a reparse point.";
                return false;
            }

            if ((attrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) == 0)
            {
                error = $"Vault path component '{current}' is not a directory.";
                return false;
            }
        }

        using var handle = ExecutionNative.CreateFileW(
            ExecutionNative.ToExtendedPath(normalized),
            ExecutionNative.FILE_READ_ATTRIBUTES,
            ExecutionNative.FILE_SHARE_READ | ExecutionNative.FILE_SHARE_WRITE | ExecutionNative.FILE_SHARE_DELETE,
            IntPtr.Zero,
            ExecutionNative.OPEN_EXISTING,
            ExecutionNative.FILE_FLAG_BACKUP_SEMANTICS | ExecutionNative.FILE_FLAG_OPEN_REPARSE_POINT | ExecutionNative.FILE_FLAG_OPEN_NO_RECALL,
            IntPtr.Zero);

        if (handle.IsInvalid || !ExecutionNative.TryGetFinalPathName(handle, out verifiedFinalPath))
        {
            error = $"Failed to resolve final physical path for vault directory '{normalized}'.";
            return false;
        }

        return true;
    }

    private static bool IsStrictlyInsideFinalPath(string verifiedParentDir, string candidateChildPath)
    {
        var prefix = verifiedParentDir.TrimEnd('\\') + "\\";
        return candidateChildPath.StartsWith(prefix, StringComparison.OrdinalIgnoreCase) &&
               candidateChildPath.Length > prefix.Length;
    }

    private static void EnsureChildStrictlyInside(string parentDir, string candidateChild)
    {
        var normParent = ReviewSignatureCodec.NormalizeCanonicalPath(parentDir);
        var normChild = ReviewSignatureCodec.NormalizeCanonicalPath(candidateChild);
        if (!IsStrictlyInsideFinalPath(normParent, normChild))
        {
            throw new ArgumentException($"Resolved vault path '{normChild}' escapes vault root '{normParent}'.");
        }
    }

    private void InsertLedgerRecord(QuarantineEntryRecord record)
    {
        using var conn = _catalogStore.OpenConnection();
        using var tx = conn.BeginTransaction();

        using (var cmd = conn.CreateCommand())
        {
            cmd.Transaction = tx;
            cmd.CommandText = """
                INSERT INTO quarantine_ledger (
                    txn_id, item_hash, vol_serial, original_path, quarantine_path,
                    allocated_bytes, action_kind, review_signature,
                    quarantined_at_utc, expires_at_utc, state
                ) VALUES (
                    $txnId, $itemHash, $volSerial, $originalPath, $quarantinePath,
                    $allocatedBytes, $actionKind, $reviewSignature,
                    $quarantinedAtUtc, $expiresAtUtc, $state
                );
                """;
            cmd.Parameters.AddWithValue("$txnId", record.TransactionId);
            cmd.Parameters.AddWithValue("$itemHash", record.ItemHash);
            cmd.Parameters.AddWithValue("$volSerial", record.VolumeSerial);
            cmd.Parameters.AddWithValue("$originalPath", record.OriginalPath);
            cmd.Parameters.AddWithValue("$quarantinePath", record.QuarantinePath);
            cmd.Parameters.AddWithValue("$allocatedBytes", record.AllocatedBytes);
            cmd.Parameters.AddWithValue("$actionKind", record.OriginAction.ToString());
            cmd.Parameters.AddWithValue("$reviewSignature", record.ReviewSignature);
            cmd.Parameters.AddWithValue("$quarantinedAtUtc", record.QuarantinedAtUtc.UtcDateTime.ToString("O", CultureInfo.InvariantCulture));
            cmd.Parameters.AddWithValue("$expiresAtUtc", record.ExpiresAtUtc.UtcDateTime.ToString("O", CultureInfo.InvariantCulture));
            cmd.Parameters.AddWithValue("$state", record.State);
            cmd.ExecuteNonQuery();
        }

        SyncVolumeQuarantinePendingBytes(conn, tx, record.VolumeSerial);
        tx.Commit();
    }

    private void DeleteStagingLedgerRecord(string transactionId, string itemHash)
    {
        using var conn = _catalogStore.OpenConnection();
        using var cmd = conn.CreateCommand();
        cmd.CommandText = """
            DELETE FROM quarantine_ledger
            WHERE txn_id = $txnId AND item_hash = $itemHash AND state = 'Staging';
            """;
        cmd.Parameters.AddWithValue("$txnId", transactionId);
        cmd.Parameters.AddWithValue("$itemHash", itemHash);
        cmd.ExecuteNonQuery();
    }

    private bool TryClaimLedgerState(
        string transactionId,
        string itemHash,
        string[] expectedStates,
        string targetState)
    {
        using var conn = _catalogStore.OpenConnection();
        using var tx = conn.BeginTransaction();
        using var cmd = conn.CreateCommand();
        cmd.Transaction = tx;

        var statePlaceholders = new string[expectedStates.Length];
        for (var i = 0; i < expectedStates.Length; i++)
        {
            var pname = "$s" + i;
            statePlaceholders[i] = pname;
            cmd.Parameters.AddWithValue(pname, expectedStates[i]);
        }

        cmd.CommandText = $"""
            UPDATE quarantine_ledger
            SET state = $targetState
            WHERE txn_id = $txnId
              AND item_hash = $itemHash
              AND state IN ({string.Join(", ", statePlaceholders)});
            """;
        cmd.Parameters.AddWithValue("$targetState", targetState);
        cmd.Parameters.AddWithValue("$txnId", transactionId);
        cmd.Parameters.AddWithValue("$itemHash", itemHash);

        var updated = cmd.ExecuteNonQuery();
        tx.Commit();
        return updated == 1;
    }

    private void UpdateLedgerState(string transactionId, string itemHash, string volumeSerial, string newState)
    {
        using var conn = _catalogStore.OpenConnection();
        using var tx = conn.BeginTransaction();

        using (var cmd = conn.CreateCommand())
        {
            cmd.Transaction = tx;
            cmd.CommandText = """
                UPDATE quarantine_ledger
                SET state = $state
                WHERE txn_id = $txnId AND item_hash = $itemHash;
                """;
            cmd.Parameters.AddWithValue("$state", newState);
            cmd.Parameters.AddWithValue("$txnId", transactionId);
            cmd.Parameters.AddWithValue("$itemHash", itemHash);
            if (cmd.ExecuteNonQuery() != 1)
            {
                throw new IOException($"Quarantine ledger entry '{transactionId}/{itemHash}' is missing.");
            }
        }

        SyncVolumeQuarantinePendingBytes(conn, tx, volumeSerial);
        tx.Commit();
    }

    private static void SyncVolumeQuarantinePendingBytes(SqliteConnection conn, SqliteTransaction tx, string volumeSerial)
    {
        using var cmd = conn.CreateCommand();
        cmd.Transaction = tx;
        cmd.CommandText = """
            UPDATE volumes
            SET quarantine_pending_bytes = (
                SELECT COALESCE(SUM(allocated_bytes), 0)
                FROM quarantine_ledger
                WHERE vol_serial = $vol AND state = 'Quarantined'
            )
            WHERE vol_serial = $vol;
            """;
        cmd.Parameters.AddWithValue("$vol", volumeSerial);
        cmd.ExecuteNonQuery();
    }

    private QuarantineEntryRecord? LoadLedgerEntry(string transactionId, string itemHash)
    {
        using var conn = _catalogStore.OpenConnection();
        using var cmd = conn.CreateCommand();
        cmd.CommandText = """
            SELECT txn_id, item_hash, vol_serial, original_path, quarantine_path,
                   allocated_bytes, action_kind, review_signature,
                   quarantined_at_utc, expires_at_utc, state
            FROM quarantine_ledger
            WHERE txn_id = $txnId AND item_hash = $itemHash;
            """;
        cmd.Parameters.AddWithValue("$txnId", transactionId);
        cmd.Parameters.AddWithValue("$itemHash", itemHash);

        using var reader = cmd.ExecuteReader();
        return reader.Read() ? ReadEntry(reader) : null;
    }

    private List<QuarantineEntryRecord> LoadEntriesByTransaction(string transactionId)
    {
        var list = new List<QuarantineEntryRecord>();
        using var conn = _catalogStore.OpenConnection();
        using var cmd = conn.CreateCommand();
        cmd.CommandText = """
            SELECT txn_id, item_hash, vol_serial, original_path, quarantine_path,
                   allocated_bytes, action_kind, review_signature,
                   quarantined_at_utc, expires_at_utc, state
            FROM quarantine_ledger
            WHERE txn_id = $txnId
            ORDER BY quarantined_at_utc ASC;
            """;
        cmd.Parameters.AddWithValue("$txnId", transactionId);

        using var reader = cmd.ExecuteReader();
        while (reader.Read())
        {
            list.Add(ReadEntry(reader));
        }

        return list;
    }

    private List<QuarantineEntryRecord> LoadEntriesByStates(params string[] states)
    {
        var list = new List<QuarantineEntryRecord>();
        if (states.Length == 0)
        {
            return list;
        }

        using var conn = _catalogStore.OpenConnection();
        using var cmd = conn.CreateCommand();

        var placeholders = new string[states.Length];
        for (var i = 0; i < states.Length; i++)
        {
            var pname = "$s" + i;
            placeholders[i] = pname;
            cmd.Parameters.AddWithValue(pname, states[i]);
        }

        cmd.CommandText = $"""
            SELECT txn_id, item_hash, vol_serial, original_path, quarantine_path,
                   allocated_bytes, action_kind, review_signature,
                   quarantined_at_utc, expires_at_utc, state
            FROM quarantine_ledger
            WHERE state IN ({string.Join(", ", placeholders)})
            ORDER BY quarantined_at_utc ASC;
            """;

        using var reader = cmd.ExecuteReader();
        while (reader.Read())
        {
            list.Add(ReadEntry(reader));
        }

        return list;
    }

    private static QuarantineEntryRecord ReadEntry(SqliteDataReader reader)
    {
        var actionText = reader.GetString(6);
        var action = Enum.TryParse<ExecutorAction>(actionText, ignoreCase: true, out var parsed)
            ? parsed
            : ExecutorAction.QuarantineVault;

        return new QuarantineEntryRecord(
            TransactionId: reader.GetString(0),
            ItemHash: reader.GetString(1),
            VolumeSerial: reader.GetString(2),
            OriginalPath: reader.GetString(3),
            QuarantinePath: reader.GetString(4),
            AllocatedBytes: reader.GetInt64(5),
            OriginAction: action,
            ReviewSignature: reader.GetString(7),
            QuarantinedAtUtc: DateTimeOffset.Parse(reader.GetString(8), CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind),
            ExpiresAtUtc: DateTimeOffset.Parse(reader.GetString(9), CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind),
            State: reader.GetString(10));
    }

    /// <summary>
    /// Synchronizes &lt;txn_dir&gt;\manifest.json across instances and processes using a per-transaction named Mutex,
    /// rebuilding authoritatively from SQLite quarantine_ledger while preserving any prior audit reasons or
    /// extra manifest items (never erasing earlier records on corrupt JSON).
    /// </summary>
    private void SyncTransactionManifest(
        string txnDir,
        string transactionId,
        Dictionary<string, string>? auditReasonByItemHash = null,
        string? discardedItemHash = null)
    {
        var mutexKey = "Local\\AiDiskCleaner_Manifest_" +
            Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(txnDir.ToUpperInvariant())), 0, 12);

        using var mutex = new Mutex(false, mutexKey);
        var acquired = false;
        try
        {
            try
            {
                acquired = mutex.WaitOne(TimeSpan.FromSeconds(10));
            }
            catch (AbandonedMutexException)
            {
                acquired = true;
            }

            if (!acquired)
            {
                throw new IOException($"Timed out acquiring manifest lock for transaction '{transactionId}'.");
            }

            Directory.CreateDirectory(txnDir);
            var manifestPath = Path.Combine(txnDir, "manifest.json");
            var existingByHash = new Dictionary<string, QuarantineManifestItem>(StringComparer.OrdinalIgnoreCase);

            if (File.Exists(manifestPath))
            {
                try
                {
                    var existingJson = File.ReadAllText(manifestPath, Encoding.UTF8);
                    var existing = JsonSerializer.Deserialize<QuarantineTransactionManifest>(existingJson, ManifestJsonOptions);
                    if (existing?.Items is not null)
                    {
                        foreach (var item in existing.Items)
                        {
                            if (!string.IsNullOrWhiteSpace(item.ItemHash))
                            {
                                existingByHash[item.ItemHash] = item;
                            }
                        }
                    }
                }
                catch
                {
                    // Preserve corrupted manifest copy before rebuilding authoritatively from durable SQLite rows
                    var backupPath = Path.Combine(txnDir, $"manifest.corrupt.{DateTimeOffset.UtcNow:yyyyMMddHHmmss}.json");
                    File.Copy(manifestPath, backupPath, overwrite: true);
                }
            }

            var ledgerRows = LoadEntriesByTransaction(transactionId);
            var mergedItems = new Dictionary<string, QuarantineManifestItem>(existingByHash, StringComparer.OrdinalIgnoreCase);
            if (discardedItemHash is not null)
            {
                mergedItems.Remove(discardedItemHash);
            }

            foreach (var row in ledgerRows)
            {
                string? preservedReason = null;
                if (auditReasonByItemHash is not null &&
                    auditReasonByItemHash.TryGetValue(row.ItemHash, out var suppliedReason))
                {
                    preservedReason = suppliedReason;
                }
                else if (existingByHash.TryGetValue(row.ItemHash, out var prev))
                {
                    preservedReason = prev.AuditReason;
                }

                mergedItems[row.ItemHash] = new QuarantineManifestItem(
                    ItemHash: row.ItemHash,
                    VolumeSerial: row.VolumeSerial,
                    OriginalPath: row.OriginalPath,
                    QuarantinePath: row.QuarantinePath,
                    AllocatedBytes: row.AllocatedBytes,
                    OriginAction: row.OriginAction.ToString(),
                    ReviewSignature: row.ReviewSignature,
                    QuarantinedAtUtc: row.QuarantinedAtUtc,
                    ExpiresAtUtc: row.ExpiresAtUtc,
                    State: row.State,
                    AuditReason: preservedReason);
            }

            var updated = new QuarantineTransactionManifest(
                SchemaVersion: 1,
                TransactionId: transactionId,
                UpdatedAtUtc: DateTimeOffset.UtcNow,
                Items: mergedItems.Values.OrderBy(static i => i.QuarantinedAtUtc).ToList());

            var serialized = JsonSerializer.Serialize(updated, ManifestJsonOptions);
            var tempPath = Path.Combine(txnDir, $"manifest.{Guid.NewGuid():N}.tmp");
            File.WriteAllText(tempPath, serialized, Encoding.UTF8);
            File.Move(tempPath, manifestPath, overwrite: true);
        }
        finally
        {
            if (acquired)
            {
                mutex.ReleaseMutex();
            }
        }
    }

    // These operations are synchronous. The OS releases ownership if the process dies mid-rename.
    private sealed class TransactionLock : IDisposable
    {
        private readonly Mutex _mutex;
        private TransactionLock(Mutex mutex) => _mutex = mutex;

        public static TransactionLock Acquire(string transactionId, CancellationToken ct) =>
            Enter(transactionId, Timeout.Infinite, ct)!;

        public static TransactionLock? TryAcquire(string transactionId) => Enter(transactionId, 0, CancellationToken.None);

        private static TransactionLock? Enter(string transactionId, int timeout, CancellationToken ct)
        {
            var mutex = new Mutex(false, @"Global\AiDiskCleaner_VaultTransaction_" + transactionId);
            try
            {
                ct.ThrowIfCancellationRequested();
                if (ct.CanBeCanceled)
                {
                    if (WaitHandle.WaitAny(new WaitHandle[] { mutex, ct.WaitHandle }, timeout) == 1)
                    {
                        throw new OperationCanceledException(ct);
                    }
                }
                else if (!mutex.WaitOne(timeout))
                {
                    mutex.Dispose();
                    return null;
                }
            }
            catch (AbandonedMutexException) { }
            catch { mutex.Dispose(); throw; }
            return new TransactionLock(mutex);
        }

        public void Dispose()
        {
            _mutex.ReleaseMutex();
            _mutex.Dispose();
        }
    }

    private static string ComputeItemHash(string canonicalPath)
    {
        var pathDigest = SHA256.HashData(Encoding.UTF8.GetBytes(canonicalPath.ToUpperInvariant()));
        var nonce = RandomNumberGenerator.GetBytes(4);
        return Convert.ToHexString(pathDigest, 0, 8).ToLowerInvariant() + "_" +
               Convert.ToHexString(nonce).ToLowerInvariant();
    }

    private static string SanitizeLeafName(string? rawName)
    {
        if (string.IsNullOrWhiteSpace(rawName))
        {
            return "item";
        }

        var invalid = Path.GetInvalidFileNameChars();
        var sb = new StringBuilder(Math.Min(rawName.Length, 64));
        foreach (var ch in rawName)
        {
            if (sb.Length >= 64)
            {
                break;
            }

            sb.Append(Array.IndexOf(invalid, ch) >= 0 || char.IsControl(ch) ? '_' : ch);
        }

        var result = sb.ToString().Trim().TrimEnd('.');
        if (string.IsNullOrWhiteSpace(result) || result is "." or "..")
        {
            return "item";
        }

        return result;
    }

    private static string NormalizeDrivePrefix(string driveLetter)
    {
        var trimmed = driveLetter.Trim();
        if (trimmed.Length == 0 || !char.IsAsciiLetter(trimmed[0]))
        {
            throw new ArgumentException($"Invalid drive letter '{driveLetter}'.", nameof(driveLetter));
        }

        return char.ToUpperInvariant(trimmed[0]) + ":\\";
    }

    private static void ValidateSafeIdentifier(string value, string paramName)
    {
        if (string.IsNullOrWhiteSpace(value) ||
            value is "." or ".." ||
            value.Contains("..", StringComparison.Ordinal) ||
            !SafeIdentifierRegex().IsMatch(value))
        {
            throw new ArgumentException(
                $"Identifier '{value}' is invalid; must start with [A-Za-z0-9], contain only [A-Za-z0-9._-] (1..64), and contain no '..' segments.",
                paramName);
        }
    }

    private static void TryDeleteEmptyDirectory(string dirPath)
    {
        try
        {
            if (Directory.Exists(dirPath) && !Directory.EnumerateFileSystemEntries(dirPath).Any())
            {
                Directory.Delete(dirPath, recursive: false);
            }
        }
        catch
        {
            // Best-effort tidy-up only
        }
    }

    [GeneratedRegex("^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$", RegexOptions.CultureInvariant)]
    private static partial Regex SafeIdentifierRegex();
}

/// <summary>
/// Self-contained JSON manifest written to &lt;VaultRoot&gt;\&lt;txn_id&gt;\manifest.json
/// so quarantined files can be audited and manually recovered even without SQLite.
/// </summary>
public sealed record QuarantineTransactionManifest(
    int SchemaVersion,
    string TransactionId,
    DateTimeOffset UpdatedAtUtc,
    List<QuarantineManifestItem> Items);

public sealed record QuarantineManifestItem(
    string ItemHash,
    string VolumeSerial,
    string OriginalPath,
    string QuarantinePath,
    long AllocatedBytes,
    string OriginAction,
    string ReviewSignature,
    DateTimeOffset QuarantinedAtUtc,
    DateTimeOffset ExpiresAtUtc,
    string State,
    string? AuditReason = null);
