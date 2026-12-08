using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using AiDiskCleaner.Native;
using ComTypes = System.Runtime.InteropServices.ComTypes;

namespace AiDiskCleaner.Services;

public sealed record PreDeleteReminderResult(
    IReadOnlyList<string> LockingProcesses,
    IReadOnlyList<string> RunningFromTarget,
    IReadOnlyList<string> DesktopShortcuts,
    bool TimedOut)
{
    public static readonly PreDeleteReminderResult Empty = new(
        Array.Empty<string>(),
        Array.Empty<string>(),
        Array.Empty<string>(),
        false);

    public bool HasReminders =>
        LockingProcesses.Count > 0 || RunningFromTarget.Count > 0 || DesktopShortcuts.Count > 0;

    public string FormatBannerText()
    {
        var lines = new List<string>(3);
        if (LockingProcesses.Count > 0)
            lines.Add($"• 文件正被进程占用：{string.Join("、", LockingProcesses.Take(4))}（建议先关闭后再清理）");
        if (RunningFromTarget.Count > 0)
            lines.Add($"• 有正在运行的程序位于待删目录内：{string.Join("、", RunningFromTarget.Take(4))}");
        if (DesktopShortcuts.Count > 0)
            lines.Add($"• 桌面快捷方式指向待删目录：{string.Join("、", DesktopShortcuts.Take(4))}");
        return string.Join("\n", lines);
    }
}

/// <summary>
/// 删除确认弹窗内的只读「防炸机提醒」检测服务（严格非阻塞、绝不拦截删除按钮）。
/// 超时、权限不足或接口异常均优雅降级为部分或空结果，绝不抛异常。
/// </summary>
public static class PreDeleteReminderService
{
    private const int RmSuccess = 0;
    private const int RmMoreData = 234;
    private const int CchRmSessionKey = 32;
    private const int CchRmMaxAppName = 255;
    private const int CchRmMaxSvcName = 63;
    private const int RmBatchSize = 64;
    private const int MaxFileAttributeOffline = 0x00001000;
    private const int MaxFileAttributeRecallOnOpen = 0x00040000;
    private const int MaxConcurrentProbes = 2;
    private static int _activeProbes;

    public static Task<PreDeleteReminderResult> InspectBoundedAsync(
        IEnumerable<string>? targetPaths,
        int timeoutMs = 400,
        int maxFiles = 128,
        CancellationToken ct = default)
        => InspectBoundedAsyncInternal(targetPaths, timeoutMs, maxFiles, ct, probeRunner: null);

    internal static async Task<PreDeleteReminderResult> InspectBoundedAsyncInternal(
        IEnumerable<string>? targetPaths,
        int timeoutMs,
        int maxFiles,
        CancellationToken ct,
        Func<CancellationToken, PreDeleteReminderResult>? probeRunner)
    {
        if (targetPaths == null || ct.IsCancellationRequested)
            return PreDeleteReminderResult.Empty;

        int budgetMs = Math.Clamp(timeoutMs, 20, 5000);
        if (Interlocked.Increment(ref _activeProbes) > MaxConcurrentProbes)
        {
            Interlocked.Decrement(ref _activeProbes);
            return new PreDeleteReminderResult(
                Array.Empty<string>(), Array.Empty<string>(), Array.Empty<string>(), TimedOut: true);
        }

        var budgetCts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        budgetCts.CancelAfter(budgetMs);
        var innerToken = budgetCts.Token;

        var worker = Task.Run(() =>
        {
            try
            {
                return probeRunner != null
                    ? probeRunner(innerToken)
                    : Inspect(targetPaths, timeoutMs, maxFiles, innerToken);
            }
            finally
            {
                Interlocked.Decrement(ref _activeProbes);
            }
        });

        try
        {
            var delay = Task.Delay(budgetMs, ct);
            var finished = await Task.WhenAny(worker, delay).ConfigureAwait(false);
            if (ReferenceEquals(finished, worker))
                return await worker.ConfigureAwait(false);

            try { budgetCts.Cancel(); } catch { }
            return new PreDeleteReminderResult(
                Array.Empty<string>(), Array.Empty<string>(), Array.Empty<string>(), TimedOut: true);
        }
        catch (OperationCanceledException)
        {
            try { budgetCts.Cancel(); } catch { }
            return PreDeleteReminderResult.Empty;
        }
        catch
        {
            return PreDeleteReminderResult.Empty;
        }
        finally
        {
            _ = worker.ContinueWith(
                static (_, state) => ((CancellationTokenSource)state!).Dispose(),
                budgetCts,
                TaskScheduler.Default);
        }
    }

    public static PreDeleteReminderResult Inspect(
        IEnumerable<string> targetPaths,
        int timeoutMs = 400,
        int maxFiles = 128,
        CancellationToken ct = default)
        => InspectInternal(targetPaths, timeoutMs, maxFiles, ct, processPathsProvider: null, shortcutDirsProvider: null);

    internal static PreDeleteReminderResult InspectInternal(
        IEnumerable<string>? targetPaths,
        int timeoutMs,
        int maxFiles,
        CancellationToken ct,
        Func<IEnumerable<string>>? processPathsProvider,
        Func<IEnumerable<string>>? shortcutDirsProvider)
    {
        if (targetPaths == null) return PreDeleteReminderResult.Empty;

        var targets = new List<string>();
        foreach (var raw in targetPaths)
        {
            string norm = PersistentKeepStore.NormalizePath(raw);
            if (norm.Length > 0 && !targets.Contains(norm, StringComparer.OrdinalIgnoreCase))
                targets.Add(norm);
        }

        if (targets.Count == 0) return PreDeleteReminderResult.Empty;

        int budgetMs = Math.Clamp(timeoutMs, 20, 5000);
        int fileCap = Math.Clamp(maxFiles, 1, 1024);
        var sw = Stopwatch.StartNew();
        bool timedOut = false;

        var locks = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var running = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var shortcuts = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        bool Expired()
        {
            if (ct.IsCancellationRequested || sw.ElapsedMilliseconds >= budgetMs)
            {
                timedOut = true;
                return true;
            }
            return false;
        }

        // 1) Win32 Restart Manager 只读句柄占用探测（严格有界文件数 + 时间预算；绝不调用 RmShutdown）
        try
        {
            if (!Expired())
            {
                var files = CollectCandidateFiles(targets, fileCap, Expired);
                if (files.Count > 0 && !Expired())
                    QueryRestartManager(files, locks, Expired);
            }
        }
        catch
        {
            // 非阻塞提醒服务绝不外抛异常
        }

        // 2) 运行中进程的可执行文件路径是否落在待删目录内
        try
        {
            if (!Expired())
                ScanRunningProcesses(targets, running, processPathsProvider, Expired);
        }
        catch
        {
        }

        // 3) 桌面顶层 .lnk 快捷方式指向待删目录
        try
        {
            if (!Expired())
                ScanDesktopShortcuts(targets, shortcuts, shortcutDirsProvider, Expired);
        }
        catch
        {
        }

        return new PreDeleteReminderResult(
            locks.OrderBy(s => s, StringComparer.OrdinalIgnoreCase).Take(8).ToList(),
            running.OrderBy(s => s, StringComparer.OrdinalIgnoreCase).Take(8).ToList(),
            shortcuts.OrderBy(s => s, StringComparer.OrdinalIgnoreCase).Take(8).ToList(),
            timedOut);
    }

    private static List<string> CollectCandidateFiles(List<string> targets, int maxFiles, Func<bool> expired)
    {
        var files = new List<string>(Math.Min(maxFiles, 64));
        var queue = new Queue<string>();

        foreach (var target in targets)
        {
            if (expired() || files.Count >= maxFiles) break;
            try
            {
                if (File.Exists(target))
                {
                    var attrs = File.GetAttributes(target);
                    if (!IsSkippedAttribute(attrs)) files.Add(target);
                }
                else if (Directory.Exists(target))
                {
                    var attrs = File.GetAttributes(target);
                    if (!IsSkippedAttribute(attrs)) queue.Enqueue(target);
                }
            }
            catch
            {
            }
        }

        while (queue.Count > 0 && files.Count < maxFiles && !expired())
        {
            string dir = queue.Dequeue();
            try
            {
                foreach (var f in Directory.EnumerateFiles(dir))
                {
                    if (expired() || files.Count >= maxFiles) break;
                    try
                    {
                        var attrs = File.GetAttributes(f);
                        if (!IsSkippedAttribute(attrs))
                            files.Add(f);
                    }
                    catch
                    {
                    }
                }

                if (files.Count >= maxFiles || expired()) break;

                foreach (var sub in Directory.EnumerateDirectories(dir))
                {
                    if (expired() || queue.Count + files.Count >= maxFiles * 2) break;
                    try
                    {
                        var attrs = File.GetAttributes(sub);
                        if (!IsSkippedAttribute(attrs))
                            queue.Enqueue(sub);
                    }
                    catch
                    {
                    }
                }
            }
            catch
            {
            }
        }

        return files;
    }

    private static bool IsSkippedAttribute(FileAttributes attrs)
    {
        int raw = (int)attrs;
        return (attrs & FileAttributes.ReparsePoint) != 0
            || (raw & MaxFileAttributeOffline) != 0
            || (raw & MaxFileAttributeRecallOnOpen) != 0;
    }

    private static void QueryRestartManager(List<string> files, HashSet<string> locks, Func<bool> expired)
    {
        var sessionKey = new char[CchRmSessionKey + 2];
        int rc = RmStartSession(out uint handle, 0, sessionKey);
        if (rc != RmSuccess) return;

        try
        {
            for (int offset = 0; offset < files.Count && !expired(); offset += RmBatchSize)
            {
                int count = Math.Min(RmBatchSize, files.Count - offset);
                var slice = files.GetRange(offset, count).ToArray();
                int reg = RmRegisterResources(handle, (uint)slice.Length, slice, 0, null, 0, null);
                if (reg != RmSuccess || expired()) continue;

                uint needed = 0;
                uint n = 0;
                int listRc = RmGetList(handle, out needed, ref n, null, out _);
                for (int attempt = 0; attempt < 2 && listRc == RmMoreData && needed > 0 && !expired(); attempt++)
                {
                    if (needed > 1024) break;
                    var infos = new RM_PROCESS_INFO[needed];
                    n = needed;
                    listRc = RmGetList(handle, out needed, ref n, infos, out _);
                    if (listRc == RmSuccess)
                    {
                        for (int i = 0; i < n && i < infos.Length; i++)
                        {
                            string appName = string.IsNullOrWhiteSpace(infos[i].strAppName)
                                ? "占用进程"
                                : infos[i].strAppName.Trim();
                            locks.Add(appName);
                        }
                        break;
                    }
                }
            }
        }
        finally
        {
            _ = RmEndSession(handle);
        }
    }

    private static void ScanRunningProcesses(
        List<string> targets,
        HashSet<string> running,
        Func<IEnumerable<string>>? provider,
        Func<bool> expired)
    {
        if (provider != null)
        {
            foreach (var exePath in provider())
            {
                if (expired()) break;
                if (MatchesAnyTarget(exePath, targets))
                {
                    string name = Path.GetFileName(exePath);
                    if (name.Length > 0) running.Add(name);
                }
            }
            return;
        }

        Process[] procs = Process.GetProcesses();
        try
        {
            foreach (var proc in procs)
            {
                if (expired()) break;
                try
                {
                    string? exePath = proc.MainModule?.FileName;
                    if (!string.IsNullOrWhiteSpace(exePath) && MatchesAnyTarget(exePath, targets))
                        running.Add(proc.ProcessName + ".exe");
                }
                catch
                {
                    // 系统进程/提权进程常拒接 MainModule，静默忽略
                }
            }
        }
        finally
        {
            foreach (var p in procs)
            {
                try { p.Dispose(); } catch { }
            }
        }
    }

    private static void ScanDesktopShortcuts(
        List<string> targets,
        HashSet<string> shortcuts,
        Func<IEnumerable<string>>? shortcutDirsProvider,
        Func<bool> expired)
    {
        var dirs = shortcutDirsProvider != null
            ? shortcutDirsProvider()
            : new[]
            {
                Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory),
                Environment.GetFolderPath(Environment.SpecialFolder.CommonDesktopDirectory),
            };

        foreach (var dir in dirs)
        {
            if (expired()) break;
            if (string.IsNullOrWhiteSpace(dir) || !Directory.Exists(dir)) continue;

            try
            {
                foreach (var lnk in Directory.EnumerateFiles(dir, "*.lnk", SearchOption.TopDirectoryOnly))
                {
                    if (expired()) break;
                    string? target = ShortcutNative.ResolveTarget(lnk);
                    if (!string.IsNullOrWhiteSpace(target) && MatchesAnyTarget(target, targets))
                        shortcuts.Add(Path.GetFileNameWithoutExtension(lnk));
                }
            }
            catch
            {
            }
        }
    }

    internal static bool MatchesAnyTarget(string? candidatePath, IReadOnlyList<string> normalizedTargets)
    {
        string norm = PersistentKeepStore.NormalizePath(candidatePath);
        if (norm.Length == 0) return false;

        foreach (var target in normalizedTargets)
        {
            if (string.Equals(norm, target, StringComparison.OrdinalIgnoreCase))
                return true;
            if (norm.Length > target.Length
                && norm[target.Length] == '\\'
                && norm.StartsWith(target, StringComparison.OrdinalIgnoreCase))
            {
                return true;
            }
        }

        return false;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct RM_UNIQUE_PROCESS
    {
        public int dwProcessId;
        public ComTypes.FILETIME ProcessStartTime;
    }

    private enum RM_APP_TYPE
    {
        RmUnknownApp = 0,
        RmMainWindow = 1,
        RmOtherWindow = 2,
        RmService = 3,
        RmExplorer = 4,
        RmConsole = 5,
        RmCritical = 1000,
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct RM_PROCESS_INFO
    {
        public RM_UNIQUE_PROCESS Process;

        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = CchRmMaxAppName + 1)]
        public string strAppName;

        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = CchRmMaxSvcName + 1)]
        public string strServiceShortName;

        public RM_APP_TYPE ApplicationType;
        public uint AppStatus;
        public uint TSSessionId;

        [MarshalAs(UnmanagedType.Bool)]
        public bool bRestartable;
    }

    [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern int RmStartSession(out uint pSessionHandle, int dwSessionFlags, [Out] char[] strSessionKey);

    [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern int RmRegisterResources(
        uint pSessionHandle,
        uint nFiles,
        string[]? rgsFileNames,
        uint nApplications,
        RM_UNIQUE_PROCESS[]? rgApplications,
        uint nServices,
        string[]? rgsServiceNames);

    [DllImport("rstrtmgr.dll", ExactSpelling = true)]
    private static extern int RmGetList(
        uint dwSessionHandle,
        out uint pnProcInfoNeeded,
        ref uint pnProcInfo,
        [In, Out] RM_PROCESS_INFO[]? rgAffectedApps,
        out uint lpdwRebootReasons);

    [DllImport("rstrtmgr.dll", ExactSpelling = true)]
    private static extern int RmEndSession(uint pSessionHandle);
}
