using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Runtime.CompilerServices;
using System.Windows.Input;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using AiDiskCleaner.Services.CleanRules;

namespace AiDiskCleaner.Views.Duplicates;

public enum DuplicateReviewDecision
{
    Undecided,
    Keep,
    CleanupCandidate,
}

public sealed class DuplicateReviewFileViewModel : INotifyPropertyChanged
{
    private DuplicateReviewDecision _decision;

    internal DuplicateReviewFileViewModel(CleanItem item)
    {
        Item = item;
        Item.Selected = false;
    }

    public CleanItem Item { get; }
    public string Name => Item.Name;
    public string FullPath => Item.FullPath;
    public long Size => Item.Size;
    public string SizeText => FileEntry.FormatSize(Size);
    public bool CanDelete => Item.CanDelete;
    public string Evidence => Item.Tech;
    public string Reason => Item.Reason;
    public DuplicateReviewDecision Decision => _decision;
    public bool IsKeep => _decision == DuplicateReviewDecision.Keep;
    public bool IsCleanupCandidate => _decision == DuplicateReviewDecision.CleanupCandidate;
    public string DecisionText => _decision switch
    {
        DuplicateReviewDecision.Keep => Loc.IsEn ? "Keep" : "保留",
        DuplicateReviewDecision.CleanupCandidate => Loc.IsEn ? "Cleanup candidate" : "清理候选",
        _ => Loc.IsEn ? "Undecided" : "未决定",
    };
    public string CanDeleteText => CanDelete
        ? ""
        : (Loc.IsEn ? "Protected from cleanup" : "受保护，不能作为清理候选");

    internal void SetDecision(DuplicateReviewDecision decision)
    {
        if (_decision == decision) return;
        _decision = decision;
        Item.Selected = decision == DuplicateReviewDecision.CleanupCandidate;
        OnPropertyChanged(nameof(Decision));
        OnPropertyChanged(nameof(IsKeep));
        OnPropertyChanged(nameof(IsCleanupCandidate));
        OnPropertyChanged(nameof(DecisionText));
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    private void OnPropertyChanged([CallerMemberName] string? name = null)
        => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}

public sealed class DuplicateReviewGroupViewModel : INotifyPropertyChanged
{
    private readonly RelayCommand _keepCommand;
    private readonly RelayCommand _candidateCommand;
    private readonly RelayCommand _resetCommand;

    internal DuplicateReviewGroupViewModel(DuplicateGroup group, IEnumerable<CleanItem> items)
    {
        ScanGroup = group;
        Files = new ObservableCollection<DuplicateReviewFileViewModel>(
            items.OrderBy(x => x.FullPath, StringComparer.OrdinalIgnoreCase)
                .Select(x => new DuplicateReviewFileViewModel(x)));

        foreach (var file in Files)
            file.PropertyChanged += File_PropertyChanged;

        _keepCommand = new RelayCommand(parameter =>
            SetDecision(parameter, DuplicateReviewDecision.Keep));
        _candidateCommand = new RelayCommand(parameter =>
            SetDecision(parameter, DuplicateReviewDecision.CleanupCandidate),
            parameter => parameter is DuplicateReviewFileViewModel file
                && file.CanDelete
                && Files.Any(x => !ReferenceEquals(x, file) && x.IsKeep));
        _resetCommand = new RelayCommand(
            parameter => SetDecision(parameter, DuplicateReviewDecision.Undecided),
            CanReset);
    }

    public DuplicateGroup ScanGroup { get; }
    public ObservableCollection<DuplicateReviewFileViewModel> Files { get; }
    public long Size => ScanGroup.Size;
    public string SizeText => FileEntry.FormatSize(Size);
    public int CopyCount => Files.Count;
    public int KeepCount => Files.Count(x => x.IsKeep);
    public int CandidateCount => Files.Count(x => x.IsCleanupCandidate);
    public int UndecidedCount => Files.Count(x => x.Decision == DuplicateReviewDecision.Undecided);
    public long CandidateBytes => Files.Where(x => x.IsCleanupCandidate).Sum(x => x.Size);
    public string ContentEvidenceText => Loc.IsEn
        ? $"Same size ({Size:N0} bytes) and matching full-file SHA-256 verified by the duplicate scan."
        : $"大小一致（{Size:N0} 字节），且重复扫描已验证完整文件 SHA-256 一致。";
    public string ChoiceHint => KeepCount > 0
        ? (Loc.IsEn
            ? "Choose cleanup candidates explicitly; undecided copies will remain untouched."
            : "请明确标记清理候选；仍未决定的副本会保留不动。")
        : (Loc.IsEn
            ? "Mark at least one copy to keep before choosing cleanup candidates."
            : "请先明确标记至少一个保留项，再选择清理候选。");
    public ICommand KeepCommand => _keepCommand;
    public ICommand CandidateCommand => _candidateCommand;
    public ICommand ResetCommand => _resetCommand;

    public event PropertyChangedEventHandler? PropertyChanged;
    public event EventHandler? SelectionChanged;

    private void SetDecision(object? parameter, DuplicateReviewDecision decision)
    {
        if (parameter is not DuplicateReviewFileViewModel file) return;

        int otherKeepCount = Files.Count(x => !ReferenceEquals(x, file) && x.IsKeep);
        if (decision == DuplicateReviewDecision.CleanupCandidate
            && (!file.CanDelete || otherKeepCount == 0))
        {
            return;
        }

        if (file.IsKeep && decision != DuplicateReviewDecision.Keep
            && otherKeepCount == 0 && CandidateCount > 0)
        {
            return;
        }

        file.SetDecision(decision);
        _candidateCommand.NotifyCanExecuteChanged();
        _resetCommand.NotifyCanExecuteChanged();
        OnPropertyChanged(nameof(KeepCount));
        OnPropertyChanged(nameof(CandidateCount));
        OnPropertyChanged(nameof(UndecidedCount));
        OnPropertyChanged(nameof(CandidateBytes));
        OnPropertyChanged(nameof(ChoiceHint));
        SelectionChanged?.Invoke(this, EventArgs.Empty);
    }

    private bool CanReset(object? parameter)
    {
        if (parameter is not DuplicateReviewFileViewModel file) return false;
        if (!file.IsKeep || CandidateCount == 0) return true;
        return Files.Any(x => !ReferenceEquals(x, file) && x.IsKeep);
    }

    private void File_PropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName is nameof(DuplicateReviewFileViewModel.IsKeep)
            or nameof(DuplicateReviewFileViewModel.IsCleanupCandidate)
            or nameof(DuplicateReviewFileViewModel.Decision))
        {
            OnPropertyChanged(nameof(KeepCount));
            OnPropertyChanged(nameof(CandidateCount));
            OnPropertyChanged(nameof(UndecidedCount));
            OnPropertyChanged(nameof(CandidateBytes));
        }
    }

    private void OnPropertyChanged([CallerMemberName] string? name = null)
        => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}

public sealed class DuplicateReviewViewModel : INotifyPropertyChanged
{
    private int _currentGroupIndex;

    public DuplicateReviewViewModel(DuplicateScanService.Outcome outcome)
    {
        ArgumentNullException.ThrowIfNull(outcome);
        ScanResult = outcome.Result;

        var itemsByHandling = outcome.Items
            .Where(x => x.Purpose == CleanPurpose.Duplicate && x.Entry != null)
            .GroupBy(x => x.Handling, StringComparer.Ordinal)
            .ToDictionary(x => x.Key, x => x.ToList(), StringComparer.Ordinal);

        Groups = new ObservableCollection<DuplicateReviewGroupViewModel>(
            outcome.Result.Groups.Select(group =>
            {
                string key = DuplicateScanService.DuplicateGroupKey(group);
                string handling = "dup-keep|" + key;
                if (!itemsByHandling.TryGetValue(handling, out var members))
                    throw new InvalidOperationException("A verified duplicate group is missing its review items.");

                var expectedPaths = group.Members
                    .Select(x => x.FullPath)
                    .ToHashSet(StringComparer.OrdinalIgnoreCase);
                var matched = members
                    .Where(x => expectedPaths.Contains(x.FullPath))
                    .Concat(itemsByHandling.TryGetValue("dup-extra|" + key, out var extras)
                        ? extras.Where(x => expectedPaths.Contains(x.FullPath))
                        : Enumerable.Empty<CleanItem>())
                    .Distinct()
                    .ToList();

                if (matched.Count != group.Members.Count)
                    throw new InvalidOperationException("A verified duplicate group has incomplete review evidence.");

                var viewGroup = new DuplicateReviewGroupViewModel(group, matched);
                viewGroup.SelectionChanged += Group_SelectionChanged;
                return viewGroup;
            }));
    }

    public DuplicateScanResult ScanResult { get; }
    public ObservableCollection<DuplicateReviewGroupViewModel> Groups { get; }
    public int GroupCount => Groups.Count;
    public int CurrentGroupIndex
    {
        get => _currentGroupIndex;
        private set
        {
            if (_currentGroupIndex == value) return;
            _currentGroupIndex = value;
            OnPropertyChanged();
            OnPropertyChanged(nameof(CurrentGroup));
            OnPropertyChanged(nameof(GroupNumberText));
            OnPropertyChanged(nameof(CanGoPrevious));
            OnPropertyChanged(nameof(CanGoNext));
            OnPropertyChanged(nameof(CurrentGroupSelectionText));
        }
    }

    public DuplicateReviewGroupViewModel? CurrentGroup =>
        CurrentGroupIndex >= 0 && CurrentGroupIndex < Groups.Count ? Groups[CurrentGroupIndex] : null;
    public string GroupNumberText => GroupCount == 0
        ? (Loc.IsEn ? "No duplicate groups" : "没有重复组")
        : (Loc.IsEn
            ? $"Group {CurrentGroupIndex + 1:N0} of {GroupCount:N0}"
            : $"第 {CurrentGroupIndex + 1:N0} / {GroupCount:N0} 组");
    public bool CanGoPrevious => CurrentGroupIndex > 0;
    public bool CanGoNext => CurrentGroupIndex + 1 < GroupCount;
    public bool ScanComplete => ScanResult.Complete;
    public string ScanStatusText => ScanResult.Complete
        ? (Loc.IsEn ? "Duplicate check completed." : "重复检测已完成。")
        : (Loc.IsEn
            ? "The duplicate check ended early. Only verified groups are shown; more may exist."
            : "重复检测未完整结束。这里只展示已验证的组，可能还有未发现的重复项。");
    public int SelectedCandidateCount => Groups.Sum(x => x.CandidateCount);
    public long SelectedCandidateBytes => Groups.Sum(x => x.CandidateBytes);
    public string SelectionSummary => Loc.IsEn
        ? $"{SelectedCandidateCount:N0} explicit cleanup candidate(s) · {FileEntry.FormatSize(SelectedCandidateBytes)}"
        : $"已明确选择 {SelectedCandidateCount:N0} 个清理候选 · {FileEntry.FormatSize(SelectedCandidateBytes)}";
    public bool CanCreateConfirmation => SelectedCandidateCount > 0;
    public bool HasGroups => GroupCount > 0;
    public string NoGroupsText => Loc.IsEn ? "No verified duplicate groups were found."
        : "没有找到已验证的重复组。";
    public string ReviewSelectedText => Loc.IsEn ? "Review selected candidates" : "核对已选候选";
    public string KeepText => Loc.IsEn ? "Keep" : "保留";
    public string CleanupText => Loc.IsEn ? "Cleanup" : "清理";
    public string UndoText => Loc.IsEn ? "Undo" : "撤销";
    public string PreviousGroupText => Loc.IsEn ? "Previous group" : "上一组";
    public string NextGroupText => Loc.IsEn ? "Next group" : "下一组";
    public string CurrentGroupSelectionText
    {
        get
        {
            int count = CurrentGroup?.CandidateCount ?? 0;
            return Loc.IsEn
                ? $"{count:N0} selected in this group"
                : $"本组已选 {count:N0} 项";
        }
    }

    public void PreviousGroup()
    {
        if (CanGoPrevious) CurrentGroupIndex--;
    }

    public void NextGroup()
    {
        if (CanGoNext) CurrentGroupIndex++;
    }

    public DuplicateCleanupConfirmationViewModel CreateConfirmation()
        => new(Groups.SelectMany(x => x.Files)
            .Where(x => x.IsCleanupCandidate)
            .Select(x => x.Item), ScanResult.Complete);

    public event PropertyChangedEventHandler? PropertyChanged;

    private void Group_SelectionChanged(object? sender, EventArgs e)
    {
        OnPropertyChanged(nameof(SelectedCandidateCount));
        OnPropertyChanged(nameof(SelectedCandidateBytes));
        OnPropertyChanged(nameof(SelectionSummary));
        OnPropertyChanged(nameof(CanCreateConfirmation));
        OnPropertyChanged(nameof(CurrentGroupSelectionText));
    }

    private void OnPropertyChanged([CallerMemberName] string? name = null)
        => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}

internal sealed class RelayCommand : ICommand
{
    private readonly Action<object?> _execute;
    private readonly Predicate<object?>? _canExecute;

    public RelayCommand(Action<object?> execute, Predicate<object?>? canExecute = null)
    {
        _execute = execute;
        _canExecute = canExecute;
    }

    public bool CanExecute(object? parameter) => _canExecute?.Invoke(parameter) ?? true;
    public void Execute(object? parameter) => _execute(parameter);
    public event EventHandler? CanExecuteChanged;
    public void NotifyCanExecuteChanged() => CanExecuteChanged?.Invoke(this, EventArgs.Empty);
}
