using System.IO;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using AiDiskCleaner.Services.Agent;
using Path = System.IO.Path;

namespace AiDiskCleaner;

public partial class MainWindow
{
    public sealed record UnifiedClassifyOutcome(
        bool Ok,
        bool HasViewableContent,
        int ClassifiedCount,
        string Error,
        List<ClassifyItem> Items,
        List<ClassifyCategoryRule> Categories)
    {
        public int Calls { get; init; }
        public ChatUsage Usage { get; init; }
    }

    // Only data belongs to a drive. The table always uses the original directory nodes.
    private sealed class ClassifyView
    {
        public Dictionary<string, ClassifyItem> ByPath { get; } = new(StringComparer.OrdinalIgnoreCase);
        public Dictionary<OrganizeNode, string> LocalCategories { get; } = new();
        public List<ClassifyCategoryRule> Categories { get; set; } = new();
        public string? Category { get; set; }
        public string Search { get; set; } = "";
        public bool SortByName { get; set; }
        public bool Ascending { get; set; }
        public DateTime? ScannedAt { get; set; }
    }

    private ClassifyView _classifyView = new();
    private List<ClassifyCategoryRule> _classifyCachedCats => _classifyView.Categories;
    private readonly FolderClassificationService _classifyService = new();
    private CancellationTokenSource? _classifyCts;
    private bool _classifyHasAiPlan;
    private int _classifyBuiltForScan = -1;
    private Dictionary<string, string>? _classifyFastInstalled;

    private void RefreshClassifyCategoryMemo() =>
        _classifyView.Categories = App.Settings.EffectiveClassifyCategories();

    private void ResetClassifyStageOnScanChange()
    {
        CancelQuietly(_classifyCts);
        _classifyHasAiPlan = false;
        _classifyBuiltForScan = -1;
        _classifyView = new ClassifyView();
        RestoreTreeControls();
    }

    private void ApplyCategories(IReadOnlyList<ClassifyItem> items, List<ClassifyCategoryRule> categories, bool fromAi)
    {
        _classifyView.Categories = categories;
        _classifyView.LocalCategories.Clear();
        _classifyView.ByPath.Clear();
        foreach (var item in items)
            _classifyView.ByPath[CleanListSnapshot.NormPath(item.SourcePath)] = item;
        foreach (var node in _organizeAll)
        {
            _classifyView.ByPath.TryGetValue(CleanListSnapshot.NormPath(node.FullPath), out var item);
            node.SetCategoryReason(item?.FromAi == true ? item.AiReason : null);
        }
        _classifyHasAiPlan = fromAi;
        _classifyBuiltForScan = _scanGeneration;
        RefreshOrganizeRows();
        RefreshOrganizeItemDetail();
    }

    private void OnScanCompletedRefreshClassify()
    {
        if (_root != null) _ = TryRestorePersistedVirtualClassifyAsync(_root, _scanGeneration, CurrentClassifyDriveRoot());
    }
    private string CurrentClassifyDriveRoot()
    {
        if (_root != null && !string.IsNullOrWhiteSpace(_root.FullPath))
            return Path.GetPathRoot(_root.FullPath) ?? _root.FullPath;
        return DriveBox?.SelectedItem?.ToString() ?? "";
    }

    // ==================== 本地持久化虚拟分类自动恢复（重启/切盘零 AI 消耗） ====================

    private async Task<bool> TryRestorePersistedVirtualClassifyAsync(FileEntry root, int expectedScanGen, string driveKey)
    {
        if (root == null || string.IsNullOrWhiteSpace(driveKey)) return false;
        if (_agentBusy || _classifyHasAiPlan) return false;
        bool Current() => expectedScanGen == _scanGeneration && ReferenceEquals(root, _root)
            && !_agentBusy && !_classifyHasAiPlan;
        var snap = await Task.Run(() => VirtualClassifyCache.TryLoad(driveKey));
        if (!Current()) return false;
        var cats = App.Settings.EffectiveClassifyCategories();
        bool includeDl = App.Settings.ClassifyIncludeDownloadsChildren;

        var baseIgnored = App.Settings.ClassifyIgnoredPaths.ToList();
        var built = await Task.Run(() =>
        {
            _classifyFastInstalled ??= FolderClassificationService.ReadInstalledLocationsFast();
            var ignored = new HashSet<string>(baseIgnored, StringComparer.OrdinalIgnoreCase);
            foreach (var k in _keepStore.ListAll())
                ignored.Add(k.Path);
            var context = FolderClassificationService.BuildContext(
                _folderPurpose.Evidence, _classifyFastInstalled, ignored);
            return FolderClassificationService.BuildCandidates(root, cats, context, includeDl);
        });

        if (!Current()) return false;

        var resolvedTargets = FolderClassificationService.ResolveCategoryTargetNames(root, cats);
        var choices = FolderClassificationService.BuildChoices(cats, resolvedTargets);

        int matched = 0;
        foreach (var item in built)
        {
            string norm = CleanListSnapshot.NormPath(item.SourcePath);
            if (snap == null || !snap.Entries.TryGetValue(norm, out var saved)) continue;
            matched++;
            if (!item.IsBlocked)
                FolderClassificationService.ApplyChoice(item, saved.CategoryId, choices);
            if (!string.IsNullOrWhiteSpace(saved.AiReason))
                item.AiReason = saved.AiReason;
            item.FromAi = saved.FromAi;
        }
        ApplyCategories(built, cats, matched > 0 && snap?.HasAiResults == true);
        SaveActiveDriveToCache();
        return matched > 0;
    }


    private async Task<UnifiedClassifyOutcome> RunUnifiedClassifyStreamingAsync(
        IChatModel model, List<ClassifyItem> built, List<ClassifyCategoryRule> cats, bool fullPaths,
        Task<AgentReportResult> reportTask, CancellationToken ct)
    {
        CancelQuietly(_classifyCts);
        using var linked = CancellationTokenSource.CreateLinkedTokenSource(ct);
        _classifyCts = linked;
        try
        {
            var token = linked.Token;
            var report = await reportTask;
            token.ThrowIfCancellationRequested();
            foreach (var item in built)
                if (report.Identities.TryGetValue(item.SourceEntry, out var identity))
                    FolderClassificationService.ApplyIdentity(item, identity);

            var aiRes = !report.Ok
                ? new ClassifyAiResult(false, 0, 0, report.Error ?? "AI 分析失败", report.ErrorKind)
                : await _classifyService.ClassifyWithAiAsync(model, built, cats, fullPaths,
                    progress: new Progress<ClassifyProgress>(p =>
                    {
                        if (ReferenceEquals(_classifyCts, linked) && !linked.IsCancellationRequested && p.Phase == "calling")
                            ShowAnalysisProgress(Loc.IsEn ? "Identifying folders" : "正在识别目录用途", p.Completed, p.Total);
                    }), ct: token);
            token.ThrowIfCancellationRequested();
            ApplyCategories(built, cats, aiRes.Ok);
            string driveRoot = CurrentClassifyDriveRoot();
            var itemsSnap = new List<ClassifyItem>(built);
            var catsSnap = new List<ClassifyCategoryRule>(cats);
            bool aiOk = aiRes.Ok;
            _ = Task.Run(() =>
            {
                if (aiOk || VirtualClassifyCache.TryLoad(driveRoot)?.HasAiResults != true)
                    VirtualClassifyCache.Save(driveRoot, itemsSnap, catsSnap, Array.Empty<string>(), hasAiResults: aiOk);
            });
            return new UnifiedClassifyOutcome(aiOk, built.Any(x => !x.IsBlocked), built.Count(x => x.FromAi), aiRes.Error, built, cats)
            {
                Calls = aiRes.Calls,
                Usage = aiRes.Usage,
            };
        }
        catch (OperationCanceledException) { throw; }
        catch (Exception ex)
        {
            AppLog.Record("Classify", ex, "classify folders");
            return new UnifiedClassifyOutcome(false, false, 0, ex.Message, new(), new());
        }
        finally
        {
            if (ReferenceEquals(_classifyCts, linked)) _classifyCts = null;
        }
    }
}
