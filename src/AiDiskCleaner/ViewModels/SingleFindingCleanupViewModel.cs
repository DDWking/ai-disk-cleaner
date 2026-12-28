using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Runtime.CompilerServices;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using AiDiskCleaner.Services.Agent;

namespace AiDiskCleaner.ViewModels;

public enum SingleFindingCleanupStage
{
    Details,
    Confirmation,
    Executing,
    Complete,
}

public sealed record SingleFindingFileEvidence(
    string Name,
    string FullPath,
    long SizeBytes,
    string SizeText,
    string ModifiedText);

public sealed record SingleFindingCitation(string Reference, string Label, string Target);

public sealed class SingleFindingCleanupCompletedEventArgs : EventArgs
{
    public SingleFindingCleanupCompletedEventArgs(
        ReportItem finding,
        FileEntry folder,
        DeletionPlan plan,
        DeletionBatchResult batch)
    {
        Finding = finding;
        Folder = folder;
        Plan = plan;
        Batch = batch;
    }

    public ReportItem Finding { get; }
    public FileEntry Folder { get; }
    public DeletionPlan Plan { get; }
    public DeletionBatchResult Batch { get; }
}

/// <summary>
/// One AI finding at a time. Inspection is read-only; cleanup requires a fresh preflight
/// followed by an explicit confirmation in the view.
/// </summary>
public sealed class SingleFindingCleanupViewModel : INotifyPropertyChanged
{
    public const int EvidenceFileLimit = 48;
    private const int EvidenceNodeLimit = 2048;

    private readonly DeletionCoordinator _deletionCoordinator;
    private readonly Func<IReadOnlyList<string>, CancellationToken, Task<PreDeleteReminderResult>> _reminderInspector;
    private ReportItem? _finding;
    private ScanSession? _session;
    private FileEntry? _folder;
    private DeletionPlan? _plan;
    private DeletionBatchResult? _batch;
    private SingleFindingCleanupStage _stage;
    private bool _allowSensitive;
    private bool _isBusy;
    private bool _reminderPending;
    private string _statusText = "";
    private string _reminderText = "";
    private string _progressText = "";
    private int _processedCount;
    private int _progressTotal;
    private bool _evidenceTruncated;
    private int _reminderGeneration;

    public SingleFindingCleanupViewModel(
        DeletionCoordinator? deletionCoordinator = null,
        Func<IReadOnlyList<string>, CancellationToken, Task<PreDeleteReminderResult>>? reminderInspector = null)
    {
        _deletionCoordinator = deletionCoordinator ?? new DeletionCoordinator();
        _reminderInspector = reminderInspector
            ?? ((paths, ct) => PreDeleteReminderService.InspectBoundedAsync(paths, ct: ct));
    }

    public event PropertyChangedEventHandler? PropertyChanged;
    public event EventHandler<SingleFindingCleanupCompletedEventArgs>? CleanupCompleted;

    public ReportItem? Finding => _finding;
    public FileEntry? Folder => _folder;
    public DeletionPlan? Plan => _plan;
    public DeletionBatchResult? Batch => _batch;

    public ObservableCollection<SingleFindingFileEvidence> EvidenceFiles { get; } = new();
    public ObservableCollection<SingleFindingCitation> Citations { get; } = new();
    public ObservableCollection<DeletionItemResult> Results { get; } = new();

    public SingleFindingCleanupStage Stage
    {
        get => _stage;
        private set
        {
            if (_stage == value) return;
            _stage = value;
            Raise();
            RaiseStageProperties();
            RaiseActionProperties();
        }
    }

    public bool IsDetails => Stage == SingleFindingCleanupStage.Details;
    public bool IsConfirmation => Stage == SingleFindingCleanupStage.Confirmation;
    public bool IsExecuting => Stage == SingleFindingCleanupStage.Executing;
    public bool IsComplete => Stage == SingleFindingCleanupStage.Complete;

    public bool IsBusy
    {
        get => _isBusy;
        private set
        {
            if (_isBusy == value) return;
            _isBusy = value;
            Raise();
            RaiseActionProperties();
        }
    }

    public bool AllowSensitive
    {
        get => _allowSensitive;
        set
        {
            if (_allowSensitive == value) return;
            _allowSensitive = value;
            Raise();
            Raise(nameof(CanConfirmCleanup));
        }
    }

    public bool ReminderPending
    {
        get => _reminderPending;
        private set
        {
            if (_reminderPending == value) return;
            _reminderPending = value;
            Raise();
        }
    }

    public string StatusText
    {
        get => _statusText;
        private set { if (_statusText == value) return; _statusText = value; Raise(); }
    }

    public string ReminderText
    {
        get => _reminderText;
        private set { if (_reminderText == value) return; _reminderText = value; Raise(); }
    }

    public string ProgressText
    {
        get => _progressText;
        private set { if (_progressText == value) return; _progressText = value; Raise(); }
    }

    public int ProgressTotal
    {
        get => _progressTotal;
        private set { if (_progressTotal == value) return; _progressTotal = value; Raise(); Raise(nameof(ProgressPercent)); }
    }

    public int ProcessedCount
    {
        get => _processedCount;
        private set { if (_processedCount == value) return; _processedCount = value; Raise(); Raise(nameof(ProgressPercent)); }
    }

    public double ProgressPercent => ProgressTotal <= 0 ? 0 : 100.0 * ProcessedCount / ProgressTotal;

    public bool EvidenceTruncated => _evidenceTruncated;
    public bool HasEvidenceFiles => EvidenceFiles.Count > 0;
    public bool HasNoEvidenceFiles => EvidenceFiles.Count == 0;
    public bool HasCitations => Citations.Count > 0;
    public bool HasResults => Results.Count > 0;
    public bool IsKeepFinding => _finding?.Verdict == ReportVerdict.Keep;
    public bool HasSensitiveItems => Plan?.Preflight.SensitiveCount > 0;

    public bool CanPrepareCleanup =>
        !IsBusy && IsDetails && _finding != null && _folder != null
        && _finding.Verdict != ReportVerdict.Keep;

    public bool CanConfirmCleanup =>
        !IsBusy && IsConfirmation && Plan?.Preflight.Items.Any(item =>
            item.CanExecute && (AllowSensitive || !item.NeedsUserConfirm)) == true;

    public string FolderName => _folder?.Name ?? "";
    public string FolderPath => _folder?.FullPath ?? "";
    public string FindingWhy => string.IsNullOrWhiteSpace(_finding?.Why) ? "AI 没有提供补充解释。" : _finding.Why;
    public string FindingRisk => string.IsNullOrWhiteSpace(_finding?.Risk) ? "AI 未提供额外风险说明；请以当前文件证据和预检结果为准。" : _finding.Risk;
    public string FindingTitle => _finding?.Title ?? "";
    public string VerdictText => _finding?.Verdict switch
    {
        ReportVerdict.Recommend => "AI 建议清理",
        ReportVerdict.Consider => "需要你判断",
        ReportVerdict.Keep => "建议保留",
        _ => "结论不确定",
    };
    public string ConfidenceText => _finding == null ? "" : $"AI 置信度 {Math.Clamp(_finding.Confidence, 0, 1):P0}";
    public string FolderSizeText => _folder == null ? "" : FileEntry.FormatSize(_folder.Size);
    public string EstimatedReclaimableText => _finding == null ? "" : FileEntry.FormatSize(_finding.ReclaimableBytes);
    public string ScanMetadataText => _session == null
        ? ""
        : $"{_session.Drive} · {_session.ScannedAt.LocalDateTime:yyyy-MM-dd HH:mm} · {ScanSourceText}";
    public string ScanSourceText => _session?.Source switch
    {
        "recursive" => "递归扫描",
        "mft" => "MFT 扫描",
        _ => "扫描来源未知",
    };
    public string EvidenceNote
    {
        get
        {
            string freshness = _session?.IsStale == true
                ? "扫描结果已超过 30 分钟，清理前会按当前磁盘状态重新预检。"
                : "";
            string quality = _session?.Quality is { Complete: true, HasSkips: false }
                ? $"以下为本次扫描树中的真实文件条目，最多列出 {EvidenceFileLimit} 项。"
                : "扫描可能有跳过或不完整内容；以下只代表当前扫描已观察到的文件，不代表目录全部内容。";
            return freshness + quality;
        }
    }
    public string PlanNote => _plan == null ? "" : DeletionCoordinator.PlanNote(_plan);
    public string ResultSummary
    {
        get
        {
            if (_batch == null) return "";
            var lines = DeletionCoordinator.Summarize(_batch);
            if (_folder?.IsDirectory == true && _batch.Recycled > 0 && _batch.FreedBytes <= 0)
                lines[0] = Loc.IsEn
                    ? $"Moved {_batch.Recycled} of {_batch.Total} item(s) to the Recycle Bin. Actual space recovered for this directory could not be measured reliably."
                    : $"已将 {_batch.Recycled}/{_batch.Total} 项移入回收站；当前执行器无法可靠核算该目录的实际释放容量。";
            return string.Join(Environment.NewLine, lines);
        }
    }
    public string ConfirmationEstimateText => _finding == null
        ? ""
        : $"扫描时目录占用 {FileEntry.FormatSize(_finding.SizeBytes)} · AI 估算可回收 {FileEntry.FormatSize(_finding.ReclaimableBytes)}";

    public void LoadFinding(ReportItem finding, ScanSession session)
    {
        ArgumentNullException.ThrowIfNull(finding);
        ArgumentNullException.ThrowIfNull(session);
        if (!session.Index.TryGet(finding.FolderId, out var folder)
            || !folder.IsDirectory || folder.IsFilesGroup || folder.IsReparsePoint)
            throw new ArgumentException("该 AI 发现无法对应到本次扫描中的真实目录。", nameof(finding));
        if (IsBusy)
            throw new InvalidOperationException("当前清理操作尚未结束，不能切换发现项。");

        _reminderGeneration++;
        _finding = finding;
        _session = session;
        _folder = folder;
        _plan = null;
        _batch = null;
        Results.Clear();
        _allowSensitive = false;
        _reminderPending = false;
        _reminderText = "";
        _statusText = "";
        _progressText = "";
        _processedCount = 0;
        _progressTotal = 0;
        IsBusy = false;
        Stage = SingleFindingCleanupStage.Details;
        BuildEvidence(folder);
        RaiseFindingProperties();
        RaiseActionProperties();
        Raise(nameof(Plan));
        Raise(nameof(Batch));
        Raise(nameof(AllowSensitive));
        Raise(nameof(ReminderPending));
        Raise(nameof(ReminderText));
        Raise(nameof(StatusText));
        Raise(nameof(ProgressText));
        Raise(nameof(ProgressTotal));
        Raise(nameof(ProcessedCount));
        Raise(nameof(ProgressPercent));
        Raise(nameof(HasSensitiveItems));
        Raise(nameof(HasResults));
        Raise(nameof(PlanNote));
        Raise(nameof(ResultSummary));
    }

    public async Task PrepareCleanupAsync()
    {
        if (!CanPrepareCleanup || _folder == null || _session == null) return;

        IsBusy = true;
        StatusText = "正在检查这个真实目录及其当前状态……";
        try
        {
            var target = new DeletionTarget
            {
                Path = _folder.FullPath,
                Label = _folder.Name,
                IsDirectory = true,
                ExpectedSize = -1,
                ExpectedModified = _folder.Modified,
                SnapshotIsExact = _session.Quality?.Source == ScanSource.Recursive,
            };
            var plan = await Task.Run(() => _deletionCoordinator.Plan(new[] { target }));
            _plan = plan;
            _batch = null;
            Results.Clear();
            _allowSensitive = false;
            StatusText = "";
            Stage = SingleFindingCleanupStage.Confirmation;
            Raise(nameof(Plan));
            Raise(nameof(Batch));
            Raise(nameof(AllowSensitive));
            Raise(nameof(HasSensitiveItems));
            Raise(nameof(PlanNote));
            Raise(nameof(ResultSummary));
            Raise(nameof(HasResults));
            Raise(nameof(CanConfirmCleanup));

            StartReminderInspection(plan);
        }
        catch (Exception ex)
        {
            StatusText = "预检未完成：" + ex.Message;
        }
        finally
        {
            IsBusy = false;
        }
    }

    public async Task ConfirmAndExecuteAsync()
    {
        if (!CanConfirmCleanup || _plan == null || _finding == null || _folder == null) return;

        var plan = _plan;
        var finding = _finding;
        var folder = _folder;
        IsBusy = true;
        Stage = SingleFindingCleanupStage.Executing;
        ProcessedCount = 0;
        ProgressTotal = plan.Preflight.TotalCount;
        ProgressText = "正在核验并移入回收站……";
        Results.Clear();

        var progress = new Progress<DeletionItemResult>(item =>
        {
            if (!IsExecuting) return;
            ProcessedCount = Math.Min(ProgressTotal, ProcessedCount + 1);
            ProgressText = $"已处理 {ProcessedCount} / {ProgressTotal} 项：{item.Label} · {item.OutcomeText}";
        });

        try
        {
            var batch = await Task.Run(
                () => _deletionCoordinator.Execute(plan, AllowSensitive, progress));
            _batch = batch;
            Results.Clear();
            foreach (var item in batch.Results) Results.Add(item);
            ProcessedCount = batch.Total;
            ProgressTotal = Math.Max(ProgressTotal, batch.Total);
            ProgressText = batch.Canceled ? "清理已停止；已处理项目保留在下方结果中。" : "本项处理完成。";
            Stage = SingleFindingCleanupStage.Complete;
            Raise(nameof(Batch));
            Raise(nameof(HasResults));
            Raise(nameof(ResultSummary));
            Raise(nameof(CanConfirmCleanup));
            CleanupCompleted?.Invoke(this, new SingleFindingCleanupCompletedEventArgs(finding, folder, plan, batch));
        }
        catch (Exception ex)
        {
            StatusText = "执行未完成：" + ex.Message;
            Stage = SingleFindingCleanupStage.Confirmation;
        }
        finally
        {
            IsBusy = false;
        }
    }

    public void ReturnToDetails()
    {
        if (IsBusy) return;
        Stage = SingleFindingCleanupStage.Details;
        _plan = null;
        _allowSensitive = false;
        _reminderPending = false;
        _reminderGeneration++;
        Raise(nameof(Plan));
        Raise(nameof(AllowSensitive));
        Raise(nameof(ReminderPending));
        Raise(nameof(PlanNote));
        Raise(nameof(HasSensitiveItems));
        RaiseActionProperties();
    }

    private void StartReminderInspection(DeletionPlan plan)
    {
        int generation = ++_reminderGeneration;
        ReminderPending = true;
        ReminderText = "正在读取可选提醒；这不会阻止确认清理。";
        _ = CompleteReminderInspectionAsync(plan, generation);
    }

    private async Task CompleteReminderInspectionAsync(DeletionPlan plan, int generation)
    {
        try
        {
            var reminder = await _reminderInspector(new[] { plan.Preflight.Items[0].Path }, CancellationToken.None);
            if (generation != _reminderGeneration || !ReferenceEquals(plan, _plan)) return;
            ReminderText = reminder.HasReminders
                ? reminder.FormatBannerText()
                : reminder.TimedOut ? "提醒检查超时；可以继续，也可以返回复核。" : "未发现额外提醒。";
        }
        catch
        {
            if (generation != _reminderGeneration || !ReferenceEquals(plan, _plan)) return;
            ReminderText = "提醒暂时不可用；这不会阻止确认清理。";
        }
        finally
        {
            if (generation == _reminderGeneration && ReferenceEquals(plan, _plan))
                ReminderPending = false;
        }
    }

    private void BuildEvidence(FileEntry folder)
    {
        EvidenceFiles.Clear();
        Citations.Clear();
        foreach (var evidence in _finding?.Evidence ?? new List<ReportEvidence>())
            Citations.Add(new SingleFindingCitation(evidence.Ref, evidence.Label, evidence.Target));

        var stack = new Stack<FileEntry>();
        stack.Push(folder);
        var rows = new List<SingleFindingFileEvidence>(EvidenceFileLimit);
        int visited = 0;
        int filesSeen = 0;
        bool hasMore = false;
        while (stack.Count > 0 && visited < EvidenceNodeLimit)
        {
            var directory = stack.Pop();
            foreach (var child in directory.ChildList)
            {
                if (++visited > EvidenceNodeLimit)
                {
                    hasMore = true;
                    break;
                }

                if (child.IsDirectory)
                {
                    if (child.IsCachePartial)
                        hasMore = true;
                    if (!child.IsReparsePoint && !child.IsFilesGroup)
                        stack.Push(child);
                    else if (child.IsReparsePoint)
                        hasMore = true;
                    continue;
                }

                if (child.IsFilesGroup || string.IsNullOrWhiteSpace(child.FullPath)) continue;
                var row = new SingleFindingFileEvidence(
                    child.Name,
                    child.FullPath,
                    Math.Max(0, child.Size),
                    FileEntry.FormatSize(child.Size),
                    child.Modified == DateTime.MinValue ? "扫描时未记录" : child.Modified.ToString("yyyy-MM-dd HH:mm"));
                filesSeen++;
                if (rows.Count < EvidenceFileLimit)
                {
                    rows.Add(row);
                    continue;
                }

                hasMore = true;
                int smallest = 0;
                for (int i = 1; i < rows.Count; i++)
                    if (rows[i].SizeBytes < rows[smallest].SizeBytes) smallest = i;
                if (row.SizeBytes > rows[smallest].SizeBytes)
                    rows[smallest] = row;
            }
        }

        _evidenceTruncated = hasMore || stack.Count > 0 || filesSeen > EvidenceFileLimit || folder.IsCachePartial;
        foreach (var row in rows
                     .OrderByDescending(item => item.SizeBytes)
                     .ThenBy(item => item.FullPath, StringComparer.OrdinalIgnoreCase))
            EvidenceFiles.Add(row);

        Raise(nameof(HasEvidenceFiles));
        Raise(nameof(HasNoEvidenceFiles));
        Raise(nameof(HasCitations));
        Raise(nameof(EvidenceTruncated));
        Raise(nameof(EvidenceNote));
        Raise(nameof(ScanMetadataText));
        Raise(nameof(ScanSourceText));
    }

    private void RaiseFindingProperties()
    {
        Raise(nameof(Finding));
        Raise(nameof(Folder));
        Raise(nameof(FolderName));
        Raise(nameof(FolderPath));
        Raise(nameof(FindingWhy));
        Raise(nameof(FindingRisk));
        Raise(nameof(FindingTitle));
        Raise(nameof(VerdictText));
        Raise(nameof(ConfidenceText));
        Raise(nameof(IsKeepFinding));
        Raise(nameof(FolderSizeText));
        Raise(nameof(EstimatedReclaimableText));
        Raise(nameof(ScanMetadataText));
        Raise(nameof(ScanSourceText));
        Raise(nameof(ConfirmationEstimateText));
    }

    private void RaiseStageProperties()
    {
        Raise(nameof(IsDetails));
        Raise(nameof(IsConfirmation));
        Raise(nameof(IsExecuting));
        Raise(nameof(IsComplete));
    }

    private void RaiseActionProperties()
    {
        Raise(nameof(CanPrepareCleanup));
        Raise(nameof(CanConfirmCleanup));
    }

    private void Raise([CallerMemberName] string? name = null)
        => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}
