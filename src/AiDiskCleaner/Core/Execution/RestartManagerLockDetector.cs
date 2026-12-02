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
                QueryRestartManagerSlice(regularFiles, sessionOffset, sessionCount, lockingProcesses, out var sliceNote, ct);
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
        if ((rootAttrs & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) != 0 && IsPathShareLocked(canonicalPath))
        {
            shareViolation = true;
        }

        if (!shareViolation && lockingProcesses.Count == 0)
        {
            foreach (var filePath in regularFiles)
            {
                ct.ThrowIfCancellationRequested();
                if (IsPathShareLocked(filePath))
                {
                    shareViolation = true;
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

        return new LockCheckResult(false, Array.Empty<string>(), note);
    }

    private static LockCheckResult IncompleteInspection(string reason) =>
        new(true, new[] { "Incomplete lock inspection" }, reason);

    private static void QueryRestartManagerSlice(
        IReadOnlyList<string> filePaths,
        int startOffset,
        int sliceLength,
        HashSet<string> lockingProcesses,
        out string? diagnosticNote,
        CancellationToken ct)
    {
        diagnosticNote = null;
        var sessionKey = new char[ExecutionNative.CCH_RM_SESSION_KEY + 2];
        var startRc = ExecutionNative.RmStartSession(out var sessionHandle, 0, sessionKey);
        if (startRc != ExecutionNative.ERROR_SUCCESS)
        {
            diagnosticNote = $"RmStartSession returned {startRc}; fell back to Win32 share probe.";
            return;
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

                ReadRestartManagerList(sessionHandle, lockingProcesses);
            }
        }
        finally
        {
            _ = ExecutionNative.RmEndSession(sessionHandle);
        }
    }

    private static void ReadRestartManagerList(uint sessionHandle, HashSet<string> lockingProcesses)
    {
        uint procInfoCount = 0;
        var rc = ExecutionNative.RmGetList(sessionHandle, out var procInfoNeeded, ref procInfoCount, null, out _);
        for (var attempt = 0; attempt < 3 && rc == ExecutionNative.ERROR_MORE_DATA && procInfoNeeded > 0; attempt++)
        {
            var processInfos = new ExecutionNative.RM_PROCESS_INFO[procInfoNeeded];
            procInfoCount = procInfoNeeded;
            rc = ExecutionNative.RmGetList(sessionHandle, out procInfoNeeded, ref procInfoCount, processInfos, out _);
            if (rc == ExecutionNative.ERROR_SUCCESS)
            {
                for (var i = 0; i < procInfoCount; i++)
                {
                    var info = processInfos[i];
                    var appName = string.IsNullOrWhiteSpace(info.strAppName) ? "UnknownProcess" : info.strAppName.Trim();
                    var label = string.IsNullOrWhiteSpace(info.strServiceShortName)
                        ? $"{appName} (PID {info.Process.dwProcessId})"
                        : $"{appName} [{info.strServiceShortName.Trim()}] (PID {info.Process.dwProcessId})";
                    lockingProcesses.Add(label);
                }

                return;
            }
        }
    }

    private static bool IsPathShareLocked(string canonicalPath)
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
            return false;
        }

        var err = Marshal.GetLastWin32Error();
        return err is ExecutionNative.ERROR_SHARING_VIOLATION or ExecutionNative.ERROR_LOCK_VIOLATION;
    }
}
