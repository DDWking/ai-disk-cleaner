using System.Collections.ObjectModel;
using System.IO;
using System.Threading.Channels;
using System.Windows;
using System.Windows.Input;
using AiDiskCleaner.Core;
using AiDiskCleaner.Core.Agent;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using AiDiskCleaner.Core.Graph;
using AiDiskCleaner.Core.Llm;
using AiDiskCleaner.Core.Scan;
using AiDiskCleaner.Core.Storage;
using AiDiskCleaner.Services;

namespace AiDiskCleaner.ViewModels;

public sealed class MainWorkbenchViewModel : ObservableObject, IDisposable
{
    private const int MaxDisplayedKeptItems = 300;

    private readonly Func<string, IProgress<string>?, CancellationToken, Task<InMemoryVolumeScanResult>> _scanAsync;
    private readonly Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>> _collectAnchorsAsync;
    private readonly Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>> _refreshAnchorsAsync;
    private readonly Func<string, IReadOnlyList<ScanArena>, IReadOnlyList<LiveAnchorRecord>, IReadOnlyList<VolumeReconciliation>,
        IReadOnlySet<string>, CancellationToken, Task<SemanticAggregationResult>> _aggregateAsync;
    private readonly IFastDiskAiAnalyzer _aiAnalyzer;
    private readonly IV4CleanupExecutor _cleanupExecutor;
    private readonly IExecutionPathFence _pathFence;
    private string? _directoryNodeBlockReason;
    private readonly SqliteCatalogStore _catalogStore;
    private readonly V4ModelConfigStore _modelConfigStore;
    private readonly IUiDispatcher _dispatcher;
    private readonly Func<IReadOnlyList<DriveOptionItem>> _driveProvider;
    private readonly Action<string> _copyPath;
    private readonly Func<string, RevealResult> _revealPath;
    private readonly Func<bool> _getIsDarkTheme;
    private readonly Action<bool> _applyTheme;
    private readonly Action _exitApplication;
    private readonly Func<(bool Ok, string? Error)> _restartAsAdmin;
    private readonly Action<string> _openFolder;
    private readonly Action? _evictCachedArenas;
    private readonly string _dataDirectoryPath;
    private readonly string _logDirectoryPath;

    private readonly List<WorkbenchItemViewModel> _items = [];
    private readonly List<KeptItemViewModel> _keptItems = [];
    private readonly Dictionary<string, DriveScanSession> _driveSessions = new(StringComparer.OrdinalIgnoreCase);

    private CancellationTokenSource? _scanCts;
    private CancellationTokenSource? _aiCts;
    private CancellationTokenSource? _recyclePreflightCts;
    private CancellationTokenSource? _selectionCheckCts;
    private Task? _selectionCheckTask;
    private long _selectionCheckGeneration;
    private readonly SemaphoreSlim _scanExecutionGate = new(1, 1);
    private long _scanGeneration;
    private long _aiGeneration;
    private string _scanId = string.Empty;
    private SemanticAggregationResult? _lastAggregation;
    private ScanArena? _lastArena;
    private IReadOnlyList<string> _aiProtectedSubtreePaths = [];
    private IReadOnlyList<string> _aiProtectedEntityPaths = [];
    private VolumeReconciliation? _lastVolumeReconciliation;

    private DriveOptionItem? _selectedDrive;
    private WorkbenchItemViewModel? _selectedItem;
    private KeptItemViewModel? _selectedKeptItem;
    private CleanFilterTab _activeFilter;
    private KeptSubFilter _keptFilterMode = KeptSubFilter.UserManual;
    private CleanSortMode _sortMode = CleanSortMode.SizeDesc;
    private RightInspectorMode _rightMode;
    private PrimaryViewTab _activePrimaryTab;
    private string _searchQuery = string.Empty;
    private StorageBarMetrics _storageBar = EmptyStorageBar();
    private string _statusHeadline = "选择磁盘开始扫描。";
    private string _aiProgressText = string.Empty;
    private string _activeProgressText = string.Empty;
    private bool _isProgressIndeterminate;
    private double _progressPercent;
    private string? _warningBannerText;
    private bool _isScanning;
    private bool _isAiAnalyzing;
    private bool _isExecutingCleanup;
    private bool _isPreparingRecycle;
    private bool _isConfirmDialogOpen;
    private bool _bypassRecycleBinPermanentDelete;

    public bool BypassRecycleBinPermanentDelete
    {
        get => _bypassRecycleBinPermanentDelete;
        set
        {
            if (SetProperty(ref _bypassRecycleBinPermanentDelete, value))
            {
                OnPropertyChanged(nameof(ConfirmCleanupButtonText));
                OnPropertyChanged(nameof(ConfirmDestinationText));
            }
        }
    }
    public string ConfirmCleanupButtonText => BypassRecycleBinPermanentDelete ? "确认永久删除" : "移入回收站";
    public string ConfirmDestinationText => BypassRecycleBinPermanentDelete
        ? "将永久删除所选项目，不移入 Windows 回收站。"
        : PendingConfirmSummary?.DetailText ?? string.Empty;
    public ICommand OpenRecycleBinCommand { get; }
    private CleanupConfirmSummary? _pendingConfirmSummary;
    private CleanupOutcomeBanner? _lastCleanupBanner;
    private bool _isAiConfigDialogOpen;
    private bool _isAppSettingsDialogOpen;
    private bool _isElevationPromptOpen;
    private bool _keptDirty = true;
    private string _lastKeptSearch = string.Empty;
    private KeptSubFilter _lastKeptFilter = (KeptSubFilter)(-1);
    private CleanSortMode _lastKeptSort = (CleanSortMode)(-1);
    private string? _keptTruncatedNotice;
    private IReadOnlyList<SignedCleanupOrder>? _pendingConfirmOrders;
    private IReadOnlyList<string>? _pendingConfirmCardIds;
    private string? _pendingConfirmScanId;
    private bool _pendingConfirmIsDirectoryNode;

    public MainWorkbenchViewModel() : this(CreateProductionServices()) { }

    private MainWorkbenchViewModel(ProductionServices services)
        : this(services.ScanAsync, services.CollectAnchorsAsync, services.AggregateAsync, services.Analyzer,
            services.Executor, services.Catalog, services.ModelConfig, services.LlmClient,
            new WpfUiDispatcher(), GetReadyDrives, CopyToClipboard, ShellReveal.Reveal,
            () => ThemeService.CurrentTheme == AppTheme.Dark,
            dark => App.SaveTheme(dark ? AppTheme.Dark : AppTheme.Light),
            evictCachedArenas: services.EvictCachedArenas, refreshAnchorsAsync: services.RefreshAnchorsAsync) { }

    public MainWorkbenchViewModel(
        Func<string, IProgress<string>?, CancellationToken, Task<InMemoryVolumeScanResult>> scanAsync,
        Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>> collectAnchorsAsync,
        Func<string, IReadOnlyList<ScanArena>, IReadOnlyList<LiveAnchorRecord>, IReadOnlyList<VolumeReconciliation>,
            IReadOnlySet<string>, CancellationToken, Task<SemanticAggregationResult>> aggregateAsync,
        IFastDiskAiAnalyzer aiAnalyzer,
        IV4CleanupExecutor cleanupExecutor,
        SqliteCatalogStore catalogStore,
        V4ModelConfigStore modelConfigStore,
        IUnifiedLlmClient llmClient,
        IUiDispatcher dispatcher,
        Func<IReadOnlyList<DriveOptionItem>>? driveProvider = null,
        Action<string>? copyPath = null,
        Func<string, RevealResult>? revealPath = null,
        Func<bool>? getIsDarkTheme = null,
        Action<bool>? applyTheme = null,
        Func<bool>? isElevatedProvider = null,
        Func<(bool Ok, string? Error)>? restartAsAdmin = null,
        Action<string>? openFolder = null,
        string? dataDirectoryPath = null,
        string? logDirectoryPath = null,
        Action? evictCachedArenas = null,
        Action? openRecycleBin = null,
        Action? exitApplication = null,
        IExecutionPathFence? pathFence = null,
        Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>>? refreshAnchorsAsync = null)
    {
        _scanAsync = scanAsync ?? throw new ArgumentNullException(nameof(scanAsync));
        _collectAnchorsAsync = collectAnchorsAsync ?? throw new ArgumentNullException(nameof(collectAnchorsAsync));
        _refreshAnchorsAsync = refreshAnchorsAsync ?? _collectAnchorsAsync;
        _aggregateAsync = aggregateAsync ?? throw new ArgumentNullException(nameof(aggregateAsync));
        _aiAnalyzer = aiAnalyzer ?? throw new ArgumentNullException(nameof(aiAnalyzer));
        _cleanupExecutor = cleanupExecutor ?? throw new ArgumentNullException(nameof(cleanupExecutor));
        _pathFence = pathFence ?? new ExecutionPathFence();
        _catalogStore = catalogStore ?? throw new ArgumentNullException(nameof(catalogStore));
        _modelConfigStore = modelConfigStore ?? throw new ArgumentNullException(nameof(modelConfigStore));
        _dispatcher = dispatcher ?? throw new ArgumentNullException(nameof(dispatcher));
        _driveProvider = driveProvider ?? GetReadyDrives;
        _copyPath = copyPath ?? CopyToClipboard;
        _revealPath = revealPath ?? ShellReveal.Reveal;
        _getIsDarkTheme = getIsDarkTheme ?? (() => ThemeService.CurrentTheme == AppTheme.Dark);
        _applyTheme = applyTheme ?? (dark => App.SaveTheme(dark ? AppTheme.Dark : AppTheme.Light));
        _exitApplication = exitApplication ?? (() => Application.Current?.Shutdown());
        _restartAsAdmin = restartAsAdmin ?? DefaultRestartAsAdmin;
        _openFolder = openFolder ?? (path => ShellReveal.Reveal(path));
        _evictCachedArenas = evictCachedArenas;
        _dataDirectoryPath = string.IsNullOrWhiteSpace(dataDirectoryPath) ? AppPaths.ConfigDirectory : dataDirectoryPath;
        _logDirectoryPath = string.IsNullOrWhiteSpace(logDirectoryPath) ? AppLog.DirectoryPath : logDirectoryPath;
        IsElevated = (isElevatedProvider ?? ElevationHelper.IsAdministrator)();
        IsElevationPromptOpen = !IsElevated;

        DirectoryBrowser = new DirectoryBrowserViewModel();
        DirectoryBrowser.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName != nameof(DirectoryBrowser.SelectedNode)) return;
            RefreshDirectoryNodeProtection();
        };
        ModelSettings = new ModelSettingsViewModel(_modelConfigStore, llmClient, _dispatcher, _getIsDarkTheme, _applyTheme);
        ModelSettings.SavedSuccessfully += () =>
        {
            IsAiConfigDialogOpen = false;
            OnPropertyChanged(nameof(IsModelConfigured));
            OnPropertyChanged(nameof(ModelStatusText));
            OnPropertyChanged(nameof(AiHeaderLabel));
            StatusHeadline = IsModelConfigured ? "AI 模型配置已保存，可点击「AI 深度分析」开始复核。" : "配置已保存，可继续使用本地扫描。";
            RaiseCommands();
        };

        StartScanCommand = new AsyncRelayCommand(StartScanAsync, () => IsElevated && SelectedDrive is not null && (!IsBusy || IsPreparingRecycle), allowConcurrentExecution: true);
        CancelScanCommand = new RelayCommand(CancelScan, () => IsScanning || IsAiAnalyzing || IsPreparingRecycle);
        StartAiAnalysisCommand = new AsyncRelayCommand(StartAiAnalysisAsync, () => CanStartAiAnalysis, allowConcurrentExecution: true);
        CancelAiAnalysisCommand = new RelayCommand(CancelAiAnalysis, () => IsAiAnalyzing);
        SetFilterCommand = new RelayCommand<object?>(SetFilter);
        SetKeptSubFilterCommand = new RelayCommand<object?>(SetKeptSubFilter);
        ToggleSystemProtectedInKeptCommand = new RelayCommand(() => ShowSystemProtectedInKept = !ShowSystemProtectedInKept);
        ToggleSortModeCommand = new RelayCommand(ToggleSortMode);
        ClearSearchCommand = new RelayCommand(() => SearchQuery = string.Empty, () => HasSearchQuery);
        SetPrimaryTabCommand = new RelayCommand<object?>(SetPrimaryTab);
        SelectDriveCommand = new RelayCommand<object?>(SelectDrive, _ => !IsBusy || IsPreparingRecycle);
        SelectAllSafeCommand = new RelayCommand(SelectAllSafe, () => SafeCount > 0 && !IsScanning && !IsExecutingCleanup);
        ClearSelectionCommand = new RelayCommand(ClearSelection, () => SelectedCount > 0);
        ToggleSelectAllFilteredCommand = new RelayCommand(ToggleSelectAllFiltered, () => FilteredItems.Count > 0 && !IsScanning && !IsExecutingCleanup);
        RequestCleanupCommand = new RelayCommand(RequestCleanup, () => CanExecuteCleanup);
        RequestRecycleDirectoryNodeCommand = new AsyncRelayCommand(RequestRecycleDirectoryNodeAsync, () => CanRecycleDirectoryNode && !IsBusy);
        ConfirmCleanupCommand = new AsyncRelayCommand(ConfirmCleanupAsync, () => IsConfirmDialogOpen && _pendingConfirmOrders is { Count: > 0 } && !IsBusy);
        CancelConfirmCommand = new RelayCommand(InvalidatePendingConfirmation, () => IsConfirmDialogOpen);
        DismissBannerCommand = new RelayCommand(() => LastCleanupBanner = null, () => HasCleanupBanner);
        OpenRecycleBinCommand = new RelayCommand(openRecycleBin ?? (() =>
            System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("explorer.exe", "shell:RecycleBinFolder")
                { UseShellExecute = true })));
        DismissWarningCommand = new RelayCommand(() => WarningBannerText = null, () => HasWarningBanner);
        RememberKeepSelectedCommand = new AsyncRelayCommand(RememberKeepSelectedAsync, () => (SelectedCount > 0 || SelectedItem is not null) && !IsBusy);
        UndoKeepCommand = new AsyncRelayCommand<KeptItemViewModel>(UndoKeepAsync, item => item is not null && !IsBusy);
        ToggleSelectedItemCheckCommand = new RelayCommand<object?>(ToggleSelectedItemCheck);
        ToggleInspectorModeCommand = new RelayCommand(() => RightMode = IsDetailsMode ? RightInspectorMode.DirectoryTree : RightInspectorMode.Details);
        SetDetailsModeCommand = new RelayCommand(() => RightMode = RightInspectorMode.Details);
        SetTreeModeCommand = new RelayCommand(() => RightMode = RightInspectorMode.DirectoryTree);
        ShowDirectoryTreeForSelectedCommand = new RelayCommand(ShowDirectoryTreeForSelected, () => SelectedItem is not null);
        ShowDirectoryTreeForKeptCommand = new RelayCommand(ShowDirectoryTreeForKept, () => SelectedKeptItem is not null);
        OpenAiConfigCommand = new RelayCommand(OpenAiConfigDialog, () => IsElevated);
        CloseAiConfigCommand = new RelayCommand(() => { ModelSettings.CancelPendingTest(); IsAiConfigDialogOpen = false; });
        OpenAppSettingsCommand = new RelayCommand(OpenAppSettingsDialog, () => IsElevated);
        CloseAppSettingsCommand = new RelayCommand(() => IsAppSettingsDialogOpen = false);
        ExitApplicationCommand = new RelayCommand(_exitApplication);
        RestartAsAdminCommand = new RelayCommand(ExecuteRestartAsAdmin, () => !IsElevated);
        OpenDataDirectoryCommand = new RelayCommand(() => _openFolder(_dataDirectoryPath));
        OpenLogDirectoryCommand = new RelayCommand(() => _openFolder(_logDirectoryPath));
        RevealPathCommand = new RelayCommand<string>(RevealPath);
        CopyPathCommand = new RelayCommand<string>(CopyPath);
        RefreshDrivesCommand = new RelayCommand(RefreshDrives);

        RefreshDrives();
    }

    public ObservableCollection<DriveOptionItem> Drives { get; } = [];
    public DriveOptionItem? SelectedDrive
    {
        get => _selectedDrive;
        set
        {
            if (!SetProperty(ref _selectedDrive, value)) return;
            CancelDirectoryProtectionCheck();
            CancelRecyclePreflight();
            OnPropertyChanged(nameof(StorageBar));
            OnPropertyChanged(nameof(StatusHeadline));
            RaiseCommands();
        }
    }

    public ObservableCollection<WorkbenchItemViewModel> FilteredItems { get; } = [];
    public ObservableCollection<KeptItemViewModel> FilteredKeptItems { get; } = [];

    public WorkbenchItemViewModel? SelectedItem
    {
        get => _selectedItem;
        set
        {
            if (!SetProperty(ref _selectedItem, value)) return;
            OnPropertyChanged(nameof(CanExecuteCleanup));
            ((RelayCommand)ShowDirectoryTreeForSelectedCommand).RaiseCanExecuteChanged();
            ((AsyncRelayCommand)RememberKeepSelectedCommand).RaiseCanExecuteChanged();
        }
    }

    public KeptItemViewModel? SelectedKeptItem
    {
        get => _selectedKeptItem;
        set
        {
            if (!SetProperty(ref _selectedKeptItem, value)) return;
            ((RelayCommand)ShowDirectoryTreeForKeptCommand).RaiseCanExecuteChanged();
        }
    }

    public CleanFilterTab ActiveFilter
    {
        get => _activeFilter;
        private set
        {
            if (SetProperty(ref _activeFilter, value)) RefreshFilteredItems();
        }
    }

    public KeptSubFilter KeptFilterMode
    {
        get => _keptFilterMode;
        private set
        {
            if (!SetProperty(ref _keptFilterMode, value)) return;
            OnPropertyChanged(nameof(ShowSystemProtectedInKept));
            OnPropertyChanged(nameof(SystemProtectedToggleText));
            _keptDirty = true;
            RefreshFilteredItems();
        }
    }

    public bool ShowSystemProtectedInKept
    {
        get => KeptFilterMode == KeptSubFilter.All;
        set => KeptFilterMode = value ? KeptSubFilter.All : KeptSubFilter.UserManual;
    }
    public string SystemProtectedToggleText => $"{(ShowSystemProtectedInKept ? "隐藏" : "显示")}系统保护项 ({KeptSystemCount})";

    public CleanSortMode SortMode
    {
        get => _sortMode;
        private set
        {
            if (!SetProperty(ref _sortMode, value)) return;
            OnPropertyChanged(nameof(SortModeLabel));
            RefreshFilteredItems();
        }
    }

    public string SortModeLabel => SortMode == CleanSortMode.SizeDesc ? "按体积 ▾" : "按名称 ▾";
    public bool IsKeptTabActive => ActiveFilter == CleanFilterTab.ProtectedKept;
    public bool IsCleanListActive => ActivePrimaryTab == PrimaryViewTab.DiskClean && !IsKeptTabActive;

    public RightInspectorMode RightMode
    {
        get => _rightMode;
        private set
        {
            if (!SetProperty(ref _rightMode, value)) return;
            OnPropertyChanged(nameof(IsDetailsMode));
            OnPropertyChanged(nameof(IsTreeMode));
            OnPropertyChanged(nameof(IsCleanDetailsVisible));
            OnPropertyChanged(nameof(IsKeptDetailsVisible));
        }
    }

    public bool IsDetailsMode => RightMode == RightInspectorMode.Details;
    public bool IsTreeMode => RightMode == RightInspectorMode.DirectoryTree;
    public bool IsCleanDetailsVisible => IsDetailsMode && !IsKeptTabActive;
    public bool IsKeptDetailsVisible => IsDetailsMode && IsKeptTabActive;

    public PrimaryViewTab ActivePrimaryTab
    {
        get => _activePrimaryTab;
        private set
        {
            if (!SetProperty(ref _activePrimaryTab, value)) return;
            OnPropertyChanged(nameof(IsDiskCleanTabActive));
            OnPropertyChanged(nameof(IsAppUninstallTabActive));
            OnPropertyChanged(nameof(IsCleanListActive));
            RefreshFilteredItems();
        }
    }

    public bool IsDiskCleanTabActive => ActivePrimaryTab == PrimaryViewTab.DiskClean;
    public bool IsAppUninstallTabActive => ActivePrimaryTab == PrimaryViewTab.AppUninstall;

    public string SearchQuery
    {
        get => _searchQuery;
        set
        {
            if (!SetProperty(ref _searchQuery, value ?? string.Empty)) return;
            OnPropertyChanged(nameof(HasSearchQuery));
            ((RelayCommand)ClearSearchCommand).RaiseCanExecuteChanged();
            RefreshFilteredItems();
        }
    }

    public bool HasSearchQuery => !string.IsNullOrWhiteSpace(SearchQuery);

    public StorageBarMetrics StorageBar
    {
        get
        {
            if (_lastVolumeReconciliation is not null && _storageBar.TotalCapacityBytes > 0)
                return _storageBar;

            if (SelectedDrive is null) return _storageBar;
            long total = SelectedDrive.TotalBytes;
            if (total <= 0) return _storageBar;
            long free = Math.Clamp(SelectedDrive.FreeBytes, 0, total);
            long used = Math.Max(0, total - free);
            double freeRatio = Math.Clamp(free / (double)total, 0.0, 1.0);
            double usedRatio = Math.Max(0.0, 1.0 - freeRatio);
            return new StorageBarMetrics(total, used, free, 0, 0, used, 0.0, 0.0, usedRatio, freeRatio,
                SelectedDrive.DisplayLabel,
                $"总容量 {FormatSizeHelper.FormatBytes(total)} · 可用 {FormatSizeHelper.FormatBytes(free)}",
                "安全清理 待扫描", "待确认 待扫描",
                $"系统与应用占用 {FormatSizeHelper.FormatBytes(used)}", $"可用 {FormatSizeHelper.FormatBytes(free)}");
        }
    }

    public string StatusHeadline { get => _statusHeadline; private set => SetProperty(ref _statusHeadline, value); }
    public string AiProgressText { get => _aiProgressText; private set => SetProperty(ref _aiProgressText, value); }
    public string ActiveProgressText { get => _activeProgressText; private set => SetProperty(ref _activeProgressText, value); }
    public bool IsProgressIndeterminate { get => _isProgressIndeterminate; private set => SetProperty(ref _isProgressIndeterminate, value); }
    public double ProgressPercent { get => _progressPercent; private set => SetProperty(ref _progressPercent, value); }
    public bool IsProgressVisible => IsBusy;

    public string? WarningBannerText
    {
        get => _warningBannerText;
        private set
        {
            if (SetProperty(ref _warningBannerText, value))
            {
                OnPropertyChanged(nameof(HasWarningBanner));
                ((RelayCommand)DismissWarningCommand).RaiseCanExecuteChanged();
            }
        }
    }

    public bool HasWarningBanner => !string.IsNullOrWhiteSpace(WarningBannerText);
    public bool IsScanning { get => _isScanning; private set { if (SetProperty(ref _isScanning, value)) NotifyBusyState(); } }
    public bool IsAiAnalyzing { get => _isAiAnalyzing; private set { if (SetProperty(ref _isAiAnalyzing, value)) NotifyBusyState(); } }
    public bool IsExecutingCleanup { get => _isExecutingCleanup; private set { if (SetProperty(ref _isExecutingCleanup, value)) NotifyBusyState(); } }
    public bool IsPreparingRecycle { get => _isPreparingRecycle; private set { if (SetProperty(ref _isPreparingRecycle, value)) NotifyBusyState(); } }
    public bool IsBusy => IsScanning || IsAiAnalyzing || IsExecutingCleanup || IsPreparingRecycle;
    public bool CanStartAiAnalysis => IsElevated && !IsBusy && _lastAggregation is not null && _lastArena is not null;

    public int AllCount => _items.Count;
    public int SafeCount => _items.Count(static item => item.IsSafeClean);
    public int ReviewCount => _items.Count(static item => item.IsReviewConfirm);
    public int KeptCount => _keptItems.Count;
    public int KeptManualCount => _keptItems.Count(static item => item.IsUserPersistedKeep);
    public int KeptSystemCount => _keptItems.Count(static item => !item.IsUserPersistedKeep);
    public string AllTabLabel => $"全部 {AllCount}";
    public string SafeTabLabel => $"安全清理 {SafeCount}";
    public string ReviewTabLabel => $"待确认 {ReviewCount}";
    public string KeptTabLabel => $"已保留 {KeptManualCount}";
    public string KeptAllSubLabel => $"全部 {KeptCount}";
    public string KeptManualSubLabel => $"手动保留 {KeptManualCount}";
    public string KeptSystemSubLabel => $"系统保护 {KeptSystemCount}";

    public string? KeptTruncatedNotice
    {
        get => _keptTruncatedNotice;
        private set
        {
            if (SetProperty(ref _keptTruncatedNotice, value))
            {
                OnPropertyChanged(nameof(ShowKeptTruncatedNotice));
            }
        }
    }

    public bool ShowKeptTruncatedNotice => IsKeptTabActive && !string.IsNullOrWhiteSpace(KeptTruncatedNotice);

    public int SelectedCount => _items.Count(static item => item.IsSelected);
    public long SelectedTotalBytes => _items.Where(static item => item.IsSelected).Sum(static item => item.DisplayBytes);
    public string SelectedSummaryText => SelectedCount == 0
        ? "未选择项目。"
        : $"已选择 {SelectedCount} 项，预计可释放 {FormatSizeHelper.FormatBytes(SelectedTotalBytes)}。";
    public string PrimaryCleanupButtonText => SelectedCount == 0
        ? "移入回收站"
        : $"移入回收站 ({SelectedCount} 项 · {FormatSizeHelper.FormatBytes(SelectedTotalBytes)})";

    public bool? IsAllFilteredSelected
    {
        get
        {
            if (FilteredItems.Count == 0) return false;
            int selected = FilteredItems.Count(static i => i.IsSelected);
            if (selected == 0) return false;
            if (selected == FilteredItems.Count) return true;
            return null;
        }
        set
        {
            if (FilteredItems.Count == 0) return;
            bool target = value switch
            {
                true => true,
                false => false,
                null => !FilteredItems.All(static i => i.IsSelected),
            };
            SetSelectAllFiltered(target);
        }
    }

    public bool CanExecuteCleanup => SelectedCount > 0 && !IsBusy;
    public bool HasItems => IsKeptTabActive ? FilteredKeptItems.Count > 0 : FilteredItems.Count > 0;
    public string EmptyListMessage => IsScanning
        ? "正在扫描并构建磁盘目录索引…"
        : IsKeptTabActive
            ? (!string.IsNullOrWhiteSpace(SearchQuery)
                ? "没有符合当前筛选条件的保留项目。"
                : KeptManualCount == 0 && !ShowSystemProtectedInKept
                    ? KeptSystemCount > 0 ? "暂无手动保留项目，可点击「显示系统保护项」查看自动保护的位置。" : "暂无手动保留项目。"
                    : "暂无保留项目。")
            : _items.Count == 0
                ? (IsAiAnalyzing ? "本地规则无直接匹配项，正在等待 AI 深度分析结果…" : "扫描后将在此显示可处理项目。")
                : "没有符合当前筛选条件的项目。";

    public bool IsConfirmDialogOpen { get => _isConfirmDialogOpen; private set { if (SetProperty(ref _isConfirmDialogOpen, value)) RaiseCommands(); } }
    public CleanupConfirmSummary? PendingConfirmSummary
    {
        get => _pendingConfirmSummary;
        private set
        {
            if (SetProperty(ref _pendingConfirmSummary, value))
                OnPropertyChanged(nameof(ConfirmDestinationText));
        }
    }
    public CleanupOutcomeBanner? LastCleanupBanner
    {
        get => _lastCleanupBanner;
        private set
        {
            if (SetProperty(ref _lastCleanupBanner, value))
            {
                OnPropertyChanged(nameof(HasCleanupBanner));
                ((RelayCommand)DismissBannerCommand).RaiseCanExecuteChanged();
            }
        }
    }

    public bool HasCleanupBanner => LastCleanupBanner is not null;
    public bool IsAiConfigDialogOpen { get => _isAiConfigDialogOpen; private set => SetProperty(ref _isAiConfigDialogOpen, value); }
    public bool IsAppSettingsDialogOpen { get => _isAppSettingsDialogOpen; private set => SetProperty(ref _isAppSettingsDialogOpen, value); }
    public bool IsElevationPromptOpen { get => _isElevationPromptOpen; private set => SetProperty(ref _isElevationPromptOpen, value); }

    public bool IsModelConfigured => V4ModelConfigStore.IsConfiguredForAi(_modelConfigStore.Load());
    public string ModelStatusText => IsModelConfigured ? "AI 模型已配置，可点击「AI 深度分析」进行复核。" : "尚未配置 AI 模型，请先设置接口后使用深度分析。";
    public string AiHeaderLabel => IsAiAnalyzing ? "AI 分析中" : IsModelConfigured ? "AI 已就绪" : "配置 AI";
    public string AiButtonTooltip => _lastAggregation is null
        ? "请先扫描磁盘，再启动 AI 深度分析"
        : _lastArena is null
            ? "当前磁盘目录树索引已释放，请先重新扫描再启动 AI 深度分析"
            : _lastAggregation.AiUnits.Count == 0
                ? "当前磁盘没有额外的 AI 候选项目"
                : _lastAggregation.Coverage is { } cov
                    ? FormattableString.Invariant($"使用 AI 模型深度分析 {cov.DirectUnitCount} 个重点候选单元（覆盖 {Math.Clamp(cov.DirectCoverageRatio * 100.0, 0.0, 100.0):F1}% 未知占用）")
                    : $"使用 AI 模型深度分析 {_lastAggregation.AiUnits.Count} 个候选项目";

    public bool IsElevated { get; }
    public string PrivilegeDetailText => IsElevated
        ? "当前已以管理员身份运行，支持磁盘文件索引加速与完整系统路径检测。"
        : "磁盘索引分析需要管理员权限，请以管理员身份重新启动。";
    private string? _elevationErrorText;
    public string? ElevationErrorText { get => _elevationErrorText; private set => SetProperty(ref _elevationErrorText, value); }

    public bool IsDarkTheme
    {
        get => _getIsDarkTheme();
        set
        {
            if (_getIsDarkTheme() == value) return;
            _dispatcher.Invoke(() => _applyTheme(value));
            OnPropertyChanged();
            OnPropertyChanged(nameof(IsLightTheme));
        }
    }

    public bool IsLightTheme
    {
        get => !IsDarkTheme;
        set => IsDarkTheme = !value;
    }

    public string DataDirectoryPath => _dataDirectoryPath;
    public string LogDirectoryPath => _logDirectoryPath;
    public string AppVersionText => "大扫货 v4.0.0";

    public DirectoryBrowserViewModel DirectoryBrowser { get; }
    public ModelSettingsViewModel ModelSettings { get; }

    public ICommand StartScanCommand { get; }
    public ICommand CancelScanCommand { get; }
    public ICommand StartAiAnalysisCommand { get; }
    public ICommand CancelAiAnalysisCommand { get; }
    public ICommand SetFilterCommand { get; }
    public ICommand SetKeptSubFilterCommand { get; }
    public ICommand ToggleSystemProtectedInKeptCommand { get; }
    public ICommand ToggleSortModeCommand { get; }
    public ICommand ClearSearchCommand { get; }
    public ICommand SetPrimaryTabCommand { get; }
    public ICommand SelectDriveCommand { get; }
    public ICommand SelectAllSafeCommand { get; }
    public ICommand ClearSelectionCommand { get; }
    public ICommand ToggleSelectAllFilteredCommand { get; }
    public ICommand RequestCleanupCommand { get; }
    public ICommand RequestRecycleDirectoryNodeCommand { get; }
    public bool CanRecycleDirectoryNode => DirectoryBrowser.SelectedNode is not null &&
        _directoryNodeBlockReason is null && !IsBusy && !string.IsNullOrEmpty(_scanId);
    public string DirectoryNodeRecycleHint => DirectoryBrowser.SelectedNode is null
        ? "选择一个文件或目录以查看操作。"
        : _directoryNodeBlockReason ?? "移入 Windows 回收站后可还原。";
    public ICommand ConfirmCleanupCommand { get; }
    public ICommand CancelConfirmCommand { get; }
    public ICommand DismissBannerCommand { get; }
    public ICommand DismissWarningCommand { get; }
    public ICommand RememberKeepSelectedCommand { get; }
    public ICommand UndoKeepCommand { get; }
    public ICommand ToggleSelectedItemCheckCommand { get; }
    public ICommand ToggleInspectorModeCommand { get; }
    public ICommand SetDetailsModeCommand { get; }
    public ICommand SetTreeModeCommand { get; }
    public ICommand ShowDirectoryTreeForSelectedCommand { get; }
    public ICommand ShowDirectoryTreeForKeptCommand { get; }
    public ICommand OpenAiConfigCommand { get; }
    public ICommand CloseAiConfigCommand { get; }
    public ICommand OpenAppSettingsCommand { get; }
    public ICommand CloseAppSettingsCommand { get; }
    public ICommand ExitApplicationCommand { get; }
    public ICommand RestartAsAdminCommand { get; }
    public ICommand OpenDataDirectoryCommand { get; }
    public ICommand OpenLogDirectoryCommand { get; }
    public ICommand RevealPathCommand { get; }
    public ICommand CopyPathCommand { get; }
    public ICommand RefreshDrivesCommand { get; }

    public void SwitchPrimaryTab(PrimaryViewTab tab) => ActivePrimaryTab = tab;

    internal void NotifyThemeChanged()
    {
        OnPropertyChanged(nameof(IsDarkTheme));
        OnPropertyChanged(nameof(IsLightTheme));
    }

    private void OpenAiConfigDialog()
    {
        IsAppSettingsDialogOpen = false;
        ModelSettings.ReloadFromStore();
        IsAiConfigDialogOpen = true;
    }

    private void OpenAppSettingsDialog()
    {
        IsAiConfigDialogOpen = false;
        NotifyThemeChanged();
        IsAppSettingsDialogOpen = true;
    }

    private void ExecuteRestartAsAdmin()
    {
        var (ok, error) = _restartAsAdmin();
        if (ok)
        {
            _exitApplication();
            return;
        }

        ElevationErrorText = error ?? "无法以管理员身份重新启动。请重试或退出程序。";
    }

    private async Task StartScanAsync()
    {
        var drive = SelectedDrive;
        if (!IsElevated || drive is null) return;
        CancelDirectoryProtectionCheck();
        CancelRecyclePreflight();
        _scanCts?.Cancel();
        _aiCts?.Cancel();
        long generation = Interlocked.Increment(ref _scanGeneration);
        Interlocked.Increment(ref _aiGeneration);
        var cts = new CancellationTokenSource();
        _scanCts = cts;
        IsScanning = true;
        IsAiAnalyzing = false;
        IsProgressIndeterminate = true;
        ProgressPercent = 0;
        ActiveProgressText = "正在校验磁盘并读取索引…";
        InvalidatePendingConfirmation();
        AiProgressText = string.Empty;
        KeptFilterMode = KeptSubFilter.UserManual;
        WarningBannerText = null;
        StatusHeadline = $"正在扫描 {drive.DisplayLabel}";
        _lastArena = null;
        DirectoryBrowser.LoadArena(null);
        EvictSessionArenas();
        RefreshFilteredItems();

        bool gateAcquired = false;
        try
        {
            gateAcquired = _scanExecutionGate.Wait(0);
            if (!gateAcquired)
            {
                ActiveProgressText = "正在等待上一次扫描释放索引…";
                await _scanExecutionGate.WaitAsync(cts.Token);
                gateAcquired = true;
                if (!IsCurrent(generation)) return;
                ActiveProgressText = "正在校验磁盘并读取索引…";
            }

            var progress = new ThrottledUiProgress(120, message => _dispatcher.Invoke(() =>
            {
                if (generation == Volatile.Read(ref _scanGeneration))
                {
                    ActiveProgressText = message;
                }
            }));

            var scan = await _scanAsync(drive.RootPath, progress, cts.Token);
            if (!IsCurrent(generation)) return;

            ActiveProgressText = "正在收集系统与进程锚点…";
            var anchors = await _collectAnchorsAsync(cts.Token);
            if (!IsCurrent(generation)) return;

            ActiveProgressText = "正在匹配本地规则与聚合分区…";
            StatusHeadline = $"正在分析 {drive.DisplayLabel} 本地规则";
            var keeps = await Task.Run(ReadPersistentKeepPaths, cts.Token);
            var aggregation = await _aggregateAsync(scan.Snapshot.ScanId, [scan.Arena], anchors,
                [scan.Snapshot.Reconciliation], keeps, cts.Token);
            if (!IsCurrent(generation)) return;

            _scanId = aggregation.ScanId;
            _lastAggregation = aggregation;
            _lastArena = scan.Arena;
            _lastVolumeReconciliation = scan.Snapshot.Reconciliation;
            _aiProtectedSubtreePaths = [];
            _aiProtectedEntityPaths = [];
            DirectoryBrowser.LoadArena(scan.Arena);

            _items.Clear();
            foreach (var card in aggregation.OfflineT1Cards)
                AddCardCore(card);

            MergeKeptItems(aggregation.ProtectedItems, keeps, resetScanDerived: true, notifyCounts: false);
            RecalculateStorageBar();
            OnCountsChanged();
            AutoSelectFirstIfNeeded();

            StatusHeadline = $"已扫描 {scan.Arena.NodeCount:N0} 个位置，发现 {AllCount} 项本地规则清理项。";
            AiProgressText = FormatCandidateSummary(aggregation);

            SaveDriveSession(drive.RootPath);
        }
        catch (OperationCanceledException) when (cts.IsCancellationRequested)
        {
            if (IsCurrent(generation))
                StatusHeadline = _items.Count > 0 ? "扫描已取消，已完成的结果仍可查看。" : "扫描已取消。";
        }
        catch (Exception ex)
        {
            AppLog.Record("Scan", ex, "scan volume");
            if (IsCurrent(generation))
            {
                WarningBannerText = "扫描未完成，请检查磁盘状态后重试。";
                StatusHeadline = "扫描失败。";
            }
        }
        finally
        {
            if (gateAcquired) _scanExecutionGate.Release();
            if (IsCurrent(generation))
            {
                IsScanning = false;
                IsAiAnalyzing = false;
                ActiveProgressText = string.Empty;
                IsProgressIndeterminate = false;
                ProgressPercent = 0;
                if (ReferenceEquals(_scanCts, cts)) _scanCts = null;
                RefreshFilteredItems();
                if (IsCleanListActive && SelectedItem is null && FilteredItems.Count > 0)
                {
                    SelectedItem = FilteredItems[0];
                }
            }
            cts.Dispose();
        }
    }

    private async Task StartAiAnalysisAsync()
    {
        if (!CanStartAiAnalysis || _lastAggregation is null || _lastArena is null) return;
        if (!IsModelConfigured)
        {
            StatusHeadline = "请先配置 AI 模型接口，再启动深度分析。";
            OpenAiConfigCommand.Execute(null);
            return;
        }

        _aiCts?.Cancel();
        long scanGen = Volatile.Read(ref _scanGeneration);
        long aiGen = Interlocked.Increment(ref _aiGeneration);
        var cts = new CancellationTokenSource();
        _aiCts = cts;
        if (RemovePriorAiCards())
        {
            InvalidatePendingConfirmation();
            RecalculateStorageBar();
            OnCountsChanged();
            AutoSelectFirstIfNeeded();
        }
        IsProgressIndeterminate = true;
        ProgressPercent = 0;
        AiProgressText = string.Empty;
        StatusHeadline = "正在准备 AI 深度分析";
        int directUnits = _lastAggregation.Coverage?.DirectUnitCount ?? _lastAggregation.AiUnits.Count;
        ActiveProgressText = $"AI 深度分析中 · 准备规划 {directUnits} 个候选单元…";

        try
        {
            await AnalyzeAsync(_lastAggregation, _lastArena, scanGen, aiGen, cts.Token);
            if (IsCurrentAi(scanGen, aiGen))
            {
                StatusHeadline = $"AI 深度分析完成，共有 {AllCount} 项可处理内容。";
                if (SelectedDrive is not null) SaveDriveSession(SelectedDrive.RootPath);
            }
        }
        catch (OperationCanceledException) when (cts.IsCancellationRequested)
        {
            if (IsCurrentAi(scanGen, aiGen)) StatusHeadline = "已停止 AI 深度分析，已保留本地规则结果。";
        }
        catch (Exception ex)
        {
            AppLog.Record("AiAnalyze", ex, "ai analyze");
            if (IsCurrentAi(scanGen, aiGen))
            {
                WarningBannerText = "AI 深度分析未完成，本地规则结果仍可正常清理。";
                StatusHeadline = "AI 深度分析失败。";
            }
        }
        finally
        {
            if (IsCurrentAi(scanGen, aiGen))
            {
                IsAiAnalyzing = false;
                ActiveProgressText = string.Empty;
                IsProgressIndeterminate = false;
                ProgressPercent = 0;
                if (SelectedDrive is not null) SaveDriveSession(SelectedDrive.RootPath);
            }
            if (ReferenceEquals(_aiCts, cts)) _aiCts = null;
            cts.Dispose();
        }
    }

    private async Task AnalyzeAsync(SemanticAggregationResult aggregation, ScanArena arena,
        long scanGeneration, long aiGeneration, CancellationToken ct)
    {
        IsAiAnalyzing = true;
        ActiveProgressText = $"AI 深度分析中 · 共 {aggregation.Coverage?.DirectUnitCount ?? aggregation.AiUnits.Count} 个候选单元…";
        var channel = Channel.CreateUnbounded<AgentUiEvent>(new UnboundedChannelOptions { SingleReader = true, SingleWriter = false });

        async Task<FastAiAnalysisResult> RunAsync()
        {
            try
            {
                return await _aiAnalyzer.AnalyzeAsync(_modelConfigStore.Load(), aggregation,
                    new Dictionary<string, ScanArena>(StringComparer.OrdinalIgnoreCase) { [arena.VolumeSerial] = arena },
                    channel.Writer, ct);
            }
            finally { channel.Writer.TryComplete(); }
        }

        Task<FastAiAnalysisResult> analysisTask = RunAsync();
        try
        {
            await foreach (var evt in channel.Reader.ReadAllAsync(ct))
            {
                if (!IsCurrentAi(scanGeneration, aiGeneration)) continue;
                HandleAgentEvent(evt);
            }

            var result = await analysisTask;
            if (!IsCurrentAi(scanGeneration, aiGeneration)) return;

            var approvedIds = result.ApprovedCards.Select(static c => c.CardId).ToHashSet(StringComparer.Ordinal);
            bool mutated = false;
            foreach (var existing in _items.Where(item => !item.Card.IsDeterministicOfflineRule && !approvedIds.Contains(item.CardId)).ToArray())
            {
                mutated |= RemoveCardCore(existing.CardId);
            }
            foreach (string revokedId in result.RevokedCardIds)
            {
                if (!approvedIds.Contains(revokedId)) mutated |= RemoveCardCore(revokedId);
            }
            foreach (var card in result.ApprovedCards)
            {
                mutated |= AddCardCore(card);
            }

            var keeps = await Task.Run(ReadPersistentKeepPaths, ct);
            ct.ThrowIfCancellationRequested();
            if (!IsCurrentAi(scanGeneration, aiGeneration)) return;
            MergeKeptItems(aggregation.ProtectedItems.Concat(result.KeptItems), keeps, resetScanDerived: true, notifyCounts: false);
            _aiProtectedSubtreePaths = result.ProtectedSubtreePaths?.ToArray() ?? [];
            _aiProtectedEntityPaths = result.ProtectedEntityPaths?.ToArray() ?? [];
            RecalculateStorageBar();
            OnCountsChanged();
            AutoSelectFirstIfNeeded();
            if (mutated) InvalidatePendingConfirmation();
            AiProgressText = result.CompletedPacks == 0 && result.ApprovedCards.Count == 0
                ? "当前磁盘没有需要 AI 复核的候选项目。"
                : $"AI 复核完成：已完成 {result.CompletedPacks} 批，新增 {result.ApprovedCards.Count} 项可处理结果。";
        }
        finally
        {
            if (IsCurrentAi(scanGeneration, aiGeneration)) IsAiAnalyzing = false;
        }
    }

    private void HandleAgentEvent(AgentUiEvent evt)
    {
        switch (evt.Kind)
        {
            case AgentUiEventKind.CardApprovedByReviewer when evt.Card is not null:
                if (AddCardCore(evt.Card))
                {
                    RecalculateStorageBar();
                    OnCountsChanged();
                    AutoSelectFirstIfNeeded();
                }
                StatusHeadline = $"AI 已复核建议：{evt.Card.Title}";
                break;
            case AgentUiEventKind.CardRevoked when evt.Card is not null:
                if (RemoveCardCore(evt.Card.CardId))
                {
                    RecalculateStorageBar();
                    OnCountsChanged();
                }
                break;
            case AgentUiEventKind.SessionStarted or AgentUiEventKind.ModelThinking when !string.IsNullOrWhiteSpace(evt.Message):
                IsProgressIndeterminate = true;
                ProgressPercent = 0.0;
                ActiveProgressText = evt.Message;
                break;
            case AgentUiEventKind.PartitionProgress when evt.PartitionProgress is { } p:
                if (p.TotalEntities <= 0)
                {
                    IsProgressIndeterminate = true;
                    ProgressPercent = 0.0;
                    if (!string.IsNullOrWhiteSpace(evt.Message))
                    {
                        ActiveProgressText = evt.Message;
                    }
                    break;
                }
                IsProgressIndeterminate = false;
                ProgressPercent = Math.Clamp(p.CompletedEntities * 100.0 / p.TotalEntities, 0.0, 100.0);
                ActiveProgressText = $"已完成 {p.CompletedPartitions}/{p.TotalPartitions} 批 · 结果将实时补充";
                break;
            case AgentUiEventKind.SessionWarning:
                WarningBannerText = "部分候选项目未能完成 AI 复核，尚未确认的项目不会执行。";
                break;
        }
    }

    private string FormatCandidateSummary(SemanticAggregationResult aggregation)
    {
        string local = $"本地规则已完成 {AllCount} 项识别";
        if (aggregation.AiUnits.Count == 0) return $"{local}，无额外待研判目录。";
        return IsModelConfigured
            ? $"{local}；还有 {aggregation.AiUnits.Count} 项未知目录可点击「AI 深度分析」深度研判。"
            : $"{local}；如需深入研判 {aggregation.AiUnits.Count} 项未知目录，请先配置 AI 模型。";
    }

    private bool AddCardCore(DecisionCardV2 card)
    {
        if (card.TargetPaths.Any(path => PersistentKeepPolicy.FindOverlap(DirectoryBrowser.DeletedPaths, path) is not null)) return false;
        if (_items.Any(item => string.Equals(item.CardId, card.CardId, StringComparison.Ordinal))) return false;
        _items.Add(new WorkbenchItemViewModel(card, OnItemSelectionChanged));
        return true;
    }

    private bool RemoveCardCore(string cardId)
    {
        var item = _items.FirstOrDefault(candidate => string.Equals(candidate.CardId, cardId, StringComparison.Ordinal));
        if (item is null) return false;
        if (ReferenceEquals(SelectedItem, item)) SelectedItem = null;
        _items.Remove(item);
        return true;
    }

    private void RemoveCard(string cardId)
    {
        if (!RemoveCardCore(cardId)) return;
        OnCountsChanged();
    }

    private bool RemovePriorAiCards()
    {
        bool removed = false;
        foreach (var aiCard in _items.Where(static item => !item.Card.IsDeterministicOfflineRule).ToArray())
        {
            removed |= RemoveCardCore(aiCard.CardId);
        }
        return removed;
    }

    private void AutoSelectFirstIfNeeded()
    {
        if (SelectedItem is null && FilteredItems.Count > 0)
        {
            SelectedItem = FilteredItems[0];
        }
    }

    private void MergeKeptItems(IEnumerable<KeptTrustItem> trustItems, IReadOnlySet<string> persistedPaths,
        bool resetScanDerived = false, bool notifyCounts = true)
    {
        var merged = new Dictionary<string, KeptItemViewModel>(StringComparer.OrdinalIgnoreCase);
        if (!resetScanDerived)
        {
            foreach (var item in _keptItems) merged[item.CanonicalPath] = item;
        }
        foreach (var item in trustItems)
        {
            merged[item.CanonicalPath] = new KeptItemViewModel(item.CanonicalPath, item.DisplayName,
                FormatSizeHelper.FormatBytes(item.AllocatedBytes), item.ReasonProtected, item.SourceJudge,
                persistedPaths.Contains(NormalizePathSafe(item.CanonicalPath)), item.AllocatedBytes, item.Scope);
        }
        foreach (var row in ReadPersistedKeeps())
        {
            if (merged.TryGetValue(row.CanonicalPath, out var existing) && existing.ByteSize > 0)
            {
                merged[row.CanonicalPath] = row with { ByteSize = existing.ByteSize, SizeText = existing.SizeText };
            }
            else
            {
                merged[row.CanonicalPath] = row;
            }
        }

        _keptItems.Clear();
        _keptItems.AddRange(merged.Values
            .OrderByDescending(static item => item.IsUserPersistedKeep)
            .ThenByDescending(static item => item.ByteSize)
            .ThenBy(static item => item.DisplayName, StringComparer.Ordinal));
        _keptDirty = true;
        if (notifyCounts) OnCountsChanged();
    }

    private IReadOnlySet<string> ReadPersistentKeepPaths()
        => new HashSet<string>(ReadPersistedKeeps().Select(static item => NormalizePathSafe(item.CanonicalPath)), StringComparer.OrdinalIgnoreCase);

    private IReadOnlyList<KeptItemViewModel> ReadPersistedKeeps()
    {
        using var connection = _catalogStore.OpenConnection();
        using var command = connection.CreateCommand();
        command.CommandText = "SELECT canonical_path, COALESCE(note, ''), updated_at_utc FROM user_decisions WHERE LOWER(decision) = 'keep';";
        using var reader = command.ExecuteReader();
        var rows = new List<KeptItemViewModel>();
        while (reader.Read())
        {
            string path = reader.GetString(0);
            string note = reader.GetString(1);
            rows.Add(new KeptItemViewModel(path, Path.GetFileName(path.TrimEnd('\\', '/')) is { Length: > 0 } name ? name : path,
                "—", string.IsNullOrWhiteSpace(note) ? "已记住此位置，请勿清理。" : note,
                "用户保留", true));
        }
        return rows;
    }

    private void SelectDrive(object? value)
    {
        if (IsBusy && !IsPreparingRecycle) return;

        var target = value switch
        {
            DriveOptionItem drive => drive,
            string root => Drives.FirstOrDefault(d => string.Equals(d.RootPath, root, StringComparison.OrdinalIgnoreCase)),
            _ => null,
        };
        if (target is null) return;
        CancelRecyclePreflight();

        if (SelectedDrive is { } previous && !string.Equals(previous.RootPath, target.RootPath, StringComparison.OrdinalIgnoreCase))
        {
            SaveDriveSession(previous.RootPath);
        }

        if (ActivePrimaryTab != PrimaryViewTab.DiskClean)
        {
            ActivePrimaryTab = PrimaryViewTab.DiskClean;
        }

        SelectedDrive = target;
        InvalidatePendingConfirmation();
        LastCleanupBanner = null;
        WarningBannerText = null;

        if (_driveSessions.TryGetValue(target.RootPath, out var session))
        {
            RestoreDriveSession(session);
            return;
        }

        _scanId = string.Empty;
        KeptFilterMode = KeptSubFilter.UserManual;
        _lastAggregation = null;
        _lastArena = null;
        _lastVolumeReconciliation = null;
        _items.Clear();
        _keptItems.Clear();
        _keptDirty = true;
        SelectedItem = null;
        DirectoryBrowser.LoadArena(null);
        _storageBar = EmptyStorageBar();
        OnPropertyChanged(nameof(StorageBar));
        StatusHeadline = $"已切换到 {target.DisplayLabel}，点击「开始扫描」开始分析。";
        AiProgressText = string.Empty;
        OnCountsChanged();
    }

    private void EvictSessionArenas(string? preserveDriveRoot = null)
    {
        foreach (string key in _driveSessions.Keys.ToArray())
        {
            if (preserveDriveRoot is not null &&
                string.Equals(key, preserveDriveRoot, StringComparison.OrdinalIgnoreCase))
            {
                continue;
            }

            if (_driveSessions.TryGetValue(key, out var existing) && existing.Arena is not null)
            {
                _driveSessions[key] = existing with { Arena = null };
            }
        }
    }

    private void SaveDriveSession(string driveRoot)
    {
        if (string.IsNullOrEmpty(_scanId) || _lastAggregation is null || _lastVolumeReconciliation is null)
            return;

        if (_lastArena is not null)
        {
            EvictSessionArenas(preserveDriveRoot: driveRoot);
        }

        _driveSessions[driveRoot] = new DriveScanSession(
            driveRoot,
            _scanId,
            _lastArena,
            _lastAggregation,
            _lastVolumeReconciliation,
            _items.Select(static i => i.Card).ToArray(),
            _keptItems.ToArray(),
            StatusHeadline,
            AiProgressText,
            KeptFilterMode,
            DirectoryBrowser.DeletedPaths.ToArray(), _aiProtectedSubtreePaths, _aiProtectedEntityPaths);
    }

    private void RestoreDriveSession(DriveScanSession session)
    {
        _scanId = session.ScanId;
        _lastArena = session.Arena;
        _lastAggregation = session.Aggregation;
        _lastVolumeReconciliation = session.Reconciliation;
        _aiProtectedSubtreePaths = session.AiProtectedSubtreePaths;
        _aiProtectedEntityPaths = session.AiProtectedEntityPaths;
        DirectoryBrowser.LoadArena(session.Arena, arenaEvicted: session.Arena is null, deletedPaths: session.DeletedPaths);
        KeptFilterMode = session.KeptFilterMode;

        _items.Clear();
        foreach (var card in session.Cards)
            AddCardCore(card);

        _keptItems.Clear();
        _keptItems.AddRange(session.KeptItems);
        _keptDirty = true;

        RecalculateStorageBar();
        StatusHeadline = session.StatusHeadline;
        AiProgressText = session.AiProgressText;
        OnCountsChanged();
        SelectedItem = FilteredItems.FirstOrDefault();
    }

    private void SetFilter(object? value)
    {
        if (value is CleanFilterTab tab) ActiveFilter = tab;
        else if (value is string text && Enum.TryParse(text, true, out CleanFilterTab parsed)) ActiveFilter = parsed;
    }

    private void SetKeptSubFilter(object? value)
    {
        if (value is KeptSubFilter filter) KeptFilterMode = filter;
        else if (value is string text && Enum.TryParse(text, true, out KeptSubFilter parsed)) KeptFilterMode = parsed;
    }

    private void ToggleSortMode()
        => SortMode = SortMode == CleanSortMode.SizeDesc ? CleanSortMode.TitleAsc : CleanSortMode.SizeDesc;

    private void SetPrimaryTab(object? value)
    {
        if (value is PrimaryViewTab tab) SwitchPrimaryTab(tab);
        else if (value is string text && Enum.TryParse(text, true, out PrimaryViewTab parsed)) SwitchPrimaryTab(parsed);
    }

    private void SelectAllSafe()
    {
        bool changed = false;
        foreach (var item in _items.Where(static item => item.IsSafeClean))
        {
            if (!item.IsSelected)
            {
                item.SetSelectedSilent(true);
                changed = true;
            }
        }
        if (changed) NotifySelectionState();
    }

    private void ClearSelection()
    {
        bool changed = false;
        foreach (var item in _items)
        {
            if (item.IsSelected)
            {
                item.SetSelectedSilent(false);
                changed = true;
            }
        }
        if (changed) NotifySelectionState();
    }

    private void ToggleSelectAllFiltered()
    {
        if (FilteredItems.Count == 0) return;
        bool allSelected = FilteredItems.All(static item => item.IsSelected);
        SetSelectAllFiltered(!allSelected);
    }

    private void SetSelectAllFiltered(bool select)
    {
        if (FilteredItems.Count == 0) return;
        bool changed = false;
        foreach (var item in FilteredItems)
        {
            if (item.IsSelected != select)
            {
                item.SetSelectedSilent(select);
                changed = true;
            }
        }
        if (changed) NotifySelectionState();
    }

    private void OnItemSelectionChanged(WorkbenchItemViewModel item)
    {
        if (item.IsSelected) SelectedItem = item;
        NotifySelectionState();
    }

    private void NotifySelectionState()
    {
        InvalidatePendingConfirmation();
        OnPropertyChanged(nameof(SelectedCount));
        OnPropertyChanged(nameof(SelectedTotalBytes));
        OnPropertyChanged(nameof(SelectedSummaryText));
        OnPropertyChanged(nameof(PrimaryCleanupButtonText));
        OnPropertyChanged(nameof(IsAllFilteredSelected));
        OnPropertyChanged(nameof(CanExecuteCleanup));
        ((RelayCommand)ClearSelectionCommand).RaiseCanExecuteChanged();
        ((RelayCommand)ToggleSelectAllFilteredCommand).RaiseCanExecuteChanged();
        ((RelayCommand)RequestCleanupCommand).RaiseCanExecuteChanged();
        ((AsyncRelayCommand)RememberKeepSelectedCommand).RaiseCanExecuteChanged();
        ((AsyncRelayCommand)ConfirmCleanupCommand).RaiseCanExecuteChanged();
    }

    private void ToggleSelectedItemCheck(object? value)
    {
        var item = value as WorkbenchItemViewModel ?? SelectedItem;
        if (item is not null) item.IsSelected = !item.IsSelected;
    }

    private void CancelDirectoryProtectionCheck()
    {
        _selectionCheckGeneration++;
        _selectionCheckCts?.Cancel();
        _selectionCheckCts?.Dispose();
        _selectionCheckCts = null;
    }

    internal Task WaitForDirectoryProtectionCheckAsync() => _selectionCheckTask ?? Task.CompletedTask;

    private void NotifyDirectoryProtection()
    {
        OnPropertyChanged(nameof(CanRecycleDirectoryNode));
        OnPropertyChanged(nameof(DirectoryNodeRecycleHint));
        ((AsyncRelayCommand)RequestRecycleDirectoryNodeCommand).RaiseCanExecuteChanged();
    }

    private void RefreshDirectoryNodeProtection(CancellationToken ct = default)
    {
        CancelDirectoryProtectionCheck();
        var node = DirectoryBrowser.SelectedNode;
        _directoryNodeBlockReason = !HasAuthoritativeDirectoryScan ? "当前扫描未完成，请完成扫描后再清理。"
            : node is null ? "请先选择文件或目录。" : null;
        if (_directoryNodeBlockReason is not null)
        {
            _selectionCheckTask = null;
            NotifyDirectoryProtection();
            return;
        }
        var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        _selectionCheckCts = cts;
        CancellationToken token = cts.Token;
        long gen = _selectionCheckGeneration;
        string expectedScanId = _scanId;
        var arena = _lastArena!;
        var aggregation = _lastAggregation!;
        var keptItems = _keptItems.ToArray();
        var protectedSubtrees = _aiProtectedSubtreePaths.ToArray();
        var protectedEntities = _aiProtectedEntityPaths.ToArray();
        _directoryNodeBlockReason = "正在核对目录保护状态…";
        NotifyDirectoryProtection();
        _selectionCheckTask = CheckAsync();

        async Task CheckAsync()
        {
            string? reason;
            try
            {
                reason = await Task.Run(() => GetDirectoryNodeBlockReason(node, arena, aggregation, keptItems,
                    protectedSubtrees, protectedEntities, checkTree: true, ct: token), token).ConfigureAwait(false);
            }
            catch (OperationCanceledException) { return; }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or
                NotSupportedException or Microsoft.Data.Sqlite.SqliteException)
            {
                AppLog.Record("TreeGuard", ex, "check directory node protection");
                reason = "无法核对路径保护状态，请重新扫描。";
            }
            if (token.IsCancellationRequested) return;
            var applied = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            _dispatcher.Invoke(() =>
            {
                try
                {
                    if (token.IsCancellationRequested || gen != _selectionCheckGeneration ||
                        !ReferenceEquals(DirectoryBrowser.SelectedNode, node) || _scanId != expectedScanId) return;
                    _directoryNodeBlockReason = reason;
                    NotifyDirectoryProtection();
                }
                finally { applied.TrySetResult(); }
            });
            try { await applied.Task.WaitAsync(token).ConfigureAwait(false); }
            catch (OperationCanceledException) { }
        }
    }

    private string? GetDirectoryNodeBlockReason(DirectoryNodeViewModel? node, ScanArena arena,
        SemanticAggregationResult aggregation, IReadOnlyList<KeptItemViewModel> keptItems,
        IReadOnlyList<string> aiProtectedSubtrees, IReadOnlyList<string> aiProtectedEntities,
        bool checkTree = true, CancellationToken ct = default)
    {
        if (node is null) return "请先选择文件或目录。";
        try
        {
            ct.ThrowIfCancellationRequested();
            var protectedPaths = aggregation.ProtectedItems
                .Where(static item => item.SourceJudge != "用户保留记录")
                .Select(static item => (item.CanonicalPath, item.Scope))
                .Concat(keptItems.Where(static item => !item.IsUserPersistedKeep && item.SourceText != "用户保留记录")
                    .Select(static item => (item.CanonicalPath, item.Scope))).ToArray();
            var subtrees = new WindowsPathOverlapIndex(protectedPaths
                .Where(static item => item.Scope == KeepPathScope.Subtree).Select(static item => item.CanonicalPath).Concat(aiProtectedSubtrees));
            var entities = new WindowsPathOverlapIndex(protectedPaths
                .Where(static item => item.Scope == KeepPathScope.EntityOnly).Select(static item => item.CanonicalPath).Concat(aiProtectedEntities));
            if (subtrees.Overlaps(node.CanonicalPath) || entities.ContainsOrHasDescendant(node.CanonicalPath))
                return "该路径或其子项受安全规则保护，已阻止清理。";
            var guard = UnifiedPathGuard.Default.Evaluate(node.CanonicalPath);
            if (guard.Policy == PathGuardPolicy.BlockSubtree || !guard.CanRecycle || guard.MinimumRiskTier >= RiskTier.T3ProtectedAsset)
                return "此位置受系统保护，不能移入回收站。";
            ct.ThrowIfCancellationRequested();
            var fence = _pathFence.Evaluate(node.CanonicalPath, ExecutorAction.RecycleBin);
            if (!fence.IsAllowed) return "路径保护已阻止此操作。";
            ct.ThrowIfCancellationRequested();
            if (!Directory.Exists(fence.CanonicalPath) && !File.Exists(fence.CanonicalPath))
                return "此位置已不存在或无法访问，请重新扫描。";
            ct.ThrowIfCancellationRequested();
            if (PersistentKeepPolicy.FindOverlap(ReadPersistentKeepPaths(), fence.CanonicalPath) is not null)
                return "此位置或其子项已被手动保留，请先取消保留。";
            ct.ThrowIfCancellationRequested();
            if (checkTree && SemanticDiskAggregator.HasIndependentTreeProtection(arena, node.CanonicalPath, aggregation.ActiveAnchors,
                aggregation.EffectiveRules, ct))
                return "该路径或其子项受安全规则或在用应用保护，已阻止清理。";
            return null;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or
            NotSupportedException or Microsoft.Data.Sqlite.SqliteException)
        {
            AppLog.Record("TreeGuard", ex, "check directory node protection");
            return "无法核对路径保护状态，请重新扫描。";
        }
    }

    private async Task RequestRecycleDirectoryNodeAsync()
    {
        if (IsBusy || !HasAuthoritativeDirectoryScan || !CanRecycleDirectoryNode || DirectoryBrowser.SelectedNode is not { } node) return;
        CancelRecyclePreflight();
        InvalidatePendingConfirmation();
        var cts = new CancellationTokenSource();
        _recyclePreflightCts = cts;
        string scanId = _scanId;
        var aggregation = _lastAggregation!;
        var arena = _lastArena!;
        var keptItems = _keptItems.ToArray();
        var protectedSubtrees = _aiProtectedSubtreePaths;
        var protectedEntities = _aiProtectedEntityPaths;
        IsPreparingRecycle = true;
        IsProgressIndeterminate = true;
        ActiveProgressText = "正在核对目标与实时安全规则…";
        try
        {
            var prepared = await Task.Run(async () =>
            {
                var fresh = await CollectCleanupAnchorsAsync(cts.Token).ConfigureAwait(false);
                cts.Token.ThrowIfCancellationRequested();
                if (fresh is null) return (Order: (SignedCleanupOrder?)null, Error: "无法核对最新应用保护状态，请重试或重新扫描。");
                if (GetDirectoryNodeBlockReason(node, arena, aggregation, keptItems, protectedSubtrees, protectedEntities, ct: cts.Token) is { } blocked)
                    return (Order: (SignedCleanupOrder?)null, Error: blocked);
                var fence = _pathFence.Evaluate(node.CanonicalPath, ExecutorAction.RecycleBin);
                string canonical = fence.CanonicalPath;
                if (!fence.IsAllowed || (!Directory.Exists(canonical) && !File.Exists(canonical)))
                    return (Order: (SignedCleanupOrder?)null, Error: "路径保护已阻止此操作，请重新扫描。");
                string options = ReviewTargetIdentity.CaptureOptions([canonical]);
                cts.Token.ThrowIfCancellationRequested();
                if (!ReviewTargetIdentity.VerifyTarget(options, canonical))
                    return (Order: (SignedCleanupOrder?)null, Error: "无法记录目标身份，请重新扫描后重试。");
                var protection = new CleanupProtectionContext(aggregation.EffectiveRules ?? RulePackEvaluator.Default,
                    aggregation.ActiveAnchors.Concat(fresh).Distinct().ToArray());
                var live = new LiveTreeProtectionFence(_pathFence, protection, _catalogStore)
                    .CheckProtectedDescendants(canonical, ExecutorAction.RecycleBin, cts.Token);
                if (!live.IsAllowed)
                    return (Order: (SignedCleanupOrder?)null, Error: "实时安全规则保护已阻止清理：" + live.Reason);
                cts.Token.ThrowIfCancellationRequested();
                if (GetDirectoryNodeBlockReason(node, arena, aggregation, keptItems, protectedSubtrees, protectedEntities, ct: cts.Token) is { } finalBlock)
                    return (Order: (SignedCleanupOrder?)null, Error: finalBlock);
                return (Order: (SignedCleanupOrder?)new SignedCleanupOrder(Guid.NewGuid().ToString("N"), scanId, "tree:" + canonical,
                    ExecutorAction.RecycleBin, [canonical], [canonical], options, node.AllocatedBytes) { ProtectionContext = protection }, Error: (string?)null);
            }, cts.Token);
            cts.Token.ThrowIfCancellationRequested();
            if (_scanId != scanId || !ReferenceEquals(DirectoryBrowser.SelectedNode, node)) return;
            if (prepared.Order is not { } order)
            {
                WarningBannerText = prepared.Error;
                if (prepared.Error != "无法核对最新应用保护状态，请重试或重新扫描。")
                {
                    _directoryNodeBlockReason = prepared.Error;
                    OnPropertyChanged(nameof(DirectoryNodeRecycleHint));
                }
                return;
            }
            _pendingConfirmOrders = [order];
            _pendingConfirmCardIds = [order.CardId];
            _pendingConfirmScanId = scanId;
            _pendingConfirmIsDirectoryNode = true;
            BypassRecycleBinPermanentDelete = false;
            PendingConfirmSummary = new CleanupConfirmSummary(1, 0, 1, 0, node.AllocatedBytes, [node.Name],
                "即将处理 1 项内容", "将移入 Windows 回收站，可随时在回收站中还原", node.SizeText,
                "安全清理 0 项 · 0 B", $"待确认 1 项 · {node.SizeText}",
                [new CleanupConfirmItem(node.Name, order.SelectedSubsetPaths[0], "手动选择", node.SizeText, false)]);
            IsConfirmDialogOpen = true;
        }
        catch (OperationCanceledException) { }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException or Microsoft.Data.Sqlite.SqliteException)
        {
            AppLog.Record("TreeGuard", ex, "prepare directory node recycle");
            if (!cts.IsCancellationRequested && _scanId == scanId && ReferenceEquals(DirectoryBrowser.SelectedNode, node))
                WarningBannerText = "无法核对目标身份，请重新扫描后重试。";
        }
        finally
        {
            if (ReferenceEquals(_recyclePreflightCts, cts))
            {
                _recyclePreflightCts = null;
                IsPreparingRecycle = false;
                ActiveProgressText = string.Empty;
                IsProgressIndeterminate = false;
            }
            cts.Dispose();
        }
    }

    private async Task<IReadOnlyList<LiveAnchorRecord>?> CollectCleanupAnchorsAsync(CancellationToken ct)
    {
        try { return await _refreshAnchorsAsync(ct).ConfigureAwait(false); }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            AppLog.Record("Cleanup", ex, "refresh live anchors");
            return null;
        }
    }

    private void CancelRecyclePreflight()
    {
        var pending = _recyclePreflightCts;
        if (pending is null) return;
        _recyclePreflightCts = null;
        pending.Cancel();
        InvalidatePendingConfirmation();
        IsPreparingRecycle = false;
        ActiveProgressText = string.Empty;
        IsProgressIndeterminate = false;
    }

    private bool HasAuthoritativeDirectoryScan => _lastArena is not null && _lastAggregation is not null &&
        !string.IsNullOrEmpty(_scanId) && string.Equals(_scanId, _lastAggregation.ScanId, StringComparison.Ordinal) &&
        DirectoryBrowser.IsShowingArena(_lastArena);

    private void RequestCleanup()
    {
        var selected = _items.Where(static item => item.IsSelected).ToArray();
        if (selected.Length == 0 || string.IsNullOrEmpty(_scanId)) return;
        _pendingConfirmIsDirectoryNode = false;
        BypassRecycleBinPermanentDelete = false;
        var protection = new CleanupProtectionContext(_lastAggregation?.EffectiveRules ?? RulePackEvaluator.Default,
            _lastAggregation?.ActiveAnchors.ToArray() ?? []);
        var orders = selected.Select(item => new SignedCleanupOrder(
            Guid.NewGuid().ToString("N"), item.Card.ScanId, item.Card.CardId,
            ExecutorAction.RecycleBin, item.Card.TargetPaths, item.Card.TargetPaths,
            item.Card.ActionOptionsJson,
            item.Card.ExclusiveFreeableBytes ?? item.Card.TotalAllocatedBytes) { ProtectionContext = protection }).ToArray();
        _pendingConfirmOrders = orders;
        _pendingConfirmCardIds = selected.Select(static item => item.CardId).ToArray();
        _pendingConfirmScanId = _scanId;

        int direct = selected.Count(static item => item.IsSafeClean);
        int review = selected.Length - direct;
        long directBytes = selected.Where(static item => item.IsSafeClean)
            .Sum(static item => item.Card.ExclusiveFreeableBytes ?? item.Card.TotalAllocatedBytes);
        long reviewBytes = selected.Where(static item => !item.IsSafeClean)
            .Sum(static item => item.Card.ExclusiveFreeableBytes ?? item.Card.TotalAllocatedBytes);
        long totalBytes = directBytes + reviewBytes;
        var previewItems = selected
            .OrderByDescending(static item => item.IsSafeClean)
            .ThenByDescending(static item => item.DisplayBytes)
            .Select(static item => new CleanupConfirmItem(
                item.Title,
                item.PrimaryPath,
                item.ActionBadgeText,
                item.DisplaySizeText,
                item.IsSafeClean))
            .ToArray();
        PendingConfirmSummary = new CleanupConfirmSummary(
            selected.Length,
            direct,
            review,
            directBytes,
            reviewBytes,
            previewItems.Select(static item => item.Title).ToArray(),
            $"即将处理 {selected.Length} 项内容",
            "将移入 Windows 回收站，可随时在回收站中还原",
            FormatSizeHelper.FormatBytes(totalBytes),
            $"安全清理 {direct} 项 · {FormatSizeHelper.FormatBytes(directBytes)}",
            $"待确认 {review} 项 · {FormatSizeHelper.FormatBytes(reviewBytes)}",
            previewItems);
        IsConfirmDialogOpen = true;
    }

    private async Task ConfirmCleanupAsync()
    {
        var orders = _pendingConfirmOrders?.Select(order => order with
        {
            Action = BypassRecycleBinPermanentDelete ? ExecutorAction.DirectDelete : ExecutorAction.RecycleBin,
        }).ToArray();
        var cardIds = _pendingConfirmCardIds;
        var expectedScanId = _pendingConfirmScanId;
        bool isDirectoryNode = _pendingConfirmIsDirectoryNode;
        InvalidatePendingConfirmation();
        if (orders is null || orders.Length == 0 || cardIds is null || string.IsNullOrEmpty(_scanId)
            || !string.Equals(expectedScanId, _scanId, StringComparison.Ordinal))
        {
            return;
        }

        IsExecutingCleanup = true;
        IsProgressIndeterminate = true;
        ProgressPercent = 0;
        ActiveProgressText = $"正在执行清理（共 {orders.Length} 项）…";
        StatusHeadline = "正在执行已确认的清理项目…";

        try
        {
            var fresh = await Task.Run(() => CollectCleanupAnchorsAsync(CancellationToken.None));
            if (fresh is null)
            {
                WarningBannerText = "无法核对最新应用保护状态，请重试或重新扫描。";
                return;
            }
            orders = orders.Select(order => order.ProtectionContext is { } context
                ? order with { ProtectionContext = context with { ActiveAnchors = context.ActiveAnchors.Concat(fresh).Distinct().ToArray() } }
                : order).ToArray();
            var cleanupProgress = new Progress<string>(message => _dispatcher.Invoke(() =>
            {
                ActiveProgressText = message;
                StatusHeadline = message;
            }));

            var report = await Task.Run(() => _cleanupExecutor.ExecuteOrdersAsync(orders, false, cleanupProgress, CancellationToken.None));
            var removed = new HashSet<string>(StringComparer.Ordinal);
            foreach (var order in orders)
            {
                var outcomes = report.ItemOutcomes.Where(outcome =>
                    order.SelectedSubsetPaths.Contains(outcome.CanonicalPath, StringComparer.OrdinalIgnoreCase)).ToArray();
                if (outcomes.Length > 0 && outcomes.All(static outcome => outcome.Disposition == CleanupDisposition.Executed))
                    removed.Add(order.CardId);
            }

            foreach (var id in removed) RemoveCardCore(id);
            var deletedPaths = report.ItemOutcomes
                .Where(static outcome => outcome.Disposition == CleanupDisposition.Executed &&
                    outcome.Action is ExecutorAction.RecycleBin or ExecutorAction.DirectDelete)
                .Select(static outcome => outcome.CanonicalPath).ToArray();
            if (deletedPaths.Length > 0) DirectoryBrowser.RemoveDeletedPaths(deletedPaths);
            // Overlapping cards contain stale size/identity evidence and must be reviewed again.
            foreach (var item in _items.Where(item => item.TargetPaths.Any(path =>
                PersistentKeepPolicy.FindOverlap(deletedPaths, path) is not null)).ToArray())
                RemoveCardCore(item.CardId);
            LastCleanupBanner = BuildCleanupBanner(report);
            if (!isDirectoryNode) ClearSelection();
            RecalculateStorageBar();
            OnCountsChanged();
            AutoSelectFirstIfNeeded();
            StatusHeadline = LastCleanupBanner.HeadlineText;
            if (SelectedDrive is not null) SaveDriveSession(SelectedDrive.RootPath);

        }
        catch (Exception ex)
        {
            AppLog.Record("Cleanup", ex, "execute cleanup");
            WarningBannerText = "清理未能完成，请查看项目状态后重试。";
            StatusHeadline = "清理执行失败。";
        }
        finally
        {
            IsExecutingCleanup = false;
            ActiveProgressText = string.Empty;
            IsProgressIndeterminate = false;
            ProgressPercent = 0;
        }
    }

    private void InvalidatePendingConfirmation()
    {
        _pendingConfirmOrders = null;
        _pendingConfirmCardIds = null;
        _pendingConfirmScanId = null;
        _pendingConfirmIsDirectoryNode = false;
        PendingConfirmSummary = null;
        if (IsConfirmDialogOpen) IsConfirmDialogOpen = false;
    }

    private static CleanupOutcomeBanner BuildCleanupBanner(CleanupBatchReport report)
    {
        int succeeded = report.ItemOutcomes.Count(static outcome => outcome.Disposition == CleanupDisposition.Executed);
        int recycled = report.ItemOutcomes.Count(static outcome => outcome.Disposition == CleanupDisposition.Executed && outcome.Action == ExecutorAction.RecycleBin);
        int locked = report.ItemOutcomes.Count(static outcome => outcome.Disposition is CleanupDisposition.SkippedLocked or CleanupDisposition.SkippedProtected);
        int failed = report.ItemOutcomes.Count(static outcome => outcome.Disposition is CleanupDisposition.FailedIoError or CleanupDisposition.RejectedInvalidApproval or CleanupDisposition.RejectedScopeExpansion);
        var lines = report.ItemOutcomes.Select(outcome =>
        {
            string state = outcome.Disposition switch
            {
                CleanupDisposition.Executed => "已清理",
                CleanupDisposition.SkippedLocked => "文件正在使用，已跳过",
                CleanupDisposition.SkippedProtected => "受保护，已跳过",
                CleanupDisposition.DryRunVerified => "已核对，未执行",
                _ => "执行失败",
            };
            string locks = outcome.LockingProcesses is { Count: > 0 } ? "；占用进程：" + string.Join("、", outcome.LockingProcesses) : string.Empty;
            return $"{outcome.CanonicalPath}：{state}{locks}；{outcome.DetailMessage}";
        }).ToArray();
        string headline = report.ItemOutcomes.Count == 0
            ? "没有可执行的清理结果。"
            : $"处理完成：清理 {succeeded} 项，其中移入回收站 {recycled} 项，跳过 {locked} 项，失败 {failed} 项。";
        return new CleanupOutcomeBanner(succeeded, recycled, locked, failed, report.MeasuredReclaimedNowBytes,
            report.MovedToRecycleBinBytes, headline, lines);
    }

    private async Task RememberKeepSelectedAsync()
    {
        var selected = _items.Where(static item => item.IsSelected).ToArray();
        if (selected.Length == 0 && SelectedItem is { } focused) selected = [focused];
        if (selected.Length == 0) return;

        IsExecutingCleanup = true;
        ActiveProgressText = "正在保存保留设置…";
        try
        {
            var orders = selected.Select(item =>
            {
                var paths = item.Card.TargetPaths;
                const string options = "{}";
                return new SignedCleanupOrder(Guid.NewGuid().ToString("N"), item.Card.ScanId, item.Card.CardId,
                    ExecutorAction.SkipAndRememberKeep, paths, paths, options, 0);
            }).ToArray();

            var report = await Task.Run(() => _cleanupExecutor.ExecuteOrdersAsync(orders, false, null, CancellationToken.None));
            var saved = report.ItemOutcomes
                .Where(static outcome => outcome.Action == ExecutorAction.SkipAndRememberKeep && outcome.Disposition == CleanupDisposition.Executed)
                .Select(static outcome => outcome.CanonicalPath)
                .ToHashSet(StringComparer.OrdinalIgnoreCase);

            foreach (var item in selected)
            {
                if (!item.Card.TargetPaths.Any(saved.Contains)) continue;
                RemoveCardCore(item.CardId);
                foreach (string path in item.Card.TargetPaths.Where(saved.Contains))
                {
                    UpsertKeptItem(new KeptItemViewModel(path, item.Title, FormatSizeHelper.FormatBytes(item.Card.TotalAllocatedBytes),
                        "你已将此位置设为保留。", "用户保留", true, item.Card.TotalAllocatedBytes), notifyCounts: false);
                }
            }

            ClearSelection();
            RecalculateStorageBar();
            OnCountsChanged();
            AutoSelectFirstIfNeeded();
            if (SelectedDrive is not null) SaveDriveSession(SelectedDrive.RootPath);
            StatusHeadline = "已记住所选位置并加入保留列表。";
        }
        catch (Exception ex)
        {
            AppLog.Record("Keep", ex, "remember keep");
            WarningBannerText = "保存保留设置失败，原文件未被清理。";
        }
        finally
        {
            IsExecutingCleanup = false;
            ActiveProgressText = string.Empty;
        }
    }

    private Task UndoKeepAsync(KeptItemViewModel? item)
    {
        if (item is null) return Task.CompletedTask;
        try
        {
            using var connection = _catalogStore.OpenConnection();
            using var command = connection.CreateCommand();
            command.CommandText = "DELETE FROM user_decisions WHERE canonical_path = $path COLLATE NOCASE AND LOWER(decision) = 'keep';";
            command.Parameters.AddWithValue("$path", item.CanonicalPath);
            int deleted = command.ExecuteNonQuery();
            if (deleted > 0 || !item.IsUserPersistedKeep)
            {
                _keptItems.RemoveAll(candidate => string.Equals(candidate.CanonicalPath, item.CanonicalPath, StringComparison.OrdinalIgnoreCase));
                _keptDirty = true;
                OnCountsChanged();
                if (SelectedDrive is not null) SaveDriveSession(SelectedDrive.RootPath);
                StatusHeadline = "已撤销此位置的保留设置。";
            }
        }
        catch (Exception ex)
        {
            AppLog.Record("Keep", ex, "undo keep");
            WarningBannerText = "撤销保留设置失败。";
        }
        return Task.CompletedTask;
    }

    private void UpsertKeptItem(KeptItemViewModel item, bool notifyCounts = true)
    {
        _keptItems.RemoveAll(existing => string.Equals(existing.CanonicalPath, item.CanonicalPath, StringComparison.OrdinalIgnoreCase));
        _keptItems.Add(item);
        _keptDirty = true;
        if (notifyCounts) OnCountsChanged();
    }

    private void ShowDirectoryTreeForSelected()
    {
        if (SelectedItem is null) return;
        RightMode = RightInspectorMode.DirectoryTree;
        DirectoryBrowser.NavigateToPath(SelectedItem.PrimaryPath);
    }

    private void ShowDirectoryTreeForKept()
    {
        if (SelectedKeptItem is null) return;
        RightMode = RightInspectorMode.DirectoryTree;
        DirectoryBrowser.NavigateToPath(SelectedKeptItem.CanonicalPath);
    }

    private void RevealPath(string? path)
    {
        string target = string.IsNullOrWhiteSpace(path) ? SelectedItem?.PrimaryPath ?? string.Empty : path;
        if (target.Length == 0) return;
        RevealResult result = default;
        _dispatcher.Invoke(() => result = _revealPath(target));
        StatusHeadline = result.Ok ? "已在资源管理器中定位路径。" : string.IsNullOrWhiteSpace(result.Message) ? "无法定位此路径。" : result.Message;
    }

    private void CopyPath(string? path)
    {
        string target = string.IsNullOrWhiteSpace(path) ? SelectedItem?.PrimaryPath ?? string.Empty : path;
        if (target.Length == 0) return;
        try
        {
            _dispatcher.Invoke(() => _copyPath(target));
            StatusHeadline = "路径已复制。";
        }
        catch { StatusHeadline = "复制路径失败。"; }
    }

    private void CancelScan()
    {
        CancelRecyclePreflight();
        if (_scanCts is not null)
        {
            Interlocked.Increment(ref _scanGeneration);
            _scanCts.Cancel();
            _scanCts = null;
            InvalidatePendingConfirmation();
            IsScanning = false;
            ActiveProgressText = string.Empty;
            IsProgressIndeterminate = false;
            ProgressPercent = 0;
            StatusHeadline = _items.Count > 0 ? "扫描已取消，已完成的结果仍可查看。" : "扫描已取消。";
        }
        if (IsAiAnalyzing)
        {
            CancelAiAnalysis();
        }
    }

    private void CancelAiAnalysis()
    {
        if (_aiCts is null && !IsAiAnalyzing) return;
        Interlocked.Increment(ref _aiGeneration);
        _aiCts?.Cancel();
        _aiCts = null;
        InvalidatePendingConfirmation();
        RemovePriorAiCards();
        IsAiAnalyzing = false;
        ActiveProgressText = string.Empty;
        IsProgressIndeterminate = false;
        ProgressPercent = 0;
        RecalculateStorageBar();
        OnCountsChanged();
        AutoSelectFirstIfNeeded();
        AiProgressText = "已停止 AI 深度分析，已保留本地规则结果。";
        StatusHeadline = $"本地规则共发现 {AllCount} 项清理内容。";
        if (SelectedDrive is not null) SaveDriveSession(SelectedDrive.RootPath);
    }

    public void Dispose()
    {
        CancelDirectoryProtectionCheck();
        CancelRecyclePreflight();
        _scanCts?.Cancel();
        _scanCts?.Dispose();
        _scanCts = null;
        _aiCts?.Cancel();
        _aiCts?.Dispose();
        _aiCts = null;
        ModelSettings.CancelPendingTest();
        _evictCachedArenas?.Invoke();
    }

    private bool IsCurrent(long generation) => generation == Volatile.Read(ref _scanGeneration);

    private bool IsCurrentAi(long scanGeneration, long aiGeneration)
        => scanGeneration == Volatile.Read(ref _scanGeneration) && aiGeneration == Volatile.Read(ref _aiGeneration);

    private void RecalculateStorageBar()
    {
        var volume = _lastVolumeReconciliation;
        if (volume is null) return;

        long total = Math.Max(0, volume.TotalCapacityBytes);
        long free = Math.Clamp(volume.FreeBytes, 0, total);
        long used = Math.Max(0, total - free);

        long safeBytes = _items.Where(static i => i.IsSafeClean).Sum(static i => Math.Max(0L, i.DisplayBytes));
        long reviewBytes = _items.Where(static i => i.IsReviewConfirm).Sum(static i => Math.Max(0L, i.DisplayBytes));
        long otherUsedBytes = Math.Max(0L, used - safeBytes - reviewBytes);

        double capacity = total;
        double freeRatio = capacity <= 0 ? 0.0 : Math.Clamp(free / capacity, 0.0, 1.0);
        double remaining = Math.Max(0.0, 1.0 - freeRatio);
        double safeRatio = RatioWithin(safeBytes, capacity, remaining);
        remaining -= safeRatio;
        double reviewRatio = RatioWithin(reviewBytes, capacity, remaining);
        remaining -= reviewRatio;
        double otherRatio = Math.Max(0.0, remaining);

        _storageBar = new StorageBarMetrics(
            total,
            used,
            free,
            safeBytes,
            reviewBytes,
            otherUsedBytes,
            safeRatio,
            reviewRatio,
            otherRatio,
            freeRatio,
            SelectedDrive?.DisplayLabel ?? volume.DriveLetter,
            $"总容量 {FormatSizeHelper.FormatBytes(total)} · 可用 {FormatSizeHelper.FormatBytes(free)}",
            $"安全清理 {FormatSizeHelper.FormatBytes(safeBytes)}",
            $"待确认 {FormatSizeHelper.FormatBytes(reviewBytes)}",
            $"系统与应用占用 {FormatSizeHelper.FormatBytes(otherUsedBytes)}",
            $"可用 {FormatSizeHelper.FormatBytes(free)}");
        OnPropertyChanged(nameof(StorageBar));
    }

    private static double RatioWithin(long bytes, double capacity, double remaining)
        => capacity <= 0 ? 0 : Math.Clamp(Math.Max(0, bytes) / capacity, 0.0, Math.Max(0, remaining));

    private void RefreshFilteredItems()
    {
        bool Matches(string title, string path) => string.IsNullOrWhiteSpace(SearchQuery) ||
            title.Contains(SearchQuery, StringComparison.OrdinalIgnoreCase) || path.Contains(SearchQuery, StringComparison.OrdinalIgnoreCase);

        if (_keptDirty
            || !string.Equals(_lastKeptSearch, SearchQuery, StringComparison.Ordinal)
            || _lastKeptFilter != KeptFilterMode
            || _lastKeptSort != SortMode)
        {
            var previousKept = SelectedKeptItem;
            FilteredKeptItems.Clear();
            var filteredKept = _keptItems
                .Where(item => KeptFilterMode switch
                {
                    KeptSubFilter.UserManual => item.IsUserPersistedKeep,
                    KeptSubFilter.SystemProtected => !item.IsUserPersistedKeep,
                    _ => true,
                })
                .Where(item => Matches(item.DisplayName, item.CanonicalPath));
            var orderedKept = SortMode == CleanSortMode.SizeDesc
                ? filteredKept
                    .OrderByDescending(static item => item.IsUserPersistedKeep)
                    .ThenByDescending(static item => item.ByteSize)
                    .ThenBy(static item => item.DisplayName, StringComparer.Ordinal)
                : filteredKept
                    .OrderBy(static item => item.DisplayName, StringComparer.Ordinal)
                    .ThenByDescending(static item => item.ByteSize);
            var matchedKept = orderedKept.ToArray();
            foreach (var item in matchedKept.Take(MaxDisplayedKeptItems))
            {
                FilteredKeptItems.Add(item);
            }
            string keptCounts = $"手动保留 {KeptManualCount} 项 · 系统保护 {KeptSystemCount:N0} 项";
            KeptTruncatedNotice = matchedKept.Length > MaxDisplayedKeptItems
                ? $"{keptCounts}（当前显示前 {MaxDisplayedKeptItems} 项，可使用上方搜索快速定位）"
                : ShowSystemProtectedInKept ? keptCounts : null;
            if (previousKept is not null && FilteredKeptItems.Contains(previousKept))
            {
                SelectedKeptItem = previousKept;
            }
            else
            {
                SelectedKeptItem = FilteredKeptItems.FirstOrDefault();
            }
            _keptDirty = false;
            _lastKeptSearch = SearchQuery;
            _lastKeptFilter = KeptFilterMode;
            _lastKeptSort = SortMode;
        }

        var previousSelected = SelectedItem;
        FilteredItems.Clear();
        if (IsCleanListActive)
        {
            var filtered = _items
                .Where(item => ActiveFilter switch
                {
                    CleanFilterTab.SafeClean => item.IsSafeClean,
                    CleanFilterTab.ReviewConfirm => item.IsReviewConfirm,
                    _ => true,
                })
                .Where(item => Matches(item.Title, item.PrimaryPath));

            var ordered = SortMode == CleanSortMode.SizeDesc
                ? filtered.OrderByDescending(static item => item.DisplayBytes).ThenBy(static item => item.Title, StringComparer.Ordinal)
                : filtered.OrderBy(static item => item.Title, StringComparer.Ordinal).ThenByDescending(static item => item.DisplayBytes);

            foreach (var item in ordered)
            {
                FilteredItems.Add(item);
            }

            if (previousSelected is not null && FilteredItems.Contains(previousSelected))
            {
                SelectedItem = previousSelected;
            }
        }
        else if (SelectedItem is not null)
        {
            SelectedItem = null;
        }

        OnPropertyChanged(nameof(IsKeptTabActive));
        OnPropertyChanged(nameof(IsCleanListActive));
        OnPropertyChanged(nameof(IsCleanDetailsVisible));
        OnPropertyChanged(nameof(IsKeptDetailsVisible));
        OnPropertyChanged(nameof(ShowKeptTruncatedNotice));
        OnPropertyChanged(nameof(IsAllFilteredSelected));
        OnPropertyChanged(nameof(HasItems));
        OnPropertyChanged(nameof(EmptyListMessage));
        ((RelayCommand)ToggleSelectAllFilteredCommand).RaiseCanExecuteChanged();
    }

    private void OnCountsChanged()
    {
        RefreshDirectoryNodeProtection();
        OnPropertyChanged(nameof(AllCount));
        OnPropertyChanged(nameof(SafeCount));
        OnPropertyChanged(nameof(ReviewCount));
        OnPropertyChanged(nameof(KeptCount));
        OnPropertyChanged(nameof(KeptManualCount));
        OnPropertyChanged(nameof(KeptSystemCount));
        OnPropertyChanged(nameof(AllTabLabel));
        OnPropertyChanged(nameof(SafeTabLabel));
        OnPropertyChanged(nameof(ReviewTabLabel));
        OnPropertyChanged(nameof(KeptTabLabel));
        OnPropertyChanged(nameof(KeptAllSubLabel));
        OnPropertyChanged(nameof(KeptManualSubLabel));
        OnPropertyChanged(nameof(KeptSystemSubLabel));
        OnPropertyChanged(nameof(SystemProtectedToggleText));
        OnPropertyChanged(nameof(SelectedCount));
        OnPropertyChanged(nameof(SelectedTotalBytes));
        OnPropertyChanged(nameof(SelectedSummaryText));
        OnPropertyChanged(nameof(PrimaryCleanupButtonText));
        OnPropertyChanged(nameof(CanExecuteCleanup));
        OnPropertyChanged(nameof(AiButtonTooltip));
        RefreshFilteredItems();
        RaiseCommands();
    }

    private void NotifyBusyState()
    {
        OnPropertyChanged(nameof(IsBusy));
        OnPropertyChanged(nameof(CanStartAiAnalysis));
        OnPropertyChanged(nameof(IsProgressVisible));
        OnPropertyChanged(nameof(AiHeaderLabel));
        OnPropertyChanged(nameof(CanExecuteCleanup));
        OnPropertyChanged(nameof(EmptyListMessage));
        RaiseCommands();
        ((RelayCommand)CancelScanCommand).RaiseCanExecuteChanged();
        ((RelayCommand)CancelAiAnalysisCommand).RaiseCanExecuteChanged();
    }

    private void RaiseCommands()
    {
        OnPropertyChanged(nameof(CanRecycleDirectoryNode));
        ((AsyncRelayCommand)RequestRecycleDirectoryNodeCommand).RaiseCanExecuteChanged();
        ((AsyncRelayCommand)StartScanCommand).RaiseCanExecuteChanged();
        ((AsyncRelayCommand)StartAiAnalysisCommand).RaiseCanExecuteChanged();
        ((RelayCommand<object?>)SelectDriveCommand).RaiseCanExecuteChanged();
        ((RelayCommand)SelectAllSafeCommand).RaiseCanExecuteChanged();
        ((RelayCommand)ClearSelectionCommand).RaiseCanExecuteChanged();
        ((RelayCommand)ToggleSelectAllFilteredCommand).RaiseCanExecuteChanged();
        ((RelayCommand)RequestCleanupCommand).RaiseCanExecuteChanged();
        ((AsyncRelayCommand)ConfirmCleanupCommand).RaiseCanExecuteChanged();
        ((AsyncRelayCommand)RememberKeepSelectedCommand).RaiseCanExecuteChanged();
        ((RelayCommand)CancelConfirmCommand).RaiseCanExecuteChanged();
        ((AsyncRelayCommand<KeptItemViewModel>)UndoKeepCommand).RaiseCanExecuteChanged();
    }

    private void RefreshDrives()
    {
        string? selectedRoot = SelectedDrive?.RootPath;
        Drives.Clear();
        foreach (var drive in _driveProvider()) Drives.Add(drive);
        SelectedDrive = Drives.FirstOrDefault(drive => string.Equals(drive.RootPath, selectedRoot, StringComparison.OrdinalIgnoreCase))
            ?? Drives.FirstOrDefault();
        if (SelectedDrive is null) StatusHeadline = "没有可用磁盘。";
    }

    private static IReadOnlyList<DriveOptionItem> GetReadyDrives()
    {
        var result = new List<DriveOptionItem>();
        foreach (var drive in DriveInfo.GetDrives())
        {
            try
            {
                if (!drive.IsReady || drive.DriveType is DriveType.NoRootDirectory or DriveType.Unknown) continue;
                long total = Math.Max(0, drive.TotalSize);
                long free = Math.Clamp(drive.AvailableFreeSpace, 0, total);
                string label = string.IsNullOrWhiteSpace(drive.VolumeLabel) ? drive.Name : $"{drive.Name} {drive.VolumeLabel}";
                result.Add(new DriveOptionItem(drive.Name, label, drive.VolumeLabel, total, free,
                    $"可用 {FormatSizeHelper.FormatBytes(free)} / {FormatSizeHelper.FormatBytes(total)}",
                    total <= 0 ? 0 : Math.Clamp((double)(total - free) / total, 0.0, 1.0)));
            }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
        }
        return result;
    }

    private static (bool Ok, string? Error) DefaultRestartAsAdmin()
    {
        bool ok = ElevationHelper.TryRestartAsAdministrator(out string? err);
        return (ok, err);
    }

    private static void CopyToClipboard(string path) => Clipboard.SetText(path);

    private static string NormalizePathSafe(string path)
    {
        try { return ReviewTargetIdentity.NormalizeCanonicalPath(path); }
        catch (ArgumentException) { return path; }
    }

    private static StorageBarMetrics EmptyStorageBar() => new(0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        "", "尚未扫描", "安全清理 0 B", "待确认 0 B", "系统与应用占用 0 B", "可用 0 B");

    private static ProductionServices CreateProductionServices()
    {
        var catalog = new SqliteCatalogStore(AppPaths.CatalogDbFile);
        catalog.InitializeSchema();
        var client = new UnifiedLlmClient();
        var modelConfig = new V4ModelConfigStore();
        var scanner = new InMemoryVolumeScanService(catalog);
        var anchors = new LiveAnchorCollector();
        var executor = new V4CleanupExecutor(catalog, refreshAnchorsAsync: ct => anchors.CollectAnchorsStrictlyAsync(ct));
        var analyzer = new FastDiskAiAnalyzer(client, catalogStore: catalog);
        return new ProductionServices(
            (path, progress, ct) => scanner.ScanVolumeWithArenaAsync(path, progress, ct),
            ct => anchors.CollectAnchorsAsync(ct),
            (scanId, arenas, liveAnchors, volumes, keepPaths, ct) => Task.Run(async () =>
            {
                var aggregator = await SemanticDiskAggregator.CreateDefaultAsync(ct).ConfigureAwait(false);
                return aggregator.Aggregate(scanId, arenas, liveAnchors, volumes, keepPaths, ct: ct);
            }, ct),
            analyzer, executor, catalog, modelConfig, client, ct => anchors.CollectAnchorsStrictlyAsync(ct), () => scanner.EvictLiveArenas());
    }

    private sealed record DriveScanSession(
        string DriveRoot,
        string ScanId,
        ScanArena? Arena,
        SemanticAggregationResult Aggregation,
        VolumeReconciliation Reconciliation,
        IReadOnlyList<DecisionCardV2> Cards,
        IReadOnlyList<KeptItemViewModel> KeptItems,
        string StatusHeadline,
        string AiProgressText,
        KeptSubFilter KeptFilterMode,
        IReadOnlyList<string> DeletedPaths,
        IReadOnlyList<string> AiProtectedSubtreePaths,
        IReadOnlyList<string> AiProtectedEntityPaths);

    private sealed record ProductionServices(
        Func<string, IProgress<string>?, CancellationToken, Task<InMemoryVolumeScanResult>> ScanAsync,
        Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>> CollectAnchorsAsync,
        Func<string, IReadOnlyList<ScanArena>, IReadOnlyList<LiveAnchorRecord>, IReadOnlyList<VolumeReconciliation>, IReadOnlySet<string>, CancellationToken, Task<SemanticAggregationResult>> AggregateAsync,
        IFastDiskAiAnalyzer Analyzer,
        IV4CleanupExecutor Executor,
        SqliteCatalogStore Catalog,
        V4ModelConfigStore ModelConfig,
        IUnifiedLlmClient LlmClient,
        Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>> RefreshAnchorsAsync,
        Action? EvictCachedArenas = null);

    private sealed class ThrottledUiProgress(long minIntervalMs, Action<string> dispatch) : IProgress<string>
    {
        private long _lastDispatchTick = Environment.TickCount64 - minIntervalMs;
        private string? _lastMessage;

        public void Report(string value)
        {
            if (string.IsNullOrWhiteSpace(value)) return;
            if (string.Equals(value, Volatile.Read(ref _lastMessage), StringComparison.Ordinal)) return;
            long now = Environment.TickCount64;
            long prev = Volatile.Read(ref _lastDispatchTick);
            if (now - prev < minIntervalMs) return;
            if (Interlocked.CompareExchange(ref _lastDispatchTick, now, prev) != prev) return;
            Volatile.Write(ref _lastMessage, value);
            dispatch(value);
        }
    }
}
