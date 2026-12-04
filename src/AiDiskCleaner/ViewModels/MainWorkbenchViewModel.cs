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
    private readonly List<WorkbenchItemViewModel> _items = [];
    private readonly List<KeptItemViewModel> _keptItems = [];
    private CancellationTokenSource? _scanCts;
    private long _scanGeneration;
    private string _scanId = string.Empty;
    private DriveOptionItem? _selectedDrive;
    private WorkbenchItemViewModel? _selectedItem;
    private CleanFilterTab _activeFilter;
    private RightInspectorMode _rightMode;
    private PrimaryViewTab _activePrimaryTab;
    private string _searchQuery = string.Empty;
    private StorageBarMetrics _storageBar = EmptyStorageBar();
    private string _statusHeadline = "选择磁盘开始扫描。";
    private string _aiProgressText = string.Empty;
    private string? _warningBannerText;
    private bool _isScanning;
    private bool _isAiAnalyzing;
    private bool _isExecutingCleanup;
    private bool _isConfirmDialogOpen;
    private CleanupConfirmSummary? _pendingConfirmSummary;
    private CleanupOutcomeBanner? _lastCleanupBanner;
    private bool _isQuarantineDrawerOpen;
    private bool _isSettingsDialogOpen;
    private int _activeQuarantineCount;
    private IReadOnlyList<SignedCleanupOrder>? _pendingConfirmOrders;
    private IReadOnlyList<string>? _pendingConfirmCardIds;
    private string? _pendingConfirmScanId;

    public MainWorkbenchViewModel() : this(CreateProductionServices()) { }

    private MainWorkbenchViewModel(ProductionServices services)
        : this(services.ScanAsync, services.CollectAnchorsAsync, services.AggregateAsync, services.Analyzer,
            services.Executor, services.Vault, services.Catalog, services.ModelConfig, services.LlmClient,
            new WpfUiDispatcher(), GetReadyDrives, CopyToClipboard, ShellReveal.Reveal,
            () => ThemeService.CurrentTheme == AppTheme.Dark,
            dark => App.SaveTheme(dark ? AppTheme.Dark : AppTheme.Light)) { }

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
        Action<bool>? applyTheme = null)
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

        DirectoryBrowser = new DirectoryBrowserViewModel();
        QuarantineDrawer = new QuarantineDrawerViewModel(_quarantineVault, _dispatcher, () => _ = RefreshQuarantineCountAsync());
        ModelSettings = new ModelSettingsViewModel(_modelConfigStore, llmClient, _dispatcher, _getIsDarkTheme, _applyTheme);
        ModelSettings.SavedSuccessfully += () =>
        {
            IsSettingsDialogOpen = false;
            OnPropertyChanged(nameof(IsModelConfigured));
            OnPropertyChanged(nameof(ModelStatusText));
            StatusHeadline = IsModelConfigured ? "模型配置已保存。" : "配置已保存，可继续使用本地扫描。";
        };

        StartScanCommand = new AsyncRelayCommand(StartScanAsync, () => SelectedDrive is not null && !IsBusy);
        CancelScanCommand = new RelayCommand(CancelScan, () => IsScanning || IsAiAnalyzing);
        SetFilterCommand = new RelayCommand<object?>(SetFilter);
        SetPrimaryTabCommand = new RelayCommand<object?>(SetPrimaryTab);
        SelectDriveCommand = new AsyncRelayCommand<object?>(SelectDriveAsync, _ => !IsExecutingCleanup);
        SelectAllSafeCommand = new RelayCommand(SelectAllSafe, () => SafeCount > 0 && !IsBusy);
        ClearSelectionCommand = new RelayCommand(ClearSelection, () => SelectedCount > 0);
        RequestCleanupCommand = new RelayCommand(RequestCleanup, () => CanExecuteCleanup);
        ConfirmCleanupCommand = new AsyncRelayCommand(ConfirmCleanupAsync, () => IsConfirmDialogOpen && CanExecuteCleanup);
        CancelConfirmCommand = new RelayCommand(() => IsConfirmDialogOpen = false, () => IsConfirmDialogOpen);
        DismissBannerCommand = new RelayCommand(() => LastCleanupBanner = null, () => HasCleanupBanner);
        DismissWarningCommand = new RelayCommand(() => WarningBannerText = null, () => HasWarningBanner);
        RememberKeepSelectedCommand = new AsyncRelayCommand(RememberKeepSelectedAsync, () => (SelectedCount > 0 || SelectedItem is not null) && !IsBusy);
        UndoKeepCommand = new AsyncRelayCommand<KeptItemViewModel>(UndoKeepAsync, item => item is not null && !IsBusy);
        ToggleSelectedItemCheckCommand = new RelayCommand<object?>(ToggleSelectedItemCheck);
        ToggleInspectorModeCommand = new RelayCommand(() => RightMode = IsDetailsMode ? RightInspectorMode.DirectoryTree : RightInspectorMode.Details);
        ShowDirectoryTreeForSelectedCommand = new RelayCommand(ShowDirectoryTreeForSelected, () => SelectedItem is not null);
        OpenQuarantineDrawerCommand = new AsyncRelayCommand(OpenQuarantineDrawerAsync, () => !IsBusy);
        CloseQuarantineDrawerCommand = new RelayCommand(() => IsQuarantineDrawerOpen = false);
        OpenSettingsCommand = new RelayCommand(() => { ModelSettings.ReloadFromStore(); IsSettingsDialogOpen = true; });
        CloseSettingsCommand = new RelayCommand(() => { ModelSettings.CancelPendingTest(); IsSettingsDialogOpen = false; });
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
    public CleanFilterTab ActiveFilter { get => _activeFilter; private set { if (SetProperty(ref _activeFilter, value)) RefreshFilteredItems(); } }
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
        }
    }
    public bool IsDetailsMode => RightMode == RightInspectorMode.Details;
    public bool IsTreeMode => RightMode == RightInspectorMode.DirectoryTree;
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
    public string SearchQuery { get => _searchQuery; set { if (SetProperty(ref _searchQuery, value ?? string.Empty)) RefreshFilteredItems(); } }
    public StorageBarMetrics StorageBar
    {
        get
        {
            if (SelectedDrive is null) return _storageBar;
            if (_storageBar.TotalCapacityBytes <= 0 && SelectedDrive.TotalBytes > 0)
            {
                long total = SelectedDrive.TotalBytes;
                long free = Math.Clamp(SelectedDrive.FreeBytes, 0, total);
                long used = Math.Max(0, total - free);
                double freeRatio = Math.Clamp(free / (double)total, 0.0, 1.0);
                double usedRatio = Math.Max(0.0, 1.0 - freeRatio);
                return new StorageBarMetrics(total, used, free, 0, 0, used, 0.0, 0.0, usedRatio, freeRatio,
                    SelectedDrive.DisplayLabel,
                    $"总容量 {FormatSizeHelper.FormatBytes(total)} · 可用 {FormatSizeHelper.FormatBytes(free)}",
                    "安全清理 待扫描", "待确认 待扫描",
                    $"已用 {FormatSizeHelper.FormatBytes(used)}", $"可用 {FormatSizeHelper.FormatBytes(free)}");
            }
            return new StorageBarMetrics(
                SelectedDrive.TotalBytes, Math.Max(0, SelectedDrive.TotalBytes - SelectedDrive.FreeBytes), SelectedDrive.FreeBytes,
                _storageBar.SafeCleanableBytes, _storageBar.ReviewCandidateBytes, _storageBar.ProtectedSystemBytes,
                _storageBar.SafeRatio, _storageBar.ReviewRatio, _storageBar.ProtectedRatio, _storageBar.FreeRatio,
                SelectedDrive.DisplayLabel, $"总容量 {FormatSizeHelper.FormatBytes(SelectedDrive.TotalBytes)} · 可用 {FormatSizeHelper.FormatBytes(SelectedDrive.FreeBytes)}",
                _storageBar.SafeLegendText, _storageBar.ReviewLegendText, _storageBar.ProtectedLegendText, _storageBar.FreeLegendText);
        }
    }
    public string StatusHeadline { get => _statusHeadline; private set => SetProperty(ref _statusHeadline, value); }
    public string AiProgressText { get => _aiProgressText; private set => SetProperty(ref _aiProgressText, value); }
    public string? WarningBannerText { get => _warningBannerText; private set { if (SetProperty(ref _warningBannerText, value)) { OnPropertyChanged(nameof(HasWarningBanner)); ((RelayCommand)DismissWarningCommand).RaiseCanExecuteChanged(); } } }
    public bool HasWarningBanner => !string.IsNullOrWhiteSpace(WarningBannerText);
    public bool IsScanning { get => _isScanning; private set { if (SetProperty(ref _isScanning, value)) NotifyBusyState(); } }
    public bool IsAiAnalyzing { get => _isAiAnalyzing; private set { if (SetProperty(ref _isAiAnalyzing, value)) NotifyBusyState(); } }
    public bool IsExecutingCleanup { get => _isExecutingCleanup; private set { if (SetProperty(ref _isExecutingCleanup, value)) NotifyBusyState(); } }
    public bool IsBusy => IsScanning || IsAiAnalyzing || IsExecutingCleanup;
    public int AllCount => _items.Count;
    public int SafeCount => _items.Count(static item => item.IsSafeDirectDelete);
    public int ReviewCount => _items.Count(static item => item.IsQuarantineReview);
    public int KeptCount => _keptItems.Count;
    public string AllTabLabel => $"全部 {AllCount}";
    public string SafeTabLabel => $"安全清理 {SafeCount}";
    public string ReviewTabLabel => $"待确认 {ReviewCount}";
    public string KeptTabLabel => $"已保留 {KeptCount}";
    public int SelectedCount => _items.Count(static item => item.IsSelected);
    public string SelectedSummaryText => SelectedCount == 0 ? "未选择项目。" : $"已选择 {SelectedCount} 项，预计可释放 {FormatSizeHelper.FormatBytes(_items.Where(static item => item.IsSelected).Sum(static item => item.Card.ExclusiveFreeableBytes ?? item.Card.TotalAllocatedBytes))}。";
    public bool CanExecuteCleanup => SelectedCount > 0 && !IsBusy;
    public bool HasItems => IsKeptTabActive ? FilteredKeptItems.Count > 0 : FilteredItems.Count > 0;
    public string EmptyListMessage => IsBusy ? "正在整理扫描结果…" : IsKeptTabActive ? "暂无保留项目。" : _items.Count == 0 ? "扫描后将在此显示可处理项目。" : "没有符合当前筛选条件的项目。";
    public bool IsConfirmDialogOpen { get => _isConfirmDialogOpen; private set { if (SetProperty(ref _isConfirmDialogOpen, value)) RaiseCommands(); } }
    public CleanupConfirmSummary? PendingConfirmSummary { get => _pendingConfirmSummary; private set => SetProperty(ref _pendingConfirmSummary, value); }
    public CleanupOutcomeBanner? LastCleanupBanner { get => _lastCleanupBanner; private set { if (SetProperty(ref _lastCleanupBanner, value)) { OnPropertyChanged(nameof(HasCleanupBanner)); ((RelayCommand)DismissBannerCommand).RaiseCanExecuteChanged(); } } }
    public bool HasCleanupBanner => LastCleanupBanner is not null;
    public bool IsQuarantineDrawerOpen { get => _isQuarantineDrawerOpen; private set => SetProperty(ref _isQuarantineDrawerOpen, value); }
    public bool IsSettingsDialogOpen { get => _isSettingsDialogOpen; private set => SetProperty(ref _isSettingsDialogOpen, value); }
    public int ActiveQuarantineCount { get => _activeQuarantineCount; private set => SetProperty(ref _activeQuarantineCount, value); }
    public bool IsModelConfigured => V4ModelConfigStore.IsConfiguredForAi(_modelConfigStore.Load());
    public string ModelStatusText => IsModelConfigured ? "模型已配置，可进行 AI 复核。" : "尚未配置模型，可继续使用本地扫描。";
    public DirectoryBrowserViewModel DirectoryBrowser { get; }
    public QuarantineDrawerViewModel QuarantineDrawer { get; }
    public ModelSettingsViewModel ModelSettings { get; }

    public ICommand StartScanCommand { get; }
    public ICommand CancelScanCommand { get; }
    public ICommand SetFilterCommand { get; }
    public ICommand SetPrimaryTabCommand { get; }
    public ICommand SelectDriveCommand { get; }
    public ICommand SelectAllSafeCommand { get; }
    public ICommand ClearSelectionCommand { get; }
    public ICommand RequestCleanupCommand { get; }
    public ICommand ConfirmCleanupCommand { get; }
    public ICommand CancelConfirmCommand { get; }
    public ICommand DismissBannerCommand { get; }
    public ICommand DismissWarningCommand { get; }
    public ICommand RememberKeepSelectedCommand { get; }
    public ICommand UndoKeepCommand { get; }
    public ICommand ToggleSelectedItemCheckCommand { get; }
    public ICommand ToggleInspectorModeCommand { get; }
    public ICommand ShowDirectoryTreeForSelectedCommand { get; }
    public ICommand OpenQuarantineDrawerCommand { get; }
    public ICommand CloseQuarantineDrawerCommand { get; }
    public ICommand OpenSettingsCommand { get; }
    public ICommand CloseSettingsCommand { get; }
    public ICommand RevealPathCommand { get; }
    public ICommand CopyPathCommand { get; }
    public ICommand RefreshDrivesCommand { get; }

    public void SwitchPrimaryTab(PrimaryViewTab tab) => ActivePrimaryTab = tab;

    private async Task StartScanAsync()
    {
        var drive = SelectedDrive;
        if (drive is null) return;
        _scanCts?.Cancel();
        long generation = Interlocked.Increment(ref _scanGeneration);
        var cts = new CancellationTokenSource();
        _scanCts = cts;
        IsScanning = true;
        IsAiAnalyzing = false;
        InvalidatePendingConfirmation();
        AiProgressText = string.Empty;
        WarningBannerText = null;
        StatusHeadline = $"正在扫描 {drive.DisplayLabel}…";
        RefreshFilteredItems();
        try
        {
            var progress = new Progress<string>(message => _dispatcher.Invoke(() =>
            {
                if (generation == Volatile.Read(ref _scanGeneration)) StatusHeadline = message;
            }));
            var scan = await _scanAsync(drive.RootPath, progress, cts.Token);
            if (!IsCurrent(generation)) return;
            DirectoryBrowser.LoadArena(scan.Arena);
            var anchors = await _collectAnchorsAsync(cts.Token);
            if (!IsCurrent(generation)) return;
            var keeps = ReadPersistentKeepPaths();
            var aggregation = await _aggregateAsync(scan.Snapshot.ScanId, [scan.Arena], anchors,
                [scan.Snapshot.Reconciliation], keeps, cts.Token);
            if (!IsCurrent(generation)) return;

            _scanId = aggregation.ScanId;
            _items.Clear();
            foreach (var card in aggregation.OfflineT1Cards)
                AddCard(card);
            MergeKeptItems(aggregation.ProtectedItems, keeps, resetScanDerived: true);
            SetStorageBar(aggregation.Accounting, scan.Snapshot.Reconciliation);
            RefreshFilteredItems();
            StatusHeadline = $"已扫描 {scan.Arena.NodeCount:N0} 个位置，找到 {AllCount} 项可处理内容。";
            if (!IsModelConfigured)
            {
                AiProgressText = "未配置模型，已显示本地规则结果；目录浏览仍可使用。";
                return;
            }

            await AnalyzeAsync(aggregation, scan.Arena, generation, cts.Token);
            if (IsCurrent(generation)) StatusHeadline = $"分析完成，共有 {AllCount} 项可处理内容。";
        }
        catch (OperationCanceledException) when (cts.IsCancellationRequested)
        {
            if (IsCurrent(generation)) StatusHeadline = "扫描已取消，已完成的结果仍可查看。";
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
            if (IsCurrent(generation))
            {
                IsScanning = false;
                IsAiAnalyzing = false;
                if (ReferenceEquals(_scanCts, cts)) _scanCts = null;
                RefreshFilteredItems();
            }
            cts.Dispose();
        }
    }

    private async Task AnalyzeAsync(SemanticAggregationResult aggregation, ScanArena arena, long generation, CancellationToken ct)
    {
        IsAiAnalyzing = true;
        AiProgressText = "正在复核候选项目…";
        var channel = Channel.CreateUnbounded<AgentUiEvent>(new UnboundedChannelOptions { SingleReader = true, SingleWriter = false });
        async Task<FastAiAnalysisResult> RunAsync()
        {
            try
            {
                return await _aiAnalyzer.AnalyzeAsync(_modelConfigStore.Load(), aggregation,
                    new Dictionary<string, ScanArena>(StringComparer.OrdinalIgnoreCase) { [arena.VolumeSerial] = arena }, channel.Writer, ct);
            }
            finally { channel.Writer.TryComplete(); }
        }

        Task<FastAiAnalysisResult> analysisTask = RunAsync();
        try
        {
            await foreach (var evt in channel.Reader.ReadAllAsync(ct))
            {
                if (!IsCurrent(generation)) continue;
                HandleAgentEvent(evt);
            }
            var result = await analysisTask;
            if (!IsCurrent(generation)) return;
            var approvedIds = result.ApprovedCards.Select(static c => c.CardId).ToHashSet(StringComparer.Ordinal);
            foreach (string revokedId in result.RevokedCardIds)
            {
                if (!approvedIds.Contains(revokedId)) RemoveCard(revokedId);
            }
            foreach (var card in result.ApprovedCards) AddCard(card);
            MergeKeptItems(result.KeptItems, ReadPersistentKeepPaths());
            AiProgressText = $"已完成 {result.CompletedPacks} 批次复核。";
            RefreshFilteredItems();
        }
        finally
        {
            if (IsCurrent(generation)) IsAiAnalyzing = false;
        }
    }

    private void HandleAgentEvent(AgentUiEvent evt)
    {
        switch (evt.Kind)
        {
            case AgentUiEventKind.CardApprovedByReviewer when evt.Card is not null:
                AddCard(evt.Card);
                StatusHeadline = "收到一项已复核建议。";
                break;
            case AgentUiEventKind.CardRevoked when evt.Card is not null:
                RemoveCard(evt.Card.CardId);
                break;
            case AgentUiEventKind.PartitionProgress when evt.PartitionProgress is { } p:
                AiProgressText = $"已复核 {p.CompletedEntities}/{p.TotalEntities} 项。";
                break;
            case AgentUiEventKind.SessionWarning:
                WarningBannerText = "部分候选项目未能完成 AI 复核，尚未确认的项目不会执行。";
                break;
        }
    }

    private void AddCard(DecisionCardV2 card)
    {
        if (_items.Any(item => string.Equals(item.CardId, card.CardId, StringComparison.Ordinal))) return;
        _items.Add(new WorkbenchItemViewModel(card, OnItemSelectionChanged));
        OnCountsChanged();
    }

    private void RemoveCard(string cardId)
    {
        var item = _items.FirstOrDefault(candidate => string.Equals(candidate.CardId, cardId, StringComparison.Ordinal));
        if (item is null) return;
        if (ReferenceEquals(SelectedItem, item)) SelectedItem = null;
        _items.Remove(item);
        OnCountsChanged();
    }

    private void MergeKeptItems(IEnumerable<KeptTrustItem> trustItems, IReadOnlySet<string> persistedPaths, bool resetScanDerived = false)
    {
        var merged = new Dictionary<string, KeptItemViewModel>(StringComparer.OrdinalIgnoreCase);
        if (!resetScanDerived)
        {
            foreach (var item in _keptItems) merged[item.CanonicalPath] = item;
        }
        foreach (var item in trustItems)
            merged[item.CanonicalPath] = new KeptItemViewModel(item.CanonicalPath, item.DisplayName,
                FormatSizeHelper.FormatBytes(item.AllocatedBytes), item.ReasonProtected, item.SourceJudge,
                persistedPaths.Contains(NormalizePathSafe(item.CanonicalPath)));
        foreach (var row in ReadPersistedKeeps())
            merged[row.CanonicalPath] = row;
        _keptItems.Clear();
        _keptItems.AddRange(merged.Values.OrderBy(static item => item.DisplayName, StringComparer.OrdinalIgnoreCase));
        OnCountsChanged();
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

    private async Task SelectDriveAsync(object? value)
    {
        switch (value)
        {
            case DriveOptionItem drive: SelectedDrive = drive; break;
            case string root: SelectedDrive = Drives.FirstOrDefault(drive => string.Equals(drive.RootPath, root, StringComparison.OrdinalIgnoreCase)); break;
        }
        if (SelectedDrive is not null) await StartScanAsync();
    }

    private void SetFilter(object? value)
    {
        if (value is CleanFilterTab tab) ActiveFilter = tab;
        else if (value is string text && Enum.TryParse(text, true, out CleanFilterTab parsed)) ActiveFilter = parsed;
    }

    private void SetPrimaryTab(object? value)
    {
        if (value is PrimaryViewTab tab) SwitchPrimaryTab(tab);
        else if (value is string text && Enum.TryParse(text, true, out PrimaryViewTab parsed)) SwitchPrimaryTab(parsed);
    }

    private void SelectAllSafe()
    {
        foreach (var item in _items.Where(static item => item.IsSafeDirectDelete)) item.IsSelected = true;
    }

    private void ClearSelection()
    {
        foreach (var item in _items.Where(static item => item.IsSelected).ToArray()) item.IsSelected = false;
    }

    private void OnItemSelectionChanged(WorkbenchItemViewModel item)
    {
        if (item.IsSelected) SelectedItem = item;
        InvalidatePendingConfirmation();
        OnPropertyChanged(nameof(SelectedCount));
        OnPropertyChanged(nameof(SelectedSummaryText));
        OnPropertyChanged(nameof(CanExecuteCleanup));
        ((RelayCommand)ClearSelectionCommand).RaiseCanExecuteChanged();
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
        long directBytes = selected.Where(static item => item.Card.RecommendedAction == ExecutorAction.DirectDelete)
            .Sum(static item => item.Card.ExclusiveFreeableBytes ?? item.Card.TotalAllocatedBytes);
        long quarantineBytes = selected.Where(static item => item.Card.RecommendedAction != ExecutorAction.DirectDelete)
            .Sum(static item => item.Card.ExclusiveFreeableBytes ?? item.Card.TotalAllocatedBytes);
        PendingConfirmSummary = new CleanupConfirmSummary(selected.Length, direct, selected.Length - direct,
            directBytes, quarantineBytes, selected.Take(5).Select(static item => item.Title).ToArray(),
            $"即将处理 {selected.Length} 项内容。", "请核对目标路径和释放空间估算。");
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
        StatusHeadline = "正在执行已确认的清理项目…";
        try
        {
            var report = await _cleanupExecutor.ExecuteOrdersAsync(orders, false, null, CancellationToken.None);
            var removed = new HashSet<string>(StringComparer.Ordinal);
            foreach (var order in orders)
            {
                var outcomes = report.ItemOutcomes.Where(outcome =>
                    order.SelectedSubsetPaths.Contains(outcome.CanonicalPath, StringComparer.OrdinalIgnoreCase)).ToArray();
                if (outcomes.Length > 0 && outcomes.All(static outcome => outcome.Disposition is CleanupDisposition.Executed or CleanupDisposition.Quarantined))
                    removed.Add(order.CardId);
            }
            foreach (var id in removed) RemoveCard(id);
            LastCleanupBanner = BuildCleanupBanner(report);
            ClearSelection();
            StatusHeadline = LastCleanupBanner.HeadlineText;
            await RefreshQuarantineCountAsync();
            if (IsQuarantineDrawerOpen) await QuarantineDrawer.RefreshAsync(SelectedDrive?.RootPath, clearStatus: false);
        }
        catch
        {
            WarningBannerText = "清理未能完成，请查看项目状态后重试。";
            StatusHeadline = "清理执行失败。";
        }
        finally { IsExecutingCleanup = false; }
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
        string headline = report.ItemOutcomes.Count == 0 ? "没有可执行的清理结果。" : $"处理完成：清理 {succeeded} 项，隔离 {quarantined} 项，跳过 {locked} 项，失败 {failed} 项。";
        return new CleanupOutcomeBanner(succeeded, quarantined, locked, failed, report.MeasuredReclaimedNowBytes,
            report.MovedToQuarantineBytes, headline, lines);
    }

    private async Task RememberKeepSelectedAsync()
    {
        var selected = _items.Where(static item => item.IsSelected).ToArray();
        if (selected.Length == 0 && SelectedItem is { } focused) selected = [focused];
        if (selected.Length == 0) return;
        IsExecutingCleanup = true;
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
            var report = await _cleanupExecutor.ExecuteOrdersAsync(orders, false, null, CancellationToken.None);
            var saved = report.ItemOutcomes.Where(static outcome => outcome.Action == ExecutorAction.SkipAndRememberKeep && outcome.Disposition == CleanupDisposition.Executed)
                .Select(static outcome => outcome.CanonicalPath).ToHashSet(StringComparer.OrdinalIgnoreCase);
            foreach (var item in selected)
            {
                if (!item.Card.TargetPaths.Any(saved.Contains)) continue;
                RemoveCard(item.CardId);
                foreach (string path in item.Card.TargetPaths.Where(saved.Contains))
                    UpsertKeptItem(new KeptItemViewModel(path, item.Title, FormatSizeHelper.FormatBytes(item.Card.TotalAllocatedBytes),
                        "你已将此位置设为保留。", "用户保留", true));
            }
            ClearSelection();
            RefreshFilteredItems();
            StatusHeadline = "已记住所选位置并加入保留列表。";
        }
        catch { WarningBannerText = "保存保留设置失败，原文件未被清理。"; }
        finally { IsExecutingCleanup = false; }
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
                OnCountsChanged();
                StatusHeadline = "已撤销此位置的保留设置。";
            }
        }
        catch { WarningBannerText = "撤销保留设置失败。"; }
        return Task.CompletedTask;
    }

    private void UpsertKeptItem(KeptItemViewModel item)
    {
        _keptItems.RemoveAll(existing => string.Equals(existing.CanonicalPath, item.CanonicalPath, StringComparison.OrdinalIgnoreCase));
        _keptItems.Add(item);
        OnCountsChanged();
    }

    private void ShowDirectoryTreeForSelected()
    {
        if (SelectedItem is null) return;
        RightMode = RightInspectorMode.DirectoryTree;
        DirectoryBrowser.NavigateToPath(SelectedItem.PrimaryPath);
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
        if (_scanCts is null) return;
        bool wasAiAnalyzing = IsAiAnalyzing;
        Interlocked.Increment(ref _scanGeneration);
        _scanCts.Cancel();
        _scanCts = null;
        InvalidatePendingConfirmation();
        if (wasAiAnalyzing)
        {
            // Drop any streamed AI cards whose batch revocations may still be in flight after cancel.
            foreach (var aiCard in _items.Where(static item => !item.Card.IsDeterministicOfflineRule).ToArray())
            {
                RemoveCard(aiCard.CardId);
            }
        }
        IsScanning = false;
        IsAiAnalyzing = false;
        StatusHeadline = wasAiAnalyzing ? "已取消 AI 复核，保留已确认的本地规则结果。" : "正在取消扫描…";
    }

    public void Dispose()
    {
        _scanCts?.Cancel();
        _scanCts?.Dispose();
        _scanCts = null;
        ModelSettings.CancelPendingTest();
    }

    private bool IsCurrent(long generation) => generation == Volatile.Read(ref _scanGeneration);

    private void SetStorageBar(ZoneAccountingSummary zones, VolumeReconciliation volume)
    {
        double capacity = Math.Max(0, volume.TotalCapacityBytes);
        double free = capacity <= 0 ? 0 : Math.Clamp(volume.FreeBytes / capacity, 0.0, 1.0);
        double remaining = Math.Max(0, 1.0 - free);
        double safe = RatioWithin(zones.Zone1KnownRuleAndActiveBytes, capacity, remaining);
        remaining -= safe;
        double review = RatioWithin(zones.Zone2AiCandidateBytes + zones.Zone3MicroClusterBytes, capacity, remaining);
        remaining -= review;
        double protectedRatio = RatioWithin(zones.Zone0ProtectedBytes, capacity, remaining);
        _storageBar = new StorageBarMetrics(volume.TotalCapacityBytes, Math.Max(0, volume.TotalUsedBytes),
            Math.Max(0, volume.FreeBytes), zones.Zone1KnownRuleAndActiveBytes,
            zones.Zone2AiCandidateBytes + zones.Zone3MicroClusterBytes, zones.Zone0ProtectedBytes,
            safe, review, protectedRatio, free, SelectedDrive?.DisplayLabel ?? volume.DriveLetter,
            $"总容量 {FormatSizeHelper.FormatBytes(volume.TotalCapacityBytes)} · 可用 {FormatSizeHelper.FormatBytes(volume.FreeBytes)}",
            $"安全清理 {FormatSizeHelper.FormatBytes(zones.Zone1KnownRuleAndActiveBytes)}",
            $"待确认 {FormatSizeHelper.FormatBytes(zones.Zone2AiCandidateBytes + zones.Zone3MicroClusterBytes)}",
            $"系统保护 {FormatSizeHelper.FormatBytes(zones.Zone0ProtectedBytes)}",
            $"可用 {FormatSizeHelper.FormatBytes(volume.FreeBytes)}");
        OnPropertyChanged(nameof(StorageBar));
    }

    private static double RatioWithin(long bytes, double capacity, double remaining)
        => capacity <= 0 ? 0 : Math.Clamp(Math.Max(0, bytes) / capacity, 0.0, Math.Max(0, remaining));

    private void RefreshFilteredItems()
    {
        FilteredItems.Clear();
        FilteredKeptItems.Clear();
        bool Matches(string title, string path) => string.IsNullOrWhiteSpace(SearchQuery) ||
            title.Contains(SearchQuery, StringComparison.OrdinalIgnoreCase) || path.Contains(SearchQuery, StringComparison.OrdinalIgnoreCase);
        foreach (var item in _keptItems.Where(item => Matches(item.DisplayName, item.CanonicalPath))) FilteredKeptItems.Add(item);
        if (IsCleanListActive)
        {
            foreach (var item in _items.Where(item => ActiveFilter switch
            {
                CleanFilterTab.SafeClean => item.IsSafeDirectDelete,
                CleanFilterTab.ReviewConfirm => item.IsQuarantineReview,
                _ => true,
            }).Where(item => Matches(item.Title, item.PrimaryPath))) FilteredItems.Add(item);
        }
        OnPropertyChanged(nameof(IsKeptTabActive));
        OnPropertyChanged(nameof(IsCleanListActive));
        OnPropertyChanged(nameof(HasItems));
        OnPropertyChanged(nameof(EmptyListMessage));
    }

    private void OnCountsChanged()
    {
        OnPropertyChanged(nameof(AllCount));
        OnPropertyChanged(nameof(SafeCount));
        OnPropertyChanged(nameof(ReviewCount));
        OnPropertyChanged(nameof(KeptCount));
        OnPropertyChanged(nameof(AllTabLabel));
        OnPropertyChanged(nameof(SafeTabLabel));
        OnPropertyChanged(nameof(ReviewTabLabel));
        OnPropertyChanged(nameof(KeptTabLabel));
        OnPropertyChanged(nameof(HasItems));
        OnPropertyChanged(nameof(EmptyListMessage));
        RefreshFilteredItems();
        RaiseCommands();
    }

    private void NotifyBusyState()
    {
        OnPropertyChanged(nameof(IsBusy));
        OnPropertyChanged(nameof(CanExecuteCleanup));
        OnPropertyChanged(nameof(EmptyListMessage));
        RaiseCommands();
        ((RelayCommand)CancelScanCommand).RaiseCanExecuteChanged();
    }

    private void RaiseCommands()
    {
        ((AsyncRelayCommand)StartScanCommand).RaiseCanExecuteChanged();
        ((AsyncRelayCommand<object?>)SelectDriveCommand).RaiseCanExecuteChanged();
        ((RelayCommand)SelectAllSafeCommand).RaiseCanExecuteChanged();
        ((RelayCommand)ClearSelectionCommand).RaiseCanExecuteChanged();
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

    private static void CopyToClipboard(string path) => Clipboard.SetText(path);

    private static string NormalizePathSafe(string path)
    {
        try { return ReviewSignatureCodec.NormalizeCanonicalPath(path); }
        catch (ArgumentException) { return path; }
    }

    private static StorageBarMetrics EmptyStorageBar() => new(0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        "", "尚未扫描", "安全清理 0 B", "待确认 0 B", "系统保护 0 B", "可用 0 B");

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
            async (scanId, arenas, liveAnchors, volumes, keepPaths, ct) =>
            {
                var aggregator = await SemanticDiskAggregator.CreateDefaultAsync(ct);
                return aggregator.Aggregate(scanId, arenas, liveAnchors, volumes, keepPaths, ct: ct);
            },
            analyzer, executor, vault, catalog, modelConfig, client);
    }

    private sealed record ProductionServices(
        Func<string, IProgress<string>?, CancellationToken, Task<InMemoryVolumeScanResult>> ScanAsync,
        Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>> CollectAnchorsAsync,
        Func<string, IReadOnlyList<ScanArena>, IReadOnlyList<LiveAnchorRecord>, IReadOnlyList<VolumeReconciliation>, IReadOnlySet<string>, CancellationToken, Task<SemanticAggregationResult>> AggregateAsync,
        IFastDiskAiAnalyzer Analyzer,
        IV4CleanupExecutor Executor,
        IQuarantineVaultService Vault,
        SqliteCatalogStore Catalog,
        V4ModelConfigStore ModelConfig,
        IUnifiedLlmClient LlmClient);
}
