using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.ViewModels;

public sealed class WorkbenchItemViewModel : ObservableObject
{
    private readonly Action<WorkbenchItemViewModel>? _onSelectionChanged;
    private bool _isSelected = false;

    public WorkbenchItemViewModel(DecisionCardV2 card, Action<WorkbenchItemViewModel>? onSelectionChanged = null)
    {
        Card = card ?? throw new ArgumentNullException(nameof(card));
        _onSelectionChanged = onSelectionChanged;
    }

    public DecisionCardV2 Card { get; }
    public string CardId => Card.CardId;
    public string Title => Card.Title;
    public string Subtitle => Card.EntitySubtitle;
    public string Summary => Card.DeleteConsequenceSummary;
    public string RecreationCost => Card.RecreationCostSummary;
    public string? UncertaintyNote => Card.UncertaintyDisclosure;
    public bool HasUncertaintyNote => !string.IsNullOrWhiteSpace(UncertaintyNote);
    public string? ReviewerNote => Card.RedTeamVerdictNote;
    public bool HasReviewerNote => !string.IsNullOrWhiteSpace(ReviewerNote);
    public bool IsSafeClean => Card.Tier == RiskTier.T1SafeRegenerable;
    public bool IsReviewConfirm => !IsSafeClean;
    public bool IsOfflineRule => Card.IsDeterministicOfflineRule;
    public string ActionBadgeText => IsSafeClean ? "安全清理" : "待确认";
    public string SourceBadgeText => IsOfflineRule ? "本地规则" : "AI 复核";
    public string ShortPathPreview => Card.TargetPaths.Count switch
    {
        <= 0 => string.Empty,
        1 => Card.TargetPaths[0],
        _ => $"{Card.TargetPaths[0]} 等 {Card.TargetPaths.Count} 处",
    };
    public bool HasDistinctReviewerNote => !string.IsNullOrWhiteSpace(ReviewerNote)
        && !IsRedundantCopy(ReviewerNote, Summary, RecreationCost)
        && !string.Equals(ReviewerNote.Trim(), "已通过复核。", StringComparison.Ordinal)
        && !string.Equals(ReviewerNote.Trim(), "已核对路径与依赖关系。", StringComparison.Ordinal)
        && !string.Equals(ReviewerNote.Trim(), "建议谨慎核对。", StringComparison.Ordinal)
        && !string.Equals(ReviewerNote.Trim(), "符合复核标准。", StringComparison.Ordinal);
    public bool HasDistinctUncertaintyNote => !string.IsNullOrWhiteSpace(UncertaintyNote)
        && !IsRedundantCopy(UncertaintyNote, Summary, RecreationCost, ReviewerNote);
    public IReadOnlyList<string> DistinctEvidenceBullets => Card.EvidenceBullets
        .Where(b => !string.IsNullOrWhiteSpace(b) && !IsRedundantCopy(b, Summary, RecreationCost))
        .Distinct(StringComparer.OrdinalIgnoreCase)
        .ToArray();
    public long DisplayBytes => Card.ExclusiveFreeableBytes ?? Card.TotalAllocatedBytes;
    public string DisplaySizeText => FormatSizeHelper.FormatBytes(DisplayBytes);
    public string TotalSizeText => FormatSizeHelper.FormatBytes(Card.TotalAllocatedBytes);
    public string ExclusiveSizeText => Card.ExclusiveFreeableBytes is { } ex ? FormatSizeHelper.FormatBytes(ex)
        : $"约 {FormatSizeHelper.FormatBytes(Math.Max(0, Card.TotalAllocatedBytes - Card.HardlinkSharedBytes))}{(Card.HardlinkSharedBytes > 0 ? "（含硬链接共享）" : string.Empty)}";
    public string? HardlinkNoteText => Card.HardlinkSharedBytes > 0 ? $"硬链接共享 {FormatSizeHelper.FormatBytes(Card.HardlinkSharedBytes)}" : null;
    public bool HasHardlinkNote => !string.IsNullOrEmpty(HardlinkNoteText);
    public string? CloudNoteText => Card.CloudPlaceholderBytes > 0 ? $"云端占位 {FormatSizeHelper.FormatBytes(Card.CloudPlaceholderBytes)}" : null;
    public bool HasCloudNote => !string.IsNullOrEmpty(CloudNoteText);
    public IReadOnlyList<string> EvidenceBullets => Card.EvidenceBullets;
    public IReadOnlyList<string> TargetPaths => Card.TargetPaths;
    public string PrimaryPath => Card.TargetPaths.Count > 0 ? Card.TargetPaths[0] : string.Empty;

    public bool IsSelected
    {
        get => _isSelected;
        set
        {
            if (SetProperty(ref _isSelected, value)) _onSelectionChanged?.Invoke(this);
        }
    }

    internal void SetSelectedSilent(bool value) => SetProperty(ref _isSelected, value, nameof(IsSelected));

    public override string ToString() => $"{Title} {ActionBadgeText} {DisplaySizeText}";

    private static bool IsRedundantCopy(string candidate, params string?[] baselines)
    {
        string normalized = candidate.Trim().TrimEnd('。', '，', '.');
        foreach (string? b in baselines)
        {
            if (string.IsNullOrWhiteSpace(b)) continue;
            string nb = b.Trim().TrimEnd('。', '，', '.');
            if (string.Equals(normalized, nb, StringComparison.OrdinalIgnoreCase)) return true;
        }
        return false;
    }
}

public sealed record KeptItemViewModel(
    string CanonicalPath,
    string DisplayName,
    string SizeText,
    string ReasonText,
    string SourceText,
    bool IsUserPersistedKeep,
    long ByteSize = 0,
    KeepPathScope Scope = KeepPathScope.Subtree)
{
    public string ActionHintText => IsUserPersistedKeep ? "手动保留" : "系统保护";
    public override string ToString() => $"{DisplayName} {SourceText} {SizeText}";
}
