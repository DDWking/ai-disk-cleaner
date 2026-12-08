using System.Diagnostics;
using System.Collections.Concurrent;
using System.Diagnostics.CodeAnalysis;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Xml;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Graph;
using AiDiskCleaner.Native;
using Microsoft.Data.Sqlite;
using Microsoft.Win32;

namespace AiDiskCleaner.Core.Scan;

/// <summary>
/// Indexed lookup structure built over collected <see cref="LiveAnchorRecord"/> entries
/// for O(1)/O(depth) path matching, ghost registry inspection, and running-process directory checks.
/// </summary>
public sealed class LiveAnchorMap
{
    private readonly Dictionary<string, LiveAnchorRecord> _byNormalizedInstallPath;
    private readonly Dictionary<string, LiveAnchorRecord> _byNormalizedExePath;

    private LiveAnchorMap(
        IReadOnlyList<LiveAnchorRecord> anchors,
        Dictionary<string, LiveAnchorRecord> byNormalizedInstallPath,
        Dictionary<string, LiveAnchorRecord> byNormalizedExePath,
        IReadOnlyList<LiveAnchorRecord> ghostEntries,
        IReadOnlySet<string> activeProcessDirectories)
    {
        Anchors = anchors;
        _byNormalizedInstallPath = byNormalizedInstallPath;
        _byNormalizedExePath = byNormalizedExePath;
        ByNormalizedInstallPath = byNormalizedInstallPath;
        GhostEntries = ghostEntries;
        ActiveProcessDirectories = activeProcessDirectories;
    }

    public IReadOnlyList<LiveAnchorRecord> Anchors { get; }
    public IReadOnlyDictionary<string, LiveAnchorRecord> ByNormalizedInstallPath { get; }
    public IReadOnlyList<LiveAnchorRecord> GhostEntries { get; }
    public IReadOnlySet<string> ActiveProcessDirectories { get; }

    public static LiveAnchorMap Build(IReadOnlyList<LiveAnchorRecord> anchors)
    {
        ArgumentNullException.ThrowIfNull(anchors);

        var byInstall = new Dictionary<string, LiveAnchorRecord>(StringComparer.OrdinalIgnoreCase);
        var byExe = new Dictionary<string, LiveAnchorRecord>(StringComparer.OrdinalIgnoreCase);
        var ghosts = new List<LiveAnchorRecord>();
        var activeDirs = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        foreach (var anchor in anchors)
        {
            if (anchor.IsGhostRegistry)
            {
                ghosts.Add(anchor);
            }

            string normInstall = NormalizePath(anchor.InstallPath);
            if (normInstall.Length > 0 && !IsBareDriveRoot(normInstall))
            {
                if (!byInstall.TryGetValue(normInstall, out var existing) ||
                    ShouldPreferAnchor(anchor, existing))
                {
                    byInstall[normInstall] = anchor;
                }
            }

            string normExe = NormalizePath(anchor.ExecutablePath);
            if (normExe.Length > 0)
            {
                if (!byExe.TryGetValue(normExe, out var existingExe) ||
                    ShouldPreferAnchor(anchor, existingExe))
                {
                    byExe[normExe] = anchor;
                }

                if (anchor.IsRunning)
                {
                    string? exeDir = Path.GetDirectoryName(normExe);
                    string normExeDir = NormalizePath(exeDir);
                    if (normExeDir.Length > 0 && !IsBareDriveRoot(normExeDir))
                    {
                        activeDirs.Add(normExeDir);
                    }
                }
            }
        }

        return new LiveAnchorMap(
            anchors,
            byInstall,
            byExe,
            ghosts,
            activeDirs);
    }

    /// <summary>
    /// Matches a canonical file or directory path against indexed anchor install roots
    /// (exact or closest ancestor directory) or exact executable paths.
    /// </summary>
    public bool TryMatchPath(string canonicalPath, [NotNullWhen(true)] out LiveAnchorRecord? anchor)
    {
        anchor = null;
        string norm = NormalizePath(canonicalPath);
        if (norm.Length == 0)
        {
            return false;
        }

        // Check exact executable match FIRST so distinct executables in a shared install folder match accurately
        if (_byNormalizedExePath.TryGetValue(norm, out anchor))
        {
            return true;
        }

        string? probe = norm;
        while (!string.IsNullOrEmpty(probe))
        {
            if (_byNormalizedInstallPath.TryGetValue(probe, out anchor))
            {
                return true;
            }

            string? parent = Path.GetDirectoryName(probe);
            if (string.IsNullOrEmpty(parent) || string.Equals(parent, probe, StringComparison.OrdinalIgnoreCase))
            {
                break;
            }

            probe = NormalizePath(parent);
            if (IsBareDriveRoot(probe))
            {
                break;
            }
        }

        return false;
    }

    public static string NormalizePath(string? path)
    {
        if (string.IsNullOrWhiteSpace(path))
        {
            return string.Empty;
        }

        string s = path.Trim().Trim('"').Trim();
        if (s.Length == 0)
        {
            return string.Empty;
        }

        if (s.StartsWith(@"\\?\UNC\", StringComparison.OrdinalIgnoreCase))
        {
            s = @"\\" + s[8..];
        }
        else if (s.StartsWith(@"\\?\", StringComparison.Ordinal))
        {
            s = s[4..];
        }

        s = s.Replace('/', '\\');

        if (s.Length >= 3 && char.IsAsciiLetter(s[0]) && s[1] == ':' && s[2] == '\\' &&
            (s.Contains("..", StringComparison.Ordinal) || s.Contains(@"\.\", StringComparison.Ordinal) ||
             s.EndsWith(@"\.", StringComparison.Ordinal)))
        {
            try
            {
                s = Path.GetFullPath(s);
            }
            catch (Exception ex) when (ex is ArgumentException or NotSupportedException or PathTooLongException)
            {
                return string.Empty;
            }
        }

        if (s.Length == 2 && char.IsAsciiLetter(s[0]) && s[1] == ':')
        {
            return char.ToUpperInvariant(s[0]) + @":\";
        }

        if (s.Length == 3 && char.IsAsciiLetter(s[0]) && s[1] == ':' && s[2] == '\\')
        {
            return char.ToUpperInvariant(s[0]) + @":\";
        }

        if (s.StartsWith(@"\\", StringComparison.Ordinal))
        {
            return @"\\" + s[2..].TrimEnd('\\');
        }

        return s.TrimEnd('\\');
    }

    internal static IEnumerable<string> EnumerateCanonicalLocalRoots(IEnumerable<LiveAnchorRecord> anchors)
    {
        foreach (var anchor in anchors)
        {
            if (anchor.IsGhostRegistry) continue;

            string install = NormalizePath(anchor.InstallPath);
            if (!IsBareDriveRoot(install) &&
                UnifiedPathGuard.TryNormalizeLocalWindowsPath(install, out string canonicalInstall, out _, out _))
                yield return canonicalInstall;

            string exe = NormalizePath(anchor.ExecutablePath);
            if (UnifiedPathGuard.TryNormalizeLocalWindowsPath(exe, out string canonicalExe, out _, out _))
                yield return canonicalExe;
        }
    }

    private static bool IsBareDriveRoot(string normalizedPath)
    {
        return normalizedPath.Length == 3 &&
               char.IsAsciiLetter(normalizedPath[0]) &&
               normalizedPath[1] == ':' &&
               normalizedPath[2] == '\\';
    }

    private static bool ShouldPreferAnchor(LiveAnchorRecord candidate, LiveAnchorRecord existing)
    {
        int candScore = AnchorPriority(candidate);
        int existScore = AnchorPriority(existing);
        if (candScore != existScore)
        {
            return candScore > existScore;
        }

        if (candidate.IsRunning != existing.IsRunning)
        {
            return candidate.IsRunning;
        }

        return !string.IsNullOrEmpty(candidate.Version) && string.IsNullOrEmpty(existing.Version);
    }

    private static int AnchorPriority(LiveAnchorRecord anchor)
    {
        int basePriority = anchor.Kind switch
        {
            AnchorKind.Win32RegistryUninstall => anchor.IsGhostRegistry ? 45 : 60,
            AnchorKind.StoreAppx => 55,
            AnchorKind.PackageManager => 50,
            AnchorKind.WindowsServiceOrTask => 40,
            AnchorKind.ShellShortcut => 30,
            AnchorKind.RunningProcess => 20,
            _ => 10,
        };

        return basePriority;
    }

    internal static bool AllowsCleanupInsideActiveAnchor(RuleEvaluationMatch? match, LiveAnchorRecord? anchor)
    {
        if (match is null || (!match.IsSafeSubMatch && !match.DirectDeleteEligible))
            return false;
        if (anchor is null)
            return true;

        string normInstall = NormalizePath(anchor.InstallPath);
        if (normInstall.Length == 0 || IsBareDriveRoot(normInstall))
            return false;

        string ruleScopeRoot = NormalizePath(match.MatchedEffectivePath ?? match.MatchedAnchorRootPath);
        if (ruleScopeRoot.Length == 0)
            return false;

        bool isInstallOrDescendant = ruleScopeRoot.Equals(normInstall, StringComparison.OrdinalIgnoreCase)
            || ruleScopeRoot.StartsWith(normInstall + "\\", StringComparison.OrdinalIgnoreCase);
        if (!isInstallOrDescendant)
            return false;

        if (ruleScopeRoot.Equals(normInstall, StringComparison.OrdinalIgnoreCase))
            return match.IsSafeSubMatch;

        return true;
    }
}

/// <summary>
/// Sub-200ms 6-channel live system anchor collector (Win32 Uninstall, Store Appx, Package Managers,
/// Running Processes, Windows Services/Tasks/Run, Shell Shortcuts) without launching external processes or COM STA.
/// </summary>
public sealed class LiveAnchorCollector : ILiveAnchorCollector
{
    public sealed record ChannelStatus(string Channel, bool IsComplete, int RecordCount);
    public IReadOnlyList<ChannelStatus> LastCollectionStatus { get; private set; } = [];

    internal sealed class ChannelBuffer
    {
        private readonly ConcurrentQueue<LiveAnchorRecord> _records = new();
        private volatile bool _complete;
        internal bool IsComplete => _complete;
        internal IReadOnlyList<LiveAnchorRecord> Snapshot() => _records.ToArray();
        internal IReadOnlyList<LiveAnchorRecord> Snapshot(out bool complete)
        {
            complete = _complete;
            return Snapshot();
        }
        internal IReadOnlyList<LiveAnchorRecord> Run(Action<Action<LiveAnchorRecord>> collect, CancellationToken budget, CancellationToken caller)
        {
            try
            {
                caller.ThrowIfCancellationRequested();
                collect(_records.Enqueue);
                _complete = !budget.IsCancellationRequested;
            }
            catch (OperationCanceledException) when (caller.IsCancellationRequested) { throw; }
            catch { /* Keep records already published by this channel. */ }
            return Snapshot();
        }
    }
    private const uint ProcessQueryLimitedInformation = 0x1000u;
    private const uint FileAttributeRecallOnOpen = 0x00040000u;
    private const uint FileAttributeRecallOnDataAccess = 0x00400000u;
    private const uint ScManagerEnumerateService = 0x0004u;
    private const uint ServiceWin32 = 0x00000030u;
    private const uint ServiceActive = 0x00000001u;
    private const uint ScEnumProcessInfo = 0u;
    private const int ErrorMoreData = 234;
    private const int MaxTaskXmlFiles = 250;
    private const int MaxShortcutFiles = 300;
    private const int MaxTaskXmlBytes = 256 * 1024;
    private const int DefaultCollectionDeadlineMs = 180;

    private readonly int _collectionDeadlineMs;
    private readonly object _bgCacheLock = new();
    private IReadOnlyList<LiveAnchorRecord> _cachedSlowChannelAnchors = Array.Empty<LiveAnchorRecord>();

    public LiveAnchorCollector(int collectionDeadlineMs = DefaultCollectionDeadlineMs)
    {
        _collectionDeadlineMs = Math.Clamp(collectionDeadlineMs, 50, 5000);
    }

    private static readonly string[] KnownBinaryExtensions =
    {
        ".exe", ".msi", ".dll", ".ico", ".bat", ".cmd", ".com", ".ps1", ".vbs", ".msc",
    };

    private static readonly HashSet<string> ExecutableShortcutExtensions = new(StringComparer.OrdinalIgnoreCase)
    {
        ".exe", ".bat", ".cmd", ".com", ".ps1", ".msc",
    };

    private static readonly HashSet<string> SystemHostExecutables = new(StringComparer.OrdinalIgnoreCase)
    {
        "msiexec.exe",
        "rundll32.exe",
        "cmd.exe",
        "powershell.exe",
        "pwsh.exe",
        "control.exe",
        "explorer.exe",
        "regsvr32.exe",
        "svchost.exe",
        "conhost.exe",
        "dllhost.exe",
        "taskhostw.exe",
    };

    private static readonly Lazy<HashSet<string>> SharedSystemOrContainerDirs = new(BuildSharedSystemDirs);

    public string Name => "V4LiveAnchorCollector";

    [DllImport("advapi32.dll", EntryPoint = "OpenSCManagerW", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern IntPtr OpenSCManagerW(string? lpMachineName, string? lpDatabaseName, uint dwDesiredAccess);

    [DllImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CloseServiceHandle(IntPtr hSCObject);

    [DllImport("advapi32.dll", EntryPoint = "EnumServicesStatusExW", SetLastError = true, CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool EnumServicesStatusExW(
        IntPtr hSCManager,
        uint infoLevel,
        uint dwServiceType,
        uint dwServiceState,
        IntPtr lpServices,
        uint cbBufSize,
        out uint pcbBytesNeeded,
        out uint lpServicesReturned,
        ref uint lpResumeHandle,
        string? pszGroupName);

    [StructLayout(LayoutKind.Sequential)]
    private struct EnumServiceStatusProcess
    {
        public IntPtr lpServiceName;
        public IntPtr lpDisplayName;
        public uint dwServiceType;
        public uint dwCurrentState;
        public uint dwControlsAccepted;
        public uint dwWin32ExitCode;
        public uint dwServiceSpecificExitCode;
        public uint dwCheckPoint;
        public uint dwWaitHint;
        public uint dwProcessId;
        public uint dwServiceFlags;
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr OpenProcess(
        uint dwDesiredAccess,
        [MarshalAs(UnmanagedType.Bool)] bool bInheritHandle,
        int dwProcessId);

    [DllImport("kernel32.dll", EntryPoint = "QueryFullProcessImageNameW", SetLastError = true, CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool QueryFullProcessImageNameW(
        IntPtr hProcess,
        uint dwFlags,
        [Out] char[] lpExeName,
        ref uint lpdwSize);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CloseHandle(IntPtr hObject);

    public async Task<IReadOnlyList<LiveAnchorRecord>> CollectAnchorsAsync(CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();

        if (!OperatingSystem.IsWindows())
        {
            return Array.Empty<LiveAnchorRecord>();
        }

        // Enforce sub-200ms contract deadline for disk-heavy channels while fast registry/process/SCM channels complete immediately
        using var deadlineCts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        deadlineCts.CancelAfter(_collectionDeadlineMs);
        CancellationToken budgetToken = deadlineCts.Token;
        var registryChannel = new ChannelBuffer();
        var storeChannel = new ChannelBuffer();
        var servicesChannel = new ChannelBuffer();
        var processesChannel = new ChannelBuffer();

        var fastTasks = new[]
        {
            Task.Run(() => registryChannel.Run(add => CollectWin32RegistryUninstall(add, budgetToken), budgetToken, ct), CancellationToken.None),
            Task.Run(() => storeChannel.Run(add => CollectStoreAppx(add, budgetToken), budgetToken, ct), CancellationToken.None),
            Task.Run(() => processesChannel.Run(add => CollectRunningProcesses(add, budgetToken), budgetToken, ct), CancellationToken.None),
            Task.Run(() => servicesChannel.Run(add => CollectWindowsServicesAndRunKeys(add, budgetToken), budgetToken, ct), CancellationToken.None),
        };

        // Slow disk-bound channels run with a background-safe token so if they exceed the 180ms deadline,
        // partial results return immediately and full results warm the background cache for the next call.
        var slowTasks = new[]
        {
            Task.Run(() => SafeCollect(() => CollectPackageManagers(ct), ct), CancellationToken.None),
            Task.Run(() => SafeCollect(() => CollectScheduledTaskXmls(ct), ct), CancellationToken.None),
            Task.Run(() => SafeCollect(() => CollectShellShortcuts(ct), ct), CancellationToken.None),
        };

        var allTasks = fastTasks.Concat(slowTasks).ToArray();
        Task allDone = Task.WhenAll(allTasks);
        await Task.WhenAny(allDone, Task.Delay(_collectionDeadlineMs, ct)).ConfigureAwait(false);

        ct.ThrowIfCancellationRequested();
        if (!allDone.IsCompleted) deadlineCts.Cancel();

        // Give the process channel a short grace period; a slow process query must not discard other channels.
        if (!fastTasks[2].IsCompleted)
        {
            try { await fastTasks[2].WaitAsync(TimeSpan.FromMilliseconds(150), ct).ConfigureAwait(false); }
            catch (TimeoutException) { }
        }

        var collectedChannels = new List<IReadOnlyList<LiveAnchorRecord>>(allTasks.Length + 1);
        collectedChannels.Add(registryChannel.Snapshot(out bool registryComplete));
        collectedChannels.Add(storeChannel.Snapshot(out bool storeComplete));
        collectedChannels.Add(processesChannel.Snapshot(out bool processesComplete));
        collectedChannels.Add(servicesChannel.Snapshot(out bool servicesComplete));
        LastCollectionStatus = [
            new("Win32RegistryUninstall", registryComplete, collectedChannels[0].Count),
            new("StoreAppx", storeComplete, collectedChannels[1].Count),
            new("WindowsServicesAndRunKeys", servicesComplete, collectedChannels[^1].Count),
            new("RunningProcesses", processesComplete, collectedChannels[2].Count),
            new("PackageManagers", slowTasks[0].IsCompletedSuccessfully, slowTasks[0].IsCompletedSuccessfully ? slowTasks[0].Result.Count : 0),
            new("ScheduledTasks", slowTasks[1].IsCompletedSuccessfully, slowTasks[1].IsCompletedSuccessfully ? slowTasks[1].Result.Count : 0),
            new("ShellShortcuts", slowTasks[2].IsCompletedSuccessfully, slowTasks[2].IsCompletedSuccessfully ? slowTasks[2].Result.Count : 0),
        ];

        bool allSlowCompleted = true;
        var slowCompletedItems = new List<LiveAnchorRecord>();
        foreach (var t in slowTasks)
        {
            if (t.IsCompletedSuccessfully)
            {
                collectedChannels.Add(t.Result);
                slowCompletedItems.AddRange(t.Result);
            }
            else
            {
                allSlowCompleted = false;
            }
        }

        if (allSlowCompleted)
        {
            lock (_bgCacheLock)
            {
                _cachedSlowChannelAnchors = slowCompletedItems;
            }
        }
        else
        {
            // Merge previously warmed slow-channel cache if available and refresh asynchronously in background
            IReadOnlyList<LiveAnchorRecord> cached;
            lock (_bgCacheLock)
            {
                cached = _cachedSlowChannelAnchors;
            }

            if (cached.Count > 0)
            {
                collectedChannels.Add(cached);
            }

            _ = Task.WhenAll(slowTasks).ContinueWith(t =>
            {
                if (t.Status == TaskStatus.RanToCompletion)
                {
                    var refreshed = new List<LiveAnchorRecord>();
                    foreach (var batch in t.Result)
                    {
                        refreshed.AddRange(batch);
                    }

                    lock (_bgCacheLock)
                    {
                        _cachedSlowChannelAnchors = refreshed;
                    }
                }
            }, TaskScheduler.Default);
        }

        return MergeChannels(collectedChannels);
    }

    public Task<IReadOnlyList<LiveAnchorRecord>> CollectAnchorsStrictlyAsync(CancellationToken ct, int timeoutMs = 15000)
        => RunStrictChannelsAsync(CreateStrictChannels(), ct, timeoutMs, status => LastCollectionStatus = status);

    internal static IReadOnlyList<(string Name, Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>> Collect)> CreateStrictChannels()
    {
        return [
            Channel("Win32RegistryUninstall", (add, ct) => CollectWin32RegistryUninstall(add, ct, strict: true)),
            Channel("StoreAppx", (add, ct) => CollectStoreAppx(add, ct, strict: true)),
            Channel("RunningProcesses", CollectRunningProcesses),
            Channel("WindowsServicesAndRunKeys", (add, ct) => CollectWindowsServicesAndRunKeys(add, ct, strict: true)),
            ("PackageManagers", ct => Task.Run(() => CollectPackageManagers(ct, strict: true), ct)),
            ("ScheduledTasks", ct => Task.Run(() => CollectScheduledTaskXmls(ct, strict: true), ct)),
            ("ShellShortcuts", ct => Task.Run(() => CollectShellShortcuts(ct, strict: true), ct)),
        ];

        static (string, Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>>) Channel(
            string name, Action<Action<LiveAnchorRecord>, CancellationToken> collect)
            => (name, ct => Task.Run<IReadOnlyList<LiveAnchorRecord>>(() =>
            {
                var records = new List<LiveAnchorRecord>();
                collect(records.Add, ct);
                return records;
            }, ct));
    }

    internal static async Task<IReadOnlyList<LiveAnchorRecord>> RunStrictChannelsAsync(
        IReadOnlyList<(string Name, Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>> Collect)> channels,
        CancellationToken ct, int timeoutMs = 15000, Action<IReadOnlyList<ChannelStatus>>? reportStatus = null)
    {
        ct.ThrowIfCancellationRequested();
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(timeoutMs);
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(ct);
        deadline.CancelAfter(timeoutMs);
        CancellationToken token = deadline.Token;
        var tasks = channels.Select(async channel =>
        {
            var records = await channel.Collect(token).ConfigureAwait(false);
            token.ThrowIfCancellationRequested();
            return records;
        }).ToArray();
        Task all = Task.WhenAll(tasks);
        try
        {
            await all.WaitAsync(token).ConfigureAwait(false);
            return MergeChannels(tasks.Select(t => t.Result));
        }
        catch (Exception ex)
        {
            deadline.Cancel();
            // Observe late failures from OS calls that cannot be interrupted by cancellation.
            _ = all.ContinueWith(t => { _ = t.Exception; }, CancellationToken.None,
                TaskContinuationOptions.OnlyOnFaulted | TaskContinuationOptions.ExecuteSynchronously, TaskScheduler.Default);
            ct.ThrowIfCancellationRequested();
            string incomplete = string.Join("; ", channels.Select((channel, i) => (channel.Name, Task: tasks[i]))
                .Where(c => !c.Task.IsCompletedSuccessfully)
                .Select(c => $"{c.Name}: {c.Task.Exception?.GetBaseException().Message ?? c.Task.Status.ToString()}"));
            throw new InvalidOperationException("Live anchor collection did not complete every channel: " + incomplete, ex);
        }
        finally
        {
            reportStatus?.Invoke(channels.Select((channel, i) => new ChannelStatus(channel.Name,
                tasks[i].IsCompletedSuccessfully, tasks[i].IsCompletedSuccessfully ? tasks[i].Result.Count : 0)).ToArray());
        }
    }

    private static IReadOnlyList<LiveAnchorRecord> MergeChannels(IEnumerable<IReadOnlyList<LiveAnchorRecord>> collectedChannels)
    {
        // Build running process lookup from Channel (d)
        var runningExePaths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var channel in collectedChannels)
        {
            foreach (var item in channel)
            {
                if (!item.IsRunning || item.Kind != AnchorKind.RunningProcess || string.IsNullOrWhiteSpace(item.ExecutablePath))
                {
                    continue;
                }

                string normExe = LiveAnchorMap.NormalizePath(item.ExecutablePath);
                if (normExe.Length > 0)
                {
                    runningExePaths.Add(normExe);
                }
            }
        }

        var deduplicated = new Dictionary<string, LiveAnchorRecord>(StringComparer.Ordinal);
        foreach (var channel in collectedChannels)
        {
            foreach (var item in channel)
            {
                LiveAnchorRecord enriched = item;
                // Do NOT infer service/scheduled-task activity from shared host processes (e.g. svchost.exe)
                if (!enriched.IsRunning &&
                    enriched.Kind != AnchorKind.WindowsServiceOrTask &&
                    IsMatchedToRunningProcess(enriched, runningExePaths))
                {
                    enriched = enriched with { IsRunning = true };
                }

                string anchorId = ComputeDeterministicAnchorId(enriched);
                LiveAnchorRecord finalRecord = enriched with { AnchorId = anchorId };

                if (deduplicated.TryGetValue(anchorId, out var existing))
                {
                    if (finalRecord.IsRunning && !existing.IsRunning)
                    {
                        deduplicated[anchorId] = existing with { IsRunning = true };
                    }
                }
                else
                {
                    deduplicated[anchorId] = finalRecord;
                }
            }
        }

        return deduplicated.Values.ToList();
    }

    /// <summary>
    /// Extracts the executable or icon file path from a registry command line, DisplayIcon,
    /// service ImagePath, or task Command string, handling quotes, resource indices (,0), and arguments.
    /// </summary>
    public static string? ExtractExecutablePath(string? commandOrIcon)
    {
        if (string.IsNullOrWhiteSpace(commandOrIcon))
        {
            return null;
        }

        string s = commandOrIcon.Trim();
        if (s.StartsWith("http://", StringComparison.OrdinalIgnoreCase) ||
            s.StartsWith("https://", StringComparison.OrdinalIgnoreCase) ||
            s.StartsWith("ms-", StringComparison.OrdinalIgnoreCase))
        {
            return null;
        }

        if (s.StartsWith(@"\??\", StringComparison.Ordinal))
        {
            s = s[4..].TrimStart();
        }
        else if (s.StartsWith(@"\SystemRoot\", StringComparison.OrdinalIgnoreCase))
        {
            s = "%SystemRoot%\\" + s[12..];
        }

        s = Environment.ExpandEnvironmentVariables(s).Trim();
        if (s.Length == 0)
        {
            return null;
        }

        string candidate;
        if (s[0] == '"')
        {
            int closeQuote = s.IndexOf('"', 1);
            if (closeQuote <= 1)
            {
                return null;
            }

            candidate = s[1..closeQuote].Trim();
        }
        else
        {
            candidate = ExtractUnquotedExecutable(s);
        }

        candidate = StripTrailingResourceIndex(candidate).Trim().Trim('"');
        if (candidate.Length == 0)
        {
            return null;
        }

        if (candidate.StartsWith(@"System32\", StringComparison.OrdinalIgnoreCase) ||
            candidate.StartsWith(@"SysWOW64\", StringComparison.OrdinalIgnoreCase))
        {
            string winDir = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
            if (!string.IsNullOrWhiteSpace(winDir))
            {
                candidate = Path.Combine(winDir, candidate);
            }
        }

        return candidate;
    }

    /// <summary>
    /// Determines whether an uninstall registry entry is a broken ghost record:
    /// true when it specifies a concrete InstallLocation or non-system-host binary target
    /// in DisplayIcon / UninstallString and none of those targets exist on disk.
    /// Pure msiexec/rundll32 entries with no InstallLocation or DisplayIcon return false.
    /// </summary>
    public static bool EvaluateGhostStatus(
        string? installLocation,
        string? displayIcon,
        string? uninstallString,
        Func<string, bool> directoryExists,
        Func<string, bool> fileExists)
    {
        ArgumentNullException.ThrowIfNull(directoryExists);
        ArgumentNullException.ThrowIfNull(fileExists);

        bool hasConcreteTarget = false;
        bool anyTargetExists = false;

        string? normalizedInstallLoc = NormalizeConcreteRootedPath(installLocation);
        if (normalizedInstallLoc != null)
        {
            hasConcreteTarget = true;
            if (SafeCheck(directoryExists, normalizedInstallLoc))
            {
                anyTargetExists = true;
            }
        }

        string? iconPath = ExtractConcreteNonHostBinary(displayIcon);
        if (iconPath != null)
        {
            hasConcreteTarget = true;
            if (SafeCheck(fileExists, iconPath))
            {
                anyTargetExists = true;
            }
        }

        string? uninstallPath = ExtractConcreteNonHostBinary(uninstallString);
        if (uninstallPath != null)
        {
            hasConcreteTarget = true;
            if (SafeCheck(fileExists, uninstallPath))
            {
                anyTargetExists = true;
            }
        }

        return hasConcreteTarget && !anyTargetExists;
    }

    private static IReadOnlyList<LiveAnchorRecord> SafeCollect(
        Func<IReadOnlyList<LiveAnchorRecord>> collector,
        CancellationToken callerCt)
    {
        try
        {
            return collector();
        }
        catch (OperationCanceledException) when (callerCt.IsCancellationRequested)
        {
            throw;
        }
        catch
        {
            return Array.Empty<LiveAnchorRecord>();
        }
    }

    // =========================================================================
    // Channel (a): Win32 Registry Uninstall
    // =========================================================================

    private static void CollectWin32RegistryUninstall(Action<LiveAnchorRecord> add, CancellationToken ct, bool strict = false)
    {
        const string uninstallSubKey = @"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
        var roots = new (RegistryHive Hive, RegistryView View)[]
        {
            (RegistryHive.LocalMachine, RegistryView.Registry64),
            (RegistryHive.LocalMachine, RegistryView.Registry32),
            (RegistryHive.CurrentUser, RegistryView.Registry64),
            (RegistryHive.CurrentUser, RegistryView.Registry32),
        };

        var seenSourceKeys = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        foreach (var (hive, view) in roots)
        {
            ct.ThrowIfCancellationRequested();
            try
            {
                using var baseKey = RegistryKey.OpenBaseKey(hive, view);
                using var uninstallKey = baseKey.OpenSubKey(uninstallSubKey, writable: false);
                if (uninstallKey == null)
                {
                    continue;
                }

                foreach (string subKeyName in uninstallKey.GetSubKeyNames())
                {
                    ct.ThrowIfCancellationRequested();
                    try
                    {
                        using var subKey = uninstallKey.OpenSubKey(subKeyName, writable: false);
                        if (subKey == null)
                        {
                            continue;
                        }

                        string viewTag = view == RegistryView.Registry32 ? "[Reg32] " : "[Reg64] ";
                        string sourceKey = viewTag + subKey.Name;
                        if (!seenSourceKeys.Add(sourceKey))
                        {
                            continue;
                        }

                        string? displayName = ReadRegistryString(subKey, "DisplayName");
                        if (string.IsNullOrWhiteSpace(displayName))
                        {
                            continue;
                        }

                        string? publisher = ReadRegistryString(subKey, "Publisher");
                        string? version = ReadRegistryString(subKey, "DisplayVersion");
                        string? rawInstallLocation = ReadRegistryString(subKey, "InstallLocation");
                        string? displayIcon = ReadRegistryString(subKey, "DisplayIcon");
                        string? uninstallString = ReadRegistryString(subKey, "UninstallString");
                        string? quietUninstallString = ReadRegistryString(subKey, "QuietUninstallString");
                        long? estimatedSizeBytes = ReadRegistryEstimatedSizeBytes(subKey);

                        bool isGhost = EvaluateGhostStatus(
                            rawInstallLocation,
                            displayIcon,
                            uninstallString,
                            Directory.Exists,
                            File.Exists);

                        string? iconExe = ExtractConcreteNonHostBinary(displayIcon);
                        string? executablePath = iconExe != null &&
                                                 iconExe.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)
                            ? LiveAnchorMap.NormalizePath(iconExe)
                            : null;

                        string? installPath = NormalizeNonSharedDir(rawInstallLocation);
                        if (installPath == null && executablePath != null)
                        {
                            string? exeDir = Path.GetDirectoryName(executablePath);
                            if (!IsWindowsInstallerCacheDir(exeDir))
                            {
                                installPath = NormalizeNonSharedDir(exeDir);
                            }
                        }

                        add(new LiveAnchorRecord(
                            AnchorId: string.Empty,
                            Kind: AnchorKind.Win32RegistryUninstall,
                            DisplayName: displayName,
                            Publisher: publisher,
                            Version: version,
                            InstallPath: installPath,
                            ExecutablePath: executablePath,
                            UninstallCommand: uninstallString,
                            QuietUninstallCommand: quietUninstallString,
                            EstimatedSizeBytes: estimatedSizeBytes,
                            IsRunning: false,
                            IsGhostRegistry: isGhost,
                            SourceKeyOrPath: sourceKey));
                    }
                    catch (OperationCanceledException)
                    {
                        throw;
                    }
                    catch
                    {
                        // Skip restricted or malformed individual subkey.
                    }
                }
            }
            catch (OperationCanceledException)
            {
                throw;
            }
            catch when (!strict)
            {
                // Skip inaccessible registry root.
            }
        }

    }

    // =========================================================================
    // Channel (b): Store Appx (direct Registry + %LOCALAPPDATA%\Packages)
    // =========================================================================

    private static void CollectStoreAppx(Action<LiveAnchorRecord> add, CancellationToken ct, bool strict = false)
    {
        var seenPackages = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        // Map PackageFamilyName -> %LOCALAPPDATA%\Packages\<PackageFamilyName>
        var localPackagesByFamily = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        string localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        if (!string.IsNullOrWhiteSpace(localAppData))
        {
            string packagesRoot = Path.Combine(localAppData, "Packages");
            if (DirectoryExistsForCollection(packagesRoot, strict))
            {
                try
                {
                    foreach (string dir in Directory.EnumerateDirectories(packagesRoot))
                    {
                        ct.ThrowIfCancellationRequested();
                        string familyName = Path.GetFileName(dir);
                        if (!string.IsNullOrWhiteSpace(familyName))
                        {
                            localPackagesByFamily[familyName] = LiveAnchorMap.NormalizePath(dir);
                        }
                    }
                }
                catch (OperationCanceledException)
                {
                    throw;
                }
                catch when (!strict)
                {
                    // Ignore restricted directory enumeration.
                }
            }
        }

        // 1. HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages
        const string hkcuAppxPath =
            @"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
        try
        {
            using var hkcuPackages = Registry.CurrentUser.OpenSubKey(hkcuAppxPath, writable: false);
            if (hkcuPackages != null)
            {
                foreach (string fullName in hkcuPackages.GetSubKeyNames())
                {
                    ct.ThrowIfCancellationRequested();
                    if (!seenPackages.Add(fullName))
                    {
                        continue;
                    }

                    try
                    {
                        using var pkgKey = hkcuPackages.OpenSubKey(fullName, writable: false);
                        if (pkgKey == null)
                        {
                            continue;
                        }

                        var (parsedName, parsedVersion, familyName) = ParseAppxPackageFullName(fullName);
                        string? rawDisplayName = ReadRegistryString(pkgKey, "DisplayName");
                        string displayName = IsFriendlyDisplayName(rawDisplayName)
                            ? rawDisplayName
                            : parsedName;

                        string? rootFolder = NormalizeNonSharedDir(ReadRegistryString(pkgKey, "PackageRootFolder"));
                        if (rootFolder == null &&
                            familyName != null &&
                            localPackagesByFamily.TryGetValue(familyName, out var localPkgDir))
                        {
                            rootFolder = localPkgDir;
                        }

                        add(new LiveAnchorRecord(
                            AnchorId: string.Empty,
                            Kind: AnchorKind.StoreAppx,
                            DisplayName: displayName,
                            Publisher: null,
                            Version: parsedVersion,
                            InstallPath: rootFolder,
                            ExecutablePath: null,
                            UninstallCommand: null,
                            QuietUninstallCommand: null,
                            EstimatedSizeBytes: null,
                            IsRunning: false,
                            IsGhostRegistry: false,
                            SourceKeyOrPath: pkgKey.Name));
                    }
                    catch (OperationCanceledException)
                    {
                        throw;
                    }
                    catch
                    {
                        // Skip restricted subkey.
                    }
                }
            }
        }
        catch (OperationCanceledException)
        {
            throw;
        }
        catch when (!strict)
        {
            // Ignore HKCU Appx errors.
        }

        // 2. HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Appx\AppxAllUserStore\Applications
        const string hklmAppxPath =
            @"SOFTWARE\Microsoft\Windows\CurrentVersion\Appx\AppxAllUserStore\Applications";
        try
        {
            using var baseKey = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64);
            using var hklmApps = baseKey.OpenSubKey(hklmAppxPath, writable: false);
            if (hklmApps != null)
            {
                foreach (string fullName in hklmApps.GetSubKeyNames())
                {
                    ct.ThrowIfCancellationRequested();
                    if (!seenPackages.Add(fullName))
                    {
                        continue;
                    }

                    try
                    {
                        using var appKey = hklmApps.OpenSubKey(fullName, writable: false);
                        if (appKey == null)
                        {
                            continue;
                        }

                        var (parsedName, parsedVersion, familyName) = ParseAppxPackageFullName(fullName);
                        string? manifestOrRoot = ReadRegistryString(appKey, "Path");
                        string? installPath = null;
                        if (!string.IsNullOrWhiteSpace(manifestOrRoot))
                        {
                            string candidate = manifestOrRoot.EndsWith("AppxManifest.xml", StringComparison.OrdinalIgnoreCase)
                                ? Path.GetDirectoryName(manifestOrRoot) ?? string.Empty
                                : manifestOrRoot;
                            installPath = NormalizeNonSharedDir(candidate);
                        }

                        if (installPath == null &&
                            familyName != null &&
                            localPackagesByFamily.TryGetValue(familyName, out var localPkgDir))
                        {
                            installPath = localPkgDir;
                        }

                        add(new LiveAnchorRecord(
                            AnchorId: string.Empty,
                            Kind: AnchorKind.StoreAppx,
                            DisplayName: parsedName,
                            Publisher: null,
                            Version: parsedVersion,
                            InstallPath: installPath,
                            ExecutablePath: null,
                            UninstallCommand: null,
                            QuietUninstallCommand: null,
                            EstimatedSizeBytes: null,
                            IsRunning: false,
                            IsGhostRegistry: false,
                            SourceKeyOrPath: appKey.Name));
                    }
                    catch (OperationCanceledException)
                    {
                        throw;
                    }
                    catch
                    {
                        // Skip restricted subkey.
                    }
                }
            }
        }
        catch (OperationCanceledException)
        {
            throw;
        }
        catch when (!strict)
        {
            // Ignore HKLM Appx errors.
        }

    }

    // =========================================================================
    // Channel (c): Package Managers (Winget / Scoop / Chocolatey / npm global)
    // =========================================================================

    private static IReadOnlyList<LiveAnchorRecord> CollectPackageManagers(CancellationToken ct, bool strict = false)
    {
        var results = new List<LiveAnchorRecord>(64);
        CollectWingetPackages(results, ct, strict);
        CollectScoopPackages(results, ct, strict);
        CollectChocolateyPackages(results, ct, strict);
        CollectNpmGlobalPackages(results, ct, strict);
        return results;
    }

    private static void CollectWingetPackages(List<LiveAnchorRecord> results, CancellationToken ct, bool strict = false)
    {
        string localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        if (string.IsNullOrWhiteSpace(localAppData))
        {
            return;
        }

        // 1. Portable / links directory: %LOCALAPPDATA%\Microsoft\WinGet\Packages\*
        string wingetPackagesDir = Path.Combine(localAppData, "Microsoft", "WinGet", "Packages");
        if (DirectoryExistsForCollection(wingetPackagesDir, strict))
        {
            try
            {
                foreach (string dir in Directory.EnumerateDirectories(wingetPackagesDir))
                {
                    if (ct.IsCancellationRequested)
                    {
                        break;
                    }

                    string folderName = Path.GetFileName(dir);
                    if (string.IsNullOrWhiteSpace(folderName))
                    {
                        continue;
                    }

                    int splitIdx = folderName.IndexOf("_Microsoft.", StringComparison.OrdinalIgnoreCase);
                    string displayName = splitIdx > 0 ? folderName[..splitIdx] : folderName;

                    results.Add(new LiveAnchorRecord(
                        AnchorId: string.Empty,
                        Kind: AnchorKind.PackageManager,
                        DisplayName: displayName,
                        Publisher: "winget",
                        Version: null,
                        InstallPath: LiveAnchorMap.NormalizePath(dir),
                        ExecutablePath: null,
                        SourceKeyOrPath: $"winget-dir:{folderName}"));
                }
            }
            catch when (!strict)
            {
                // Ignore directory errors.
            }
        }

        // 2. Winget SQLite installed.db (strictly Mode=ReadOnly;Pooling=False)
        string uwpPackagesDir = Path.Combine(localAppData, "Packages");
        if (!DirectoryExistsForCollection(uwpPackagesDir, strict))
        {
            return;
        }

        try
        {
            foreach (string appInstallerDir in Directory.EnumerateDirectories(
                uwpPackagesDir,
                "Microsoft.DesktopAppInstaller_*"))
            {
                if (ct.IsCancellationRequested)
                {
                    break;
                }

                string dbPath = Path.Combine(appInstallerDir, "LocalState", "installed.db");
                if (!File.Exists(dbPath))
                {
                    continue;
                }

                ReadWingetInstalledDb(dbPath, results, ct, strict);
            }
        }
        catch when (!strict)
        {
            // Ignore winget DB scan failure.
        }
    }

    private static void ReadWingetInstalledDb(
        string dbPath,
        List<LiveAnchorRecord> results,
        CancellationToken ct, bool strict = false)
    {
        try
        {
            var csb = new SqliteConnectionStringBuilder
            {
                DataSource = dbPath,
                Mode = SqliteOpenMode.ReadOnly,
                Pooling = false,
            };

            using var conn = new SqliteConnection(csb.ToString());
            conn.Open();

            var tables = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            using (var tblCmd = conn.CreateCommand())
            {
                tblCmd.CommandText = "SELECT name FROM sqlite_master WHERE type = 'table';";
                using var tblReader = tblCmd.ExecuteReader();
                while (tblReader.Read())
                {
                    if (!tblReader.IsDBNull(0))
                    {
                        tables.Add(tblReader.GetString(0));
                    }
                }
            }

            if (!tables.Contains("manifest") ||
                !tables.Contains("ids") ||
                !tables.Contains("names") ||
                !tables.Contains("versions"))
            {
                if (strict) throw new InvalidDataException("Unsupported winget installed.db schema.");
                return;
            }

            using var cmd = conn.CreateCommand();
            cmd.CommandText = """
                SELECT i.id, n.name, v.version
                FROM manifest m
                LEFT JOIN ids i ON m.id = i.rowid
                LEFT JOIN names n ON m.name = n.rowid
                LEFT JOIN versions v ON m.version = v.rowid
                """ + (strict ? ";" : " LIMIT 2000;");

            using var reader = cmd.ExecuteReader();
            while (reader.Read())
            {
                if (ct.IsCancellationRequested)
                {
                    break;
                }

                string? pkgId = reader.IsDBNull(0) ? null : reader.GetString(0);
                string? pkgName = reader.IsDBNull(1) ? null : reader.GetString(1);
                string? pkgVersion = reader.IsDBNull(2) ? null : reader.GetString(2);

                string displayName = !string.IsNullOrWhiteSpace(pkgName)
                    ? pkgName.Trim()
                    : (pkgId?.Trim() ?? string.Empty);

                if (displayName.Length == 0)
                {
                    continue;
                }

                results.Add(new LiveAnchorRecord(
                    AnchorId: string.Empty,
                    Kind: AnchorKind.PackageManager,
                    DisplayName: displayName,
                    Publisher: "winget",
                    Version: string.IsNullOrWhiteSpace(pkgVersion) ? null : pkgVersion.Trim(),
                    InstallPath: null,
                    ExecutablePath: null,
                    SourceKeyOrPath: $"winget-db:{pkgId ?? displayName}"));
            }
        }
        catch when (!strict)
        {
            // Ignore locked or incompatible winget installed.db schemas.
        }
    }

    private static void CollectScoopPackages(List<LiveAnchorRecord> results, CancellationToken ct, bool strict = false)
    {
        var scoopRoots = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        string? envScoop = Environment.GetEnvironmentVariable("SCOOP");
        if (!string.IsNullOrWhiteSpace(envScoop))
        {
            string norm = LiveAnchorMap.NormalizePath(envScoop);
            if (norm.Length > 0)
            {
                scoopRoots.Add(norm);
            }
        }

        string userProfile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        if (!string.IsNullOrWhiteSpace(userProfile))
        {
            scoopRoots.Add(LiveAnchorMap.NormalizePath(Path.Combine(userProfile, "scoop")));
        }

        foreach (string root in scoopRoots)
        {
            string appsDir = Path.Combine(root, "apps");
            if (!DirectoryExistsForCollection(appsDir, strict))
            {
                continue;
            }

            try
            {
                using var appsChain = ScanPathSafety.OpenDirectory(appsDir);
                foreach (string appDir in Directory.EnumerateDirectories(appsDir))
                {
                    if (ct.IsCancellationRequested)
                    {
                        break;
                    }

                    string appName = Path.GetFileName(appDir);
                    if (string.IsNullOrWhiteSpace(appName))
                    {
                        continue;
                    }

                    AddPackageDirectoryAnchor(appDir, appName, "Scoop", "scoop", results);
                }
            }
            catch when (!strict)
            {
                // Ignore inaccessible scoop directories.
            }
        }
    }

    private static void CollectChocolateyPackages(List<LiveAnchorRecord> results, CancellationToken ct, bool strict = false)
    {
        var chocoRoots = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        string? envChoco = Environment.GetEnvironmentVariable("ChocolateyInstall");
        if (!string.IsNullOrWhiteSpace(envChoco))
        {
            string norm = LiveAnchorMap.NormalizePath(envChoco);
            if (norm.Length > 0)
            {
                chocoRoots.Add(norm);
            }
        }

        string programData = Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData);
        if (!string.IsNullOrWhiteSpace(programData))
        {
            chocoRoots.Add(LiveAnchorMap.NormalizePath(Path.Combine(programData, "chocolatey")));
        }

        foreach (string root in chocoRoots)
        {
            string libDir = Path.Combine(root, "lib");
            if (!DirectoryExistsForCollection(libDir, strict))
            {
                continue;
            }

            try
            {
                using var libChain = ScanPathSafety.OpenDirectory(libDir);
                foreach (string pkgDir in Directory.EnumerateDirectories(libDir))
                {
                    if (ct.IsCancellationRequested)
                    {
                        break;
                    }

                    string dirName = Path.GetFileName(pkgDir);
                    if (string.IsNullOrWhiteSpace(dirName))
                    {
                        continue;
                    }

                    AddPackageDirectoryAnchor(pkgDir, dirName, "Chocolatey", "choco", results);
                }
            }
            catch when (!strict)
            {
                // Ignore inaccessible chocolatey dirs.
            }
        }
    }

    private static void CollectNpmGlobalPackages(List<LiveAnchorRecord> results, CancellationToken ct, bool strict = false)
    {
        string appData = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
        if (string.IsNullOrWhiteSpace(appData))
        {
            return;
        }

        string nodeModulesDir = Path.Combine(appData, "npm", "node_modules");
        if (!DirectoryExistsForCollection(nodeModulesDir, strict))
        {
            return;
        }

        try
        {
            using var modulesChain = ScanPathSafety.OpenDirectory(nodeModulesDir);
            foreach (string entry in Directory.EnumerateDirectories(nodeModulesDir))
            {
                if (ct.IsCancellationRequested)
                {
                    break;
                }

                string folderName = Path.GetFileName(entry);
                if (string.IsNullOrWhiteSpace(folderName) || folderName.StartsWith('.'))
                {
                    continue;
                }

                if (folderName.StartsWith('@'))
                {
                    try
                    {
                        using var scopeChain = ScanPathSafety.OpenDirectory(entry);
                        foreach (string scopedPkgDir in Directory.EnumerateDirectories(entry))
                        {
                            if (ct.IsCancellationRequested)
                            {
                                break;
                            }

                            string scopedPkgName = Path.GetFileName(scopedPkgDir);
                            if (string.IsNullOrWhiteSpace(scopedPkgName))
                            {
                                continue;
                            }

                            AddPackageDirectoryAnchor(
                                scopedPkgDir,
                                $"{folderName}/{scopedPkgName}",
                                "npm", "npm", results);
                        }
                    }
                    catch
                    {
                        // Ignore inaccessible scope directory.
                    }
                }
                else
                {
                    AddPackageDirectoryAnchor(entry, folderName, "npm", "npm", results);
                }
            }
        }
        catch when (!strict)
        {
            // Ignore inaccessible npm directory.
        }
    }

    internal static void AddPackageDirectoryAnchor(string packageDir, string fallbackName,
        string publisher, string source, List<LiveAnchorRecord> results)
    {
        try
        {
            using var chain = ScanPathSafety.OpenDirectory(packageDir);
            results.Add(new LiveAnchorRecord(string.Empty, AnchorKind.PackageManager, fallbackName,
                publisher, null, LiveAnchorMap.NormalizePath(packageDir), null, SourceKeyOrPath: $"{source}:{packageDir}"));
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            // Skip unsafe packages without losing their safe siblings.
        }
    }

    // =========================================================================
    // Channel (d): Running Processes
    // =========================================================================

    private static void CollectRunningProcesses(Action<LiveAnchorRecord> add, CancellationToken ct)
    {
        var seenExes = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        // Publish the host before the deadline can interrupt other process queries.
        string? selfPath = Environment.ProcessPath;
        if (!string.IsNullOrWhiteSpace(selfPath))
        {
            string normSelf = LiveAnchorMap.NormalizePath(selfPath);
            if (normSelf.Length > 0 && seenExes.Add(normSelf))
                add(new LiveAnchorRecord(string.Empty, AnchorKind.RunningProcess, Path.GetFileNameWithoutExtension(normSelf),
                    null, null, NormalizeNonSharedDir(Path.GetDirectoryName(normSelf)), normSelf,
                    IsRunning: true, SourceKeyOrPath: $"proc:{normSelf}"));
        }
        char[] pathBuffer = new char[1024];

        Process[] processes = Process.GetProcesses();
        try
        {
            foreach (Process proc in processes)
            {
                ct.ThrowIfCancellationRequested();

                int pid;
                try
                {
                    pid = proc.Id;
                }
                catch
                {
                    continue;
                }

                if (pid is 0 or 4)
                {
                    continue;
                }

                string? exePath = TryQueryProcessExecutablePath(pid, pathBuffer);
                if (string.IsNullOrWhiteSpace(exePath))
                {
                    continue;
                }

                string normExe = LiveAnchorMap.NormalizePath(exePath);
                if (normExe.Length == 0 || !seenExes.Add(normExe))
                {
                    continue;
                }

                string? exeDir = Path.GetDirectoryName(normExe);
                string displayName = Path.GetFileNameWithoutExtension(normExe);
                if (string.IsNullOrWhiteSpace(displayName))
                {
                    displayName = Path.GetFileName(normExe);
                }

                add(new LiveAnchorRecord(
                    AnchorId: string.Empty,
                    Kind: AnchorKind.RunningProcess,
                    DisplayName: displayName,
                    Publisher: null,
                    Version: null,
                    InstallPath: NormalizeNonSharedDir(exeDir),
                    ExecutablePath: normExe,
                    IsRunning: true,
                    IsGhostRegistry: false,
                    SourceKeyOrPath: $"proc:{normExe}"));
            }
        }
        finally
        {
            foreach (Process proc in processes)
            {
                try
                {
                    proc.Dispose();
                }
                catch
                {
                    // Never fail on Dispose.
                }
            }
        }

    }

    private static string? TryQueryProcessExecutablePath(int pid, char[] buffer)
    {
        IntPtr hProcess = IntPtr.Zero;
        try
        {
            hProcess = OpenProcess(ProcessQueryLimitedInformation, bInheritHandle: false, pid);
            if (hProcess == IntPtr.Zero)
            {
                return null;
            }

            uint size = (uint)buffer.Length;
            if (!QueryFullProcessImageNameW(hProcess, 0u, buffer, ref size) || size == 0)
            {
                return null;
            }

            return new string(buffer, 0, (int)size);
        }
        catch
        {
            return null;
        }
        finally
        {
            if (hProcess != IntPtr.Zero)
            {
                CloseHandle(hProcess);
            }
        }
    }

    // =========================================================================
    // Channel (e): Windows Services (with exact SCM running status), Startup Run Keys, Scheduled Task XMLs
    // =========================================================================

    private static void CollectWindowsServicesAndRunKeys(Action<LiveAnchorRecord> add, CancellationToken ct, bool strict = false)
    {
        HashSet<string> runningServiceNames = QueryRunningServiceNamesFromScm(strict);
        CollectWindowsServices(add, runningServiceNames, ct, strict);
        CollectStartupRunKeys(add, ct, strict);
    }

    private static IReadOnlyList<LiveAnchorRecord> CollectScheduledTaskXmls(CancellationToken ct, bool strict = false)
    {
        var results = new List<LiveAnchorRecord>(64);
        CollectScheduledTaskXmlsCore(results, ct, strict);
        return results;
    }

    private static HashSet<string> QueryRunningServiceNamesFromScm(bool strict = false)
    {
        var running = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        IntPtr scm = OpenSCManagerW(null, null, ScManagerEnumerateService);
        if (scm == IntPtr.Zero)
        {
            if (strict) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
            return running;
        }

        IntPtr buffer = IntPtr.Zero;
        try
        {
            uint resumeHandle = 0u;
            EnumServicesStatusExW(
                scm,
                ScEnumProcessInfo,
                ServiceWin32,
                ServiceActive,
                IntPtr.Zero,
                0u,
                out uint bytesNeeded,
                out _,
                ref resumeHandle,
                null);

            if (bytesNeeded == 0)
            {
                if (strict && Marshal.GetLastWin32Error() != 0)
                    throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
                return running;
            }

            uint bufSize = bytesNeeded + 4096u;
            buffer = Marshal.AllocHGlobal((int)bufSize);
            resumeHandle = 0u;

            while (true)
            {
                bool ok = EnumServicesStatusExW(
                    scm,
                    ScEnumProcessInfo,
                    ServiceWin32,
                    ServiceActive,
                    buffer,
                    bufSize,
                    out _,
                    out uint count,
                    ref resumeHandle,
                    null);

                int err = Marshal.GetLastWin32Error();
                if (strict && !ok && (err != ErrorMoreData || count == 0))
                    throw new System.ComponentModel.Win32Exception(err);
                int structSize = Marshal.SizeOf<EnumServiceStatusProcess>();
                for (uint i = 0; i < count; i++)
                {
                    IntPtr entryPtr = IntPtr.Add(buffer, (int)(i * (uint)structSize));
                    var status = Marshal.PtrToStructure<EnumServiceStatusProcess>(entryPtr);
                    if (status.lpServiceName != IntPtr.Zero)
                    {
                        string? svcName = Marshal.PtrToStringUni(status.lpServiceName);
                        if (!string.IsNullOrWhiteSpace(svcName))
                        {
                            running.Add(svcName);
                        }
                    }
                }

                if (ok || err != ErrorMoreData || count == 0)
                {
                    break;
                }
            }
        }
        catch when (!strict)
        {
            // Return whatever running services were enumerated.
        }
        finally
        {
            if (buffer != IntPtr.Zero)
            {
                Marshal.FreeHGlobal(buffer);
            }

            CloseServiceHandle(scm);
        }

        return running;
    }

    private static void CollectWindowsServices(
        Action<LiveAnchorRecord> add,
        HashSet<string> runningServiceNames,
        CancellationToken ct, bool strict = false)
    {
        try
        {
            using var servicesKey = Registry.LocalMachine.OpenSubKey(
                @"SYSTEM\CurrentControlSet\Services",
                writable: false);
            if (servicesKey == null)
            {
                return;
            }

            foreach (string serviceName in servicesKey.GetSubKeyNames())
            {
                if (ct.IsCancellationRequested)
                {
                    break;
                }

                try
                {
                    using var svcKey = servicesKey.OpenSubKey(serviceName, writable: false);
                    if (svcKey == null)
                    {
                        continue;
                    }

                    int? serviceType = ReadRegistryInt32(svcKey, "Type");
                    if (serviceType is 1 or 2)
                    {
                        continue;
                    }

                    string? imagePath = ReadRegistryString(svcKey, "ImagePath");
                    string? exePath = ExtractExecutablePath(imagePath);
                    if (string.IsNullOrWhiteSpace(exePath))
                    {
                        continue;
                    }

                    string normExe = LiveAnchorMap.NormalizePath(exePath);
                    if (!Path.IsPathFullyQualified(normExe) || normExe.StartsWith(@"\\", StringComparison.Ordinal)) continue;
                    string? rawDisplayName = ReadRegistryString(svcKey, "DisplayName");
                    string displayName = !string.IsNullOrWhiteSpace(rawDisplayName) && !rawDisplayName.StartsWith('@')
                        ? rawDisplayName
                        : serviceName;

                    add(new LiveAnchorRecord(
                        AnchorId: string.Empty,
                        Kind: AnchorKind.WindowsServiceOrTask,
                        DisplayName: displayName,
                        Publisher: null,
                        Version: null,
                        InstallPath: NormalizeNonSharedDir(Path.GetDirectoryName(normExe)),
                        ExecutablePath: normExe,
                        IsRunning: runningServiceNames.Contains(serviceName),
                        SourceKeyOrPath: svcKey.Name));
                }
                catch
                {
                    // Skip restricted service entry.
                }
            }
        }
        catch when (!strict)
        {
            // Ignore services registry errors.
        }
    }

    private static void CollectStartupRunKeys(Action<LiveAnchorRecord> add, CancellationToken ct, bool strict = false)
    {
        const string runSubKey = @"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
        var roots = new (RegistryHive Hive, RegistryView View)[]
        {
            (RegistryHive.LocalMachine, RegistryView.Registry64),
            (RegistryHive.LocalMachine, RegistryView.Registry32),
            (RegistryHive.CurrentUser, RegistryView.Registry64),
            (RegistryHive.CurrentUser, RegistryView.Registry32),
        };

        var seenEntries = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        foreach (var (hive, view) in roots)
        {
            if (ct.IsCancellationRequested)
            {
                break;
            }

            try
            {
                using var baseKey = RegistryKey.OpenBaseKey(hive, view);
                using var runKey = baseKey.OpenSubKey(runSubKey, writable: false);
                if (runKey == null)
                {
                    continue;
                }

                string viewTag = view == RegistryView.Registry32 ? "[Reg32] " : "[Reg64] ";
                string keyName = viewTag + runKey.Name;
                foreach (string valueName in runKey.GetValueNames())
                {
                    if (ct.IsCancellationRequested)
                    {
                        break;
                    }

                    if (string.IsNullOrWhiteSpace(valueName))
                    {
                        continue;
                    }

                    string entryKey = $"{keyName}\\{valueName}";
                    if (!seenEntries.Add(entryKey))
                    {
                        continue;
                    }

                    string? command = runKey.GetValue(valueName) as string;
                    string? exePath = ExtractExecutablePath(command);
                    if (string.IsNullOrWhiteSpace(exePath))
                    {
                        continue;
                    }

                    string normExe = LiveAnchorMap.NormalizePath(exePath);
                    if (!Path.IsPathFullyQualified(normExe) || normExe.StartsWith(@"\\", StringComparison.Ordinal)) continue;
                    add(new LiveAnchorRecord(
                        AnchorId: string.Empty,
                        Kind: AnchorKind.WindowsServiceOrTask,
                        DisplayName: valueName.Trim(),
                        Publisher: null,
                        Version: null,
                        InstallPath: NormalizeNonSharedDir(Path.GetDirectoryName(normExe)),
                        ExecutablePath: normExe,
                        SourceKeyOrPath: entryKey));
                }
            }
            catch when (!strict)
            {
                // Ignore restricted Run key.
            }
        }
    }

    private static void CollectScheduledTaskXmlsCore(List<LiveAnchorRecord> results, CancellationToken ct, bool strict = false)
    {
        string winDir = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        if (string.IsNullOrWhiteSpace(winDir))
        {
            return;
        }

        string tasksRoot = Path.Combine(winDir, "System32", "Tasks");
        CollectScheduledTaskXmlsCore(results, ct, strict, tasksRoot);
    }

    internal static void CollectScheduledTaskXmlsCore(List<LiveAnchorRecord> results, CancellationToken ct, bool strict, string tasksRoot)
    {
        if (!DirectoryExistsForCollection(tasksRoot, strict))
        {
            return;
        }

        int processed = 0;
        ScanPathSafety.WalkDirectories(tasksRoot, strict, ct, (currentDir, volumeSerial) =>
        {
            try
            {
                foreach (string file in Directory.EnumerateFiles(currentDir))
                {
                    if ((!strict && processed >= MaxTaskXmlFiles) || ct.IsCancellationRequested)
                    {
                        return false;
                    }

                    processed++;
                    if (IsUnhydratedCloudFile(file, strict))
                    {
                        continue;
                    }

                    string? exePath = ExtractExecutablePath(TryExtractTaskXmlCommandCore(file, volumeSerial, strict));
                    if (string.IsNullOrWhiteSpace(exePath)) continue;
                    string normExe = LiveAnchorMap.NormalizePath(exePath);
                    if (!Path.IsPathFullyQualified(normExe) || normExe.StartsWith(@"\\", StringComparison.Ordinal)) continue;

                    string relName = Path.GetRelativePath(tasksRoot, file);
                    results.Add(new LiveAnchorRecord(
                        AnchorId: string.Empty,
                        Kind: AnchorKind.WindowsServiceOrTask,
                        DisplayName: relName,
                        Publisher: null,
                        Version: null,
                        InstallPath: NormalizeNonSharedDir(Path.GetDirectoryName(normExe)),
                        ExecutablePath: normExe,
                        SourceKeyOrPath: file));
                }
            }
            catch (OperationCanceledException) { throw; }
            catch (Exception) when (!strict)
            {
                // Best-effort collection may skip inaccessible task folders.
            }

            return (!strict && processed >= MaxTaskXmlFiles) || ct.IsCancellationRequested ? false : true;
        });
    }

    internal static string? TryExtractTaskXmlCommand(string xmlPath, bool strict = false)
    {
        try
        {
            string? parent = Path.GetDirectoryName(xmlPath);
            if (string.IsNullOrEmpty(parent)) return null;
            using var chain = ScanPathSafety.OpenDirectory(parent);
            return TryExtractTaskXmlCommandCore(xmlPath, chain.VolumeSerial, strict);
        }
        catch (Exception ex) when (ex is XmlException || (!strict && (ex is IOException or UnauthorizedAccessException or ArgumentException)))
        {
            // Ignore unsafe, inaccessible, or malformed task definitions.
            return null;
        }
    }

    private static string? TryExtractTaskXmlCommandCore(string xmlPath, uint expectedVolumeSerial, bool strict)
    {
        try
        {
            using var handle = ScanPathSafety.OpenPinned(xmlPath, V4ScanNative.GENERIC_READ);
            ScanPathSafety.ValidateEntry(xmlPath, ScanPathSafety.InspectHandle(handle), expectedVolumeSerial, isDirectory: false);
            using var stream = new FileStream(handle, FileAccess.Read);
            long length = stream.Length;
            if (length <= 0 || length > MaxTaskXmlBytes) return null;
            byte[] buffer = new byte[(int)length];
            stream.ReadExactly(buffer);

            var settings = new XmlReaderSettings
            {
                DtdProcessing = DtdProcessing.Prohibit,
                XmlResolver = null,
                IgnoreComments = true,
                IgnoreWhitespace = true,
            };
            using var boundedStream = new MemoryStream(buffer, writable: false);
            using var reader = XmlReader.Create(boundedStream, settings);
            while (reader.Read())
            {
                if (reader.NodeType == XmlNodeType.Element &&
                    string.Equals(reader.LocalName, "Command", StringComparison.OrdinalIgnoreCase))
                {
                    string command = reader.ReadElementContentAsString();
                    if (!string.IsNullOrWhiteSpace(command)) return command.Trim();
                }
            }
        }
        catch (Exception ex) when (ex is XmlException || (!strict && (ex is IOException or UnauthorizedAccessException or ArgumentException)))
        {
            // Ignore unsafe, inaccessible, or malformed task definitions.
        }

        return null;
    }

    // =========================================================================
    // Channel (f): Shell Shortcuts (.lnk via BinaryShellLinkParser, zero COM STA)
    // =========================================================================

    private static IReadOnlyList<LiveAnchorRecord> CollectShellShortcuts(CancellationToken ct, bool strict = false)
        => CollectShellShortcutsFromRoots(GetShellShortcutRoots(Environment.GetFolderPath, strict)
            .Select(static pair => (pair.Key, pair.Value)), ct, strict);

    internal static IReadOnlyList<LiveAnchorRecord> CollectShellShortcutsFromRoots(
        IEnumerable<(string Root, int MaxDepth)> roots, CancellationToken ct, bool strict = false)
    {
        var results = new List<LiveAnchorRecord>(64);
        int processed = 0;

        foreach (var (root, maxDepth) in roots)
        {
            if ((!strict && processed >= MaxShortcutFiles) || ct.IsCancellationRequested)
            {
                break;
            }

            ScanPathSafety.WalkDirectories(root, strict, ct, currentDir =>
                {
                    foreach (string lnkPath in Directory.EnumerateFiles(currentDir, "*.lnk"))
                    {
                        if ((!strict && processed >= MaxShortcutFiles) || ct.IsCancellationRequested)
                        {
                            break;
                        }

                        processed++;
                        if (IsUnhydratedCloudFile(lnkPath, strict))
                        {
                            continue;
                        }

                        if (!BinaryShellLinkParser.TryParseFile(lnkPath, out ParsedShellLink? parsed, strict) ||
                            parsed.IsNetworkTarget || string.IsNullOrWhiteSpace(parsed.TargetPath)) continue;

                        string normTarget = LiveAnchorMap.NormalizePath(parsed.TargetPath);
                        if (!Path.IsPathFullyQualified(normTarget) || normTarget.StartsWith(@"\\", StringComparison.Ordinal)) continue;

                        string? installPath = null;
                        string? executablePath = null;
                        if (Directory.Exists(normTarget))
                        {
                            // A directory shortcut owns the directory itself, not its parent.
                            installPath = NormalizeNonSharedDir(normTarget);
                        }
                        else if (ExecutableShortcutExtensions.Contains(Path.GetExtension(normTarget)))
                        {
                            executablePath = normTarget;
                            installPath = NormalizeNonSharedDir(Path.GetDirectoryName(normTarget));
                        }

                        string displayName = Path.GetFileNameWithoutExtension(lnkPath);
                        if (string.IsNullOrWhiteSpace(displayName)) displayName = Path.GetFileName(normTarget);

                        results.Add(new LiveAnchorRecord(
                            AnchorId: string.Empty,
                            Kind: AnchorKind.ShellShortcut,
                            DisplayName: displayName,
                            Publisher: null,
                            Version: null,
                            InstallPath: installPath,
                            ExecutablePath: executablePath,
                            SourceKeyOrPath: lnkPath));
                    }

                    return (strict || processed < MaxShortcutFiles) && !ct.IsCancellationRequested;
                }, maxDepth);
        }

        return results;
    }

    // =========================================================================
    // Helpers
    // =========================================================================

    private static bool IsMatchedToRunningProcess(
        LiveAnchorRecord anchor,
        HashSet<string> runningExePaths)
    {
        if (runningExePaths.Count == 0)
        {
            return false;
        }

        if (!string.IsNullOrWhiteSpace(anchor.ExecutablePath))
        {
            string normExe = LiveAnchorMap.NormalizePath(anchor.ExecutablePath);
            if (normExe.Length > 0 && runningExePaths.Contains(normExe))
            {
                return true;
            }
        }

        string normInstall = LiveAnchorMap.NormalizePath(anchor.InstallPath);
        if (normInstall.Length > 0 && !IsSharedSystemOrContainerDir(normInstall))
        {
            foreach (string procExe in runningExePaths)
            {
                if (IsPathEqualOrUnder(procExe, normInstall))
                {
                    return true;
                }
            }
        }

        return false;
    }

    private static bool IsPathEqualOrUnder(string candidatePath, string directoryPath)
    {
        if (candidatePath.Equals(directoryPath, StringComparison.OrdinalIgnoreCase))
        {
            return true;
        }

        return candidatePath.Length > directoryPath.Length &&
               candidatePath.StartsWith(directoryPath, StringComparison.OrdinalIgnoreCase) &&
               candidatePath[directoryPath.Length] == '\\';
    }

    private static string ComputeDeterministicAnchorId(LiveAnchorRecord anchor)
    {
        string raw = string.Join(
            "|",
            ((int)anchor.Kind).ToString(),
            anchor.SourceKeyOrPath ?? string.Empty,
            anchor.DisplayName,
            anchor.InstallPath ?? string.Empty,
            anchor.ExecutablePath ?? string.Empty);

        byte[] hash = SHA256.HashData(Encoding.UTF8.GetBytes(raw));
        return "anc_" + Convert.ToHexString(hash.AsSpan(0, 12)).ToLowerInvariant();
    }

    private static string ExtractUnquotedExecutable(string input)
    {
        int bestBoundary = -1;
        foreach (string ext in KnownBinaryExtensions)
        {
            int searchStart = 0;
            while (searchStart < input.Length)
            {
                int idx = input.IndexOf(ext, searchStart, StringComparison.OrdinalIgnoreCase);
                if (idx < 0)
                {
                    break;
                }

                int endIdx = idx + ext.Length;
                bool validBoundary = endIdx == input.Length ||
                                     char.IsWhiteSpace(input[endIdx]) ||
                                     input[endIdx] == ',';
                if (validBoundary && (bestBoundary < 0 || endIdx < bestBoundary))
                {
                    bestBoundary = endIdx;
                    break;
                }

                searchStart = idx + 1;
            }
        }

        if (bestBoundary > 0)
        {
            return input[..bestBoundary].Trim();
        }

        int firstSpace = input.IndexOf(' ');
        return firstSpace > 0 ? input[..firstSpace].Trim() : input;
    }

    private static string StripTrailingResourceIndex(string path)
    {
        int lastComma = path.LastIndexOf(',');
        if (lastComma <= 0)
        {
            return path;
        }

        int lastSlash = path.LastIndexOfAny(new[] { '\\', '/' });
        if (lastComma < lastSlash)
        {
            return path;
        }

        ReadOnlySpan<char> suffix = path.AsSpan(lastComma + 1).Trim();
        if (suffix.Length > 0 && int.TryParse(suffix, out _))
        {
            return path[..lastComma];
        }

        return path;
    }

    private static string? NormalizeConcreteRootedPath(string? rawPath)
    {
        if (string.IsNullOrWhiteSpace(rawPath))
        {
            return null;
        }

        string expanded = Environment.ExpandEnvironmentVariables(rawPath.Trim()).Trim().Trim('"');
        if (expanded.Length < 3 ||
            expanded.StartsWith(@"\\", StringComparison.Ordinal) ||
            !char.IsAsciiLetter(expanded[0]) ||
            expanded[1] != ':' ||
            (expanded[2] != '\\' && expanded[2] != '/'))
        {
            return null;
        }

        string norm = LiveAnchorMap.NormalizePath(expanded);
        return norm.Length == 0 ? null : norm;
    }

    private static string? ExtractConcreteNonHostBinary(string? commandOrIcon)
    {
        string? exe = ExtractExecutablePath(commandOrIcon);
        if (string.IsNullOrWhiteSpace(exe) ||
            exe.Length < 3 ||
            exe.StartsWith(@"\\", StringComparison.Ordinal) ||
            !char.IsAsciiLetter(exe[0]) ||
            exe[1] != ':')
        {
            return null;
        }

        string fileName = Path.GetFileName(exe);
        if (string.IsNullOrWhiteSpace(fileName) || SystemHostExecutables.Contains(fileName))
        {
            return null;
        }

        return exe;
    }

    private static bool SafeCheck(Func<string, bool> predicate, string path)
    {
        try
        {
            return predicate(path);
        }
        catch
        {
            return false;
        }
    }

    internal static string? NormalizeNonSharedDir(string? rawDir)
    {
        string norm = LiveAnchorMap.NormalizePath(
            string.IsNullOrWhiteSpace(rawDir)
                ? null
                : Environment.ExpandEnvironmentVariables(rawDir));

        if (!Path.IsPathFullyQualified(norm) || norm.StartsWith(@"\\", StringComparison.Ordinal) || IsSharedSystemOrContainerDir(norm))
        {
            return null;
        }

        return norm;
    }

    private static bool IsSharedSystemOrContainerDir(string normalizedPath)
    {
        if (normalizedPath.Length == 3 &&
            char.IsAsciiLetter(normalizedPath[0]) &&
            normalizedPath[1] == ':' &&
            normalizedPath[2] == '\\')
        {
            return true;
        }

        return SharedSystemOrContainerDirs.Value.Contains(normalizedPath);
    }

    private static bool IsWindowsInstallerCacheDir(string? directoryPath)
    {
        if (string.IsNullOrWhiteSpace(directoryPath))
        {
            return false;
        }

        string winDir = LiveAnchorMap.NormalizePath(Environment.GetFolderPath(Environment.SpecialFolder.Windows));
        if (winDir.Length == 0)
        {
            return false;
        }

        string installerDir = Path.Combine(winDir, "Installer");
        return IsPathEqualOrUnder(LiveAnchorMap.NormalizePath(directoryPath), installerDir);
    }

    private static HashSet<string> BuildSharedSystemDirs()
    {
        var set = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        void Add(Environment.SpecialFolder folder)
        {
            try
            {
                string norm = LiveAnchorMap.NormalizePath(Environment.GetFolderPath(folder));
                if (norm.Length > 0)
                {
                    set.Add(norm);
                }
            }
            catch
            {
                // Ignore unavailable special folder.
            }
        }

        Add(Environment.SpecialFolder.Windows);
        Add(Environment.SpecialFolder.System);
        Add(Environment.SpecialFolder.SystemX86);
        Add(Environment.SpecialFolder.ProgramFiles);
        Add(Environment.SpecialFolder.ProgramFilesX86);
        Add(Environment.SpecialFolder.CommonApplicationData);
        Add(Environment.SpecialFolder.ApplicationData);
        Add(Environment.SpecialFolder.LocalApplicationData);
        Add(Environment.SpecialFolder.UserProfile);
        Add(Environment.SpecialFolder.DesktopDirectory);
        Add(Environment.SpecialFolder.CommonDesktopDirectory);

        string winDir = LiveAnchorMap.NormalizePath(Environment.GetFolderPath(Environment.SpecialFolder.Windows));
        if (winDir.Length > 0)
        {
            set.Add(Path.Combine(winDir, "Installer"));
            set.Add(Path.Combine(winDir, "WinSxS"));
        }

        return set;
    }

    private static string? ReadRegistryString(RegistryKey key, string valueName)
    {
        object? raw = key.GetValue(valueName);
        if (raw is not string s)
        {
            return null;
        }

        string trimmed = s.Trim();
        return trimmed.Length == 0 ? null : trimmed;
    }

    private static int? ReadRegistryInt32(RegistryKey key, string valueName)
    {
        object? raw = key.GetValue(valueName);
        return raw switch
        {
            int i => i,
            uint u => unchecked((int)u),
            long l => unchecked((int)l),
            _ => null,
        };
    }

    private static long? ReadRegistryEstimatedSizeBytes(RegistryKey key)
    {
        object? raw = key.GetValue("EstimatedSize");
        if (raw == null)
        {
            return null;
        }

        long kb = raw switch
        {
            int i => unchecked((uint)i),
            uint u => u,
            long l when l >= 0 => l,
            string s when long.TryParse(s.Trim(), out long parsed) && parsed >= 0 => parsed,
            _ => 0L,
        };

        return kb > 0 ? kb * 1024L : null;
    }

    private static (string Name, string? Version, string? FamilyName) ParseAppxPackageFullName(string fullName)
    {
        string[] parts = fullName.Split('_');
        if (parts.Length >= 5)
        {
            string name = parts[0];
            string version = parts[1];
            string family = $"{parts[0]}_{parts[^1]}";
            return (name, string.IsNullOrWhiteSpace(version) ? null : version, family);
        }

        return (fullName, null, null);
    }

    private static bool IsFriendlyDisplayName([NotNullWhen(true)] string? displayName)
    {
        if (string.IsNullOrWhiteSpace(displayName))
        {
            return false;
        }

        return !displayName.StartsWith("@{", StringComparison.Ordinal) &&
               !displayName.StartsWith("ms-resource:", StringComparison.OrdinalIgnoreCase);
    }

    private static bool DirectoryExistsForCollection(string path, bool strict)
    {
        if (!strict) return Directory.Exists(path);
        try { return (File.GetAttributes(path) & FileAttributes.Directory) != 0; }
        catch (FileNotFoundException) { return false; }
        catch (DirectoryNotFoundException) { return false; }
    }

    internal static Dictionary<string, int> GetShellShortcutRoots(
        Func<Environment.SpecialFolder, string> getFolderPath, bool strict = false)
    {
        var roots = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
        // Desktop subdirectories are user data; only Start Menu folders need recursive discovery.
        AddSpecialFolderIfExists(Environment.SpecialFolder.DesktopDirectory, 0);
        AddSpecialFolderIfExists(Environment.SpecialFolder.CommonDesktopDirectory, 0);
        AddSpecialFolderIfExists(Environment.SpecialFolder.Programs, int.MaxValue);
        AddSpecialFolderIfExists(Environment.SpecialFolder.CommonPrograms, int.MaxValue);
        return roots;

        void AddSpecialFolderIfExists(Environment.SpecialFolder folder, int maxDepth)
        {
            try
            {
                string dir = getFolderPath(folder);
                if (!string.IsNullOrWhiteSpace(dir) && DirectoryExistsForCollection(dir, strict))
                {
                    string root = LiveAnchorMap.NormalizePath(dir);
                    roots.TryGetValue(root, out int existingDepth);
                    roots[root] = Math.Max(existingDepth, maxDepth);
                }
            }
            catch when (!strict)
            {
                // Ignore unavailable special folder.
            }
        }
    }

    private static bool IsReparsePoint(string path, bool strict = false)
    {
        try
        {
            return (File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0;
        }
        catch (Exception) when (!strict)
        {
            return true;
        }
    }

    private static bool IsUnhydratedCloudFile(string path, bool strict = false)
    {
        try
        {
            uint attrs = unchecked((uint)File.GetAttributes(path));
            return (attrs & (FileAttributeRecallOnOpen | FileAttributeRecallOnDataAccess)) != 0;
        }
        catch (Exception) when (!strict)
        {
            return false;
        }
    }
}
