using System.IO;
using System.Runtime.InteropServices;

namespace AiDiskCleaner.Core.Execution;

/// <summary>
/// Outcome of Gate 4 handle-lock inspection on a target file or directory.
/// </summary>
public sealed record LockCheckResult(
    bool IsLocked,
    IReadOnlyList<string> LockingProcesses,
    string? DiagnosticNote = null)
{
    public static readonly LockCheckResult Unlocked = new(false, Array.Empty<string>());
}

/// <summary>
/// Read-only preflight handle lock detector. Implementations MUST NEVER terminate user processes.
/// </summary>
public interface ILockDetector
{
    LockCheckResult CheckLocks(string canonicalPath, CancellationToken ct = default);
}

/// <summary>
/// Gate 4 Win32 Restart Manager (rstrtmgr.dll) lock detector with complete directory traversal
/// and safe Win32 share-lock handle fallback.
/// Queries RmStartSession / RmRegisterResources / RmGetList / RmEndSession strictly read-only
/// in bounded batches without truncating large directories (and failing closed if an explicit cap is hit),
/// and never kills or restarts any user process.
/// </summary>
public sealed class RestartManagerLockDetector : ILockDetector
{
    private const int RestartManagerBatchSize = 64;
    private const int RestartManagerFilesPerSession = 256;

    private readonly int _maxFilesToInspect;
    internal Func<string, int> ShareProbe { get; init; } = ProbePathSharing;
    internal Func<IReadOnlyList<string>, int, int, HashSet<string>, CancellationToken, string?> RestartManagerQuery { get; init; } = QueryRestartManagerSlice;

    public RestartManagerLockDetector(int maxFilesToInspect = int.MaxValue)
    {
        _maxFilesToInspect = Math.Max(1, maxFilesToInspect);
    }

    public LockCheckResult CheckLocks(string canonicalPath, CancellationToken ct = default)
    {
        ct.ThrowIfCancellationRequested();

        if (string.IsNullOrWhiteSpace(canonicalPath))
        {
            return IncompleteInspection("Empty target path.");
        }

        if (!ExecutionNative.TryGetAttributes(canonicalPath, out var rootAttrs, out var error))
        {
            return IncompleteInspection($"Cannot inspect target attributes (Win32 {error}).");
        }

        // Never follow reparse points or open CFAPI cloud placeholders during lock probing
        if ((rootAttrs & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0 ||
            ExecutionNative.IsCloudPlaceholderAttributes(rootAttrs))
        {
            return IncompleteInspection("Target is a reparse or cloud entry.");
        }

        var regularFiles = SafeFileOperations.CollectRegularFilesForLockProbe(
            canonicalPath,
            _maxFilesToInspect,
            out var incomplete,
            ct);

        if (incomplete)
        {
            return IncompleteInspection($"File enumeration failed or exceeded the {_maxFilesToInspect}-file limit.");
        }

        var lockingProcesses = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        string? note = null;

        // Phase 1: Win32 Restart Manager (rstrtmgr.dll) in bounded sessions so large trees stay fast and complete
        if (regularFiles.Count > 0)
        {
            for (var sessionOffset = 0; sessionOffset < regularFiles.Count; sessionOffset += RestartManagerFilesPerSession)
            {
                ct.ThrowIfCancellationRequested();
                var sessionCount = Math.Min(RestartManagerFilesPerSession, regularFiles.Count - sessionOffset);
                var sliceNote = RestartManagerQuery(regularFiles, sessionOffset, sessionCount, lockingProcesses, ct);
                if (sliceNote is not null)
                {
                    note ??= sliceNote;
                }
            }
        }

        // Phase 2: Win32 CreateFileW(DELETE, share = 0) fallback probe for direct files, subfiles, and directory handles.
        // Uses FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS;
        // opening with DELETE desired access and closing the handle immediately mutates 0 bytes.
        var shareViolation = false;
        int probeError = 0;
        if ((rootAttrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) != 0)
        {
            probeError = ShareProbe(canonicalPath);
            shareViolation = probeError is ExecutionNative.ERROR_SHARING_VIOLATION or ExecutionNative.ERROR_LOCK_VIOLATION;
        }

        if (probeError == 0 && lockingProcesses.Count == 0)
        {
            foreach (var filePath in regularFiles)
            {
                ct.ThrowIfCancellationRequested();
                probeError = ShareProbe(filePath);
                if (probeError != 0)
                {
                    shareViolation = probeError is ExecutionNative.ERROR_SHARING_VIOLATION or ExecutionNative.ERROR_LOCK_VIOLATION;
                    break;
                }
            }
        }

        if (lockingProcesses.Count > 0)
        {
            return new LockCheckResult(true, lockingProcesses.OrderBy(static x => x, StringComparer.OrdinalIgnoreCase).ToArray(), note);
        }

        if (shareViolation)
        {
            return new LockCheckResult(
                true,
                new[] { "Active handle lock (Win32 sharing violation)" },
                note ?? "Detected via non-destructive Win32 share probe.");
        }

        return probeError == 0 ? new LockCheckResult(false, Array.Empty<string>(), note)
            : IncompleteInspection($"{note} Win32 share probe could not verify access ({probeError}).");
    }

    private static LockCheckResult IncompleteInspection(string reason) =>
        new(true, new[] { "Incomplete lock inspection" }, reason);

    private static string? QueryRestartManagerSlice(
        IReadOnlyList<string> filePaths,
        int startOffset,
        int sliceLength,
        HashSet<string> lockingProcesses,
        CancellationToken ct)
    {
        string? diagnosticNote = null;
        var sessionKey = new char[ExecutionNative.CCH_RM_SESSION_KEY + 2];
        var startRc = ExecutionNative.RmStartSession(out var sessionHandle, 0, sessionKey);
        if (startRc != ExecutionNative.ERROR_SUCCESS)
        {
            return $"RmStartSession returned {startRc}; fell back to Win32 share probe.";
        }

        try
        {
            var endOffset = startOffset + sliceLength;
            for (var offset = startOffset; offset < endOffset; offset += RestartManagerBatchSize)
            {
                ct.ThrowIfCancellationRequested();
                var count = Math.Min(RestartManagerBatchSize, endOffset - offset);
                var batch = new string[count];
                for (var i = 0; i < count; i++)
                {
                    batch[i] = filePaths[offset + i];
                }

                var regRc = ExecutionNative.RmRegisterResources(
                    sessionHandle,
                    (uint)batch.Length,
                    batch,
                    0,
                    null,
                    0,
                    null);

                if (regRc != ExecutionNative.ERROR_SUCCESS)
                {
                    diagnosticNote = $"RmRegisterResources returned {regRc}.";
                    continue;
                }

                var listRc = ReadRestartManagerList(sessionHandle, lockingProcesses);
                if (listRc != ExecutionNative.ERROR_SUCCESS)
                    diagnosticNote = $"RmGetList returned {listRc} or exhausted retries; fell back to Win32 share probe.";
            }
        }
        finally
        {
            _ = ExecutionNative.RmEndSession(sessionHandle);
        }
        return diagnosticNote;
    }

    internal delegate int ListReader(uint session, out uint needed, ref uint count,
        ExecutionNative.RM_PROCESS_INFO[]? processes, out uint rebootReasons);

    internal static int ReadRestartManagerList(uint sessionHandle, HashSet<string> lockingProcesses, ListReader? reader = null)
    {
        reader ??= ExecutionNative.RmGetList;
        uint procInfoCount = 0;
        var rc = reader(sessionHandle, out var procInfoNeeded, ref procInfoCount, null, out _);
        for (var attempt = 0; attempt < 3 && rc == ExecutionNative.ERROR_MORE_DATA && procInfoNeeded > 0; attempt++)
        {
            if (procInfoNeeded > 16384) return ExecutionNative.ERROR_MORE_DATA;
            var processInfos = new ExecutionNative.RM_PROCESS_INFO[procInfoNeeded];
            procInfoCount = procInfoNeeded;
            rc = reader(sessionHandle, out procInfoNeeded, ref procInfoCount, processInfos, out _);
            if (rc == ExecutionNative.ERROR_SUCCESS)
            {
                if (procInfoCount > processInfos.Length) return ExecutionNative.ERROR_MORE_DATA;
                for (var i = 0; i < procInfoCount; i++)
                {
                    var info = processInfos[i];
                    var appName = string.IsNullOrWhiteSpace(info.strAppName) ? "UnknownProcess" : info.strAppName.Trim();
                    var label = string.IsNullOrWhiteSpace(info.strServiceShortName)
                        ? $"{appName} (PID {info.Process.dwProcessId})"
                        : $"{appName} [{info.strServiceShortName.Trim()}] (PID {info.Process.dwProcessId})";
                    lockingProcesses.Add(label);
                }

                return ExecutionNative.ERROR_SUCCESS;
            }
        }
        return rc;
    }

    private static int ProbePathSharing(string canonicalPath)
    {
        const uint flags = ExecutionNative.FILE_FLAG_OPEN_NO_RECALL
            | ExecutionNative.FILE_FLAG_OPEN_REPARSE_POINT
            | ExecutionNative.FILE_FLAG_BACKUP_SEMANTICS;

        using var handle = ExecutionNative.CreateFileW(
            ExecutionNative.ToExtendedPath(canonicalPath),
            ExecutionNative.DELETE_ACCESS,
            dwShareMode: 0,
            IntPtr.Zero,
            ExecutionNative.OPEN_EXISTING,
            flags,
            IntPtr.Zero);

        if (!handle.IsInvalid)
        {
            return ExecutionNative.ERROR_SUCCESS;
        }

        return Marshal.GetLastWin32Error();
    }
}
