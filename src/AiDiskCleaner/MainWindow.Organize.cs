using System.Collections.ObjectModel;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;

namespace AiDiskCleaner;

/// <summary>
/// 「文件夹整理」主工作区。
///
/// 这一页是**实际工作区**，不是说明页：
/// <list type="bullet">
/// <item>扫描一结束就直接列出本地整理出来的文件夹对象（名称 / 用途 / 容量 / 真实路径）；</item>
/// <item>**自动识别一、二级**：本地能判断的当场认出，本地说不清的扫描后在后台批量补 AI，
/// 用户不需要逐个点按钮；</item>
/// <item>**三级及更深一律不自动调用 AI** —— 进入到具体文件夹后，才用「识别当前文件夹」
/// 显式分析**当前这一层**的直接子目录（有范围说明、请求数量、取消、超时、重试）；</item>
/// <item>平台游戏库这类容器保留往里找游戏的入口，但同样只铺到二级。</item>
/// </list>
///
/// 安全边界：这里**没有**任何删除代码 —— 删除一律走底部执行栏与后端
/// MainWindow.FolderDelete.cs 合同（预览 → 明确确认 → 回收站）。勾选只写在
/// 行内复选框上（<see cref="OrganizeNode.IsChecked"/>）。识别不改 Risk / CanDelete / Selected，
/// 也不自动选择、不移动、不归档真实文件；「在资源管理器中打开」只打开目录，不执行任何程序。
/// 送给模型的内容有硬上限并强制脱敏（见 <see cref="SourceSnippetReader"/>）。
/// </summary>
public partial class MainWindow
{
    /// <summary>列表数据源（扁平：展开时把子对象插到父对象后面）。</summary>
    private ObservableCollection<OrganizeNode> _organizeRows = new();

    /// <summary>所有已经材料化出来的对象（自动识别的范围就是它）。</summary>
    private List<OrganizeNode> _organizeAll = new();

    /// <summary>按真实目录索引，保证同一个目录只有一个对象（不重复建节点）。</summary>
    private Dictionary<FileEntry, OrganizeNode> _organizeByDir = new();

    /// <summary>顶层对象（扁平顺序从这里出发）。</summary>
    private List<OrganizeNode> _organizeRoots = new();

    /// <summary>系统解析出来的识别入口（一次解析，批量识别复用，不再逐行碰磁盘）。</summary>
    private IReadOnlyList<string> _organizeEntryPoints = Array.Empty<string>();

    /// <summary>
    /// 「待确认筛选」：只看还没认出来的（避免满屏重复的「未识别」）。
    ///
    /// **页面上已经没有这个入口了**（「未识别」胶囊按钮已移除），所以它永远保持 false；
    /// 视图筛选本身（<see cref="RefreshOrganizeRows"/> 里的祖先+命中集合）留着，
    /// 既不影响任何展开状态，也是这套「筛选只是视图」逻辑的回归检查对象。
    /// </summary>
    private bool _organizePendingOnly;

    /// <summary>重建代次：展开/重扫会让旧请求的回写作废，绝不覆盖新结果。</summary>
    private int _organizeGeneration;

    /// <summary>整理列表是按哪一代扫描建的；每代只建一次，避免重复铺开。</summary>
    private int _organizeBuiltForScan = -1;

    /// <summary>一次性的短提示（打开失败、纠正完成之类），跟着统计行显示。</summary>
    private string _organizeNote = "";
    private int _organizeSkipped;

    /// <summary>右键目标。</summary>
    private OrganizeNode? _organizeMenuNode;

    /// <summary>三色筛选（null = 全部；只过滤视图，不改展开状态）。</summary>
    private FolderColorTone? _organizeColorFilter;

    /// <summary>最近一次从右侧 AI 报告跳转高亮的目录行。</summary>
    private OrganizeNode? _lastJumpNode;

    /// <summary>按规范化完整路径索引的 AI 报告标色与摘要，供延迟材料化的节点自动同步。</summary>
    private Dictionary<string, (FolderColorTone Tone, string Badge, string Summary, string Brief)> _aiReportAnnotations
        = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>已把直接子文件材料化进展开列表的目录节点，避免重复添加。</summary>
    private HashSet<OrganizeNode> _directFilesMaterialized = new();

    /// <summary>在颜色筛选平铺视图中被用户点开的节点（切换筛选即清空）。</summary>
    private HashSet<OrganizeNode> _filterExpandedNodes = new();

    /// <summary>筛选视图下按父节点缓存的实际直属子项（不跳过系统入口节点，避免点进容器没头）。</summary>
    private Dictionary<OrganizeNode, List<OrganizeNode>> _filterDrillChildren = new();

    /// <summary>仅因在筛选模式逐级点开才临时创建的深层节点；禁止在刷新筛选列表时反向挤掉原有顶层大文件夹。</summary>
    private HashSet<OrganizeNode> _filterDrillOnlyNodes = new();

    private const int MaxDirectFilesPerFolder = 400;

    /// <summary>「当前文件夹」：三级手动识别的目标（展开/点选都会更新它）。</summary>

    /// <summary>自动识别是否已经跑过一次（同一次扫描不重复自动跑）。</summary>

    private enum OrganizeStateKind { None, NoScan, Scanning, Empty, NoModel, Failed, AllDone }

    /// <summary>状态框按钮当前要做什么（没按钮时为 null）。</summary>
    private Action? _organizeStateAction;

    // ==================== 初始化 / 文案 ====================

    private void ApplyOrganizeUi()
    {
        if (OrganizeGrid == null) return;
        if (TabOrganizeBtn != null) TabOrganizeBtn.Content = Loc.TabOrganize;
        OrganizeGrid.ItemsSource = _organizeRows;
        ColOrgPurpose.Header = Loc.OrganizeColPurpose;
        OrgCtxOpen.Header = Loc.OrganizeOpen;
        OrgCtxCopy.Header = Loc.OrganizeCopyPath;
        OrganizeGridHost.SizeChanged -= TreeHost_SizeChanged;
        OrganizeGridHost.SizeChanged += TreeHost_SizeChanged;
        ApplyOrganizeColumnPriority(OrganizeContentWidth());
        UpdateOrganizeHeader();
        // 后端 FolderDelete 合同（MainWindow.FolderDelete.cs）在这里刷新底部执行栏
        RefreshFolderDeleteBar();
    }

    /// <summary>主内容区可用宽度，窄窗口或打开详情面板时按列让位。</summary>
    private double OrganizeContentWidth()
    {
        double w = OrganizeGridHost?.ActualWidth ?? 0;
        if (w > 28) return w - 28;
        w = RightPanel?.ActualWidth ?? 0;
        if (w <= 0) w = Math.Max(0, ActualWidth - 40);
        return w;
    }

    /// <summary>
    /// 极窄时优先保留名称列，仍可用右键查看详情。
    /// </summary>
    private void ApplyOrganizeColumnPriority(double width)
    {
        if (OrganizeGrid == null || ColOrgSize == null || width < 1) return;
        ColOrgDate.Visibility = width >= 825 ? Visibility.Visible : Visibility.Collapsed;
        ColOrgPurpose.Visibility = width >= 520 ? Visibility.Visible : Visibility.Collapsed;
        ColOrgAdvice.Visibility = width >= 400 ? Visibility.Visible : Visibility.Collapsed;
        double sizeWidth = width >= 760 ? 179 : 115;
        ColOrgSize.Width = new DataGridLength(sizeWidth);
        double remaining = width - 42 - sizeWidth - (width >= 825 ? 115 : 0) - (width >= 400 ? 96 : 0);
        double nameWidth = width >= 520 ? Math.Floor(remaining * 0.52) : remaining;
        ColOrgName.Width = new DataGridLength(Math.Max(114, nameWidth));
        ColOrgPurpose.Width = new DataGridLength(Math.Max(100, remaining - nameWidth));
        TreeSearchBox.Width = width >= 650 ? 172 : width >= 470 ? 130 : 82;
        TreeStats.Visibility = width >= 500 ? Visibility.Visible : Visibility.Collapsed;
        TreeTitle.Visibility = width >= 300 ? Visibility.Visible : Visibility.Collapsed;
    }

    private void TreeHost_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (e.WidthChanged) ApplyOrganizeColumnPriority(OrganizeContentWidth());
    }

    // ==================== 重建对象列表 ====================

    /// <summary>
    /// 用当前扫描结果重建整理对象。**只读扫描树**，不碰磁盘、不调模型。
    /// 每次重建都推进代次，旧识别结果不会再回写到新列表。
    /// 建完就启动**一、二级的自动识别**（本地立即完成，AI 在后台批量补）。
    /// </summary>
    private sealed class BuiltOrganizeSnapshot
    {
        public required List<OrganizeNode> Roots { get; init; }
        public required List<OrganizeNode> All { get; init; }
        public required Dictionary<FileEntry, OrganizeNode> ByDir { get; init; }
        public required IReadOnlyList<string> EntryPoints { get; init; }
        public required int UnlistedTotal { get; init; }
        public required int Skipped { get; init; }
    }

    private BuiltOrganizeSnapshot BuildOrganizeSnapshotCore(
        FileEntry root, int nodeGen, string aiSig, HashSet<string>? preserveCheckedPaths,
        IReadOnlyDictionary<string, (FolderColorTone Tone, string Badge, string Summary, string Brief)>? annotations,
        CancellationToken ct = default, ScanSnapshot? previous = null)
    {
        ct.ThrowIfCancellationRequested();
        var rs = FolderOrganize.BuildRoots(root);
        var entryPoints = rs.EntryPoints;
        var roots = new List<OrganizeNode>();
        var all = new List<OrganizeNode>();
        var byDir = new Dictionary<FileEntry, OrganizeNode>();
        int unlistedTotal = 0;

        string RelativeFor(FileEntry dir)
        {
            string rootPath = root.FullPath ?? "";
            if (rootPath.Length > 0 && dir.FullPath.StartsWith(rootPath, StringComparison.OrdinalIgnoreCase))
                return dir.FullPath[rootPath.Length..].TrimStart('\\');
            return dir.FullPath;
        }

        OrganizeNode CreateNode(FileEntry dir, int depth, OrganizeLevelPolicy policy)
        {
            ct.ThrowIfCancellationRequested();
            if (byDir.TryGetValue(dir, out var existing)) return existing;

            var (tailDir, chainName, chainDirs) = ResolveSingleChildChainCore(dir, byDir, entryPoints);
            string rel = RelativeFor(dir);
            bool isEntry = FolderOrganize.IsEntryPoint(dir.FullPath, entryPoints);
            var node = new OrganizeNode(dir, new FolderId(dir.FullPath, nodeGen), depth, rel)
            {
                IsSystemEntry = isEntry,
                IsPlatformContainer = FolderOrganize.KeepsObjectEntries(tailDir),
            };
            node.SetLevel(policy.Level);
            int directDirs = FolderOrganize.DirectChildDirs(tailDir, 0).Total;
            node.SetChildDirCount(directDirs == 0 && tailDir.IsCachePartial && tailDir.FolderCount > 0
                ? tailDir.FolderCount
                : directDirs);
            if (!ReferenceEquals(tailDir, dir))
                node.SetCollapsedChain(tailDir, chainName);

            foreach (var d in chainDirs)
                byDir[d] = node;
            node.IsKeptByUser = _keepStore.IsKept(node.FullPath);
            all.Add(node);
            LocalRecognizeCore(node, entryPoints, aiSig);
            if (annotations != null && (annotations.TryGetValue(CleanListSnapshot.NormPath(dir.FullPath), out var ann)
                || annotations.TryGetValue(CleanListSnapshot.NormPath(tailDir.FullPath), out ann)))
                node.ApplyAiAnnotation(ann.Tone, ann.Badge, ann.Summary, ann.Brief);

            if (preserveCheckedPaths != null && !node.IsSelectionProtected
                && preserveCheckedPaths.Contains(node.FullPath))
                node.IsChecked = true;

            long? oldBytes = null;
            if (previous?.Folders != null && ReferenceEquals(dir.Parent, root) &&
                string.Equals(previous.Drive, root.FullPath, StringComparison.OrdinalIgnoreCase) &&
                previous.Folders.TryGetValue(dir.Name, out long bytes))
                oldBytes = bytes;
            FolderSuggestionRules.Prepare(node, oldBytes, _systemPathSnapshot.DownloadsPath);
            return node;
        }

        void MaterializeNode(OrganizeNode node, int childBudget, int materializeBudget)
        {
            if (node.ChildrenLoaded || all.Count >= FolderOrganize.AutoMaterializeObjectCap
                || FolderOrganize.ObjectBudgetReached(all.Count)) return;
            var parentPolicy = new OrganizeLevelPolicy(node.Level, node.Size, node.FileCount);
            bool parentIsEntry = FolderOrganize.IsEntryPoint(node.ExpandDir.FullPath, entryPoints);
            int cap = Math.Max(childBudget, materializeBudget);
            var set = FolderOrganize.DirectChildDirs(node.ExpandDir, cap);
            var kids = new List<OrganizeNode>(set.Dirs.Count);
            int alreadyTop = 0;
            foreach (var d in set.Dirs)
            {
                if (FolderOrganize.ObjectBudgetReached(all.Count)) break;
                if (byDir.ContainsKey(d)) { alreadyTop++; continue; }
                bool isEntry = FolderOrganize.IsEntryPoint(d.FullPath, entryPoints);
                kids.Add(CreateNode(d, node.Depth + 1,
                    FolderOrganize.ForChild(parentPolicy, d, isEntry, parentIsEntry)));
            }
            int unlisted = Math.Max(0, set.Total - kids.Count - alreadyTop);
            node.SetChildren(kids, set.Truncated || unlisted > 0, set.Total, unlisted, autoExpand: false);
            unlistedTotal += unlisted;
        }

        FileEntry? mergedUsersRoot = null;
        FileEntry? mergedProfileRoot = null;
        foreach (var rDir in rs.Roots)
        {
            var parts = ProtectedPaths.Segments(rDir.FullPath);
            if (parts.Length == 2 && parts[1].Equals("Users", StringComparison.OrdinalIgnoreCase))
            {
                mergedUsersRoot = rDir;
                break;
            }
        }
        if (mergedUsersRoot != null && mergedUsersRoot.Size > 0)
        {
            foreach (var rDir in rs.Roots)
            {
                if (ReferenceEquals(rDir, mergedUsersRoot)) continue;
                var parts = ProtectedPaths.Segments(rDir.FullPath);
                if (parts.Length == 3 && OrganizePathIsUnder(rDir.FullPath, mergedUsersRoot.FullPath)
                    && rDir.Size >= (long)(mergedUsersRoot.Size * 0.95))
                {
                    mergedProfileRoot = rDir;
                    break;
                }
            }
        }

        foreach (var d in rs.Roots)
        {
            if (mergedProfileRoot != null && ReferenceEquals(d, mergedUsersRoot))
                continue;
            var rootNode = CreateNode(d, 0, FolderOrganize.ForRoot(d));
            if (!roots.Contains(rootNode))
                roots.Add(rootNode);
            if (mergedProfileRoot != null && ReferenceEquals(d, mergedProfileRoot) && mergedUsersRoot != null)
            {
                rootNode.SetCollapsedChain(rootNode.ExpandDir, "Users / " + rootNode.DisplayName);
                byDir[mergedUsersRoot] = rootNode;
            }
        }

        if (roots.Count > 0)
        {
            foreach (var r in roots)
            {
                if (all.Count >= FolderOrganize.AutoMaterializeObjectCap || FolderOrganize.ObjectBudgetReached(all.Count)) break;
                if (FolderOrganize.ShouldAutoMaterializeChildren(
                    new OrganizeLevelPolicy(r.Level, r.Size, r.FileCount), r.Dir, r.Kind, entryPoints))
                    MaterializeNode(r, FolderOrganize.ChildBudget, FolderOrganize.AutoMaterializeBudget(r.Depth == 0));
            }
            var level1 = all
                .Where(n => n.Level == OrganizeLevelPolicy.AutoLevel)
                .OrderByDescending(n => n.Size)
                .ToList();
            foreach (var n in level1)
            {
                if (all.Count >= FolderOrganize.AutoMaterializeObjectCap || FolderOrganize.ObjectBudgetReached(all.Count)) break;
                if (FolderOrganize.ShouldAutoMaterializeChildren(
                    new OrganizeLevelPolicy(n.Level, n.Size, n.FileCount), n.Dir, n.Kind, entryPoints))
                    MaterializeNode(n, FolderOrganize.ChildBudget, FolderOrganize.AutoMaterializeBudget(n.Depth == 0));
            }
        }

        foreach (var (dir, depth) in FolderSuggestionRules.FindNestedCaches(rs.Roots, byDir, ct).Take(96))
        {
            if (all.Count >= FolderOrganize.AutoMaterializeObjectCap) break;
            var node = new OrganizeNode(dir, new FolderId(dir.FullPath, nodeGen), depth, RelativeFor(dir))
            {
                IsCacheDiscovery = true,
                IsKeptByUser = _keepStore.IsKept(dir.FullPath),
            };
            node.SetLevel(Math.Max(depth + 1, FolderOrganize.AutoLevels + 1));
            int directDirs = dir.ChildList.Count(d => d.IsDirectory && !d.IsReparsePoint && !d.IsFilesGroup);
            node.SetChildDirCount(directDirs == 0 && dir.IsCachePartial ? dir.FolderCount : directDirs);
            if (annotations != null && annotations.TryGetValue(CleanListSnapshot.NormPath(dir.FullPath), out var ann))
                node.ApplyAiAnnotation(ann.Tone, ann.Badge, ann.Summary, ann.Brief);
            FolderSuggestionRules.Prepare(node);
            if (preserveCheckedPaths?.Contains(node.FullPath) == true && !node.IsSelectionProtected && !node.IsKeptByUser)
                node.IsChecked = true;
            byDir[dir] = node;
            all.Add(node);
        }

        return new BuiltOrganizeSnapshot
        {
            Roots = roots,
            All = all,
            ByDir = byDir,
            EntryPoints = entryPoints,
            UnlistedTotal = unlistedTotal,
            Skipped = rs.Skipped,
        };
    }

    private CancellationTokenSource? _startupChoreographyCts;
    private void CancelStartupChoreographyAndFlush()
    {
        var cts = _startupChoreographyCts;
        _startupChoreographyCts = null;
        if (cts != null)
        {
            try { cts.Cancel(); } catch { }
            try { cts.Dispose(); } catch { }
        }
    }

    private void CommitOrganizeSnapshot(BuiltOrganizeSnapshot snap, int scanGen, bool resetFilter = true)
    {
        _organizeGeneration++;
        _organizeBuiltForScan = scanGen;
        _classifyView.LocalCategories.Clear();
        _organizeRows.Clear();
        _organizeAll.Clear();
        _organizeAll.AddRange(snap.All);
        _organizeByDir.Clear();
        foreach (var kv in snap.ByDir) _organizeByDir[kv.Key] = kv.Value;
        _organizeRoots.Clear();
        _organizeRoots.AddRange(snap.Roots);
        _organizeEntryPoints = snap.EntryPoints;
        _organizeUnlistedTotal = snap.UnlistedTotal;
        _directFilesMaterialized.Clear();
        _filterDrillChildren.Clear();
        _filterDrillOnlyNodes.Clear();
        if (resetFilter)
        {
            _filterExpandedNodes.Clear();
            _organizeColorFilter = null;
            _organizePendingOnly = false;
            _lastJumpNode = null;
        }
        else
        {
            _filterExpandedNodes.Clear();
        }
        _organizeSkipped = snap.Skipped;
        if (resetFilter) _organizeNote = "";

        if (_organizeRoots.Count == 0)
        {
            ShowOrganizeState(OrganizeStateKind.Empty);
            UpdateOrganizeHeader();
            return;
        }

        ShowOrganizeState(OrganizeStateKind.None);
        RefreshOrganizeRows();
    }

    private void ResetPurposeForNewScan()
    {
        try { _folderPurpose.ResetForScan(); } catch (Exception ex) { AppLog.Record("Organize", ex, "reset purpose for scan"); }
    }

    private async Task RebuildOrganizeAsync(FileEntry root, int expectedScanGen, bool preserveChecks, CancellationToken ct,
        bool replaceRoot = false, bool comparePrevious = false)
    {
        if (OrganizeGrid == null || root == null) return;
        ResetPurposeForNewScan();

        HashSet<string>? prevChecked = null;
        HashSet<string>? prevExpanded = null;
        HashSet<string>? prevFilterExpanded = null;
        HashSet<string>? prevFilesOpen = null;
        HashSet<string>? prevDetailOpen = null;
        string? prevSelectedPath = null;
        double prevScrollOffset = 0;

        if (preserveChecks && _organizeAll.Count > 0)
        {
            prevChecked = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            prevExpanded = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            prevFilterExpanded = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            prevFilesOpen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            prevDetailOpen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

            foreach (var n in _organizeAll)
            {
                if (n.IsChecked) prevChecked.Add(n.FullPath);
                if (n.IsExpanded && !HasTreeFilter) prevExpanded.Add(n.FullPath);
                if (n.IsFilesOpen) prevFilesOpen.Add(n.FullPath);
                if (n.IsDetailOpen) prevDetailOpen.Add(n.FullPath);
            }
            foreach (var n in _filterExpandedNodes)
                prevFilterExpanded.Add(n.FullPath);
            prevSelectedPath = (OrganizeGrid.SelectedItem as OrganizeNode)?.FullPath;
            prevScrollOffset = FindScrollViewer(OrganizeGrid)?.VerticalOffset ?? 0;
        }

        int nodeGen = expectedScanGen;
        string aiSig = AiConfigSignature();
        var annotations = _aiReportAnnotations.Count == 0 ? null : new Dictionary<string,
            (FolderColorTone, string, string, string)>(_aiReportAnnotations, StringComparer.OrdinalIgnoreCase);
        var snap = await Task.Run(() =>
        {
            var prevPrio = Thread.CurrentThread.Priority;
            try
            {
                Thread.CurrentThread.Priority = ThreadPriority.BelowNormal;
                ct.ThrowIfCancellationRequested();
                // 只有新扫描与旧快照比较，缓存预览不对自身做差。
                var previous = comparePrevious ? ScanSnapshot.Load(root.FullPath) : null;
                return BuildOrganizeSnapshotCore(root, nodeGen, aiSig, prevChecked, annotations, ct, previous);
            }
            finally
            {
                Thread.CurrentThread.Priority = prevPrio;
            }
        }, ct);

        if (ct.IsCancellationRequested || expectedScanGen != _scanGeneration || (!replaceRoot && !ReferenceEquals(_root, root)))
            return;

        if (replaceRoot) _root = root;
        CommitOrganizeSnapshot(snap, expectedScanGen, resetFilter: !preserveChecks);
        if (preserveChecks)
        {
            RestoreOrganizeViewStateAfterSilentRefresh(
                prevExpanded, prevFilterExpanded, prevFilesOpen, prevDetailOpen, prevSelectedPath, prevScrollOffset);
        }
    }

    private void RestoreOrganizeViewStateAfterSilentRefresh(
        HashSet<string>? expandedPaths,
        HashSet<string>? filterExpandedPaths,
        HashSet<string>? filesOpenPaths,
        HashSet<string>? detailOpenPaths,
        string? selectedPath,
        double scrollOffset)
    {
        bool changed = false;

        if (HasTreeFilter && filterExpandedPaths is { Count: > 0 })
        {
            // 先按路径长度从短到长展开，保证祖先展开出子项后再继续展开孙辈
            foreach (var path in filterExpandedPaths.OrderBy(p => p.Length))
            {
                var target = FindOrMaterializeFilterNodeByPath(path);
                if (target == null || !target.Dir.IsDirectory) continue;
                var kids = EnsureFilterDrillChildren(target, new HashSet<OrganizeNode> { target });
                if (kids.Count > 0)
                {
                    _filterExpandedNodes.Add(target);
                    target.Expand();
                    changed = true;
                }
            }
        }
        else if (!HasTreeFilter && expandedPaths is { Count: > 0 })
        {
            foreach (var path in expandedPaths.OrderBy(p => p.Length))
            {
                if (ExpandOrganizeNodeByPath(path))
                    changed = true;
            }
        }

        if (filesOpenPaths is { Count: > 0 } || detailOpenPaths is { Count: > 0 })
        {
            foreach (var n in _organizeAll)
            {
                if (filesOpenPaths != null && filesOpenPaths.Contains(n.FullPath) && n.CanViewFiles && !n.IsFilesOpen)
                {
                    n.SetFilesOpen(true);
                    changed = true;
                }
                if (detailOpenPaths != null && detailOpenPaths.Contains(n.FullPath) && !n.IsDetailOpen)
                {
                    n.SetDetailOpen(true);
                    changed = true;
                }
            }
        }

        OrganizeNode? anchor = null;
        if (!string.IsNullOrEmpty(selectedPath))
            anchor = _organizeAll.FirstOrDefault(n => OrganizePathIsSame(n.FullPath, selectedPath));

        if (changed || anchor != null || scrollOffset > 0)
            RefreshOrganizeRows(anchorNode: anchor, restoreScrollOffset: scrollOffset);
    }

    private OrganizeNode? FindOrMaterializeFilterNodeByPath(string fullPath)
    {
        var hit = _organizeAll.FirstOrDefault(n => n.Dir.IsDirectory && OrganizePathIsSame(n.FullPath, fullPath));
        if (hit != null) return hit;

        var seeds = _organizeAll.Where(n => n.Dir.IsDirectory && OrganizePathIsUnder(fullPath, n.FullPath))
            .OrderByDescending(n => n.FullPath.Length)
            .ToList();
        if (seeds.Count == 0) return null;

        var cur = seeds[0];
        for (int guard = 0; guard < 16 && !OrganizePathIsSame(cur.FullPath, fullPath); guard++)
        {
            var kids = EnsureFilterDrillChildren(cur, new HashSet<OrganizeNode> { cur });
            var next = kids.FirstOrDefault(k => k.Dir.IsDirectory && OrganizePathIsUnder(fullPath, k.FullPath));
            if (next == null) return null;
            cur = next;
        }
        return OrganizePathIsSame(cur.FullPath, fullPath) ? cur : null;
    }

    private bool ExpandOrganizeNodeByPath(string fullPath)
    {
        if (_root == null) return false;
        var entry = FolderOrganize.Find(_root, fullPath);
        if (entry != null && _organizeByDir.TryGetValue(entry, out var known))
        {
            if (known.CanExpand && !known.IsExpanded)
            {
                if (!known.ChildrenLoaded)
                    Materialize(known, FolderOrganize.MaxMaterializePerNode, null, autoExpand: true);
                else
                    known.Expand();
                EnsureDirectFilesMaterialized(known);
                return known.IsExpanded;
            }
            return false;
        }

        var root = _organizeRoots
            .Where(r => OrganizePathIsUnder(fullPath, r.FullPath))
            .OrderByDescending(r => r.FullPath.Length)
            .FirstOrDefault();
        if (root == null) return false;

        var cur = root;
        for (int guard = 0; guard < 24 && !OrganizePathIsSame(cur.FullPath, fullPath); guard++)
        {
            if (!cur.ChildrenLoaded)
                Materialize(cur, FolderOrganize.MaxMaterializePerNode, null, autoExpand: false);
            var next = cur.Children.FirstOrDefault(c => c.Dir.IsDirectory && OrganizePathIsUnder(fullPath, c.FullPath));
            if (next == null) return false;
            cur = next;
        }
        if (!OrganizePathIsSame(cur.FullPath, fullPath) || !cur.CanExpand) return false;
        if (!cur.ChildrenLoaded)
            Materialize(cur, FolderOrganize.MaxMaterializePerNode, null, autoExpand: true);
        else
            cur.Expand();
        EnsureDirectFilesMaterialized(cur);
        return cur.IsExpanded;
    }

    private void RebuildOrganize()
    {
        if (OrganizeGrid == null) return;
        _organizeGeneration++;
        _organizeBuiltForScan = _scanGeneration;

        ResetPurposeForNewScan();

        _organizeRows.Clear();
        _organizeAll.Clear();
        _organizeByDir.Clear();
        _organizeRoots.Clear();
        _organizeNote = "";
        _organizeSkipped = 0;
        _organizePendingOnly = false;
        _organizeColorFilter = null;
        _lastJumpNode = null;
        _aiReportAnnotations.Clear();
        _directFilesMaterialized.Clear();
        _filterExpandedNodes.Clear();
        _filterDrillChildren.Clear();
        _filterDrillOnlyNodes.Clear();
        _organizeUnlistedTotal = 0;

        if (_root == null)
        {
            ShowOrganizeState(OrganizeStateKind.NoScan);
            UpdateOrganizeHeader();
            return;
        }

        try
        {
            var snap = BuildOrganizeSnapshotCore(_root, NodeGeneration, AiConfigSignature(), null, _aiReportAnnotations);
            CommitOrganizeSnapshot(snap, _scanGeneration);
            AppLog.Info("Organize", $"op=build roots={_organizeRoots.Count} objects={_organizeAll.Count} "
                + $"rows={_organizeRows.Count} entries={_organizeEntryPoints.Count} skipped={snap.Skipped} "
                + $"levels=1-{OrganizeLevelPolicy.AutoChildLevel}");
        }
        catch (Exception ex)
        {
            AppLog.Record("Organize", ex, "organize build");
            ShowOrganizeState(OrganizeStateKind.Failed);
            UpdateOrganizeHeader();
        }
    }

    private OrganizeNode CreateOrganizeNode(FileEntry dir, int depth, OrganizeLevelPolicy policy)
    {
        if (_organizeByDir.TryGetValue(dir, out var existing)) return existing;

        var (tailDir, chainName, chainDirs) = ResolveSingleChildChain(dir);
        string rel = RelativeOf(dir);
        bool isEntry = FolderOrganize.IsEntryPoint(dir.FullPath, _organizeEntryPoints);
        var node = new OrganizeNode(dir, new FolderId(dir.FullPath, NodeGeneration), depth, rel)
        {
            IsSystemEntry = isEntry,
            IsPlatformContainer = FolderOrganize.KeepsObjectEntries(tailDir),
        };
        node.SetLevel(policy.Level);
        int directDirs = FolderOrganize.DirectChildDirs(tailDir, 0).Total;
        node.SetChildDirCount(directDirs == 0 && tailDir.IsCachePartial && tailDir.FolderCount > 0
            ? tailDir.FolderCount
            : directDirs);
        if (!ReferenceEquals(tailDir, dir))
            node.SetCollapsedChain(tailDir, chainName);

        foreach (var d in chainDirs)
            _organizeByDir[d] = node;
        node.IsKeptByUser = _keepStore.IsKept(node.FullPath);
        _organizeAll.Add(node);
        LocalRecognize(node);
        if (_aiReportAnnotations.TryGetValue(CleanListSnapshot.NormPath(dir.FullPath), out var ann)
            || _aiReportAnnotations.TryGetValue(CleanListSnapshot.NormPath(tailDir.FullPath), out ann))
            node.ApplyAiAnnotation(ann.Tone, ann.Badge, ann.Summary, ann.Brief);
        FolderSuggestionRules.Prepare(node, downloadsPath: _systemPathSnapshot.DownloadsPath);
        return node;
    }

    private static bool IsRootContainerName(string? name) => name != null && (
        name.Equals("Windows", StringComparison.OrdinalIgnoreCase)
        || name.Equals("Program Files", StringComparison.OrdinalIgnoreCase)
        || name.Equals("Program Files (x86)", StringComparison.OrdinalIgnoreCase)
        || name.Equals("ProgramData", StringComparison.OrdinalIgnoreCase)
        || name.Equals("Users", StringComparison.OrdinalIgnoreCase)
        || name.Equals("Recovery", StringComparison.OrdinalIgnoreCase)
        || name.Equals("PerfLogs", StringComparison.OrdinalIgnoreCase));

    /// <summary>
    /// 折叠单线包装目录（只有一个子目录且占据 98% 以上空间、无独立散文件），
    /// 避免展开时一层包一层只显示同名单个文件夹。
    /// </summary>
    private (FileEntry TailDir, string ChainName, List<FileEntry> ChainDirs) ResolveSingleChildChain(FileEntry startDir)
        => ResolveSingleChildChainCore(startDir, _organizeByDir, _organizeEntryPoints);

    private static (FileEntry TailDir, string ChainName, List<FileEntry> ChainDirs) ResolveSingleChildChainCore(
        FileEntry startDir,
        IReadOnlyDictionary<FileEntry, OrganizeNode> existingByDir,
        IReadOnlyList<string> entryPoints)
    {
        var chain = new List<FileEntry> { startDir };
        if (!startDir.IsDirectory || startDir.Size <= 0
            || ProtectedPaths.IsDriveRoot(startDir.FullPath)
            || IsRootContainerName(startDir.Name))
            return (startDir, startDir.Name ?? "", chain);

        var cur = startDir;
        var names = new List<string> { cur.Name ?? "" };
        for (int hop = 0; hop < 4; hop++)
        {
            FileEntry? singleChild = null;
            int childDirCount = 0;
            long directFileBytes = 0;
            foreach (var child in cur.ChildList)
            {
                if (child.IsDirectory)
                {
                    if (child.IsReparsePoint || child.IsFilesGroup) continue;
                    childDirCount++;
                    singleChild ??= child;
                    if (childDirCount > 1) break;
                }
                else
                {
                    directFileBytes += Math.Max(0, child.Size);
                }
            }

            if (childDirCount != 1 || singleChild == null || directFileBytes > cur.Size / 20)
                break;
            if (existingByDir.ContainsKey(singleChild)
                || FolderOrganize.IsEntryPoint(singleChild.FullPath, entryPoints)
                || ProtectedPaths.IsCleanupBlocked(singleChild))
                break;
            if (singleChild.Size < (long)(cur.Size * 0.98))
                break;

            cur = singleChild;
            chain.Add(cur);
            if (!string.IsNullOrEmpty(cur.Name)) names.Add(cur.Name);
        }

        return (cur, string.Join(" / ", names), chain);
    }

    private OrganizeNode CreateOrganizeFileNode(FileEntry file, int depth, int level)
    {
        if (_organizeByDir.TryGetValue(file, out var existing)) return existing;

        string rel = RelativeOf(file);
        var node = new OrganizeNode(file, new FolderId(file.FullPath, NodeGeneration), depth, rel);
        node.SetLevel(level);
        node.SetChildDirCount(0);
        node.IsKeptByUser = _keepStore.IsKept(node.FullPath);
        _organizeByDir[file] = node;
        _organizeAll.Add(node);
        return node;
    }

    private void EnsureDirectFilesMaterialized(OrganizeNode node)
    {
        if (!node.Dir.IsDirectory) return;
        if (!_directFilesMaterialized.Add(node)) return;

        var directFiles = new List<FileEntry>();
        foreach (var child in node.ExpandDir.ChildList)
        {
            if (!OrganizeNode.IsListableFile(child)) continue;
            directFiles.Add(child);
        }
        if (directFiles.Count == 0) return;

        directFiles.Sort(static (a, b) =>
        {
            int bySize = b.Size.CompareTo(a.Size);
            if (bySize != 0) return bySize;
            return string.Compare(a.Name, b.Name, StringComparison.CurrentCultureIgnoreCase);
        });

        int take = Math.Min(directFiles.Count, MaxDirectFilesPerFolder);
        var fileNodes = new List<OrganizeNode>(take);
        for (int i = 0; i < take; i++)
        {
            var f = directFiles[i];
            if (!_organizeByDir.ContainsKey(f) && FolderOrganize.ObjectBudgetReached(_organizeAll.Count))
                break;
            fileNodes.Add(CreateOrganizeFileNode(f, node.Depth + 1, node.Level + 1));
        }

        if (fileNodes.Count > 0)
            node.AppendDirectFiles(fileNodes);
    }

    private string RelativeOf(FileEntry dir)
    {
        string rootPath = _root?.FullPath ?? "";
        if (rootPath.Length > 0 && dir.FullPath.StartsWith(rootPath, StringComparison.OrdinalIgnoreCase))
            return dir.FullPath[rootPath.Length..].TrimStart('\\');
        return dir.FullPath;
    }

    /// <summary>
    /// **本地**先认一遍：用户纠正 → 缓存 → 本地规则。
    /// 本地就能说清的绝不留到批量识别里，也不会因此向模型发任何东西。
    /// </summary>
    private void LocalRecognize(OrganizeNode node)
        => LocalRecognizeCore(node, _organizeEntryPoints, AiConfigSignature());

    private void LocalRecognizeCore(OrganizeNode node, IReadOnlyList<string> entryPoints, string aiSig)
    {
        if (_folderPurpose.TryGetUserCorrection(node.Id) is { } user) { node.Apply(user); return; }

        var sum = FolderPurposeRules.Summarize(node.Dir, node.Id, node.Depth, node.RelativePath);
        if (_folderPurpose.TryGetCached(node.Id, sum, aiSig) is { } hit)
        {
            node.Apply(hit);
            return;
        }
        var local = FolderPurposeRules.RecognizeLocally(node.Dir, sum, entryPoints, _folderPurpose.Evidence);
        node.SetEvidence(sum);
        node.SetKind(local.Kind);
        if (local.HasConclusion) node.Apply(local);
    }

    /// <summary>
    /// 后台把一、二级对象建出来（**材料化 ≠ 展开**）。
    ///
    /// 分两趟做，是刻意的：**先给每个根铺直接子项，再铺第 1 级对象的下一层**。
    /// 如果按「一个根一路铺到底」，第一个大目录（比如 Program Files）就会把对象预算
    /// 全部吃掉，后面的根连直接子项都建不出来 —— 那样识别覆盖会严重不均。
    /// 两趟遍历保证每个根都先拿到自己那一层。
    ///
    /// 首屏可见树只显示根的一级：这里建好的子对象默认都不展开。
    /// </summary>
    private void AutoMaterializeAll()
    {
        // 第 1 趟：每个根的直接子项
        foreach (var r in _organizeRoots) TryAutoMaterialize(r);
        // 第 2 趟：第 1 级对象的下一层（第 2 级对象）
        var level1 = _organizeAll
            .Where(n => n.Level == OrganizeLevelPolicy.AutoLevel)
            .OrderByDescending(n => n.Size)
            .ToList();
        foreach (var n in level1) TryAutoMaterialize(n);
    }

    /// <summary>
    /// 一次材料化尝试的结果。**必须有返回值**：点了箭头却什么都没有时，
    /// 界面要说清是"到上限了 / 没有子文件夹 / 子项已经在首屏那一级"，
    /// 不能给一个没有反应的空点击，也不能假装展开了。
    /// </summary>
    private enum OrganizeMaterializeResult
    {
        /// <summary>子项已经在列表里了（新材料化出来的，或之前就材料化过的）。</summary>
        Loaded,
        /// <summary>这个文件夹没有子文件夹。</summary>
        NoChildren,
        /// <summary>子文件夹已经作为顶层对象列在首屏那一级了，这一层没有新东西可展开。</summary>
        AlreadyElsewhere,
        /// <summary>对象数量到上限了，这次没法材料化。</summary>
        BudgetReached,
    }

    private void TryAutoMaterialize(OrganizeNode node)
    {
        if (FolderOrganize.ObjectBudgetReached(_organizeAll.Count)) return;
        if (!FolderOrganize.ShouldAutoMaterializeChildren(
                new OrganizeLevelPolicy(node.Level, node.Size, node.FileCount), node.Dir, node.Kind,
                _organizeEntryPoints)) return;
        // 后台材料化**绝不展开**（autoExpand 默认 false）：首屏只显示根的一级
        Materialize(node, FolderOrganize.ChildBudget, FolderOrganize.AutoMaterializeBudget(node.Depth == 0));
    }

    /// <summary>
    /// 把一个目录的直接子对象材料化出来（有预算、有去重、有上限）。
    /// 子对象的层级由父对象 + 子对象是不是系统入口一起决定（入口的直接子目录与入口同级）。
    ///
    /// <paramref name="autoExpand"/> 为 true 时才展开 —— **只有用户点箭头**会传 true，
    /// 而且只在真的建出了子项时展开（否则会出现"展开了个空的"这种假成功）。
    /// </summary>
    private OrganizeMaterializeResult Materialize(
        OrganizeNode node, int childBudget, int? materializeBudget = null, bool autoExpand = false)
    {
        if (node.ChildrenLoaded)
        {
            if (autoExpand) node.Expand();
            return OrganizeMaterializeResult.Loaded;
        }
        if (FolderOrganize.ObjectBudgetReached(_organizeAll.Count))
            return OrganizeMaterializeResult.BudgetReached;

        var parentPolicy = new OrganizeLevelPolicy(node.Level, node.Size, node.FileCount);
        bool parentIsEntry = FolderOrganize.IsEntryPoint(node.ExpandDir.FullPath, _organizeEntryPoints);
        int cap = Math.Max(childBudget, materializeBudget ?? childBudget);
        var set = FolderOrganize.DirectChildDirs(node.ExpandDir, cap);
        var kids = new List<OrganizeNode>(set.Dirs.Count);
        int alreadyTop = 0;
        foreach (var d in set.Dirs)
        {
            if (FolderOrganize.ObjectBudgetReached(_organizeAll.Count)) break;
            // 已经是顶层对象的目录不再挂到父节点下面：同一个真实目录只出现一次
            if (_organizeByDir.TryGetValue(d, out var existing))
            {
                if (existing.IsCacheDiscovery) kids.Add(existing);
                else alreadyTop++;
                continue;
            }
            bool isEntry = FolderOrganize.IsEntryPoint(d.FullPath, _organizeEntryPoints);
            kids.Add(CreateOrganizeNode(d, node.Depth + 1,
                FolderOrganize.ForChild(parentPolicy, d, isEntry, parentIsEntry)));
        }
        // 没材料化出来的子目录：如实计数 —— 它们**没有结论**，也不是「已识别」。
        // 已经是顶层对象的不算「未列出」（它们就在首页那一级）。
        int unlisted = Math.Max(0, set.Total - kids.Count - alreadyTop);
        node.SetChildren(kids, set.Truncated || unlisted > 0, set.Total, unlisted,
            autoExpand && kids.Count > 0);
        RegisterUnlisted(node, unlisted);

        if (kids.Count > 0) return OrganizeMaterializeResult.Loaded;
        if (set.Total == 0) return OrganizeMaterializeResult.NoChildren;
        return OrganizeMaterializeResult.AlreadyElsewhere;
    }

    /// <summary>累计「没有材料化、也没有结论」的直接子目录数（页头如实展示）。</summary>
    private int _organizeUnlistedTotal;

    private void RegisterUnlisted(OrganizeNode node, int unlisted)
    {
        int before = node.UnlistedChildCount;
        if (unlisted == before) return;
        _organizeUnlistedTotal += unlisted - before;
        if (_organizeUnlistedTotal < 0) _organizeUnlistedTotal = 0;
    }

    // ==================== 行渲染 ====================

    /// <summary>
    /// 「待确认筛选」的可见集合：命中的行 **加上它们的祖先**（保留上下文，不出现孤儿行）。
    /// null = 筛选没开。**它只是视图** —— 绝不改 <see cref="OrganizeNode.IsExpanded"/>，
    /// 所以关掉筛选就回到打开前的样子（用户本来展开的仍然展开）。
    /// </summary>
    private HashSet<OrganizeNode>? _organizeFilterSet;

    private void RefreshOrganizeRows(OrganizeNode? anchorNode = null, double? restoreScrollOffset = null)
        => RefreshOrganizeRowsCore(anchorNode, restoreScrollOffset, skipViewportRestore: false);

    private void RefreshOrganizeRowsCore(OrganizeNode? anchorNode, double? restoreScrollOffset, bool skipViewportRestore)
    {
        if (OrganizeGrid == null) return;
        _organizeFilterSet = null;
        UpdateProtectedParents();
        double scrollOffset = restoreScrollOffset ?? (FindScrollViewer(OrganizeGrid)?.VerticalOffset ?? 0);

        if (HasTreeFilter)
        {
            foreach (var n in _organizeAll) n.SetFlatFilterMode(null);
            var filtered = SortSiblings(TopLevelMatches(_organizeAll.Where(MatchesTreeFilter))).ToList();
            var filterRootSet = new HashSet<OrganizeNode>(filtered);
            var branchVisited = new HashSet<OrganizeNode>();

            _organizeRows.Clear();
            int count = 0;
            foreach (var item in filtered)
            {
                if (FolderOrganize.RowBudgetReached(count)) break;
                item.SetFlatFilterMode(0);
                _organizeRows.Add(item);
                count++;
                if (_filterExpandedNodes.Contains(item))
                {
                    branchVisited.Add(item);
                    AddFilterExpandedChildren(item, 1, filterRootSet, branchVisited, ref count);
                    branchVisited.Remove(item);
                }
            }
            MarkCoveredRows();
            UpdateRowSizeShares();
            UpdateOrganizeHeader();
            RefreshFolderDeleteBar();
            if (!skipViewportRestore)
                RestoreOrganizeViewport(anchorNode, scrollOffset);
            return;
        }

        foreach (var n in _organizeAll) n.SetFlatFilterMode(null);

        if (_organizePendingOnly)
        {
            var set = new HashSet<OrganizeNode>();
            bool Matches(OrganizeNode n) => n.IsPending;
            // 只遍历已经材料化出来的层：筛选不会去碰磁盘、也不会触发识别
            bool Mark(OrganizeNode n)
            {
                bool keep = Matches(n);
                if (n.ChildrenLoaded)
                    foreach (var c in n.Children)
                        if (Mark(c)) keep = true;
                if (keep) set.Add(n);
                return keep;
            }
            foreach (var r in _organizeRoots) Mark(r);
            _organizeFilterSet = set;
        }

        _organizeRows.Clear();
        int n2 = 0;
        foreach (var r in SortSiblings(_organizeRoots))
        {
            AddVisibleRows(r, ref n2);
            if (FolderOrganize.RowBudgetReached(n2)) break;
        }
        MarkCoveredRows();
        UpdateRowSizeShares();
        UpdateOrganizeHeader();
        // 行集合变了：底部执行栏的「已选 / 可删除 / 状态」跟着重算（后端合同提供）
        RefreshFolderDeleteBar();
        if (!skipViewportRestore)
            RestoreOrganizeViewport(anchorNode, scrollOffset);
    }

    private void RestoreOrganizeViewport(OrganizeNode? anchorNode, double scrollOffset)
    {
        if (OrganizeGrid == null) return;
        if (anchorNode != null && _organizeRows.Contains(anchorNode))
            OrganizeGrid.SelectedItem = anchorNode;

        if (scrollOffset <= 0) return;
        var sv = FindScrollViewer(OrganizeGrid);
        sv?.ScrollToVerticalOffset(scrollOffset);
        int generation = _organizeGeneration;
        OrganizeGrid.Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Loaded, new Action(() =>
        {
            if (OrganizeGrid == null || generation != _organizeGeneration) return;
            var laterSv = FindScrollViewer(OrganizeGrid);
            if (laterSv != null && Math.Abs(laterSv.VerticalOffset - scrollOffset) > 1.0)
                laterSv.ScrollToVerticalOffset(Math.Min(scrollOffset, laterSv.ScrollableHeight));
        }));
    }

    private void UpdateRowSizeShares()
    {
        long maxSize = 0;
        foreach (var n in _organizeRows)
            if (n.Size > maxSize) maxSize = n.Size;
        foreach (var n in _organizeRows)
            n.SetSizeShare(maxSize > 0 && n.Size > 0 ? (double)n.Size / maxSize : 0.0);
    }

    private void AddFilterExpandedChildren(
        OrganizeNode parent,
        int childDepth,
        HashSet<OrganizeNode> filterRootSet,
        HashSet<OrganizeNode> branchVisited,
        ref int count)
    {
        var kids = EnsureFilterDrillChildren(parent, branchVisited);
        foreach (var c in SortSiblings(kids))
        {
            if (FolderOrganize.RowBudgetReached(count)) return;
            if (filterRootSet.Contains(c) || !branchVisited.Add(c)) continue;
            c.SetFlatFilterMode(childDepth);
            _organizeRows.Add(c);
            count++;
            if (_filterExpandedNodes.Contains(c))
                AddFilterExpandedChildren(c, childDepth + 1, filterRootSet, branchVisited, ref count);
            branchVisited.Remove(c);
        }
    }

    /// <summary>
    /// 筛选模式下展开某个目录时按真实磁盘层级列出所有子目录与大文件，
    /// 不因为子节点也在顶层系统入口（如 AppData\Local / Downloads）就跳过不挂，彻底避免“点进去没头了”。
    /// </summary>
    private List<OrganizeNode> EnsureFilterDrillChildren(OrganizeNode parent, HashSet<OrganizeNode> branchVisited)
    {
        HydratePartialCacheDirIfNeeded(parent);
        if (_filterDrillChildren.TryGetValue(parent, out var cachedKids))
            return cachedKids;

        var parentPolicy = new OrganizeLevelPolicy(parent.Level, parent.Size, parent.FileCount);
        bool parentIsEntry = FolderOrganize.IsEntryPoint(parent.ExpandDir.FullPath, _organizeEntryPoints);
        var set = FolderOrganize.DirectChildDirs(parent.ExpandDir, FolderOrganize.MaxMaterializePerNode);

        var combined = new List<OrganizeNode>(set.Dirs.Count + 16);
        var seenEntries = new HashSet<FileEntry>();

        foreach (var d in set.Dirs)
        {
            if (!seenEntries.Add(d)) continue;
            OrganizeNode childNode;
            if (_organizeByDir.TryGetValue(d, out var existing))
            {
                if (ReferenceEquals(existing, parent) || branchVisited.Contains(existing))
                    continue;
                childNode = existing;
            }
            else
            {
                bool isEntry = FolderOrganize.IsEntryPoint(d.FullPath, _organizeEntryPoints);
                childNode = CreateOrganizeNode(d, parent.Depth + 1,
                    FolderOrganize.ForChild(parentPolicy, d, isEntry, parentIsEntry));
                _filterDrillOnlyNodes.Add(childNode);
            }
            combined.Add(childNode);
        }

        var directFiles = new List<FileEntry>();
        foreach (var child in parent.ExpandDir.ChildList)
        {
            if (!OrganizeNode.IsListableFile(child)) continue;
            if (seenEntries.Add(child)) directFiles.Add(child);
        }
        directFiles.Sort(static (a, b) =>
        {
            int bySize = b.Size.CompareTo(a.Size);
            if (bySize != 0) return bySize;
            return string.Compare(a.Name, b.Name, StringComparison.CurrentCultureIgnoreCase);
        });
        int takeFiles = Math.Min(directFiles.Count, MaxDirectFilesPerFolder);
        for (int i = 0; i < takeFiles; i++)
            combined.Add(CreateOrganizeFileNode(directFiles[i], parent.Depth + 1, parent.Level + 1));

        combined.Sort(static (a, b) =>
        {
            int bySize = b.Size.CompareTo(a.Size);
            if (bySize != 0) return bySize;
            return string.Compare(a.Name, b.Name, StringComparison.CurrentCultureIgnoreCase);
        });

        _filterDrillChildren[parent] = combined;
        return combined;
    }

    /// <summary>
    /// 后台 MFT 尚未扫完前，若用户先点了冷启动缓存里被截断的目录（IsCachePartial），
    /// 直接轻量枚举该目录一层填充真实子目录与文件，保证“永远能继续往下点”。
    /// </summary>
    private bool HydratePartialCacheDirIfNeeded(OrganizeNode node)
    {
        var dir = node.ExpandDir;
        if (!dir.IsDirectory || !dir.IsCachePartial) return false;
        dir.IsCachePartial = false;

        if (string.IsNullOrWhiteSpace(dir.FullPath) || !System.IO.Directory.Exists(dir.FullPath))
        {
            node.InvalidateContentMetrics();
            return false;
        }

        var existingDirsByName = new Dictionary<string, FileEntry>(StringComparer.OrdinalIgnoreCase);
        var existingFilesByName = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var c in dir.ChildList)
        {
            if (c.IsDirectory) existingDirsByName[c.Name] = c;
            else existingFilesByName.Add(c.Name);
        }

        bool addedNew = false;
        try
        {
            int budget = 600;
            int subdirProbeBudget = 64;
            var di = new System.IO.DirectoryInfo(dir.FullPath);
            foreach (var info in di.EnumerateFileSystemInfos())
            {
                if (budget-- <= 0) break;
                bool isReparse = (info.Attributes & System.IO.FileAttributes.ReparsePoint) != 0;
                bool isHidden = (info.Attributes & System.IO.FileAttributes.Hidden) != 0;
                bool isSystem = (info.Attributes & System.IO.FileAttributes.System) != 0;

                if (info is System.IO.DirectoryInfo sub)
                {
                    if (existingDirsByName.ContainsKey(sub.Name)) continue;
                    bool hasSubItems = false;
                    if (!isReparse && subdirProbeBudget-- > 0)
                    {
                        try { hasSubItems = sub.EnumerateFileSystemInfos().Take(1).Any(); }
                        catch { hasSubItems = false; }
                    }
                    var subEntry = new FileEntry
                    {
                        Name = sub.Name,
                        FullPath = sub.FullName,
                        Kind = EntryKind.Directory,
                        Parent = dir,
                        IsReparsePoint = isReparse,
                        IsHidden = isHidden,
                        IsSystem = isSystem,
                        Modified = sub.LastWriteTime,
                        FolderCount = hasSubItems ? 1 : 0,
                        IsCachePartial = hasSubItems,
                    };
                    dir.Children.Add(subEntry);
                    addedNew = true;
                }
                else if (info is System.IO.FileInfo fi)
                {
                    if (existingFilesByName.Contains(fi.Name)) continue;
                    var fileEntry = new FileEntry
                    {
                        Name = fi.Name,
                        FullPath = fi.FullName,
                        Kind = EntryKind.File,
                        Category = FileClassifier.Classify(fi.Name),
                        Parent = dir,
                        Size = fi.Length,
                        Allocated = fi.Length,
                        IsReparsePoint = isReparse,
                        IsHidden = isHidden,
                        IsSystem = isSystem,
                        Modified = fi.LastWriteTime,
                    };
                    dir.Children.Add(fileEntry);
                    addedNew = true;
                }
            }
        }
        catch (Exception ex)
        {
            AppLog.Record("Organize", ex, "hydrate cache dir " + LogRedactor.ScrubPath(dir.FullPath));
        }

        node.SetChildDirCount(FolderOrganize.DirectChildDirs(dir, 0).Total);
        node.InvalidateContentMetrics();
        FolderSuggestionRules.Prepare(node, downloadsPath: _systemPathSnapshot.DownloadsPath);
        if (addedNew) _filterDrillChildren.Remove(node);
        return addedNew;
    }

    private static bool IsSystemContainerPath(string? path)
    {
        if (string.IsNullOrWhiteSpace(path)) return false;
        var parts = ProtectedPaths.Segments(path);
        if (parts.Length <= 1) return true;
        if (parts.Length == 2 && IsRootContainerName(parts[1])) return true;
        if (parts.Length == 3 && parts[1].Equals("Users", StringComparison.OrdinalIgnoreCase)) return true;
        if (parts.Length == 4 && parts[1].Equals("Users", StringComparison.OrdinalIgnoreCase)
            && parts[3].Equals("AppData", StringComparison.OrdinalIgnoreCase)) return true;
        if (parts.Length == 5 && parts[1].Equals("Users", StringComparison.OrdinalIgnoreCase)
            && parts[3].Equals("AppData", StringComparison.OrdinalIgnoreCase)
            && (parts[4].Equals("Local", StringComparison.OrdinalIgnoreCase)
                || parts[4].Equals("Roaming", StringComparison.OrdinalIgnoreCase)
                || parts[4].Equals("LocalLow", StringComparison.OrdinalIgnoreCase))) return true;
        return false;
    }

    /// <summary>
    /// 标记「列表里上面那一项已经把它整个包住」的行。
    ///
    /// 用户看到 `Users`(179 G) 和 `Users\32098`(179 G) 会以为重复了 —— 它们是父子，
    /// 而这个盘上 `32098` 是 `Users` 里唯一的东西，所以容量一样。**勾了两个不会算两遍**
    /// （<see cref="FolderSelectionService"/> 按父目录覆盖子目录去重），但列表得说清楚。
    ///
    /// 算法：把这一屏的路径收进集合，再让每一行顺着自己的父目录往上查 —— O(行数×深度)，
    /// 不做两两比较（2645 行两两比是 700 万次）。
    /// </summary>
    void MarkCoveredRows() => MarkCoveredRows(_organizeRows);

    private static void MarkCoveredRows(IEnumerable<OrganizeNode> rows)
    {
        var paths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var n in rows) paths.Add(n.FullPath);
        foreach (var n in rows)
            n.IsCoveredByAncestor = OrganizeBucket.HasAncestorIn(n.FullPath, paths);
    }

    private void AddVisibleRows(OrganizeNode node, ref int count)
    {
        if (count >= FolderOrganize.MaxRows) return;
        if (_organizeFilterSet != null)
        {
            // 筛选模式：祖先与命中项都显示，顺序即树序 => 不会出现孤儿行
            if (!_organizeFilterSet.Contains(node)) return;
            _organizeRows.Add(node);
            count++;
            foreach (var c in SortSiblings(node.Children)) AddVisibleRows(c, ref count);
            return;
        }
        _organizeRows.Add(node);
        count++;
        if (!node.IsExpanded) return;
        foreach (var c in SortSiblings(node.Children)) AddVisibleRows(c, ref count);
    }

    /// <summary>页头统计：对象数 / 容量 / 已认出 / 待确认 / 失败，外加一次性短提示与三色筛选。</summary>
    private void UpdateOrganizeHeader()
    {
        if (OrganizeSub == null) return;

        if (_root == null)
        {
            OrganizeSub.Text = Loc.OrganizeNoScan;
            OrganizeCounts.Text = "";
            if (OrganizeNoteText != null) OrganizeNoteText.Text = "";
            UpdateColorFilterButtons();
            return;
        }

        // 顶层对象之间现在允许「入口与它的祖先同时出现」，
        // 所以**不能把根的容量相加**（会重复计算）。直接用扫描根的真实总量。
        long bytes = _root.Size;
        // 分档计数只统计真实文件夹（展开的直接文件不充当目录总数）。
        int dirTotal = _organizeAll.Count(x => x.Dir.IsDirectory);
        int local = _organizeAll.Count(x => x.Dir.IsDirectory && x.HasConclusion
            && x.Source is PurposeSource.Local or PurposeSource.User);
        int unknown = _organizeAll.Count(x => x.Dir.IsDirectory && !x.HasConclusion && x.State != PurposeState.Failed);
        int failed = _organizeAll.Count(x => x.Dir.IsDirectory && x.State == PurposeState.Failed);

        OrganizeSub.Text = Loc.OrganizeTotals(dirTotal, bytes);
        string line = Loc.OrganizeCountsLine(local, unknown, failed);
        if (_organizeUnlistedTotal > 0) line += " · " + Loc.OrganizeUnlistedTotal(_organizeUnlistedTotal);
        if (_organizePendingOnly) line += " · " + Loc.OrganizeFilterActive(_organizeRows.Count, dirTotal);
        if (HasTreeFilter && _organizeRows.Count == 0) line += " · " + Loc.ColorFilterEmpty;
        if (_organizeNote.Length > 0) line += " · " + _organizeNote;
        OrganizeCounts.Text = line;
        if (OrganizeNoteText != null)
        {
            string shortNote = _organizeNote;
            if (shortNote.Length == 0 && HasTreeFilter && _organizeRows.Count == 0)
                shortNote = Loc.IsEn ? "No matches" : "没有匹配的项目";
            OrganizeNoteText.Text = shortNote;
            if (OrganizeNoteBanner != null && OrganizeNoteBannerText != null)
            {
                OrganizeNoteBannerText.Text = shortNote;
                OrganizeNoteBanner.Visibility = string.IsNullOrWhiteSpace(shortNote)
                    ? Visibility.Collapsed
                    : Visibility.Visible;
            }
        }
        UpdateColorFilterButtons();
    }

    private void SetColorFilter(FolderColorTone? tone)
    {
        _organizeColorFilter = _organizeColorFilter == tone ? null : tone;
        ApplyTreeFilter();
    }

    private void SetOrganizeNote(string text)
    {
        _organizeNote = text ?? "";
        UpdateOrganizeHeader();
    }

    private void OrganizeNoteDismiss_Click(object sender, RoutedEventArgs e)
        => SetOrganizeNote("");

    // ==================== 状态框 ====================

    private void ShowOrganizeState(OrganizeStateKind kind)
    {
        if (OrganizeStateBox == null) return;
        if (kind == OrganizeStateKind.None)
        {
            OrganizeStateBox.Visibility = Visibility.Collapsed;
            _organizeStateAction = null;
            return;
        }
        OrganizeStateBox.Visibility = Visibility.Visible;
        OrganizeStateBtn.Visibility = Visibility.Visible;
        switch (kind)
        {
            case OrganizeStateKind.NoScan:
                OrganizeStateTitle.Text = Loc.OrganizeNoScan;
                OrganizeStateBody.Text = Loc.OrganizeNoScanBody;
                OrganizeStateBtn.Content = Loc.Scan;
                _organizeStateAction = () => RunScan();
                break;
            case OrganizeStateKind.Scanning:
                OrganizeStateTitle.Text = Loc.OrganizeScanning;
                OrganizeStateBody.Text = Loc.OrganizeScanningBody;
                OrganizeStateBtn.Visibility = Visibility.Collapsed;
                _organizeStateAction = null;
                break;
            case OrganizeStateKind.Empty:
                OrganizeStateTitle.Text = Loc.OrganizeEmpty;
                OrganizeStateBody.Text = Loc.OrganizeEmptyBody;
                OrganizeStateBtn.Content = Loc.Scan;
                _organizeStateAction = () => RunScan();
                break;
            case OrganizeStateKind.NoModel:
                OrganizeStateTitle.Text = Loc.OrganizeNoModel;
                OrganizeStateBody.Text = Loc.OrganizeNoModelBody;
                OrganizeStateBtn.Content = Loc.OrganizeOpenSettings;
                _organizeStateAction = () => OpenSettingsFromOrganize();
                break;
            case OrganizeStateKind.Failed:
                OrganizeStateTitle.Text = Loc.OrganizeFailed;
                OrganizeStateBody.Text = Loc.OrganizeFailedBody;
                OrganizeStateBtn.Content = Loc.Scan;
                _organizeStateAction = () => RunScan();
                break;
            default:
                OrganizeStateTitle.Text = Loc.OrganizeAllDone;
                OrganizeStateBody.Text = Loc.OrganizeAllDoneBody;
                OrganizeStateBtn.Visibility = Visibility.Collapsed;
                _organizeStateAction = null;
                break;
        }
    }

    private void OrganizeStateAction_Click(object sender, RoutedEventArgs e)
        => _organizeStateAction?.Invoke();

    private void OpenSettingsFromOrganize()
    {
        try { SettingsButton_Click(SettingsButton, new RoutedEventArgs()); }
        catch (Exception ex) { AppLog.Record("Organize", ex, "open settings"); }
    }

    // ==================== 展开 / 收起 ====================

    private void OrganizeExpand_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.Tag is OrganizeNode t) { if (!t.IsClassifyGroupHeader) ToggleOrganize(t); return; }
        if ((sender as FrameworkElement)?.DataContext is OrganizeNode n && !n.IsClassifyGroupHeader) ToggleOrganize(n);
    }

    // 说明：按文件夹删除的删除入口（OrganizeSelect_Click / FolderDeletePreview_Click /
    // FolderDeleteCancel_Click）与底部执行栏的 FolderDelete / RefreshFolderDeleteBar()
    // 由后端合同 MainWindow.FolderDelete.cs 提供；这一页只负责在合适的位置调用与绑定。

    /// <summary>
    /// 「只有文件」那一行的文件按钮：就地列出这个文件夹自己的文件。
    /// **纯只读展示** —— 不改展开状态、不触发识别、不碰任何清理字段。
    /// </summary>
    private void OrganizeFiles_Click(object sender, RoutedEventArgs e)
    {
        var node = (sender as FrameworkElement)?.Tag as OrganizeNode
            ?? (sender as FrameworkElement)?.DataContext as OrganizeNode;
        if (node == null || node.IsClassifyGroupHeader) return;
        HydratePartialCacheDirIfNeeded(node);
        node.ToggleFiles();
        AppLog.Info("Organize", $"op=files dir={node.Name} open={node.IsFilesOpen} "
            + $"listed={node.VisibleFiles.Count} direct={node.DirectFileCount} kind={node.ContentKind}");
    }

    private void ToggleOrganize(OrganizeNode node)
    {
        if (!node.Dir.IsDirectory) return;

        // 展开前先记一下滚动位置：下面补位时要把「DataGrid 自己把视图甩到了哪」写进日志，
        // 这条日志是真机上判断这次展开到底有没有踩到 bug 的唯一凭据。
        var offsetBefore = OrganizeScrollOffset();

        if (HasTreeFilter)
        {
            if (_filterExpandedNodes.Contains(node))
            {
                _filterExpandedNodes.Remove(node);
                node.Collapse();
            }
            else
            {
                HydratePartialCacheDirIfNeeded(node);
                var kids = EnsureFilterDrillChildren(node, new HashSet<OrganizeNode> { node });
                if (kids.Count > 0)
                {
                    _filterExpandedNodes.Add(node);
                    node.Expand();
                }
                else
                {
                    SetOrganizeNote(Loc.OrganizeExpandNoChildren);
                }
            }
            RefreshOrganizeRows(anchorNode: node);
            KeepExpandedRowInView(node, offsetBefore);
            // 平铺分支也要留痕：不然日志里「anchor 后面没有 toggle」会让人分不清
            // 是走了筛选分支还是丢了日志（这次排查就是这么被绕了一道的）。
            AppLog.Info("Organize", $"op=toggle mode=flat dir={node.Name} level={node.Level} "
                + $"expanded={node.IsExpanded} loaded={node.ChildrenLoaded} kids={node.Children.Count} "
                + $"rows={_organizeRows.Count}");
            return;
        }

        bool hydratedNew = HydratePartialCacheDirIfNeeded(node);
        if (node.IsExpanded)
        {
            node.Collapse();
        }
        else if (node.ChildrenLoaded && !hydratedNew)
        {
            // 展开不重复请求：结果还在节点上，直接显示；并补齐该目录的直接子文件。
            node.Expand();
            EnsureDirectFilesMaterialized(node);
        }
        else
        {
            // 首次展开（或冷启动缓存刚补全磁盘真实现状）：先材料化子目录，再补充直接子文件并展开。
            if (hydratedNew && node.ChildrenLoaded)
            {
                // 追加刚刚从磁盘补全出来、原本缓存截断缺失的子目录
                var parentPolicy = new OrganizeLevelPolicy(node.Level, node.Size, node.FileCount);
                bool parentIsEntry = FolderOrganize.IsEntryPoint(node.ExpandDir.FullPath, _organizeEntryPoints);
                var set = FolderOrganize.DirectChildDirs(node.ExpandDir, FolderOrganize.MaxMaterializePerNode);
                var merged = new List<OrganizeNode>(node.Children);
                foreach (var d in set.Dirs)
                {
                    if (_organizeByDir.TryGetValue(d, out var existing))
                    {
                        if (existing.IsCacheDiscovery && !merged.Contains(existing)) merged.Add(existing);
                        continue;
                    }
                    if (FolderOrganize.ObjectBudgetReached(_organizeAll.Count)) break;
                    bool isEntry = FolderOrganize.IsEntryPoint(d.FullPath, _organizeEntryPoints);
                    merged.Add(CreateOrganizeNode(d, node.Depth + 1,
                        FolderOrganize.ForChild(parentPolicy, d, isEntry, parentIsEntry)));
                }
                node.SetChildren(merged, set.Truncated, set.Total, Math.Max(0, set.Total - merged.Count), autoExpand: merged.Count > 0);
                EnsureDirectFilesMaterialized(node);
            }
            else
            {
                var r = Materialize(node, FolderOrganize.MaxMaterializePerNode, null, autoExpand: true);
                EnsureDirectFilesMaterialized(node);
                if (node.Children.Count > 0 && !node.IsExpanded)
                    node.Expand();
                if (!node.IsExpanded)
                {
                    switch (r)
                    {
                        case OrganizeMaterializeResult.BudgetReached:
                            SetOrganizeNote(Loc.OrganizeExpandBudgetReached);
                            break;
                        case OrganizeMaterializeResult.AlreadyElsewhere:
                            SetOrganizeNote(Loc.OrganizeExpandAlreadyListed);
                            break;
                        case OrganizeMaterializeResult.NoChildren:
                            SetOrganizeNote(Loc.OrganizeExpandNoChildren);
                            break;
                    }
                }
            }
        }
        RefreshOrganizeRows(anchorNode: node);
        KeepExpandedRowInView(node, offsetBefore);
        AppLog.Info("Organize", $"op=toggle dir={node.Name} level={node.Level} "
            + $"expanded={node.IsExpanded} loaded={node.ChildrenLoaded} kids={node.Children.Count} "
            + $"rows={_organizeRows.Count}");
    }

    /// <summary>
    /// 展开之后，把**刚点开的那一行**钉回视口。
    ///
    /// 展开一次是往扁平列表里插几十到几百行（<c>Clear()</c> 加 N 次 <c>Add()</c>）：
    /// DataGrid 收到这批变更会重算滚动位置，虚拟化面板也会回收再生成行容器。
    /// 更麻烦的是行集合被 Reset 之后，DataGrid 还会按「当前单元格」重新定位视图，
    /// 而当前单元格可能就是这个大文件夹下面的某个子行 —— 视图一旦落到子行上，
    /// 父行的头正好被滚到视口上方。屏幕上的结果就是「只剩一排缩进的子文件夹，
    /// 外面那个大文件夹自己的头没了」—— 行其实还在 <c>_organizeRows</c> 里，
    /// 只是没人保证它留在可视区。
    ///
    /// 父行本来完整可见时这里是空操作（<see cref="UIElement.BringIntoView()"/> 对已可见元素不滚动），
    /// 所以正常展开不会有额外跳动。
    /// </summary>
    private void KeepExpandedRowInView(OrganizeNode node, double? offsetBefore)
    {
        if (OrganizeGrid == null || !node.IsExpanded) return;

        // 先把这一批插入落成一次布局：让 DataGrid 自己的重定位先发生完，
        // 下面这一下才是最后说话的人（否则我们滚完它再滚回去）。
        OrganizeGrid.UpdateLayout();
        var offsetThrown = OrganizeScrollOffset();

        var row = OrganizeGrid.ItemContainerGenerator.ContainerFromItem(node) as DataGridRow;
        if (row == null || row.ActualHeight <= 0)
        {
            // 行容器还没生成（虚拟化把它留在了窗口外）：请 DataGrid 按索引把它拉进来。
            OrganizeGrid.ScrollIntoView(node);
            OrganizeGrid.UpdateLayout();
            row = OrganizeGrid.ItemContainerGenerator.ContainerFromItem(node) as DataGridRow;
        }

        // 父行恰好占满视口下沿时，虚拟化面板可能还没有生成第一个子行。
        int index = _organizeRows.IndexOf(node);
        if (index >= 0 && index + 1 < _organizeRows.Count && node.Children.Contains(_organizeRows[index + 1])
            && OrganizeGrid.ItemContainerGenerator.ContainerFromIndex(index + 1) == null)
            OrganizeGrid.ScrollIntoView(_organizeRows[index + 1]);
        row?.BringIntoView();

        // off=展开前->DataGrid 自己甩到哪->补位之后。中间那个数离第一个很远，
        // 就是这次展开本来会把父行甩出屏幕（真机排查时看这一条就够）。
        AppLog.Info("Organize", $"op=anchor dir={node.Name} idx={_organizeRows.IndexOf(node)} "
            + (row == null ? "row=none" : $"row={row.ActualHeight:F0}")
            + $" off={FmtOffset(offsetBefore)}->{FmtOffset(offsetThrown)}->{FmtOffset(OrganizeScrollOffset())}");
    }

    static string FmtOffset(double? v) => v.HasValue ? v.Value.ToString("F0") : "?";

    /// <summary>整理列表当前的纵向滚动偏移；量不到时返回 <c>null</c>（日志里写 ?，不编个 0）。</summary>
    private double? OrganizeScrollOffset()
        => OrganizeGrid == null ? null : FindChildScrollViewer(OrganizeGrid)?.VerticalOffset;

    static ScrollViewer? FindChildScrollViewer(DependencyObject root)
    {
        int n = System.Windows.Media.VisualTreeHelper.GetChildrenCount(root);
        for (int i = 0; i < n; i++)
        {
            var child = System.Windows.Media.VisualTreeHelper.GetChild(root, i);
            if (child is ScrollViewer hit) return hit;
            var nested = FindChildScrollViewer(child);
            if (nested != null) return nested;
        }
        return null;
    }

    // ==================== 定位（供 AI 报告里的「去处理」使用） ====================

    private enum OrganizeRevealKind { Located, Partial, NotFound }

    private readonly record struct OrganizeRevealResult(OrganizeRevealKind Kind, OrganizeNode? Node);

    /// <summary>
    /// 把整理列表定位到一个真实目录：展开祖先、选中并滚动到该行。
    /// **只改视图** —— 不写 <see cref="OrganizeNode.IsChecked"/>、不触发识别、不碰任何清理字段；
    /// 目标不在列表里（受保护 / 超出层级 / 对象预算）时退回到最近的上级并如实返回 Partial。
    /// </summary>
    private OrganizeRevealResult RevealOrganizeFolder(FileEntry folder)
    {
        if (folder == null || _organizeRoots.Count == 0 || OrganizeGrid == null)
            return new OrganizeRevealResult(OrganizeRevealKind.NotFound, null);

        // 对象已经建过：直接找回它在树里的链，不需要再材料化一遍
        if (_organizeByDir.TryGetValue(folder, out var known))
        {
            var knownChain = new List<OrganizeNode>();
            foreach (var r in _organizeRoots)
                if (TryFindOrganizeChain(r, known, knownChain)) break;
            if (knownChain.Count > 0)
            {
                ExpandOrganizeAncestors(knownChain);
                ExpandRevealedTarget(knownChain[^1]);
                return SelectOrganizeRow(knownChain[^1]);
            }
        }

        // 还没建过：从最深的根开始逐级材料化，直到走到目标目录
        OrganizeNode? root = null;
        foreach (var r in _organizeRoots)
        {
            if (!OrganizePathIsUnder(folder.FullPath, r.FullPath)) continue;
            if (root == null || r.FullPath.Length > root.FullPath.Length) root = r;
        }
        if (root == null) return new OrganizeRevealResult(OrganizeRevealKind.NotFound, null);

        var chain = new List<OrganizeNode> { root };
        var current = root;
        for (int guard = 0; guard < 64 && !OrganizePathIsSame(current.FullPath, folder.FullPath); guard++)
        {
            Materialize(current, FolderOrganize.MaxMaterializePerNode, null, autoExpand: false);
            if (!folder.IsDirectory) EnsureDirectFilesMaterialized(current);
            OrganizeNode? next = null;
            foreach (var c in current.Children)
            {
                if (!OrganizePathIsUnder(folder.FullPath, c.FullPath)) continue;
                next = c;
                break;
            }
            if (next == null)
            {
                // 因为对象预算/去重没有挂在下面：停在最近的上级
                ExpandOrganizeAncestors(chain);
                ExpandRevealedTarget(current);
                return SelectOrganizeRow(current) with { Kind = OrganizeRevealKind.Partial };
            }
            chain.Add(next);
            current = next;
        }

        ExpandOrganizeAncestors(chain);
        ExpandRevealedTarget(current);
        return SelectOrganizeRow(current);
    }

    private static bool TryFindOrganizeChain(OrganizeNode node, OrganizeNode target, List<OrganizeNode> chain)
    {
        chain.Add(node);
        if (ReferenceEquals(node, target)) return true;
        foreach (var c in node.Children)
            if (TryFindOrganizeChain(c, target, chain)) return true;
        chain.RemoveAt(chain.Count - 1);
        return false;
    }

    private void ExpandOrganizeAncestors(IReadOnlyList<OrganizeNode> chain)
    {
        for (int i = 0; i < chain.Count - 1; i++)
        {
            chain[i].Expand();
            EnsureDirectFilesMaterialized(chain[i]);
        }
    }

    private void ExpandRevealedTarget(OrganizeNode target)
    {
        if (!target.CanExpand) return;
        if (!target.ChildrenLoaded)
            Materialize(target, FolderOrganize.MaxMaterializePerNode, null, autoExpand: true);
        else
            target.Expand();
        EnsureDirectFilesMaterialized(target);
        if (target.Children.Count > 0 && !target.IsExpanded)
            target.Expand();
    }

    private OrganizeRevealResult SelectOrganizeRow(OrganizeNode node, bool alreadyInCurrentView = false)
    {
        if (!alreadyInCurrentView)
        {
            if (HasTreeFilter && node.CanExpand) _filterExpandedNodes.Add(node);
            // 关键：跳过 RestoreOrganizeViewport，彻底根除「跳转完瞬间被旧滚动条位置拉回画面外」的 Bug！
            RefreshOrganizeRowsCore(null, null, skipViewportRestore: true);
            if (HasTreeFilter && !_organizeRows.Contains(node))
            {
                _organizeColorFilter = null;
                _classifyView.Category = null;
                _classifyView.Search = "";
                RestoreTreeControls();
                _filterExpandedNodes.Clear();
                RefreshOrganizeRowsCore(null, null, skipViewportRestore: true);
            }
        }
        if (!_organizeRows.Contains(node))
            return new OrganizeRevealResult(OrganizeRevealKind.Partial, node);
        if (_lastJumpNode != null && !ReferenceEquals(_lastJumpNode, node))
            _lastJumpNode.IsJumpHighlighted = false;
        node.IsJumpHighlighted = true;
        _lastJumpNode = node;
        OrganizeGrid.SelectedItem = node;
        ScrollOrganizeRowIntoCenterAndSpotlight(node);
        OrganizeGrid.Focus();
        return new OrganizeRevealResult(OrganizeRevealKind.Located, node);
    }

    private void ScrollOrganizeRowIntoCenterAndSpotlight(OrganizeNode node)
    {
        if (OrganizeGrid == null) return;
        OrganizeGrid.UpdateLayout();
        OrganizeGrid.ScrollIntoView(node);
        OrganizeGrid.UpdateLayout();

        OrganizeGrid.Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Loaded, new Action(() =>
        {
            if (OrganizeGrid == null || !_organizeRows.Contains(node)) return;
            OrganizeGrid.ScrollIntoView(node);
            OrganizeGrid.UpdateLayout();

            var sv = FindScrollViewer(OrganizeGrid);
            if (OrganizeGrid.ItemContainerGenerator.ContainerFromItem(node) is DataGridRow row && row.IsVisible)
            {
                if (sv != null && OrganizeGrid.ActualHeight > 0 && row.ActualHeight > 0)
                {
                    double rowTopInGrid = row.TransformToAncestor(OrganizeGrid).Transform(new Point(0, 0)).Y;
                    double desiredTop = Math.Max(42.0, (OrganizeGrid.ActualHeight - row.ActualHeight) * 0.40);
                    double delta = rowTopInGrid - desiredTop;
                    if (Math.Abs(delta) > 8.0)
                    {
                        double targetOffset = Math.Clamp(sv.VerticalOffset + delta, 0.0, sv.ScrollableHeight);
                        sv.ScrollToVerticalOffset(targetOffset);
                        OrganizeGrid.UpdateLayout();
                    }
                }
            }
        }));
    }

    private void OrganizeGrid_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (OrganizeGrid == null) return;
        if (_lastJumpNode != null && !ReferenceEquals(OrganizeGrid.SelectedItem, _lastJumpNode))
        {
            _lastJumpNode.IsJumpHighlighted = false;
            _lastJumpNode = null;
        }
    }

    private static string OrganizeNormalizePath(string? path) => (path ?? "").TrimEnd('\\');

    private static bool OrganizePathIsSame(string? a, string? b) =>
        string.Equals(OrganizeNormalizePath(a), OrganizeNormalizePath(b), StringComparison.OrdinalIgnoreCase);

    private static bool OrganizePathIsUnder(string? path, string? ancestor)
    {
        string p = OrganizeNormalizePath(path);
        string a = OrganizeNormalizePath(ancestor);
        if (p.Length == 0 || a.Length == 0) return false;
        if (string.Equals(p, a, StringComparison.OrdinalIgnoreCase)) return true;
        return p.Length > a.Length && p[a.Length] == '\\'
            && p.StartsWith(a, StringComparison.OrdinalIgnoreCase);
    }

    private void OrganizePurpose_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement { DataContext: OrganizeNode node } || node.IsClassifyGroupHeader) return;
        e.Handled = true;
        ShowOrganizeItemDetail(node);
    }

    /// <summary>双击一行 = 就地展开/收起这个文件夹（纯文件目录展开文件列表，不换视图、不触发识别）。</summary>
    private void OrganizeGrid_MouseDoubleClick(object sender, MouseButtonEventArgs e)
    {
        if (e.OriginalSource is DependencyObject source && Ancestor<Button>(source) != null) return;
        if ((sender as DataGrid)?.SelectedItem is not OrganizeNode n || n.IsClassifyGroupHeader) return;
        HydratePartialCacheDirIfNeeded(n);
        if (n.CanExpand) ToggleOrganize(n);
        else if (n.CanViewFiles) n.ToggleFiles();
    }

    // ==================== 待确认筛选（页面上已无入口） ====================
    // 「未识别」胶囊按钮已从页头移除：用户看不到、也点不到这个筛选。
    // 视图筛选本身留在 RefreshOrganizeRows 里（祖先 + 命中集合），它只是视图、不改任何展开状态，
    // 也是「筛选不会篡改展开状态 / 不留孤儿行」那一组回归检查的对象。

    private void OrganizeFilter_Click(object sender, RoutedEventArgs e)
    {
        // 筛选**只是视图**：这里一次都不碰 IsExpanded。
        // 以前打开筛选会把所有已材料化的节点全部展开、关掉又不收回，
        // 等于悄悄改掉了用户（和首屏）的展开状态 —— 那是错的。
        _organizePendingOnly = !_organizePendingOnly;
        RefreshOrganizeRows();
        ShowOrganizeState(_organizePendingOnly && _organizeRows.Count == 0
            ? OrganizeStateKind.AllDone
            : OrganizeStateKind.None);
    }

    // ==================== 右键菜单 / 打开 ====================

    private void OrganizeGrid_PreviewRightDown(object sender, MouseButtonEventArgs e)
    {
        _organizeMenuNode = null;
        OrganizeGrid.ContextMenu.ClearValue(ContextMenu.PlacementTargetProperty);
        OrganizeGrid.ContextMenu.ClearValue(ContextMenu.PlacementProperty);
        if (e.OriginalSource is not DependencyObject src) return;
        var row = Ancestor<DataGridRow>(src);
        if (row?.Item is OrganizeNode n) _organizeMenuNode = n;
        else if ((e.OriginalSource as FrameworkElement)?.DataContext is OrganizeNode d) _organizeMenuNode = d;
    }

    private void OrganizeMenu_Opened(object sender, RoutedEventArgs e)
    {
        var n = _organizeMenuNode;
        bool isReal = n != null && !n.IsClassifyGroupHeader;
        if (OrgCtxDetail != null) OrgCtxDetail.IsEnabled = isReal;
        if (OrgCtxOpen != null) OrgCtxOpen.IsEnabled = isReal;
        if (OrgCtxCopy != null) OrgCtxCopy.IsEnabled = isReal;
        if (OrgCtxKeep != null)
        {
            OrgCtxKeep.IsEnabled = isReal;
            var action = GetWhitelistAction(isReal ? n!.FullPath : null);
            OrgCtxKeep.Header = action.Label;
            OrgCtxKeep.ToolTip = action.Tip;
        }
    }

    private void OrganizeDetail_Click(object sender, RoutedEventArgs e)
    {
        var node = _organizeMenuNode ?? (OrganizeGrid?.SelectedItem as OrganizeNode);
        if (node != null && !node.IsClassifyGroupHeader)
            ShowOrganizeItemDetail(node);
    }

    private void OrganizeToggleKeep_Click(object sender, RoutedEventArgs e)
    {
        var node = _organizeMenuNode ?? (OrganizeGrid?.SelectedItem as OrganizeNode);
        if (node != null && !node.IsClassifyGroupHeader)
            ToggleKeepForPath(node.FullPath, node.DisplayName);
    }

    private void OrganizeOpen_Click(object sender, RoutedEventArgs e)
    {
        var node = _organizeMenuNode
            ?? (sender as FrameworkElement)?.Tag as OrganizeNode
            ?? (sender as FrameworkElement)?.DataContext as OrganizeNode;
        if (node != null) RevealOrganize(node);
    }

    /// <summary>只打开真实目录（<see cref="ShellReveal"/>），**不执行**里面的任何程序。</summary>
    private void RevealOrganize(OrganizeNode node)
    {
        var r = ShellReveal.Reveal(node.FullPath);
        if (r.Ok) return;
        if (r.Kind == RevealKind.NoPath) return;
        SetOrganizeNote(r.Message);
        AppLog.Info("Organize", $"reveal {r.Kind} for {LogRedactor.ScrubPath(r.Target)}");
    }

    private void OrganizeCopyPath_Click(object sender, RoutedEventArgs e)
    {
        var node = _organizeMenuNode;
        if (node == null) return;
        try
        {
            Clipboard.SetText(node.FullPath);
            SetOrganizeNote(Loc.CopyPath);
        }
        catch (Exception ex)
        {
            // 剪贴板被别的进程占用：只记日志，不打断
            AppLog.Record("Organize", ex, "copy path");
        }
    }
}
