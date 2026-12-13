using System.Collections.ObjectModel;
using System.ComponentModel;
using System.IO;
using System.Windows;
using System.Windows.Input;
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
    public bool IsPreloading { get; init; }
    public string RescanTip { get; init; } = "";
}

/// <summary>
/// 启动多盘自动扫描（C:\ 与 D:\）、卸载清单预加载，以及跨盘切换秒级缓存。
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
        public DateTimeOffset ScannedAt { get; set; }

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
        public required ObservableCollection<OrganizeNode> Rows { get; init; }
        public required List<OrganizeNode> All { get; init; }
        public required List<OrganizeNode> Roots { get; init; }
        public required Dictionary<FileEntry, OrganizeNode> ByDir { get; init; }
        public required IReadOnlyList<string> EntryPoints { get; init; }
        public int Unlisted { get; init; }
        public string Note { get; init; } = "";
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
        public bool Sorted { get; init; }
        public bool KeepHeader { get; init; }
        public DateTime? RestoredUtc { get; init; }
        public string Warning { get; init; } = "";
        public bool ReportShown { get; init; }
        public double Offset { get; init; }
        public OrganizeNode? Selected { get; init; }
        public StorageTotals? Storage { get; init; }
    }

    private CancellationTokenSource? _driveSwitchCts;
    private bool _loadingDrive;

    private readonly Dictionary<string, DriveScanCacheEntry> _driveCache = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, Task<DriveScanCacheEntry?>> _bgScanTasks = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, (string Label, long Total, long Free, long Tick)> _driveInfoMemo = new(StringComparer.OrdinalIgnoreCase);
    private readonly ObservableCollection<DriveCardItem> _driveCards = new();
    private CancellationTokenSource? _preloadCts;
    private string _activeDriveKey = "";
    private bool _startupQueueStarted;
    private FileEntry? _collectingFilesForRoot;
    private string _bgPreloadMessage = "";
    private bool _bgPreloadBusy;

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
        entry.ScannedAt = DateTimeOffset.Now;
        entry.AllFiles = _allFiles;
        entry.CleanReport = _report;
        entry.Layered = _layered;
        entry.DupIncomplete = _dupIncomplete;
        entry.AgentSession = _agentSession;
        entry.AgentReport = _lastAgentReport;
        entry.View = new DriveView
        {
            Rows = _organizeRows, All = _organizeAll, Roots = _organizeRoots, ByDir = _organizeByDir,
            EntryPoints = _organizeEntryPoints, Unlisted = _organizeUnlistedTotal, Note = _organizeNote,
            Annotations = _aiReportAnnotations, DirectFiles = _directFilesMaterialized,
            FilterExpanded = _filterExpandedNodes, DrillChildren = _filterDrillChildren,
            DrillOnly = _filterDrillOnlyNodes, Filter = _organizeColorFilter,
            PendingOnly = _organizePendingOnly, FilterSet = _organizeFilterSet,
            Classification = _classifyView, HasPlan = _classifyHasAiPlan && _classifyBuiltForScan == _scanGeneration,
            Sorted = _classifySortActive, KeepHeader = _classifyKeepHeaderVisible,
            RestoredUtc = _classifyRestoredFromDiskAtUtc, Warning = _classifyAiWarning,
            ReportShown = OrganizeReportPanel?.Visibility == Visibility.Visible,
            Offset = FindScrollViewer(OrganizeGrid)?.VerticalOffset ?? 0,
            Selected = OrganizeGrid?.SelectedItem as OrganizeNode, Storage = _storageTotals,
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
            Note = tree.Skipped > 0 ? Loc.OrganizeSkippedNoAccess(tree.Skipped) : "",
            Storage = CalculateStorageTotals(SnapshotStorage(tree.All)),
        };
    }

    private void AttachDriveView(DriveView view)
    {
        _organizeGeneration++;
        _organizeBuiltForScan = _scanGeneration;
        _organizeRows = view.Rows;
        _organizeAll = view.All;
        _organizeRoots = view.Roots;
        _organizeByDir = view.ByDir;
        _organizeEntryPoints = view.EntryPoints;
        _organizeUnlistedTotal = view.Unlisted;
        _organizeNote = view.Note;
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
        _classifyHasAiPlan = view.HasPlan;
        _classifyBuiltForScan = view.HasPlan ? _scanGeneration : -1;
        _classifyBuiltForDrive = view.HasPlan ? _activeDriveKey : "";
        _classifySortActive = view.Sorted;
        _classifyKeepHeaderVisible = view.KeepHeader;
        _classifyRestoredFromDiskAtUtc = view.RestoredUtc;
        _classifyAiWarning = view.Warning;
        _classifyAnimInFlight = false;
        _activeFlightEndTick.Clear();
        _storageRevision++;
        _storageTotals = view.Storage;
        if (_storageTotals == null && view.All.Count > 0) UpdateStorageBreakdownBar();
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
        _lastAgentError = _agentProgressText = "";
        _loadingDrive = false;
        SetTopScanBeam(false);
        AttachDriveView(view);
        ShowOrganizeState(view.Roots.Count == 0 ? OrganizeStateKind.Empty : OrganizeStateKind.None);
        UpdateOrganizeHeader();
        UpdateVolumeInfo();
        RefreshFolderDeleteBar(animate: false);
        ShowScanQuality();
        if (CleanPane?.Visibility == Visibility.Visible) RefreshCleanUi();
        else RefreshOrganizeClassifyShortcutBar();
        UpdateAiReportButton();
        UpdateStopButton();
        bool showReport = view.ReportShown && entry.AgentReport != null;
        if (showReport) ShowDockedAgentReport(entry.AgentReport!, animate: false);
        else SetDockedReportVisible(false, animate: false);
        SetStatus($"{entry.Drive} 已就绪");
        if (entry.CleanReport == null && CleanPane?.Visibility == Visibility.Visible)
            _ = RunCleanPipelineAsync(entry.Root);
    }

    private async Task HandleDriveSelectionChangedAsync()
    {
        if (!IsUiReady) return;
        string target = NormalizeDriveKey(DriveBox.SelectedItem?.ToString());
        if (target.Length == 0 || target == _activeDriveKey) return;
        var watch = System.Diagnostics.Stopwatch.StartNew();
        CancelQuietly(_driveSwitchCts);
        using var request = new CancellationTokenSource();
        _driveSwitchCts = request;
        var ct = request.Token;
        CancelStartupChoreographyAndFlush();
        if (!_loadingDrive) SaveActiveDriveToCache();
        CancelQuietly(_scanCts);
        CancelQuietly(_classifyCts);
        CancelQuietly(_agentCts);
        InvalidateFollowUpStages();
        int generation = ++_scanGeneration;
        _layerGeneration++;
        _scanning = false;
        _activeDriveKey = target;
        _cleanScopeRoot = null;
        ScanProgressPanel.Visibility = Visibility.Collapsed;
        ScanProgressBar.IsIndeterminate = false;
        HideCleanProgress();
        CloseOrganizeItemDetail();
        if (_scanRingActive) CompleteRadialScanGrowthImmediate();
        if (_agentBusy) SetRadialAiRotating(false);
        bool Current() => !ct.IsCancellationRequested && generation == _scanGeneration && target == _activeDriveKey;
        try
        {
            bool diskSnapshot = false;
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
                SetDockedReportVisible(false, animate: false);
                UpdateVolumeInfo();
                UpdateOrganizeHeader();
                RefreshOrganizeClassifyShortcutBar();
                RefreshFolderDeleteBar(animate: false);
                UpdateAiReportButton();
                UpdateStopButton();
                SetTopScanBeam(true);
                SetStatus($"正在加载 {target}…");
                ShowOrganizeState(OrganizeStateKind.Scanning);
                if (entry == null)
                {
                    var root = await Task.Run(() => OrganizeTreeCache.TryLoad(target, out _), ct);
                    if (!Current()) return;
                    if (!_driveCache.TryGetValue(target, out entry))
                    {
                        if (root != null)
                        {
                            entry = new DriveScanCacheEntry { Drive = target, Root = root };
                            diskSnapshot = true;
                        }
                        else if (_bgScanTasks.TryGetValue(target, out var pending))
                            entry = await pending.WaitAsync(ct);
                    }
                }
                if (!Current()) return;
                if (entry == null)
                {
                    _loadingDrive = false;
                    SetTopScanBeam(false);
                    RunScan();
                    return;
                }
                if (entry.View == null)
                {
                    string signature = AiConfigSignature();
                    var prepared = await Task.Run(() => PrepareDriveView(entry.Root, generation, signature, ct), ct);
                    if (!Current()) return;
                    entry.View = prepared;
                }
                _driveCache[target] = entry;
            }
            double preparedMs = watch.Elapsed.TotalMilliseconds;
            RestoreDriveFromCache(entry!);
            double appliedMs = watch.Elapsed.TotalMilliseconds;
            _ = TraceDriveSwitchAsync(watch, generation, hot, preparedMs, appliedMs);
            if (!entry!.ClassificationChecked && !entry.View!.HasPlan && !_agentBusy)
            {
                await TryRestorePersistedVirtualClassifyAsync(entry.Root, generation, target);
                if (!Current()) return;
                entry.ClassificationChecked = true;
            }
            if (diskSnapshot && !_agentBusy && !_bgScanTasks.ContainsKey(target))
                _ = RunScanCoreAsync(silentRefresh: true);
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

    private void ShowBgPreloadBanner(string message, bool busy)
    {
        _bgPreloadMessage = message ?? "";
        _bgPreloadBusy = busy;
        if (BgPreloadBanner == null || BgPreloadText == null) return;
        string bgKey = busy ? "BrandAccentSoft" : "CardSurface";
        string fgKey = busy ? "BrandAccent" : "TextDim";
        string borderKey = busy ? "BrandAccentSoft" : "Border";
        BgPreloadBanner.Background = ThemeService.Brush(bgKey);
        BgPreloadBanner.BorderBrush = ThemeService.Brush(borderKey);
        BgPreloadText.Foreground = ThemeService.Brush(fgKey);
        BgPreloadText.Text = _bgPreloadMessage;
        if (BgPreloadProgress != null)
        {
            BgPreloadProgress.Foreground = ThemeService.Brush("BrandAccent");
            BgPreloadProgress.Visibility = busy ? Visibility.Visible : Visibility.Collapsed;
        }
        bool wasHidden = BgPreloadBanner.Visibility != Visibility.Visible;
        BgPreloadBanner.Visibility = Visibility.Visible;
        if (wasHidden)
            AnimateSlideFadeIn(BgPreloadBanner, offsetY: -6, durationMs: 200, fromOpacity: 0.0);
        RefreshDriveCards();
    }

    private void HideBgPreloadBanner()
    {
        _bgPreloadMessage = "";
        if (BgPreloadBanner != null)
            BgPreloadBanner.Visibility = Visibility.Collapsed;
        RefreshDriveCards();
    }

    private void RefreshBgPreloadTheme()
    {
        if (BgPreloadBanner == null || BgPreloadBanner.Visibility != Visibility.Visible || _bgPreloadMessage.Length == 0)
            return;
        string bgKey = _bgPreloadBusy ? "BrandAccentSoft" : "CardSurface";
        string fgKey = _bgPreloadBusy ? "BrandAccent" : "TextDim";
        string borderKey = _bgPreloadBusy ? "BrandAccentSoft" : "Border";
        BgPreloadBanner.Background = ThemeService.Brush(bgKey);
        BgPreloadBanner.BorderBrush = ThemeService.Brush(borderKey);
        if (BgPreloadText != null) BgPreloadText.Foreground = ThemeService.Brush(fgKey);
        if (BgPreloadProgress != null) BgPreloadProgress.Foreground = ThemeService.Brush("BrandAccent");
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
            bool isPreloading = _bgScanTasks.ContainsKey(key);
            bool isCached = _driveCache.ContainsKey(key) || (isActive && _root != null && !_scanning);
            string statusText = isPreloading
                ? Loc.DrivePreloadingTag
                : isCached
                    ? Loc.DriveCachedTag
                    : $"{pct:0.#}%";

            if (index < _driveCards.Count && _driveCards[index] is var current && current.DriveName == raw
                && current.Title == title && current.UsageSummary == usageSummary && current.FreeText == freeText
                && current.StatusText == statusText && current.UsagePercent == pct && current.IsCached == isCached
                && current.IsPreloading == isPreloading && current.RescanTip == Loc.DriveRescanTip)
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
                IsPreloading = isPreloading,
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
        if (sender is System.Windows.Controls.Button { Content: UIElement icon })
            AnimateSpinIconOnce(icon, 480);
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

    private async Task ShowBgPreloadDoneBrieflyAsync(string message, CancellationToken ct)
    {
        try
        {
            ShowBgPreloadBanner(message, busy: false);
            await Task.Delay(4000, ct);
            if (!ct.IsCancellationRequested && BgPreloadText?.Text == message)
                HideBgPreloadBanner();
        }
        catch (OperationCanceledException)
        {
            HideBgPreloadBanner();
        }
    }

    /// <summary>
    /// 首盘（C:\）首帧展示稳定后，延后在低优先级后台串联完成预载：
    /// 1) 静默校准并持久化另一块常驻盘（如 D:\）的轻量目录树缓存；
    /// 2) 稍后按需补齐卸载清点所需的扁平清单，彻底消除刚开软件时的 Gen2 GC 与 UI 卡顿。
    /// </summary>
    private async void StartStartupPreloadQueueAsync()
    {
        if (_startupQueueStarted) return;
        _startupQueueStarted = true;

        if (_preloadCts == null || _preloadCts.IsCancellationRequested)
            _preloadCts = new CancellationTokenSource();
        var ct = _preloadCts.Token;

        var doneParts = new List<string>();
        if (_activeDriveKey.Length > 0) doneParts.Add(_activeDriveKey.TrimEnd('\\'));

        try
        {
            // 先让首屏动画、圆环与用户首批交互完全平稳过渡，再静默做后台任务
            await Task.Delay(1200, ct);

            // 1) 串联预扫另一块启动目标盘（C:\ / D:\）并写入轻量持久化目录缓存
            var pendingDrives = new List<string>();
            if (DriveBox?.ItemsSource is IEnumerable<string> available)
            {
                var targets = new[] { @"C:\", @"D:\" };
                foreach (var raw in available)
                {
                    string key = NormalizeDriveKey(raw);
                    if (!targets.Any(t => string.Equals(t, key, StringComparison.OrdinalIgnoreCase)))
                        continue;
                    if (string.Equals(key, _activeDriveKey, StringComparison.OrdinalIgnoreCase))
                        continue;
                    if (_driveCache.ContainsKey(key) || _bgScanTasks.ContainsKey(key))
                        continue;
                    pendingDrives.Add(key);
                }
            }

            foreach (var key in pendingDrives)
            {
                ct.ThrowIfCancellationRequested();
                ShowBgPreloadBanner($"{key.TrimEnd('\\')} 同步中", busy: true);
                var task = PreloadDriveInBackgroundAsync(key);
                _bgScanTasks[key] = task;
                var entry = await task;
                if (entry != null) doneParts.Add(key.TrimEnd('\\'));
                await Task.Delay(350, ct);
            }

            // 2) 轻量读取已安装目录快照，补齐本地用途识别证据（不依赖重型卸载清点）
            await RefreshInstalledEvidenceFastAsync(ct);

            if (doneParts.Count > 0)
                _ = ShowBgPreloadDoneBrieflyAsync($"已就绪 · {string.Join(" / ", doneParts)}", ct);
            else
                HideBgPreloadBanner();
        }
        catch (OperationCanceledException)
        {
            HideBgPreloadBanner();
        }
        catch (Exception ex)
        {
            AppLog.Record("Scan", ex, "startup preload queue failed");
            HideBgPreloadBanner();
        }
    }

    private async Task EnsureActiveFilesCollectedAsync(FileEntry activeRoot, CancellationToken ct = default)
    {
        if (ReferenceEquals(_collectingFilesForRoot, activeRoot)) return;
        _collectingFilesForRoot = activeRoot;
        try
        {
            var collected = await Task.Run(() => CollectFilesLowPriority(activeRoot), ct);
            if (!ReferenceEquals(_root, activeRoot)) return;
            _allFiles = collected;
            SaveActiveDriveToCache();
        }
        catch (OperationCanceledException)
        {
        }
        catch (Exception ex)
        {
            AppLog.Record("Scan", ex, "collect root files in background");
        }
        finally
        {
            if (ReferenceEquals(_collectingFilesForRoot, activeRoot))
                _collectingFilesForRoot = null;
        }
    }

    private static List<FileEntry> CollectFilesLowPriority(FileEntry root)
    {
        var prev = Thread.CurrentThread.Priority;
        try
        {
            Thread.CurrentThread.Priority = ThreadPriority.BelowNormal;
            return CollectFiles(root);
        }
        finally
        {
            Thread.CurrentThread.Priority = prev;
        }
    }

    private async Task<DriveScanCacheEntry?> PreloadDriveInBackgroundAsync(string driveKey)
    {
        if (_preloadCts == null || _preloadCts.IsCancellationRequested)
            _preloadCts = new CancellationTokenSource();
        var ct = _preloadCts.Token;
        var sw = System.Diagnostics.Stopwatch.StartNew();

        try
        {
            var bgWorkflow = new CleanupWorkflowService(new MftScanService(), new RecursiveScanService());
            var outcome = await bgWorkflow.ScanAsync(driveKey, progress: null, ct);
            ct.ThrowIfCancellationRequested();

            // 后台轻量落盘目录树缓存，便于下次冷启动直接秒开 D:
            _ = Task.Run(() => OrganizeTreeCache.Save(outcome.Root, ct), ct);

            var files = await Task.Run(() => CollectFilesLowPriority(outcome.Root), ct);
            ct.ThrowIfCancellationRequested();
            sw.Stop();

            if (_driveCache.TryGetValue(driveKey, out var existing)) return existing;
            if ((_scanning || _root != null) && string.Equals(_activeDriveKey, driveKey, StringComparison.OrdinalIgnoreCase))
                return null;

            var entry = new DriveScanCacheEntry
            {
                Drive = driveKey,
                Root = outcome.Root,
                Quality = outcome.Quality,
                UsedFallback = outcome.UsedFallback,
                FallbackReason = outcome.FallbackReason,
                ScanElapsedSeconds = sw.Elapsed.TotalSeconds,
                ScannedAt = DateTimeOffset.Now,
                AllFiles = files,
            };
            _driveCache[driveKey] = entry;
            RefreshDriveCards();
            AppLog.Info("Scan", $"background preload cached drive={driveKey} files={files.Count} ms={sw.ElapsedMilliseconds}");

            return entry;
        }
        catch (OperationCanceledException)
        {
            AppLog.Info("Scan", $"background preload canceled drive={driveKey}");
            return null;
        }
        catch (Exception ex)
        {
            AppLog.Record("Scan", ex, $"background preload failed drive={driveKey}");
            return null;
        }
        finally
        {
            _bgScanTasks.Remove(driveKey);
        }
    }

    /// <summary>合并已缓存的全部磁盘文件清单，使「卸载」页能跨 C:\ 与 D:\ 同时核对软件实际占用。</summary>
    private List<FileEntry> GetAllCachedScanFiles()
    {
        if (_driveCache.Count == 0) return _allFiles;
        var seen = new HashSet<FileEntry>();
        var merged = new List<FileEntry>(_allFiles.Count + 4096);
        foreach (var f in _allFiles)
            if (seen.Add(f)) merged.Add(f);
        foreach (var entry in _driveCache.Values)
        {
            foreach (var f in entry.AllFiles)
                if (seen.Add(f)) merged.Add(f);
        }
        return merged;
    }

    private async Task RefreshInstalledEvidenceFastAsync(CancellationToken ct = default)
    {
        try
        {
            _classifyFastInstalled ??= await Task.Run(FolderClassificationService.ReadInstalledLocationsFast, ct);
            InjectInstalledEvidence(_classifyFastInstalled);
        }
        catch (OperationCanceledException)
        {
        }
        catch (Exception ex)
        {
            AppLog.Record("Evidence", ex, "refresh installed evidence fast");
        }
    }

    protected override void OnClosed(EventArgs e)
    {
        CancelQuietly(_driveSwitchCts);
        _scanGeneration++;
        _storageRevision++;
        CancelQuietly(_scanCts);
        CancelQuietly(_analyzeCts);
        CancelQuietly(_dupCts);
        CancelQuietly(_snapshotCts);
        CancelQuietly(_aiConfigCts);
        CancelQuietly(_preloadCts);
        CancelQuietly(_agentCts);
        base.OnClosed(e);
    }
}
