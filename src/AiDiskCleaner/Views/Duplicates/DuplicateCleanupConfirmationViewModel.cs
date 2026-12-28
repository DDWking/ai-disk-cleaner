using System.Collections.ObjectModel;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using AiDiskCleaner.Services.CleanRules;

namespace AiDiskCleaner.Views.Duplicates;

public sealed record DuplicateConfirmationFile(
    CleanItem Item,
    string Name,
    string FullPath,
    long Size,
    string SizeText,
    string EvidenceText,
    string Reason);

public sealed class DuplicateConfirmationGroup
{
    internal DuplicateConfirmationGroup(IEnumerable<CleanItem> items)
    {
        var ordered = items.OrderBy(x => x.FullPath, StringComparer.OrdinalIgnoreCase).ToList();
        Files = new ObservableCollection<DuplicateConfirmationFile>(ordered.Select(item =>
            new DuplicateConfirmationFile(
                item,
                item.Name,
                item.FullPath,
                item.Size,
                FileEntry.FormatSize(item.Size),
                Loc.IsEn
                    ? $"Same size ({item.Size:N0} bytes) and full-file SHA-256 match verified during scan. {item.Tech}"
                    : $"大小一致（{item.Size:N0} 字节），重复扫描已验证完整文件 SHA-256 一致。{item.Tech}",
                item.Reason)));

        var first = ordered[0];
        GroupName = Loc.IsEn
            ? $"{ordered.Count:N0} selected copy/copies · {FileEntry.FormatSize(first.Size)} each"
            : $"{ordered.Count:N0} 个已选副本 · 每个 {FileEntry.FormatSize(first.Size)}";
    }

    public string GroupName { get; }
    public ObservableCollection<DuplicateConfirmationFile> Files { get; }
}

/// <summary>
/// Final duplicate-only confirmation summary. It contains only items explicitly
/// marked as cleanup candidates during review; it never changes the user choice.
/// </summary>
public sealed class DuplicateCleanupConfirmationViewModel
{
    public DuplicateCleanupConfirmationViewModel(
        IEnumerable<CleanItem> explicitCandidates,
        bool duplicateScanComplete = true)
    {
        ArgumentNullException.ThrowIfNull(explicitCandidates);

        var candidates = explicitCandidates
            .Where(x => x.Selected && x.CanDelete
                && x.Purpose == CleanPurpose.Duplicate
                && !string.IsNullOrWhiteSpace(x.FullPath))
            .Distinct()
            .ToList();

        SelectedItems = new ReadOnlyCollection<CleanItem>(candidates);

        var groups = candidates
            .GroupBy(GetGroupKey, StringComparer.Ordinal)
            .Select(x => new DuplicateConfirmationGroup(x))
            .ToList();
        Groups = new ReadOnlyCollection<DuplicateConfirmationGroup>(groups);

        SelectedBytes = candidates.Sum(x => Math.Max(0, x.Size));
        ScanComplete = duplicateScanComplete;
    }

    public IReadOnlyList<CleanItem> SelectedItems { get; }
    public IReadOnlyList<DuplicateConfirmationGroup> Groups { get; }
    public int SelectedCount => SelectedItems.Count;
    public long SelectedBytes { get; }
    public string SelectedBytesText => FileEntry.FormatSize(SelectedBytes);
    public bool HasCandidates => SelectedCount > 0;
    public bool ScanComplete { get; }
    public string SummaryText => Loc.IsEn
        ? $"{SelectedCount:N0} explicitly chosen duplicate cleanup candidate(s) · about {SelectedBytesText}"
        : $"仅包含明确选择的 {SelectedCount:N0} 个重复文件清理候选 · 预计 {SelectedBytesText}";
    public string ConfirmationNote => Loc.IsEn
        ? "No files have been changed. Continuing sends only the listed candidates through the existing delete preflight and Recycle Bin flow."
          + (ScanComplete ? "" : " The duplicate check ended early; additional groups may exist.")
        : "尚未改动文件。继续后仅会把以下候选交给现有删除预检与回收站流程。"
          + (ScanComplete ? "" : " 重复检测未完整结束，可能还有未发现的重复组。");
    public string TitleText => Loc.IsEn ? "Confirm duplicate cleanup" : "确认清理重复文件";
    public string BackText => Loc.IsEn ? "Back to review" : "返回审阅";
    public string ConfirmText => Loc.IsEn ? "Confirm these candidates" : "确认清理这些候选";
    public string EmptyText => Loc.IsEn ? "No cleanup candidates were explicitly selected."
        : "没有明确选择的清理候选。";

    private static string GetGroupKey(CleanItem item)
    {
        const string prefix = "dup-extra|";
        return item.Handling.StartsWith(prefix, StringComparison.Ordinal)
            ? item.Handling[prefix.Length..]
            : item.Handling;
    }
}
