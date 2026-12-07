using System.ComponentModel;
using System.Globalization;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Storage;
using AiDiskCleaner.Services;
using Microsoft.Data.Sqlite;

namespace AiDiskCleaner.Core.Execution;

public interface IRecycleBinService
{
    void SendToRecycleBin(string canonicalPath, Action<string>? preDeleteVerify = null);
}

/// <summary>Requires IFileOperation + FOFX_RECYCLEONDELETE; no permanent-delete fallback.</summary>
public sealed class Win32RecycleBinService : IRecycleBinService
{
    private readonly ShellRecycleOperation _shellRecycle = new();

    public void SendToRecycleBin(string canonicalPath, Action<string>? preDeleteVerify = null)
    {
        var result = _shellRecycle.Recycle(canonicalPath, preDeleteVerify);
        if (result.Status == RecycleShellStatus.Aborted)
            throw new OperationCanceledException(result.Message) { HResult = result.HResult };
        if (result.Status != RecycleShellStatus.Recycled)
            throw new IOException(result.Message) { HResult = result.HResult };
    }
}

/// <summary>Subset and snapshot validation, path fences, locks, Keep protection and durable mutation intent.</summary>
public sealed class V4CleanupExecutor : IV4CleanupExecutor
{
    private readonly SqliteCatalogStore _catalogStore;
    private readonly IExecutionPathFence _pathFence;
    private readonly ILockDetector _lockDetector;
    private readonly IRecycleBinService _recycleBinService;
    private readonly Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>>? _refreshAnchorsAsync;

    public string Name => nameof(V4CleanupExecutor);

    public V4CleanupExecutor(SqliteCatalogStore catalogStore, IExecutionPathFence? pathFence = null,
        ILockDetector? lockDetector = null, IRecycleBinService? recycleBinService = null,
        Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>>? refreshAnchorsAsync = null)
    {
        _catalogStore = catalogStore ?? throw new ArgumentNullException(nameof(catalogStore));
        _pathFence = pathFence ?? new ExecutionPathFence();
        _lockDetector = lockDetector ?? new RestartManagerLockDetector();
        _recycleBinService = recycleBinService ?? new Win32RecycleBinService();
        _refreshAnchorsAsync = refreshAnchorsAsync;
        _catalogStore.InitializeSchema();
    }

    public bool SupportsAction(ExecutorAction action) =>
        action is ExecutorAction.RecycleBin or ExecutorAction.DirectDelete or ExecutorAction.SkipAndRememberKeep;

    public async Task<CleanupBatchReport> ExecuteOrdersAsync(IReadOnlyList<SignedCleanupOrder> orders,
        bool dryRunOnly, IProgress<string>? progress, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(orders);
        ct.ThrowIfCancellationRequested();
        // Freeze caller-owned collections before the first await.
        orders = orders.Select(order => order with
        {
            ApprovedCanonicalPaths = Array.AsReadOnly(order.ApprovedCanonicalPaths.ToArray()),
            SelectedSubsetPaths = Array.AsReadOnly(order.SelectedSubsetPaths.ToArray()),
            ProtectionContext = order.ProtectionContext is { } context
                ? context with { ActiveAnchors = Array.AsReadOnly(context.ActiveAnchors.ToArray()) } : null,
        }).ToArray();
        using var op = AppLog.Begin("Cleanup");
        op.Stage("start", $"dryRun={dryRunOnly} orders={orders.Count}", orders.Count);
        var transactionId = "txn_" + Guid.NewGuid().ToString("N");
        var scans = orders.Select(o => o.ScanId).Distinct(StringComparer.Ordinal).ToArray();
        var scanId = scans.FirstOrDefault() ?? "none";
        var drives = ResolveTargetDrives(orders);
        var before = MeasureTotalFreeBytes(drives);
        var outcomes = new List<CleanupItemOutcome>();
        var previewKeeps = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        bool batchUsesRecycleBin = orders.Any(o => o.Action == ExecutorAction.RecycleBin);
        int total = orders.Sum(o => o.SelectedSubsetPaths.Count);
        int visited = 0;

        if (_refreshAnchorsAsync is not null && orders.Any(order => order.ProtectionContext is not null &&
            order.Action is ExecutorAction.RecycleBin or ExecutorAction.DirectDelete))
        {
            try
            {
                var fresh = await _refreshAnchorsAsync(ct).ConfigureAwait(false);
                ct.ThrowIfCancellationRequested();
                orders = orders.Select(order => order.ProtectionContext is { } context
                    ? order with { ProtectionContext = context with { ActiveAnchors = context.ActiveAnchors.Concat(fresh).Distinct().ToArray() } }
                    : order).ToArray();
            }
            catch (Exception ex) when (ex is not OperationCanceledException)
            {
                AppLog.Record("Cleanup", ex, "refresh live anchors");
                foreach (var order in orders)
                    RejectOrder(order, CleanupDisposition.SkippedProtected, "无法核对最新应用保护状态，请重试或重新扫描。");
                return new(transactionId, scanId, before, before, 0, 0, outcomes.ToArray(), DateTimeOffset.UtcNow);
            }
        }

        foreach (var order in orders.OrderByDescending(o => o.Action == ExecutorAction.SkipAndRememberKeep))
        {
            ct.ThrowIfCancellationRequested();
            if (scans.Length != 1 || string.IsNullOrWhiteSpace(order.ScanId))
            {
                RejectOrder(order, CleanupDisposition.RejectedInvalidApproval, "清理请求缺少扫描标识，或包含不同扫描的目标。");
                continue;
            }
            if (!SupportsAction(order.Action))
            {
                RejectOrder(order, CleanupDisposition.SkippedProtected, "不支持的清理动作。");
                continue;
            }
            if (!ReviewTargetIdentity.ValidateSelection(order.ScanId, order.ApprovedCanonicalPaths, order.SelectedSubsetPaths))
            {
                RejectOrder(order, CleanupDisposition.RejectedScopeExpansion, "所选路径为空、未规范化或超出已批准范围。");
                continue;
            }
            if (!IsValidOptions(order.ActionOptionsJson))
            {
                RejectOrder(order, CleanupDisposition.SkippedProtected, "目标快照格式无效，请重新扫描确认。");
                continue;
            }
            if (batchUsesRecycleBin && order.Action == ExecutorAction.DirectDelete && OrderTargetsRecycleBinPurge(order))
            {
                RejectOrder(order, CleanupDisposition.SkippedProtected, "$Recycle.Bin 清空与移入回收站不能在同一批次执行。");
                continue;
            }

            int start = outcomes.Count;
            try
            {
                using var lease = await PersistentKeepPolicy.AcquireAsync(_catalogStore, ct).ConfigureAwait(false);
                if (order.Action == ExecutorAction.SkipAndRememberKeep)
                {
                    foreach (var path in order.SelectedSubsetPaths)
                    {
                        if (!dryRunOnly) SaveKeep(path, order.ActionOptionsJson);
                        else previewKeeps.Add(path);
                        RecordOutcome(outcomes, transactionId, order,
                            new(path, order.Action, dryRunOnly ? CleanupDisposition.DryRunVerified : CleanupDisposition.Executed,
                                0, dryRunOnly ? "已核对保留设置，未写入。" : "已保存 Keep 保留设置。"));
                    }
                    continue;
                }
                var keeps = PersistentKeepPolicy.ReadPaths(_catalogStore);
                keeps.UnionWith(previewKeeps);
                var conflict = order.SelectedSubsetPaths.Select(path => PersistentKeepPolicy.FindOverlap(keeps, path))
                    .FirstOrDefault(path => path is not null);
                if (conflict is not null)
                {
                    RejectOrder(order, CleanupDisposition.SkippedProtected, $"路径受用户 Keep 保护：{conflict}");
                    continue;
                }
                foreach (var path in order.SelectedSubsetPaths)
                {
                    ct.ThrowIfCancellationRequested();
                    progress?.Report($"正在清理 ({++visited}/{total})：{Path.GetFileName(path)}…");
                    ExecuteTarget(transactionId, order, path, dryRunOnly, outcomes, ct);
                }
            }
            catch (SqliteException ex)
            {
                var reported = outcomes.Skip(start).Select(o => o.CanonicalPath).ToHashSet(StringComparer.OrdinalIgnoreCase);
                foreach (var path in order.SelectedSubsetPaths.Where(path => !reported.Contains(path)))
                    RecordOutcome(outcomes, transactionId, order, new(path, order.Action,
                        CleanupDisposition.FailedIoError, 0, "数据库不可用，未开始执行：" + ex.Message));
            }
        }

        var after = MeasureTotalFreeBytes(drives);
        long reclaimed = dryRunOnly ? 0 : Math.Max(0, after - before);
        long recycled = outcomes.Where(o => o.Action == ExecutorAction.RecycleBin && o.Disposition == CleanupDisposition.Executed)
            .Sum(o => o.EstimatedBytes);
        op.Done($"txn={transactionId} dryRun={dryRunOnly} reclaimed={reclaimed}", outcomes.Count);
        return new(transactionId, scanId, before, after, reclaimed, recycled, outcomes.ToArray(), DateTimeOffset.UtcNow);

        void RejectOrder(SignedCleanupOrder order, CleanupDisposition disposition, string reason)
        {
            var paths = order.SelectedSubsetPaths.Count > 0 ? order.SelectedSubsetPaths : [order.CardId];
            foreach (var path in paths)
                RecordOutcome(outcomes, transactionId, order, new(path, order.Action, disposition, 0, reason));
        }
    }

    private void ExecuteTarget(string transactionId, SignedCleanupOrder order, string path, bool dryRunOnly,
        List<CleanupItemOutcome> outcomes, CancellationToken ct)
    {
        long bytes = 0;
        IExecutionPathFence pathFence = order.ProtectionContext is { } context
            ? new LiveTreeProtectionFence(_pathFence, context, _catalogStore) : _pathFence;
        try
        {
            var fence = pathFence.Evaluate(path, order.Action);
            if (!fence.IsAllowed)
            {
                Finish(CleanupDisposition.SkippedProtected, "路径保护已阻止：" + fence.Reason);
                return;
            }
            var canonical = fence.CanonicalPath;
            if (!ExecutionNative.TryGetAttributes(canonical, out var attrs, out var error))
            {
                Finish(error is ExecutionNative.ERROR_FILE_NOT_FOUND or ExecutionNative.ERROR_PATH_NOT_FOUND or ExecutionNative.ERROR_ACCESS_DENIED
                    ? CleanupDisposition.SkippedProtected : CleanupDisposition.FailedIoError,
                    error == ExecutionNative.ERROR_ACCESS_DENIED
                        ? "目标受访问权限保护，已跳过。(Win32 5)"
                        : $"无法访问已确认的目标，请重新扫描。(Win32 {error})");
                return;
            }
            if ((attrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) != 0 || pathFence is LiveTreeProtectionFence)
            {
                var descendant = pathFence.CheckProtectedDescendants(canonical, order.Action, ct);
                if (!descendant.IsAllowed)
                {
                    Finish(CleanupDisposition.SkippedProtected, "子目录保护已阻止：" + descendant.Reason);
                    return;
                }
            }
            bytes = SafeFileOperations.SafeMeasureAllocatedBytes(canonical, ct);
            var locks = _lockDetector.CheckLocks(canonical, ct);
            if (locks.IsLocked)
            {
                RecordOutcome(outcomes, transactionId, order, new(path, order.Action, CleanupDisposition.SkippedLocked,
                    bytes, "文件正被使用，已跳过。", locks.LockingProcesses));
                return;
            }
            if ((dryRunOnly || order.Action == ExecutorAction.DirectDelete) &&
                !ReviewTargetIdentity.VerifyTarget(order.ActionOptionsJson, canonical))
            {
                Finish(CleanupDisposition.SkippedProtected, "Target identity changed or was not recorded. 请重新扫描确认。");
                return;
            }
            if (dryRunOnly)
            {
                Finish(CleanupDisposition.DryRunVerified, "已核对路径和目标快照，未执行清理。");
                return;
            }
            if (order.Action == ExecutorAction.DirectDelete)
            {
                if (!TryRecordMutationIntent(outcomes, transactionId, order, canonical, bytes)) return;
                // SafeDeleteNoReparse retains and rechecks the reviewed handle through deletion.
                SafeFileOperations.SafeDeleteNoReparse(canonical, ct, pathFence, order.ActionOptionsJson);
                Finish(CleanupDisposition.Executed, "已永久删除。");
            }
            else
            {
                // IFileOperation is path-based; NTFS cannot move an open directory handle. Pin all ancestors
                // without FILE_SHARE_DELETE from identity verification through MutationIntent and PerformOperations;
                // PreDeleteItem releases its reverified leaf before S_OK, while DirectDelete pins it through deletion.
                // shortcut: Shell validation and move are not atomic; concurrent-writer exclusion needs filesystem support.
                using var ancestorPin = OpenRecyclePath(ancestorsOnly: true);
                VerifyRecycleTarget(canonical);
                if (!TryRecordMutationIntent(outcomes, transactionId, order, canonical, bytes)) return;
                _recycleBinService.SendToRecycleBin(canonical, VerifyRecycleTarget);
                Finish(CleanupDisposition.Executed, "已移入 Windows 回收站。");
            }

            RetainedPathHandle OpenRecyclePath(bool ancestorsOnly)
            {
                try
                {
                    return ancestorsOnly ? RetainedPathHandle.OpenAncestors(canonical) : RetainedPathHandle.Open(canonical);
                }
                catch (IOException ex) when (ex.InnerException is RetainedPathSafetyException or Win32Exception { NativeErrorCode: 5 })
                {
                    throw new UnauthorizedAccessException("路径或目标身份校验未通过：" + ex.Message, ex);
                }
            }

            void VerifyRecycleTarget(string shellPath)
            {
                ct.ThrowIfCancellationRequested();
                if (!string.Equals(shellPath, canonical, StringComparison.OrdinalIgnoreCase))
                    throw new UnauthorizedAccessException("Shell target path differs from the approved path.");
                var currentFence = pathFence.Evaluate(shellPath, order.Action);
                if (!currentFence.IsAllowed || !string.Equals(currentFence.CanonicalPath, canonical, StringComparison.OrdinalIgnoreCase))
                    throw new UnauthorizedAccessException("路径保护已阻止：" + currentFence.Reason);
                using (var leafCheck = OpenRecyclePath(ancestorsOnly: false))
                {
                    leafCheck.VerifyApproval(order.ActionOptionsJson);
                    if (leafCheck.IsDirectory || pathFence is LiveTreeProtectionFence)
                    {
                        var desc = pathFence is LiveTreeProtectionFence live ? live.CheckRetained(leafCheck, ct)
                            : pathFence.CheckProtectedDescendants(canonical, order.Action, ct);
                        if (!desc.IsAllowed) throw new UnauthorizedAccessException("子目录保护已阻止：" + desc.Reason);
                    }
                    // Dispose the leaf before returning to Shell; ancestorPin outlives PerformOperations.
                }
            }
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested) { throw; }
        catch (Exception ex)
        {
            var disposition = ex is UnauthorizedAccessException or
                IOException { InnerException: RetainedPathSafetyException or Win32Exception { NativeErrorCode: 5 } }
                ? CleanupDisposition.SkippedProtected : CleanupDisposition.FailedIoError;
            string detail = disposition == CleanupDisposition.SkippedProtected ? ex.Message : order.Action == ExecutorAction.RecycleBin
                ? "无法移入 Windows 回收站：可能已禁用、容量不足或文件超出上限；未转为永久删除。" + ex.Message
                : "清理未完成：" + ex.Message;
            Finish(disposition, detail);
        }

        void Finish(CleanupDisposition disposition, string detail) =>
            RecordOutcome(outcomes, transactionId, order, new(path, order.Action, disposition, bytes, detail));
    }

    private void SaveKeep(string path, string options)
    {
        using var json = JsonDocument.Parse(options);
        var note = json.RootElement.TryGetProperty("note", out var value) && value.ValueKind == JsonValueKind.String
            ? value.GetString() : "User selected SkipAndRememberKeep";
        using var conn = _catalogStore.OpenConnection();
        using var cmd = conn.CreateCommand();
        cmd.CommandText = """
            INSERT INTO user_decisions (path_hash, canonical_path, decision, note, fingerprint, updated_at_utc)
            VALUES ($hash, $path, 'Keep', $note, '', $updated)
            ON CONFLICT(path_hash) DO UPDATE SET canonical_path = excluded.canonical_path,
                decision = 'Keep', note = excluded.note, fingerprint = '', updated_at_utc = excluded.updated_at_utc;
            """;
        cmd.Parameters.AddWithValue("$hash", Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(path.ToUpperInvariant()))).ToLowerInvariant());
        cmd.Parameters.AddWithValue("$path", path);
        cmd.Parameters.AddWithValue("$note", (object?)note ?? DBNull.Value);
        cmd.Parameters.AddWithValue("$updated", DateTimeOffset.UtcNow.UtcDateTime.ToString("O", CultureInfo.InvariantCulture));
        cmd.ExecuteNonQuery();
    }

    private void RecordOutcome(List<CleanupItemOutcome> outcomes, string transactionId,
        SignedCleanupOrder order, CleanupItemOutcome outcome)
    {
        outcomes.Add(outcome);
        try { WriteAudit(transactionId, order.ScanId, outcome, outcome.Disposition.ToString()); }
        catch (SqliteException ex)
        {
            string error = "Audit persistence failed: " + ex.Message;
            outcomes[^1] = outcome with { AuditError = error, DetailMessage = outcome.DetailMessage + " " + error };
        }
    }

    private bool TryRecordMutationIntent(List<CleanupItemOutcome> outcomes, string transactionId,
        SignedCleanupOrder order, string path, long bytes)
    {
        var intent = new CleanupItemOutcome(path, order.Action, CleanupDisposition.FailedIoError, bytes, "Mutation not started.");
        try
        {
            WriteAudit(transactionId, order.ScanId, intent, "MutationIntent");
            return true;
        }
        catch (SqliteException ex)
        {
            outcomes.Add(intent with { AuditError = ex.Message, DetailMessage = "无法保存审计记录，已拒绝执行：" + ex.Message });
            return false;
        }
    }

    private void WriteAudit(string transactionId, string scanId, CleanupItemOutcome outcome, string disposition)
    {
        using var conn = _catalogStore.OpenConnection();
        using var cmd = conn.CreateCommand();
        // Keep the legacy NOT NULL column readable by older catalogs; it no longer authorizes execution.
        cmd.CommandText = """
            PRAGMA synchronous = FULL;
            INSERT INTO audit_log (txn_id, scan_id, action_kind, canonical_path,
                estimated_bytes, measured_delta_bytes, disposition, review_signature, executed_at_utc)
            VALUES ($txn, $scan, $action, $path, $bytes, 0, $disposition, '', $time);
            """;
        cmd.Parameters.AddWithValue("$txn", transactionId);
        cmd.Parameters.AddWithValue("$scan", scanId ?? "");
        cmd.Parameters.AddWithValue("$action", outcome.Action.ToString());
        cmd.Parameters.AddWithValue("$path", outcome.CanonicalPath);
        cmd.Parameters.AddWithValue("$bytes", outcome.EstimatedBytes);
        cmd.Parameters.AddWithValue("$disposition", disposition);
        cmd.Parameters.AddWithValue("$time", DateTimeOffset.UtcNow.UtcDateTime.ToString("O", CultureInfo.InvariantCulture));
        cmd.ExecuteNonQuery();
    }

    private static bool IsValidOptions(string options)
    {
        try
        {
            using var json = JsonDocument.Parse(options);
            return json.RootElement.ValueKind == JsonValueKind.Object;
        }
        catch (JsonException) { return false; }
    }

    private static bool OrderTargetsRecycleBinPurge(SignedCleanupOrder order) =>
        order.SelectedSubsetPaths.Any(path => path.Contains("$Recycle.Bin", StringComparison.OrdinalIgnoreCase));

    private static IReadOnlyList<string> ResolveTargetDrives(IReadOnlyList<SignedCleanupOrder> orders)
    {
        var drives = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var path in orders.SelectMany(order => order.SelectedSubsetPaths))
        {
            try
            {
                if (Path.GetPathRoot(path) is { Length: > 0 } root) drives.Add(root);
            }
            catch (ArgumentException) { }
        }
        return drives.ToArray();
    }

    private static long MeasureTotalFreeBytes(IReadOnlyList<string> roots)
    {
        long total = 0;
        foreach (var root in roots)
        {
            try
            {
                var drive = new DriveInfo(root);
                if (drive.IsReady) total += drive.AvailableFreeSpace;
            }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
        }
        return total;
    }
}
