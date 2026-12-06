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
    private readonly Func<string, IReadOnlyList<ScanArena>, IReadOnlyList<LiveAnchorRecord>, IReadOnlyList<VolumeReconciliation>,
        IReadOnlySet<string>, CancellationToken, Task<SemanticAggregationResult>> _aggregateAsync;
    private readonly IFastDiskAiAnalyzer _aiAnalyzer;
    private readonly IV4CleanupExecutor _cleanupExecutor;
    private readonly IQuarantineVaultService _quarantineVault;
    private readonly SqliteCatalogStore _catalogStore;
    private readonly V4ModelConfigStore _modelConfigStore;
    private readonly IUiDispatcher _dispatcher;
    private readonly Func<IReadOnlyList<DriveOptionItem>> _driveProvider;
    private readonly Action<string> _copyPath;
    private readonly Func<string, RevealResult> _revealPath;
    private readonly Func<bool> _getIsDarkTheme;
    private readonly Action<bool> _applyTheme;
    private readonly Func<ElevationMode> _elevationModeProvider;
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
    private readonly SemaphoreSlim _scanExecutionGate = new(1, 1);
    private long _scanGeneration;
    private long _aiGeneration;
    private string _scanId = string.Empty;
    private SemanticAggregationResult? _lastAggregation;
    private ScanArena? _lastArena;
    private VolumeReconciliation? _lastVolumeReconciliation;

    private DriveOptionItem? _selectedDrive;
    private WorkbenchItemViewModel? _selectedItem;
    private KeptItemViewModel? _selectedKeptItem;
    private CleanFilterTab _activeFilter;
    private KeptSubFilter _keptFilterMode;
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
    private bool _isConfirmDialogOpen;
    private CleanupConfirmSummary? _pendingConfirmSummary;
    private CleanupOutcomeBanner? _lastCleanupBanner;
    private bool _isQuarantineDrawerOpen;
    private bool _isAiConfigDialogOpen;
    private bool _isAppSettingsDialogOpen;
    private bool _isElevationPromptOpen;
    private int _activeQuarantineCount;
    private bool _keptDirty = true;
    private string _lastKeptSearch = string.Empty;
    private KeptSubFilter _lastKeptFilter = (KeptSubFilter)(-1);
    private CleanSortMode _lastKeptSort = (CleanSortMode)(-1);
    private string? _keptTruncatedNotice;
    private IReadOnlyList<SignedCleanupOrder>? _pendingConfirmOrders;
    private IReadOnlyList<string>? _pendingConfirmCardIds;
    private string? _pendingConfirmScanId;

    public MainWorkbenchViewModel() : this(CreateProductionServices()) { }

    private MainWorkbenchViewModel(ProductionServices services)
        : this(services.ScanAsync, services.CollectAnchorsAsync, services.AggregateAsync, services.Analyzer,
            services.Executor, services.Vault, services.Catalog, services.ModelConfig, services.LlmClient,
            new WpfUiDispatcher(), GetReadyDrives, CopyToClipboard, ShellReveal.Reveal,
            () => ThemeService.CurrentTheme == AppTheme.Dark,
            dark => App.SaveTheme(dark ? AppTheme.Dark : AppTheme.Light),
            evictCachedArenas: services.EvictCachedArenas) { }

    public MainWorkbenchViewModel(
        Func<string, IProgress<string>?, CancellationToken, Task<InMemoryVolumeScanResult>> scanAsync,
        Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>> collectAnchorsAsync,
        Func<string, IReadOnlyList<ScanArena>, IReadOnlyList<LiveAnchorRecord>, IReadOnlyList<VolumeReconciliation>,
            IReadOnlySet<string>, CancellationToken, Task<SemanticAggregationResult>> aggregateAsync,
        IFastDiskAiAnalyzer aiAnalyzer,
        IV4CleanupExecutor cleanupExecutor,
        IQuarantineVaultService quarantineVault,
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
        Func<ElevationMode>? elevationModeProvider = null,
        Action? evictCachedArenas = null)
    {
        _scanAsync = scanAsync ?? throw new ArgumentNullException(nameof(scanAsync));
        _collectAnchorsAsync = collectAnchorsAsync ?? throw new ArgumentNullException(nameof(collectAnchorsAsync));
        _aggregateAsync = aggregateAsync ?? throw new ArgumentNullException(nameof(aggregateAsync));
        _aiAnalyzer = aiAnalyzer ?? throw new ArgumentNullException(nameof(aiAnalyzer));
        _cleanupExecutor = cleanupExecutor ?? throw new ArgumentNullException(nameof(cleanupExecutor));
        _quarantineVault = quarantineVault ?? throw new ArgumentNullException(nameof(quarantineVault));
        _catalogStore = catalogStore ?? throw new ArgumentNullException(nameof(catalogStore));
        _modelConfigStore = modelConfigStore ?? throw new ArgumentNullException(nameof(modelConfigStore));
        _dispatcher = dispatcher ?? throw new ArgumentNullException(nameof(dispatcher));
        _driveProvider = driveProvider ?? GetReadyDrives;
        _copyPath = copyPath ?? CopyToClipboard;
        _revealPath = revealPath ?? ShellReveal.Reveal;
        _getIsDarkTheme = getIsDarkTheme ?? (() => ThemeService.CurrentTheme == AppTheme.Dark);
        _applyTheme = applyTheme ?? (dark => App.SaveTheme(dark ? AppTheme.Dark : AppTheme.Light));
        _elevationModeProvider = elevationModeProvider ?? (isElevatedProvider is not null
            ? () => isElevatedProvider() ? ElevationMode.Elevated : ElevationMode.CanRequestUac
            : ElevationHelper.GetCurrentElevationMode);
        _restartAsAdmin = restartAsAdmin ?? DefaultRestartAsAdmin;
        _openFolder = openFolder ?? (path => ShellReveal.Reveal(path));
        _evictCachedArenas = evictCachedArenas;
        _dataDirectoryPath = string.IsNullOrWhiteSpace(dataDirectoryPath) ? AppPaths.ConfigDirectory : dataDirectoryPath;
        _logDirectoryPath = string.IsNullOrWhiteSpace(logDirectoryPath) ? AppLog.DirectoryPath : logDirectoryPath;
        CurrentElevationMode = _elevationModeProvider();
        IsElevated = CurrentElevationMode == ElevationMode.Elevated;

        DirectoryBrowser = new DirectoryBrowserViewModel();
        QuarantineDrawer = new QuarantineDrawerViewModel(_quarantineVault, _dispatcher, () => _ = RefreshQuarantineCountAsync());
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

        StartScanCommand = new AsyncRelayCommand(StartScanAsync, () => SelectedDrive is not null && !IsBusy, allowConcurrentExecution: true);
        CancelScanCommand = new RelayCommand(CancelScan, () => IsScanning || IsAiAnalyzing);
        StartAiAnalysisCommand = new AsyncRelayCommand(StartAiAnalysisAsync, () => CanStartAiAnalysis, allowConcurrentExecution: true);
        CancelAiAnalysisCommand = new RelayCommand(CancelAiAnalysis, () => IsAiAnalyzing);
        SetFilterCommand = new RelayCommand<object?>(SetFilter);
        SetKeptSubFilterCommand = new RelayCommand<object?>(SetKeptSubFilter);
        ToggleSortModeCommand = new RelayCommand(ToggleSortMode);
        ClearSearchCommand = new RelayCommand(() => SearchQuery = string.Empty, () => HasSearchQuery);
        SetPrimaryTabCommand = new RelayCommand<object?>(SetPrimaryTab);
        SelectDriveCommand = new RelayCommand<object?>(SelectDrive, _ => !IsBusy);
        SelectAllSafeCommand = new RelayCommand(SelectAllSafe, () => SafeCount > 0 && !IsScanning && !IsExecutingCleanup);
        ClearSelectionCommand = new RelayCommand(ClearSelection, () => SelectedCount > 0);
        ToggleSelectAllFilteredCommand = new RelayCommand(ToggleSelectAllFiltered, () => FilteredItems.Count > 0 && !IsScanning && !IsExecutingCleanup);
        RequestCleanupCommand = new RelayCommand(RequestCleanup, () => CanExecuteCleanup);
        ConfirmCleanupCommand = new AsyncRelayCommand(ConfirmCleanupAsync, () => IsConfirmDialogOpen && CanExecuteCleanup);
        CancelConfirmCommand = new RelayCommand(() => IsConfirmDialogOpen = false, () => IsConfirmDialogOpen);
        DismissBannerCommand = new RelayCommand(() => LastCleanupBanner = null, () => HasCleanupBanner);
        DismissWarningCommand = new RelayCommand(() => WarningBannerText = null, () => HasWarningBanner);
        RememberKeepSelectedCommand = new AsyncRelayCommand(RememberKeepSelectedAsync, () => (SelectedCount > 0 || SelectedItem is not null) && !IsBusy);
        UndoKeepCommand = new AsyncRelayCommand<KeptItemViewModel>(UndoKeepAsync, item => item is not null && !IsBusy);
        ToggleSelectedItemCheckCommand = new RelayCommand<object?>(ToggleSelectedItemCheck);
        ToggleInspectorModeCommand = new RelayCommand(() => RightMode = IsDetailsMode ? RightInspectorMode.DirectoryTree : RightInspectorMode.Details);
        SetDetailsModeCommand = new RelayCommand(() => RightMode = RightInspectorMode.Details);
        SetTreeModeCommand = new RelayCommand(() => RightMode = RightInspectorMode.DirectoryTree);
        ShowDirectoryTreeForSelectedCommand = new RelayCommand(ShowDirectoryTreeForSelected, () => SelectedItem is not null);
        ShowDirectoryTreeForKeptCommand = new RelayCommand(ShowDirectoryTreeForKept, () => SelectedKeptItem is not null);
        OpenQuarantineDrawerCommand = new AsyncRelayCommand(OpenQuarantineDrawerAsync, () => !IsBusy);
        CloseQuarantineDrawerCommand = new RelayCommand(() => IsQuarantineDrawerOpen = false);
        OpenAiConfigCommand = new RelayCommand(OpenAiConfigDialog);
        CloseAiConfigCommand = new RelayCommand(() => { ModelSettings.CancelPendingTest(); IsAiConfigDialogOpen = false; });
        OpenAppSettingsCommand = new RelayCommand(OpenAppSettingsDialog);
        CloseAppSettingsCommand = new RelayCommand(() => IsAppSettingsDialogOpen = false);
        OpenElevationPromptCommand = new RelayCommand(() => IsElevationPromptOpen = true, () => !IsElevated);
        DismissElevationPromptCommand = new RelayCommand(() => IsElevationPromptOpen = false);
        RestartAsAdminCommand = new RelayCommand(ExecuteRestartAsAdmin, () => CanRequestInAppElevation);
        RevealExecutableCommand = new RelayCommand(() =>
        {
            string target = Environment.ProcessPath ?? AppContext.BaseDirectory;
            _revealPath(target);
            StatusHeadline = "已打开程序所在目录，请关闭本窗口后右键「以管理员身份运行」。";
        });
        OpenDataDirectoryCommand = new RelayCommand(() => _openFolder(_dataDirectoryPath));
        OpenLogDirectoryCommand = new RelayCommand(() => _openFolder(_logDirectoryPath));
        RevealPathCommand = new RelayCommand<string>(RevealPath);
        CopyPathCommand = new RelayCommand<string>(CopyPath);
        RefreshDrivesCommand = new RelayCommand(RefreshDrives);

        RefreshDrives();
        _ = RefreshQuarantineCountAsync();
    }

    public ObservableCollection<DriveOptionItem> Drives { get; } = [];
    public DriveOptionItem? SelectedDrive
    {
        get => _selectedDrive;
        set
        {
            if (!SetProperty(ref _selectedDrive, value)) return;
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
            _keptDirty = true;
            RefreshFilteredItems();
        }
    }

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
    public bool IsProgressVisible => IsScanning || IsAiAnalyzing || IsExecutingCleanup;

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
    public bool IsBusy => IsScanning || IsAiAnalyzing || IsExecutingCleanup;
    public bool CanStartAiAnalysis => !IsScanning && !IsAiAnalyzing && !IsExecutingCleanup && _lastAggregation is not null && _lastArena is not null;

    public int AllCount => _items.Count;
    public int SafeCount => _items.Count(static item => item.IsSafeDirectDelete);
    public int ReviewCount => _items.Count(static item => item.IsQuarantineReview);
    public int KeptCount => _keptItems.Count;
    public int KeptManualCount => _keptItems.Count(static item => item.IsUserPersistedKeep);
    public int KeptSystemCount => _keptItems.Count(static item => !item.IsUserPersistedKeep);
    public string AllTabLabel => $"全部 {AllCount}";
    public string SafeTabLabel => $"安全清理 {SafeCount}";
    public string ReviewTabLabel => $"待确认 {ReviewCount}";
    public string KeptTabLabel => $"已保留 {KeptCount}";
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
        ? "执行清理"
        : $"执行清理 ({SelectedCount} 项 · {FormatSizeHelper.FormatBytes(SelectedTotalBytes)})";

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
            ? (!string.IsNullOrWhiteSpace(SearchQuery) || KeptFilterMode != KeptSubFilter.All
                ? "没有符合当前筛选条件的保留项目。"
                : "暂无保留项目。")
            : _items.Count == 0
                ? (IsAiAnalyzing ? "本地规则无直接匹配项，正在等待 AI 深度分析结果…" : "扫描后将在此显示可处理项目。")
                : "没有符合当前筛选条件的项目。";

    public bool IsConfirmDialogOpen { get => _isConfirmDialogOpen; private set { if (SetProperty(ref _isConfirmDialogOpen, value)) RaiseCommands(); } }
    public CleanupConfirmSummary? PendingConfirmSummary { get => _pendingConfirmSummary; private set => SetProperty(ref _pendingConfirmSummary, value); }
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
    public bool IsQuarantineDrawerOpen { get => _isQuarantineDrawerOpen; private set => SetProperty(ref _isQuarantineDrawerOpen, value); }
    public bool IsAiConfigDialogOpen { get => _isAiConfigDialogOpen; private set => SetProperty(ref _isAiConfigDialogOpen, value); }
    public bool IsAppSettingsDialogOpen { get => _isAppSettingsDialogOpen; private set => SetProperty(ref _isAppSettingsDialogOpen, value); }
    public bool IsElevationPromptOpen { get => _isElevationPromptOpen; private set => SetProperty(ref _isElevationPromptOpen, value); }

    public int ActiveQuarantineCount { get => _activeQuarantineCount; private set => SetProperty(ref _activeQuarantineCount, value); }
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

    public ElevationMode CurrentElevationMode { get; }
    public bool IsElevated { get; }
    public bool IsRestrictedByParentLauncher => CurrentElevationMode == ElevationMode.RestrictedByParent;
    public bool CanRequestInAppElevation => CurrentElevationMode == ElevationMode.CanRequestUac && !ElevationHelper.WasElevationRetryRequested();
    public bool NeedManualRunAsHint => !IsElevated && !CanRequestInAppElevation;
    public string PrivilegeBadgeText => IsElevated ? "管理员" : "受限模式 · 查看提权";
    public string PrivilegeDetailText => IsElevated
        ? "当前已以管理员身份运行，支持 $MFT 高速索引与完整系统路径检测。"
        : CanRequestInAppElevation
            ? "当前未以管理员身份运行，无法读取 $MFT 高速索引。可点击「以管理员重启」，或右键程序选择「以管理员身份运行」。"
            : "当前窗口由受限启动器拉起（已剥离管理员令牌），程序内「提权重启」无法生效。请点击「定位程序位置」，关闭后右键 AiDiskCleaner.exe 选择「以管理员身份运行」。";
    public string ElevationPromptDetailText => CanRequestInAppElevation
        ? "若以普通用户继续，软件将回退到受限目录遍历模式（部分系统保护目录不可见）。你也可以点击下方提权重启，或关闭后右键程序选择「以管理员身份运行」。"
        : "当前窗口由受限启动器拉起（系统已剥离管理员权限令牌），直接重启仍会保持受限状态。请点击「定位程序位置」，关闭本窗口后右键 AiDiskCleaner.exe 选择「以管理员身份运行」。";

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
    public QuarantineDrawerViewModel QuarantineDrawer { get; }
    public ModelSettingsViewModel ModelSettings { get; }

    public ICommand StartScanCommand { get; }
    public ICommand CancelScanCommand { get; }
    public ICommand StartAiAnalysisCommand { get; }
    public ICommand CancelAiAnalysisCommand { get; }
    public ICommand SetFilterCommand { get; }
    public ICommand SetKeptSubFilterCommand { get; }
    public ICommand ToggleSortModeCommand { get; }
    public ICommand ClearSearchCommand { get; }
    public ICommand SetPrimaryTabCommand { get; }
    public ICommand SelectDriveCommand { get; }
    public ICommand SelectAllSafeCommand { get; }
    public ICommand ClearSelectionCommand { get; }
    public ICommand ToggleSelectAllFilteredCommand { get; }
    public ICommand RequestCleanupCommand { get; }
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
    public ICommand OpenQuarantineDrawerCommand { get; }
    public ICommand CloseQuarantineDrawerCommand { get; }
    public ICommand OpenAiConfigCommand { get; }
    public ICommand CloseAiConfigCommand { get; }
    public ICommand OpenAppSettingsCommand { get; }
    public ICommand CloseAppSettingsCommand { get; }
    public ICommand OpenElevationPromptCommand { get; }
    public ICommand DismissElevationPromptCommand { get; }
    public ICommand RestartAsAdminCommand { get; }
    public ICommand RevealExecutableCommand { get; }
    public ICommand OpenDataDirectoryCommand { get; }
    public ICommand OpenLogDirectoryCommand { get; }
    public ICommand RevealPathCommand { get; }
    public ICommand CopyPathCommand { get; }
    public ICommand RefreshDrivesCommand { get; }

    public event Action? ElevationRestartSucceeded;

    public void SwitchPrimaryTab(PrimaryViewTab tab) => ActivePrimaryTab = tab;

    internal void NotifyThemeChanged()
    {
        OnPropertyChanged(nameof(IsDarkTheme));
        OnPropertyChanged(nameof(IsLightTheme));
    }

    internal void ShowStartupElevationPromptIfNeeded()
    {
        if (!IsElevated && !ElevationHelper.ShouldSuppressElevationPrompt())
        {
            IsElevationPromptOpen = true;
        }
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
            IsElevationPromptOpen = false;
            ElevationRestartSucceeded?.Invoke();
            return;
        }

        IsElevationPromptOpen = false;
        if (!string.IsNullOrWhiteSpace(error))
        {
            WarningBannerText = error;
            StatusHeadline = error;
        }
    }

    private async Task StartScanAsync()
    {
        var drive = SelectedDrive;
        if (drive is null) return;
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
            DirectoryBrowser.LoadArena(scan.Arena);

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
            RecalculateStorageBar();
            OnCountsChanged();
            AutoSelectFirstIfNeeded();
            if (mutated) InvalidatePendingConfirmation();
            AiProgressText = result.CompletedPacks == 0 && result.ApprovedCards.Count == 0
                ? "当前磁盘没有需要 AI 复核的候选项目。"
                : $"已完成 {result.CompletedPacks} 批次 AI 复核。";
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
                ActiveProgressText = $"AI 深度分析中 · 已复核 {p.CompletedEntities}/{p.TotalEntities} 项 ({ProgressPercent:0}%)";
                break;
            case AgentUiEventKind.SessionWarning:
                WarningBannerText = "部分候选项目未能完成 AI 复核，尚未确认的项目不会执行。";
                break;
        }
    }

    private string FormatCandidateSummary(SemanticAggregationResult aggregation)
    {
        if (!IsModelConfigured) return "未配置模型，已显示本地规则结果；目录浏览仍可使用。";
        if (aggregation.AiUnits.Count == 0) return "本地规则已全面覆盖，当前没有额外 AI 候选项目。";
        if (aggregation.Coverage is { } cov)
        {
            string pct = Math.Clamp(cov.DirectCoverageRatio * 100.0, 0.0, 100.0)
                .ToString("F1", System.Globalization.CultureInfo.InvariantCulture);
            if (aggregation.OverflowMergedCount > 0 && cov.OverflowBytes > 0)
            {
                return $"另有 {cov.DirectUnitCount} 个候选单元（覆盖 {pct}% 未知占用），剩余 {aggregation.OverflowMergedCount:N0} 个零散小项共 {FormatSizeHelper.FormatBytes(cov.OverflowBytes)}，可点击「AI 深度分析」进行复核。";
            }
            if (aggregation.OverflowMergedCount > 0)
            {
                return $"另有 {cov.DirectUnitCount} 个候选单元（覆盖 {pct}% 未知占用），剩余 {aggregation.OverflowMergedCount:N0} 个零散小项，可点击「AI 深度分析」进行复核。";
            }
            return $"另有 {cov.DirectUnitCount} 个候选单元（已 {pct}% 覆盖未知占用），可点击「AI 深度分析」进行复核。";
        }
        return $"另有 {aggregation.AiUnits.Count} 个候选单元，可点击「AI 深度分析」进行复核。";
    }

    private bool AddCardCore(DecisionCardV2 card)
    {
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
                persistedPaths.Contains(NormalizePathSafe(item.CanonicalPath)), item.AllocatedBytes);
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
        if (IsBusy) return;

        var target = value switch
        {
            DriveOptionItem drive => drive,
            string root => Drives.FirstOrDefault(d => string.Equals(d.RootPath, root, StringComparison.OrdinalIgnoreCase)),
            _ => null,
        };
        if (target is null) return;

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
            AiProgressText);
    }

    private void RestoreDriveSession(DriveScanSession session)
    {
        _scanId = session.ScanId;
        _lastArena = session.Arena;
        _lastAggregation = session.Aggregation;
        _lastVolumeReconciliation = session.Reconciliation;
        DirectoryBrowser.LoadArena(session.Arena, arenaEvicted: session.Arena is null);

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
        foreach (var item in _items.Where(static item => item.IsSafeDirectDelete))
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

    private void RequestCleanup()
    {
        var selected = _items.Where(static item => item.IsSelected).ToArray();
        if (selected.Length == 0 || string.IsNullOrEmpty(_scanId)) return;
        var orders = selected.Select(item => new SignedCleanupOrder(
            Guid.NewGuid().ToString("N"), item.Card.ScanId, item.Card.CardId,
            item.Card.RecommendedAction, item.Card.TargetPaths, item.Card.TargetPaths,
            null, item.Card.ActionOptionsJson, item.Card.ReviewSignature ?? string.Empty,
            item.Card.ExclusiveFreeableBytes ?? item.Card.TotalAllocatedBytes)).ToArray();
        _pendingConfirmOrders = orders;
        _pendingConfirmCardIds = selected.Select(static item => item.CardId).ToArray();
        _pendingConfirmScanId = _scanId;

        int direct = selected.Count(static item => item.Card.RecommendedAction == ExecutorAction.DirectDelete);
        int quarantine = selected.Length - direct;
        long directBytes = selected.Where(static item => item.Card.RecommendedAction == ExecutorAction.DirectDelete)
            .Sum(static item => item.Card.ExclusiveFreeableBytes ?? item.Card.TotalAllocatedBytes);
        long quarantineBytes = selected.Where(static item => item.Card.RecommendedAction != ExecutorAction.DirectDelete)
            .Sum(static item => item.Card.ExclusiveFreeableBytes ?? item.Card.TotalAllocatedBytes);
        long totalBytes = directBytes + quarantineBytes;
        var previewItems = selected
            .OrderByDescending(static item => item.IsSafeDirectDelete)
            .ThenByDescending(static item => item.DisplayBytes)
            .Select(static item => new CleanupConfirmItem(
                item.Title,
                item.PrimaryPath,
                item.ActionBadgeText,
                item.DisplaySizeText,
                item.IsSafeDirectDelete))
            .ToArray();
        PendingConfirmSummary = new CleanupConfirmSummary(
            selected.Length,
            direct,
            quarantine,
            directBytes,
            quarantineBytes,
            previewItems.Select(static item => item.Title).ToArray(),
            $"即将处理 {selected.Length} 项内容",
            "直接安全清理将立即释放空间；同卷隔离项目将在隔离仓保留 7 天，随时可原位恢复。",
            FormatSizeHelper.FormatBytes(totalBytes),
            $"安全清理 {direct} 项 · {FormatSizeHelper.FormatBytes(directBytes)}",
            $"同卷隔离 7 天 {quarantine} 项 · {FormatSizeHelper.FormatBytes(quarantineBytes)}",
            previewItems);
        IsConfirmDialogOpen = true;
    }

    private async Task ConfirmCleanupAsync()
    {
        var orders = _pendingConfirmOrders;
        var cardIds = _pendingConfirmCardIds;
        var expectedScanId = _pendingConfirmScanId;
        InvalidatePendingConfirmation();
        if (orders is null || orders.Count == 0 || cardIds is null || string.IsNullOrEmpty(_scanId)
            || !string.Equals(expectedScanId, _scanId, StringComparison.Ordinal))
        {
            return;
        }

        IsExecutingCleanup = true;
        IsProgressIndeterminate = true;
        ProgressPercent = 0;
        ActiveProgressText = $"正在执行清理（共 {orders.Count} 项）…";
        StatusHeadline = "正在执行已确认的清理项目…";

        try
        {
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
                if (outcomes.Length > 0 && outcomes.All(static outcome => outcome.Disposition is CleanupDisposition.Executed or CleanupDisposition.Quarantined))
                    removed.Add(order.CardId);
            }

            foreach (var id in removed) RemoveCardCore(id);
            LastCleanupBanner = BuildCleanupBanner(report);
            ClearSelection();
            RecalculateStorageBar();
            OnCountsChanged();
            AutoSelectFirstIfNeeded();
            StatusHeadline = LastCleanupBanner.HeadlineText;
            if (SelectedDrive is not null) SaveDriveSession(SelectedDrive.RootPath);

            await RefreshQuarantineCountAsync();
            if (IsQuarantineDrawerOpen) await QuarantineDrawer.RefreshAsync(SelectedDrive?.RootPath, clearStatus: false);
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
        PendingConfirmSummary = null;
        if (IsConfirmDialogOpen) IsConfirmDialogOpen = false;
    }

    private static CleanupOutcomeBanner BuildCleanupBanner(CleanupBatchReport report)
    {
        int succeeded = report.ItemOutcomes.Count(static outcome => outcome.Disposition == CleanupDisposition.Executed);
        int quarantined = report.ItemOutcomes.Count(static outcome => outcome.Disposition == CleanupDisposition.Quarantined);
        int locked = report.ItemOutcomes.Count(static outcome => outcome.Disposition is CleanupDisposition.SkippedLocked or CleanupDisposition.SkippedProtected);
        int failed = report.ItemOutcomes.Count(static outcome => outcome.Disposition is CleanupDisposition.FailedIoError or CleanupDisposition.RejectedInvalidSignature or CleanupDisposition.RejectedScopeExpansion);
        var lines = report.ItemOutcomes.Select(outcome =>
        {
            string state = outcome.Disposition switch
            {
                CleanupDisposition.Executed => "已清理",
                CleanupDisposition.Quarantined => "已移入隔离区",
                CleanupDisposition.SkippedLocked => "文件正在使用，已跳过",
                CleanupDisposition.SkippedProtected => "受保护，已跳过",
                CleanupDisposition.DryRunVerified => "已核对，未执行",
                _ => "执行失败",
            };
            string locks = outcome.LockingProcesses is { Count: > 0 } ? "；占用进程：" + string.Join("、", outcome.LockingProcesses) : string.Empty;
            return $"{outcome.CanonicalPath}：{state}{locks}";
        }).ToArray();
        string headline = report.ItemOutcomes.Count == 0
            ? "没有可执行的清理结果。"
            : $"处理完成：清理 {succeeded} 项，隔离 {quarantined} 项，跳过 {locked} 项，失败 {failed} 项。";
        return new CleanupOutcomeBanner(succeeded, quarantined, locked, failed, report.MeasuredReclaimedNowBytes,
            report.MovedToQuarantineBytes, headline, lines);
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
                    ExecutorAction.SkipAndRememberKeep, paths, paths, null, options,
                    ReviewSignatureCodec.Compute(item.Card.ScanId, ExecutorAction.SkipAndRememberKeep, paths, actionOptionsJson: options), 0);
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

    private async Task OpenQuarantineDrawerAsync()
    {
        IsQuarantineDrawerOpen = true;
        await QuarantineDrawer.RefreshAsync(SelectedDrive?.RootPath);
        await RefreshQuarantineCountAsync();
    }

    private async Task RefreshQuarantineCountAsync()
    {
        try
        {
            var entries = await _quarantineVault.ListActiveEntriesAsync(SelectedDrive?.RootPath, CancellationToken.None);
            ActiveQuarantineCount = entries.Count(entry => entry.ExpiresAtUtc > DateTimeOffset.UtcNow);
        }
        catch { ActiveQuarantineCount = 0; }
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

        long safeBytes = _items.Where(static i => i.IsSafeDirectDelete).Sum(static i => Math.Max(0L, i.DisplayBytes));
        long reviewBytes = _items.Where(static i => i.IsQuarantineReview).Sum(static i => Math.Max(0L, i.DisplayBytes));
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
            KeptTruncatedNotice = matchedKept.Length > MaxDisplayedKeptItems
                ? $"当前显示前 {MaxDisplayedKeptItems} 项，共 {matchedKept.Length:N0} 项保留记录；可使用上方搜索快速定位。"
                : null;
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
                    CleanFilterTab.SafeClean => item.IsSafeDirectDelete,
                    CleanFilterTab.ReviewConfirm => item.IsQuarantineReview,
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
        ((AsyncRelayCommand)OpenQuarantineDrawerCommand).RaiseCanExecuteChanged();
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
        bool ok = ElevationHelper.TryRestartElevated(out string? err);
        return (ok, err);
    }

    private static void CopyToClipboard(string path) => Clipboard.SetText(path);

    private static string NormalizePathSafe(string path)
    {
        try { return ReviewSignatureCodec.NormalizeCanonicalPath(path); }
        catch (ArgumentException) { return path; }
    }

    private static StorageBarMetrics EmptyStorageBar() => new(0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        "", "尚未扫描", "安全清理 0 B", "待确认 0 B", "系统与应用占用 0 B", "可用 0 B");

    private static ProductionServices CreateProductionServices()
    {
        var catalog = new SqliteCatalogStore(AppPaths.CatalogDbFile);
        catalog.InitializeSchema();
        var vault = new QuarantineVaultService(catalog);
        var executor = new V4CleanupExecutor(catalog, vault);
        var client = new UnifiedLlmClient();
        var modelConfig = new V4ModelConfigStore();
        var scanner = new InMemoryVolumeScanService(catalog);
        var anchors = new LiveAnchorCollector();
        var analyzer = new FastDiskAiAnalyzer(client, catalogStore: catalog);
        return new ProductionServices(
            (path, progress, ct) => scanner.ScanVolumeWithArenaAsync(path, progress, ct),
            ct => anchors.CollectAnchorsAsync(ct),
            (scanId, arenas, liveAnchors, volumes, keepPaths, ct) => Task.Run(async () =>
            {
                var aggregator = await SemanticDiskAggregator.CreateDefaultAsync(ct).ConfigureAwait(false);
                return aggregator.Aggregate(scanId, arenas, liveAnchors, volumes, keepPaths, ct: ct);
            }, ct),
            analyzer, executor, vault, catalog, modelConfig, client, () => scanner.EvictLiveArenas());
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
        string AiProgressText);

    private sealed record ProductionServices(
        Func<string, IProgress<string>?, CancellationToken, Task<InMemoryVolumeScanResult>> ScanAsync,
        Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>> CollectAnchorsAsync,
        Func<string, IReadOnlyList<ScanArena>, IReadOnlyList<LiveAnchorRecord>, IReadOnlyList<VolumeReconciliation>, IReadOnlySet<string>, CancellationToken, Task<SemanticAggregationResult>> AggregateAsync,
        IFastDiskAiAnalyzer Analyzer,
        IV4CleanupExecutor Executor,
        IQuarantineVaultService Vault,
        SqliteCatalogStore Catalog,
        V4ModelConfigStore ModelConfig,
        IUnifiedLlmClient LlmClient,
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
