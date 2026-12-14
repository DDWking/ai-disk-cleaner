using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using AiDiskCleaner.Services.Agent;

namespace AiDiskCleaner;

internal readonly record struct ExplorerProgress(string Message, double Percent = -1, int Step = 1, long Count = 0);

internal sealed class ExplorerSession(AppSettings settings)
{
    public PersistentKeepStore KeepStore { get; } = new();
    public PurposeHistory History { get; } = new();

    public Task<ExplorerDisk> ScanAsync(string root, IProgress<ExplorerProgress> progress, CancellationToken token)
        => Task.Run(async () =>
        {
            string path = Path.TrimEndingDirectorySeparator(Path.GetFullPath(root));
            if (!Directory.Exists(path)) throw new DirectoryNotFoundException("无法访问此目录。");
            var timer = Stopwatch.StartNew();
            var updates = new ActionProgress<ScanProgress>(p =>
            {
                if (timer.ElapsedMilliseconds < 90 || token.IsCancellationRequested) return;
                timer.Restart();
                string message = p.Percent >= 0 ? $"{p.CurrentDirectory} · {p.Percent}%" : $"已扫描 {p.FileCount:N0} 个文件";
                progress.Report(new(message, Math.Min(94d, p.Percent), 1, p.FileCount));
            });
            ScanOutcome outcome;
            if (ProtectedPaths.IsDriveRoot(path))
                outcome = await ScanServices.CreateDefault().RunAsync(path, updates, token,
                    _ => progress.Report(new("正在使用兼容扫描…"))).ConfigureAwait(false);
            else
            {
                // Scanning a directory must never silently widen the scope to its volume.
                for (var dir = new DirectoryInfo(path); dir != null; dir = dir.Parent)
                    if (dir.Attributes.HasFlag(FileAttributes.ReparsePoint))
                        throw new IOException("无法扫描链接目录。");
                var scanner = new RecursiveScanService();
                var tree = scanner.Scan(path, updates, token);
                outcome = new ScanOutcome(tree, scanner.LastQuality, false, "", null);
            }
            token.ThrowIfCancellationRequested();
            progress.Report(new("正在整理目录与清理建议…", 95, 2, outcome.Root.FileCount));
            var disk = new ExplorerDisk(outcome, settings, KeepStore, History);
            disk.List(disk.Root, token);
            token.ThrowIfCancellationRequested();
            return disk;
        }, token);
}

internal sealed class ExplorerDisk
{
    private readonly Dictionary<FileEntry, IReadOnlyList<ExplorerRow>> _directories = new();
    private readonly Dictionary<FileEntry, (string Purpose, string Reason, string? Category, ReportVerdict? Verdict)> _annotations = new();
    private readonly HashSet<ExplorerRow> _selected = new();
    private readonly IReadOnlyList<ClassifyCategoryRule> _categories;
    private readonly IReadOnlyList<string> _entryPoints = FolderPurposeRules.EntryPoints();
    private readonly LocalEvidenceService _evidence = LocalEvidenceService.CreateSystemOnly();
    private readonly HashSet<string> _protectedParents = new(StringComparer.OrdinalIgnoreCase);

    public FileEntry Tree { get; }
    public ScanQuality? Quality { get; }
    public PersistentKeepStore KeepStore { get; }
    public string Root => Tree.FullPath;
    public IReadOnlyList<FileEntry> Entries => Tree.ChildList;
    public IReadOnlyCollection<ExplorerRow> SelectedRows => _selected;
    public string Summary { get; }
    public string LastAnalysisUsage { get; set; } = "0 Token";

    private readonly PurposeHistory _history;
    private readonly string _signature;
    private readonly VirtualClassifyCache.VirtualClassifySnapshot? _savedCategories;

    internal ExplorerDisk(ScanOutcome scan, AppSettings settings, PersistentKeepStore keepStore, PurposeHistory history)
    {
        _history = history;
        _signature = PurposeHistory.Signature(settings);
        Tree = scan.Root;
        Quality = scan.Quality;
        KeepStore = keepStore;
        _savedCategories = VirtualClassifyCache.TryLoad(Root);
        _categories = settings.EffectiveClassifyCategories().Where(c => c.Enabled).ToArray();
        // MFT groups loose root files before assigning paths. Remove that presentation-only
        // segment before the model is shared with classification, preview and reveal.
        foreach (var group in Tree.ChildList.Where(x => x.IsFilesGroup).ToArray())
        {
            Tree.Children.Remove(group);
            foreach (var file in group.ChildList.Where(f => !f.IsDirectory && f.Name.Length != 0 &&
                         f.Name is not "." and not ".." && Path.GetFileName(f.Name) == f.Name))
            {
                file.Parent = Tree;
                file.FullPath = Path.Combine(Root, file.Name);
                Tree.Children.Add(file);
            }
        }
        RefreshProtection();
        Summary = $"{Tree.FileCount:N0} 个文件 · {Tree.FolderCount:N0} 个目录 · {Tree.SizeText}";
        if (Quality is { } q)
            Summary += $"\n{(q.Source == ScanSource.Mft ? "MFT 高速扫描" : "兼容扫描")} · {q.DurationSeconds:N1} 秒" +
                       $"\n跳过 {q.SkippedDirs:N0} 个目录 · 权限不足 {q.PermissionErrors:N0} 次 · 链接 {q.ReparsePoints:N0} 项" +
                       $"\n路径错误 {q.PathErrors:N0} 次 · 读取错误 {q.ReadErrors:N0} 次";
        if (scan.UsedFallback) Summary += $"\n兼容扫描原因：{scan.FallbackReason}";
    }

    public IReadOnlyList<ExplorerRow> List(string path, CancellationToken token = default)
    {
        token.ThrowIfCancellationRequested();
        var dir = FolderOrganize.Find(Tree, path);
        if (dir == null || dir.IsReparsePoint || dir.IsFilesGroup) return Array.Empty<ExplorerRow>();
        lock (_directories)
        {
            if (_directories.TryGetValue(dir, out var cached)) return cached;
        }
        var rows = new List<ExplorerRow>(dir.ChildCount);
        foreach (var entry in dir.ChildList)
        {
            token.ThrowIfCancellationRequested();
            if (entry.IsReparsePoint || entry.IsFilesGroup || OrganizeNode.IsProgramComponent(entry)) continue;
            rows.Add(Describe(entry));
        }
        rows.Sort((a, b) => b.Bytes.CompareTo(a.Bytes));
        lock (_directories)
        {
            if (_directories.TryGetValue(dir, out var cached)) return cached;
            foreach (var row in rows)
            {
                ApplyProtection(row);
                if (_annotations.TryGetValue(row.Entry, out var note)) row.Annotate(note.Purpose, note.Reason, note.Category, note.Verdict);
            }
            _directories.Add(dir, rows);
            return rows;
        }
    }

    private ExplorerRow Describe(FileEntry entry)
    {
        var id = new FolderId(entry.FullPath, 0);
        var node = new OrganizeNode(entry, id, 0, entry.Name);
        string purpose, categoryId, basis = "";
        bool corrected = false;
        if (entry.IsDirectory)
        {
            var summary = FolderPurposeRules.Summarize(entry, id, 0, entry.Name);
            var result = _history.Restore(summary, _signature)
                ?? FolderPurposeRules.RecognizeLocally(entry, summary, _entryPoints, _evidence);
            purpose = result.PurposeName;
            basis = result.Basis;
            corrected = result.Source == PurposeSource.User;
            categoryId = _categories.FirstOrDefault(c => c.Name == result.Category)?.Id
                ?? FolderClassificationService.SuggestCategoryByName(entry.Name, _categories);
            // WPF snapshots have no content fingerprint. Only reuse the display category, never a deletion verdict.
            if (!corrected && _savedCategories != null &&
                _savedCategories.Entries.TryGetValue(CleanListSnapshot.NormPath(entry.FullPath), out var saved) &&
                _categories.Any(c => c.Id == saved.CategoryId))
                categoryId = saved.CategoryId;
            FolderSuggestionRules.Prepare(node);
        }
        else
        {
            purpose = FileClassifier.Classify(entry.Name);
            categoryId = purpose switch
            {
                "视频" or "图片" or "音频" => "media",
                "文档" or "文本" => "docs",
                "安装包" or "压缩包" or "光盘映像" => "installers",
                "代码" or "硬盘映像" => "dev",
                "游戏资源包" => "games",
                _ => ClassifyCategoryRule.KeepId
            };
        }
        string category = _categories.FirstOrDefault(c => c.Id == categoryId)?.Name ?? "未归类";
        if (purpose.Length == 0) purpose = category == "未归类" ? "用途待确认" : category;
        bool blocked = entry.IsSystem || entry.IsCachePartial || node.IsSelectionProtected ||
                       node.ColorTone == FolderColorTone.Red ||
                       (entry.IsDirectory && FolderDeleteGuard.ClassifyFolder(entry.FullPath).Guard == PathGuard.Blocked);
        string advice = blocked ? "保护" : node.HasSuggestion ? "建议整理" :
            node.ColorTone == FolderColorTone.Green ? "可清理" : "待看";
        string reason = node.ColorBadgeTip;
        if (blocked && node.ColorTone != FolderColorTone.Red) reason = "系统或受保护的项目，不能整体选择。";
        if (reason.Length == 0) reason = basis.Length > 0 ? basis : "请核对内容和用途后再决定是否整理。";
        return new ExplorerRow(entry, purpose, category, advice, reason, UpdateSelection, corrected);
    }

    private void UpdateSelection(ExplorerRow row)
    {
        if (row.Selected) _selected.Add(row);
        else _selected.Remove(row);
    }

    public void RefreshProtection()
    {
        lock (_directories)
        {
            _protectedParents.Clear();
            foreach (var kept in KeepStore.ListAll())
                for (var p = Path.GetDirectoryName(kept.Path); p != null && _protectedParents.Add(p); p = Path.GetDirectoryName(p)) { }
            foreach (var rows in _directories.Values)
                foreach (var row in rows) ApplyProtection(row);
        }
    }

    private void ApplyProtection(ExplorerRow row) => row.SetKept(KeepStore.IsKept(row.Path),
        row.IsFolder && _protectedParents.Contains(row.Path));

    public void Annotate(FileEntry entry, string purpose, string reason, string? category = null, ReportVerdict? verdict = null)
    {
        lock (_directories)
        {
            _annotations[entry] = (purpose, reason, category, verdict);
            var parent = entry.Parent ?? FolderOrganize.Find(Tree, Path.GetDirectoryName(entry.FullPath));
            if (parent != null && _directories.TryGetValue(parent, out var rows))
                rows.FirstOrDefault(row => row.Entry == entry)?.Annotate(purpose, reason, category, verdict);
        }
    }
}
