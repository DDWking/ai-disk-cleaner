using System.Collections.ObjectModel;
using System.ComponentModel;
using System.IO;
using System.Windows;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using AiDiskCleaner.Services.Agent;
using AiDiskCleaner.Services.CleanRules;

namespace AiDiskCleaner;

public sealed class DriveCardItem : INotifyPropertyChanged
{
    public string DriveName { get; init; } = "";
    public string DriveLetter { get; init; } = "";
    public string Title { get; init; } = "";
    public string FreeText { get; init; } = "";
    public string UsageSummary { get; init; } = "";
    public string StatusText { get; init; } = "";
    public double UsagePercent { get; init; }
    public bool IsActive { get; internal set; }
    public event PropertyChangedEventHandler? PropertyChanged;

    internal void SetActive(bool active)
    {
        if (IsActive == active) return;
        IsActive = active;
        PropertyChanged?.Invoke(this, new(nameof(IsActive)));
    }
    public bool IsHighUsage { get; init; }
    public bool IsCached { get; init; }
    public string RescanTip { get; init; } = "";
}

/// <summary>
/// 只在用户切换磁盘时加载目录，复用本次运行已完成的扫描和视图。
/// </summary>
public partial class MainWindow
{
    private sealed class DriveScanCacheEntry
    {
        public string Drive { get; init; } = "";
        public FileEntry Root { get; set; } = null!;
        public ScanQuality? Quality { get; set; }
        public bool UsedFallback { get; set; }
        public string FallbackReason { get; set; } = "";
        public double ScanElapsedSeconds { get; set; }
        public bool IsDiskSnapshot { get; init; }

        public List<FileEntry> AllFiles { get; set; } = new();
        public CleanReport? CleanReport { get; set; }
        public CleanLayeredResult? Layered { get; set; }
        public int DupIncomplete { get; set; }

        public ScanSession? AgentSession { get; set; }
        public AgentReport? AgentReport { get; set; }
        public DriveView? View { get; set; }
        public bool ClassificationChecked { get; set; }
    }

    // 一块盘独占一组行和索引。离开时仅交接引用；不保存 DataGrid、行控件或动画时钟。
    private sealed class DriveView
    {
        public FolderNavigation Navigation { get; init; } = new();
        public required ObservableCollection<OrganizeNode> Rows { get; init; }
        public required List<OrganizeNode> All { get; init; }
        public required List<OrganizeNode> Roots { get; init; }
        public required Dictionary<FileEntry, OrganizeNode> ByDir { get; init; }
        public required IReadOnlyList<string> EntryPoints { get; init; }
        public int Unlisted { get; init; }
        public string Note { get; init; } = "";
        public int Skipped { get; init; }
        public AnalysisUsage? Usage { get; init; }
        public Dictionary<string, (FolderColorTone Tone, string Badge, string Summary, string Brief)> Annotations { get; init; }
            = new(StringComparer.OrdinalIgnoreCase);
        public HashSet<OrganizeNode> DirectFiles { get; init; } = new();
        public HashSet<OrganizeNode> FilterExpanded { get; init; } = new();
        public Dictionary<OrganizeNode, List<OrganizeNode>> DrillChildren { get; init; } = new();
        public HashSet<OrganizeNode> DrillOnly { get; init; } = new();
        public FolderColorTone? Filter { get; init; }
        public bool PendingOnly { get; init; }
        public HashSet<OrganizeNode>? FilterSet { get; init; }
        public ClassifyView Classification { get; init; } = new();
        public bool HasPlan { get; init; }
        public double Offset { get; init; }
        public OrganizeNode? Selected { get; init; }
    }

    private CancellationTokenSource? _driveSwitchCts;
    private bool _loadingDrive;

    private readonly Dictionary<string, DriveScanCacheEntry> _driveCache = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, (string Label, long Total, long Free, long Tick)> _driveInfoMemo = new(StringComparer.OrdinalIgnoreCase);
    private readonly ObservableCollection<DriveCardItem> _driveCards = new();
    private string _activeDriveKey = "";

    private static string NormalizeDriveKey(string? drive)
    {
        string text = (drive ?? "").Trim();
        if (text.Length == 0) return "";
        if (text.Length == 2 && text[1] == ':') return text + "\\";
        if (!text.EndsWith('\\')) text += "\\";
        return text.ToUpperInvariant();
    }

    private void InvalidateDriveCache(string? drive)
    {
        string key = NormalizeDriveKey(drive);
        if (key.Length == 0) return;
        _driveCache.Remove(key);
    }

    private void SaveActiveDriveToCache()
    {
        if (_root == null || _loadingDrive || _organizeBuiltForScan != _scanGeneration) return;
        string key = NormalizeDriveKey(_activeDriveKey.Length > 0 ? _activeDriveKey : Path.GetPathRoot(_root.FullPath));
        if (key.Length == 0) return;
        _activeDriveKey = key;

        if (!_driveCache.TryGetValue(key, out var entry) || !ReferenceEquals(entry.Root, _root))
        {
            entry = new DriveScanCacheEntry { Drive = key };
            _driveCache[key] = entry;
        }

        entry.Root = _root;
        entry.Quality = _scanQuality;
        entry.UsedFallback = _scanUsedFallback;
        entry.FallbackReason = _scanFallbackReason;
        entry.ScanElapsedSeconds = _scanElapsed;
        entry.AllFiles = _allFiles;
        entry.CleanReport = _report;
        entry.Layered = _layered;
        entry.DupIncomplete = _dupIncomplete;
        entry.AgentSession = _agentSession;
        entry.AgentReport = _lastAgentReport;
        entry.ClassificationChecked |= _classifyBuiltForScan == _scanGeneration;
        entry.View = new DriveView
        {
            Rows = _organizeRows, All = _organizeAll, Roots = _organizeRoots, ByDir = _organizeByDir,
            EntryPoints = _organizeEntryPoints, Unlisted = _organizeUnlistedTotal, Note = _organizeNote,
            Skipped = _organizeSkipped, Usage = _analysisUsage,
            Annotations = _aiReportAnnotations, DirectFiles = _directFilesMaterialized,
            Navigation = _navigation,
            FilterExpanded = _filterExpandedNodes, DrillChildren = _filterDrillChildren,
            DrillOnly = _filterDrillOnlyNodes, Filter = _organizeColorFilter,
            PendingOnly = _organizePendingOnly, FilterSet = _organizeFilterSet,
            Classification = _classifyView, HasPlan = _classifyHasAiPlan && _classifyBuiltForScan == _scanGeneration,
            Offset = FindScrollViewer(OrganizeGrid)?.VerticalOffset ?? 0,
            Selected = OrganizeGrid?.SelectedItem as OrganizeNode,
        };
    }

    private void UpdateDriveCacheAnalysis(FileEntry root)
    {
        foreach (var entry in _driveCache.Values)
        {
            if (!ReferenceEquals(entry.Root, root)) continue;
            entry.AllFiles = _allFiles;
            entry.CleanReport = _report;
            entry.Layered = _layered;
            entry.DupIncomplete = _dupIncomplete;
            break;
        }
    }

    private DriveView PrepareDriveView(FileEntry root, int generation, string aiSig, CancellationToken ct)
    {
        var tree = BuildOrganizeSnapshotCore(root, generation, aiSig, null, null, ct);
        var rows = new ObservableCollection<OrganizeNode>();
        long largest = 0;
        foreach (var node in tree.Roots)
        {
            if (FolderOrganize.RowBudgetReached(rows.Count)) break;
            rows.Add(node);
            largest = Math.Max(largest, node.Size);
        }
        foreach (var node in rows)
            node.SetSizeShare(largest > 0 ? (double)node.Size / largest : 0);
        MarkCoveredRows(rows);
        ct.ThrowIfCancellationRequested();
        return new DriveView
        {
            Rows = rows, All = tree.All, Roots = tree.Roots, ByDir = tree.ByDir,
            EntryPoints = tree.EntryPoints, Unlisted = tree.UnlistedTotal,
            Skipped = tree.Skipped,
        };
    }

    private void AttachDriveView(DriveView view)
    {
        _organizeGeneration++;
        _organizeBuiltForScan = _scanGeneration;
        StopFolderIndex();
        _navigation = view.Navigation;
        _organizeRows = view.Rows;
        _organizeAll = view.All;
        _organizeRoots = view.Roots;
        _organizeByDir = view.ByDir;
        _organizeEntryPoints = view.EntryPoints;
        _organizeUnlistedTotal = view.Unlisted;
        _organizeNote = view.Note;
        _organizeSkipped = view.Skipped;
        _analysisUsage = view.Usage;
        _aiReportAnnotations = view.Annotations;
        _directFilesMaterialized = view.DirectFiles;
        _filterExpandedNodes = view.FilterExpanded;
        _filterDrillChildren = view.DrillChildren;
        _filterDrillOnlyNodes = view.DrillOnly;
        _organizeColorFilter = view.Filter;
        _organizePendingOnly = view.PendingOnly;
        _organizeFilterSet = view.FilterSet;
        _organizeMenuNode = _lastJumpNode = null;
        _classifyView = view.Classification;
        SyncKeepStateToOrganizeNodes();
        UpdateProtectedParents();
        _classifyHasAiPlan = view.HasPlan;
        _classifyBuiltForScan = view.HasPlan ? _scanGeneration : -1;
        RestoreTreeControls();
        OrganizeGrid.ShowRows(view.Rows);
        if (view.Selected != null) OrganizeGrid.SelectedItem = view.Selected;
        if (view.Offset > 0) RestoreOrganizeViewport(null, view.Offset);
        else FindScrollViewer(OrganizeGrid)?.ScrollToTop();
    }

    private void RestoreDriveFromCache(DriveScanCacheEntry entry)
    {
        var view = entry.View!;
        _root = entry.Root;
        _scanQuality = entry.Quality;
        _scanUsedFallback = entry.UsedFallback;
        _scanFallbackReason = entry.FallbackReason;
        _scanElapsed = entry.ScanElapsedSeconds;
        _allFiles = entry.AllFiles;
        _report = entry.CleanReport;
        _layered = entry.Layered ?? CleanLayeredResult.Empty;
        _dupIncomplete = entry.DupIncomplete;
        _agentSession = entry.AgentSession;
        _lastAgentReport = entry.AgentReport;
        _loadingDrive = false;
        SetTopScanBeam(false);
        AttachDriveView(view);
        if (_navigation.Folder is { } current) _ = IndexFolderAsync(current);
        ShowOrganizeState(view.Roots.Count == 0 ? OrganizeStateKind.Empty : OrganizeStateKind.None);
        UpdateOrganizeHeader();
        UpdateVolumeInfo();
        RefreshFolderDeleteBar(animate: false);
        ShowScanQuality();
        if (CleanPane?.Visibility == Visibility.Visible) RefreshCleanUi();
        OnShellScanReset();
        UpdateAiReportButton();
        UpdateStopButton();
        SetStatus($"{entry.Drive} 已就绪");
        if (!entry.IsDiskSnapshot && entry.CleanReport == null && CleanPane?.Visibility == Visibility.Visible)
            _ = RunCleanPipelineAsync(entry.Root);
    }

    private async Task HandleDriveSelectionChangedAsync()
    {
        if (!IsUiReady || FolderDelete.IsBusy) return;
        string target = NormalizeDriveKey(DriveBox.SelectedItem?.ToString());
        if (target.Length == 0 || target == _activeDriveKey) return;
        var watch = System.Diagnostics.Stopwatch.StartNew();
        CancelQuietly(_driveSwitchCts);
        using var request = new CancellationTokenSource();
        _driveSwitchCts = request;
        var ct = request.Token;
        if (!_loadingDrive) SaveActiveDriveToCache();
        CancelQuietly(_scanCts);
        CancelQuietly(_classifyCts);
        CancelQuietly(_agentCts);
        InvalidateFollowUpStages();
        int generation = ++_scanGeneration;
        ResetFeedback();
        ResetShellTransientState();
        _layerGeneration++;
        _scanning = false;
        _activeDriveKey = target;
        _cleanScopeRoot = null;
        ScanProgressPanel.Visibility = Visibility.Collapsed;
        ScanProgressBar.IsIndeterminate = false;
        HideCleanProgress();
        CloseOrganizeItemDetail();
        bool Current() => !ct.IsCancellationRequested && generation == _scanGeneration && target == _activeDriveKey;
        try
        {
            _driveCache.TryGetValue(target, out var entry);
            bool hot = entry?.View != null;
            if (!hot)
            {
                // 从此处到提交期间，旧盘的节点和勾选都不能通过当前盘的操作入口访问。
                _loadingDrive = true;
                _root = null;
                _report = null;
                _agentSession = null;
                _lastAgentReport = null;
                _scanQuality = null;
                _allFiles = new();
                ClearCleanLayers();
                AttachDriveView(new DriveView { Rows = new(), All = new(), Roots = new(), ByDir = new(), EntryPoints = [] });
                UpdateVolumeInfo();
                UpdateOrganizeHeader();
                RefreshFolderDeleteBar(animate: false);
                UpdateAiReportButton();
                UpdateStopButton();
                ShowFeedback(Loc.IsEn ? $"Reading {target.TrimEnd('\\')}" : $"正在读取 {target.TrimEnd('\\')}");
                SetTopScanBeam(true);
                SetStatus($"正在加载 {target}…");
                ShowOrganizeState(OrganizeStateKind.Scanning);
                if (entry == null)
                {
                    var root = await Task.Run(() => OrganizeTreeCache.TryLoad(target, out _), ct);
                    if (!Current()) return;
                    if (root == null)
                    {
                        _loadingDrive = false;
                        SetTopScanBeam(false);
                        RunScan();
                        return;
                    }
                    entry = new DriveScanCacheEntry { Drive = target, Root = root, IsDiskSnapshot = true };
                }
                string signature = AiConfigSignature();
                var prepared = await Task.Run(() => PrepareDriveView(entry.Root, generation, signature, ct), ct);
                if (!Current()) return;
                entry.View = prepared;
                _driveCache[target] = entry;
            }
            double preparedMs = watch.Elapsed.TotalMilliseconds;
            RestoreDriveFromCache(entry!);
            double appliedMs = watch.Elapsed.TotalMilliseconds;
            _ = TraceDriveSwitchAsync(watch, generation, hot, preparedMs, appliedMs);
            // 磁盘快照只是预览。切盘中止更新后仍需刷新，分类等真实目录就绪再恢复。
            if (entry!.IsDiskSnapshot)
            {
                _ = RunScanCoreAsync(silentRefresh: true);
                return;
            }
            if (!hot) ShowFeedback(Loc.IsEn ? "Drive ready" : "磁盘已就绪", Feedback.Success);
            if (!entry.ClassificationChecked && !entry.View!.HasPlan && !_agentBusy)
                await TryRestorePersistedVirtualClassifyAsync(entry.Root, generation, target);
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested) { }
        catch (Exception ex)
        {
            if (!Current()) return;
            AppLog.Record("Scan", ex, "drive switch");
            _loadingDrive = false;
            SetTopScanBeam(false);
            ShowOrganizeState(OrganizeStateKind.Failed);
            SetStatus(Loc.ScanFailed);
            ShowFeedback(Loc.ScanFailed, Feedback.Failed);
            UpdateStopButton();
        }
        finally
        {
            if (ReferenceEquals(_driveSwitchCts, request)) _driveSwitchCts = null;
        }
    }

    private async Task TraceDriveSwitchAsync(System.Diagnostics.Stopwatch watch, int generation,
        bool hot, double preparedMs, double appliedMs)
    {
        await System.Windows.Threading.Dispatcher.Yield(System.Windows.Threading.DispatcherPriority.Loaded);
        if (generation != _scanGeneration) return;
        double elapsedMs = watch.Elapsed.TotalMilliseconds;
        await Task.Run(() => AppLog.Info("Perf", $"drive-switch hot={hot} prepareMs={preparedMs:0.0} applyMs={appliedMs - preparedMs:0.0} dispatcherMs={elapsedMs:0.0}"));
    }

    private void InitDriveCards()
    {
        if (DriveCardsList != null)
            DriveCardsList.ItemsSource = _driveCards;
        RefreshDriveCards();
    }

    private void RefreshDriveCards()
    {
        if (DriveCardsList == null || DriveBox?.ItemsSource is not IEnumerable<string> drives)
            return;

        string active = NormalizeDriveKey(_activeDriveKey.Length > 0 ? _activeDriveKey : DriveBox.SelectedItem?.ToString());
        int index = 0;
        foreach (var raw in drives)
        {
            string key = NormalizeDriveKey(raw);
            if (key.Length == 0) continue;
            string letter = key.TrimEnd('\\');
            bool isSystem = letter.Equals("C:", StringComparison.OrdinalIgnoreCase);

            string title = isSystem ? Loc.DriveSystemLabel : Loc.DriveDataLabel;
            string freeText = "";
            string usageSummary = key;
            double pct = 0;

            if (_driveInfoMemo.TryGetValue(key, out var memo) && memo.Total > 0)
            {
                if (!isSystem && !string.IsNullOrWhiteSpace(memo.Label)) title = memo.Label.Trim();
                long used = Math.Max(0, memo.Total - memo.Free);
                pct = Math.Clamp(100.0 * used / memo.Total, 0, 100);
                freeText = Loc.IsEn ? $"Free {FileEntry.FormatSize(memo.Free)}" : $"余 {FileEntry.FormatSize(memo.Free)}";
                usageSummary = $"{FileEntry.FormatSize(used)} / {FileEntry.FormatSize(memo.Total)}";
            }
            if ((memo.Tick == 0 || Environment.TickCount64 - memo.Tick > 15_000) && _readingVolumes.Add(key))
                _ = ReadVolumeAsync(key);

            bool isActive = string.Equals(key, active, StringComparison.OrdinalIgnoreCase);
            bool isCached = _driveCache.ContainsKey(key) || (isActive && _root != null && !_scanning);
            string statusText = isCached ? Loc.DriveCachedTag : $"{pct:0.#}%";

            if (index < _driveCards.Count && _driveCards[index] is var current && current.DriveName == raw
                && current.Title == title && current.UsageSummary == usageSummary && current.FreeText == freeText
                && current.StatusText == statusText && current.UsagePercent == pct && current.IsCached == isCached
                && current.RescanTip == Loc.DriveRescanTip)
            {
                current.SetActive(isActive);
                index++;
                continue;
            }
            var card = new DriveCardItem
            {
                DriveName = raw,
                DriveLetter = letter,
                Title = title,
                FreeText = freeText,
                UsageSummary = usageSummary,
                StatusText = statusText,
                UsagePercent = pct,
                IsActive = isActive,
                IsHighUsage = pct >= 90.0,
                IsCached = isCached,
                RescanTip = Loc.DriveRescanTip,
            };
            if (index >= _driveCards.Count) _driveCards.Add(card);
            else _driveCards[index] = card;
            index++;
        }
        while (_driveCards.Count > index) _driveCards.RemoveAt(_driveCards.Count - 1);
    }

    private readonly HashSet<string> _readingVolumes = new(StringComparer.OrdinalIgnoreCase);

    private async Task ReadVolumeAsync(string key)
    {
        try
        {
            var data = await Task.Run(() =>
            {
                var drive = new DriveInfo(key);
                return drive.IsReady ? (drive.VolumeLabel, Math.Max(1, drive.TotalSize), drive.TotalFreeSpace)
                    : ("", 0L, 0L);
            });
            _driveInfoMemo[key] = (data.Item1, data.Item2, data.Item3, Environment.TickCount64);
            if (key == NormalizeDriveKey(DriveBox.SelectedItem?.ToString())) UpdateVolumeInfo();
            else RefreshDriveCards();
        }
        catch (Exception ex)
        {
            _driveInfoMemo[key] = ("", 0, 0, Environment.TickCount64);
            AppLog.Write(new LogEntry(DateTime.UtcNow, LogLevel.Debug, "UI", "", "volume-info", ex.GetType().Name));
        }
        finally { _readingVolumes.Remove(key); }
    }

    private void DriveCardBtn_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.DataContext is not DriveCardItem card || DriveBox == null)
            return;
        if (!string.Equals(DriveBox.SelectedItem?.ToString(), card.DriveName, StringComparison.OrdinalIgnoreCase))
            DriveBox.SelectedItem = card.DriveName;
        if (_rightTab != RightTab.Clean && _rightTab != RightTab.Organize)
            ShowRightTab(RightTab.Clean);
    }

    private void DriveCardRescan_Click(object sender, RoutedEventArgs e)
    {
        e.Handled = true;
        if ((sender as FrameworkElement)?.DataContext is not DriveCardItem card || DriveBox == null)
            return;
        if (_rightTab != RightTab.Clean && _rightTab != RightTab.Organize)
            ShowRightTab(RightTab.Clean);

        InvalidateDriveCache(card.DriveName);
        if (string.Equals(DriveBox.SelectedItem?.ToString(), card.DriveName, StringComparison.OrdinalIgnoreCase))
        {
            if (!_scanning) RunScan();
            return;
        }
        DriveBox.SelectedItem = card.DriveName;
    }

    protected override void OnClosed(EventArgs e)
    {
        StopFolderIndex();
        CancelQuietly(_driveSwitchCts);
        _scanGeneration++;
        CancelQuietly(_scanCts);
        CancelQuietly(_analyzeCts);
        CancelQuietly(_dupCts);
        CancelQuietly(_snapshotCts);
        CancelQuietly(_aiConfigCts);
        CancelQuietly(_agentCts);
        ResetFeedback();
        base.OnClosed(e);
    }
}
