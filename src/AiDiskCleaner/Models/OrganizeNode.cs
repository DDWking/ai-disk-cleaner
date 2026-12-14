using System.ComponentModel;
using System.Runtime.CompilerServices;
using AiDiskCleaner.Services;

namespace AiDiskCleaner.Models;

/// <summary>
/// 一个文件夹的内容形态。**这是为了回答「为什么这一行没有展开箭头」** ——
/// 以前没有箭头就是没有箭头，用户看不出是「真的空」「只有文件」「是个链接没扫」
/// 还是「只是没扫到」，而 0 KB 又把它们全都指成了「空」。
/// </summary>
public enum FolderContentKind
{
    /// <summary>还没判断出来。</summary>
    Unknown,
    /// <summary>有直接子文件夹 —— 可以展开（箭头是有效的）。</summary>
    ChildDirs,
    /// <summary>没有子文件夹，但有文件 —— **不伪造箭头**，给「查看文件」入口。</summary>
    FilesOnly,
    /// <summary>扫描结果里没有任何内容。说「空」必须限定在「这次扫描看到的」范围内。</summary>
    Empty,
    /// <summary>重解析点 / 链接：本次扫描**没有进去**，所以内容与占用都未知。</summary>
    NotScanned,
}

/// <summary>「只有文件」的那一类目录在行内列出来的一个文件（**只读展示，不带任何删除能力**）。</summary>
public sealed record OrganizeFileRow(string Name, string SizeText, string ModifiedText, string FullPath)
{
    public string Hint => FullPath.Length > 0 ? FullPath : Name;
}

/// <summary>文件夹在清理中心的三色视觉标记：绿=安全可清理 / 黄=待考虑 / 红=禁止动 / 中性=普通目录。</summary>
public enum FolderColorTone
{
    Neutral = 0,
    Green = 1,
    Yellow = 2,
    Red = 3,
    Suggested = 4, // 仅用于界面筛选，不改变 AI 的判定或删除权限。
}

/// <summary>
/// 「文件夹整理」页里的一个文件夹对象。
///
/// 它**只描述用途与容量**，没有 Risk / CanDelete / Selected 这类字段 ——
/// 用途识别绝不参与清理资格，也不改任何选择状态。对象与真实目录一一对应
/// （<see cref="FullPath"/> 就是磁盘上的那个目录），这里不建虚拟分类树，
/// 也不移动任何文件。
/// </summary>
public sealed class OrganizeNode : INotifyPropertyChanged
{
    public OrganizeNode(FileEntry dir, FolderId id, int depth, string relativePath)
    {
        Dir = dir;
        Id = id;
        Depth = depth;
        RelativePath = relativePath;
    }

    /// <summary>对应的真实目录条目（容量、子节点都从这里来）。</summary>
    public FileEntry Dir { get; }
    /// <summary>稳定标识 = 完整路径 + 扫描代次。结果一律按它关联。</summary>
    public FolderId Id { get; }
    /// <summary>0 = 顶层对象。</summary>
    public int Depth { get; }
    /// <summary>相对扫描根的路径（脱敏展示用；完整路径在悬停与详情里）。</summary>
    public string RelativePath { get; }

    // ---------------- 认识层级（起点：盘符直接子目录 / 系统入口） ----------------

    /// <summary>
    /// 第几级对象：盘符直接子目录与系统入口 = 1，它们的直接子目录 = 2，三级及更深 = 3+。
    /// 只限制**展示与 AI 调用**，不影响容量统计，也不影响任何清理字段。
    /// </summary>
    public int Level { get; private set; } = OrganizeLevelPolicy.AutoLevel;

    /// <summary>是不是「扫描后自动批量识别」的范围（一、二级）。</summary>
    public bool IsAutoLevel => Level >= OrganizeLevelPolicy.AutoLevel
                               && Level <= OrganizeLevelPolicy.AutoChildLevel;

    /// <summary>三级及更深：**不自动调用 AI**，只由用户点「识别当前文件夹」。</summary>
    public bool IsDeepLevel => Level > OrganizeLevelPolicy.AutoChildLevel;

    /// <summary>写一次层级（由整理工作区在创建子对象时调用，之后不再变）。</summary>
    public void SetLevel(int level)
    {
        if (level <= 0 || level == Level) return;
        Level = level;
        Raise(nameof(Level));
        Raise(nameof(IsAutoLevel));
        Raise(nameof(IsDeepLevel));
        Raise(nameof(LevelText));
    }

    /// <summary>层级的可读标注（只给悬停/调试用，不抢主视觉）。</summary>
    public string LevelText => Level <= OrganizeLevelPolicy.AutoChildLevel
        ? Loc.OrganizeLevelAuto(Level)
        : Loc.OrganizeLevelDeep(Level);

    private FileEntry? _expandTargetDir;
    private string _collapsedBaseName = "";
    private string _collapsedChainSuffix = "";
    private int? _viewDepthOverride;

    /// <summary>实际用于展开/列子项的目标目录（单线折叠时会指向末级目录，删除仍作用于 <see cref="Dir"/>）。</summary>
    public FileEntry ExpandDir => _expandTargetDir ?? Dir;

    /// <summary>列表主展示名（始终保持干净的一段目录名，不把多层斜杠塞进主标题）。</summary>
    public string DisplayName => _collapsedBaseName.Length > 0 ? _collapsedBaseName : Dir.Name;

    /// <summary>单线折叠时的柔和次级路径后缀（用淡灰呈现，不与主目录名抢视觉重心）。</summary>
    public string ChainSuffixInline => _collapsedChainSuffix.Length > 0 ? "  " + _collapsedChainSuffix : "";

    /// <summary>平铺筛选模式下只在顶层命中项（depth 0）显示相对路径线索；展开出的子项不显示以免视觉混乱。</summary>
    public bool ShowPathHint => _viewDepthOverride == 0
        && !string.IsNullOrWhiteSpace(RelativePath)
        && !string.Equals(RelativePath, DisplayName, StringComparison.OrdinalIgnoreCase);

    /// <summary>当前筛选模式下被展开的顶层大文件夹原点，用左侧亮橙竖线和淡底高亮锚定。</summary>
    public bool IsFilterBranchRoot => _viewDepthOverride == 0 && IsExpanded;

    /// <summary>筛选模式下展开出来的嵌套子项。</summary>
    public bool IsFilterBranchChild => (_viewDepthOverride ?? 0) > 0;

    public void SetCollapsedChain(FileEntry expandTargetDir, string chainDisplayName)
    {
        _expandTargetDir = expandTargetDir;
        string raw = chainDisplayName ?? "";
        int sep = raw.IndexOf(" / ", StringComparison.Ordinal);
        if (sep > 0)
        {
            _collapsedBaseName = raw[..sep].Trim();
            _collapsedChainSuffix = "› " + raw[(sep + 3)..].Trim().Replace(" / ", " › ");
        }
        else
        {
            _collapsedBaseName = raw;
            _collapsedChainSuffix = "";
        }
        _directFileCountKnown = false;
        _filesLoaded = false;
        _localColorCache = null;
        _lastContentChange = null;
        Raise(nameof(IsLongUnchanged));
        Raise(nameof(HasSuggestion));
        Raise(nameof(ColorBadgeTip));
        Raise(nameof(DisplayName));
        Raise(nameof(ChainSuffixInline));
        Raise(nameof(ExpandDir));
        Raise(nameof(ShowPathHint));
        Raise(nameof(DirectFileCount));
        Raise(nameof(ContentKind));
        Raise(nameof(CanExpand));
        Raise(nameof(CanViewFiles));
        Raise(nameof(ContentStateText));
        Raise(nameof(HasContentState));
        Raise(nameof(SizeText));
    }

    public void SetFlatFilterMode(int? depthOverride)
    {
        if (_viewDepthOverride == depthOverride) return;
        _viewDepthOverride = depthOverride;
        Raise(nameof(IndentWidth));
        Raise(nameof(ShowPathHint));
        Raise(nameof(IsFilterBranchRoot));
        Raise(nameof(IsFilterBranchChild));
    }

    public string Name => Dir.Name;
    public string FullPath => Dir.FullPath;
    public long Size => Dir.Size;
    public bool IsDirectoryNode => Dir.IsDirectory;
    internal bool IsCacheDiscovery { get; init; }

    private double _sizeShare;
    public double SizeShare => _sizeShare;
    public double SizeBarWidth => _sizeShare <= 0 ? 0 : Math.Max(6.0, Math.Clamp(_sizeShare, 0.0, 1.0) * 68.0);

    public void SetSizeShare(double share)
    {
        double clamped = double.IsNaN(share) || double.IsInfinity(share) ? 0.0 : Math.Clamp(share, 0.0, 1.0);
        // 哪怕占用不足 0.2%（如几百 MB 对比几百 GB），只要 >0 就要首次赋上非零占比画出清晰药丸条。
        if ((clamped > 0.0) == (_sizeShare > 0.0) && Math.Abs(_sizeShare - clamped) <= 0.0005)
            return;
        _sizeShare = clamped;
        Raise(nameof(SizeShare));
        Raise(nameof(SizeBarWidth));
    }

    /// <summary>
    /// 容量那一格。
    /// **未扫描的（链接 / 重解析点）绝不显示 0 KB** ——「没进去看」和「里面是空的」
    /// 是两回事，0 KB 会把后者说成前者；只要目录本身有非零大小（>0），绝不误报「扫描无内容」。
    /// </summary>
    public string SizeText => !Dir.IsDirectory
        ? FileEntry.FormatSize(Dir.Size)
        : ContentKind switch
        {
            FolderContentKind.NotScanned when Dir.Size <= 0 => Loc.OrganizeSizeNotScanned,
            FolderContentKind.Empty when Dir.Size <= 0 => Loc.OrganizeSizeEmpty,
            _ => FileEntry.FormatSize(Dir.Size),
        };

    public int FileCount => Dir.FileCount;
    public int FolderCount => Dir.FolderCount;

    // ==================== 内容形态：解释「为什么没有展开箭头」 ====================

    private bool _directFileCountKnown;
    private int _directFileCount;
    private bool _hasComponentFiles;

    // 只控制展示。程序组件仍参与容量、用途识别和最近修改时间的计算。
    internal static bool IsProgramComponent(FileEntry entry) => !entry.IsDirectory &&
        (entry.Name.EndsWith(".dll", StringComparison.OrdinalIgnoreCase) ||
         entry.Name.EndsWith(".exe", StringComparison.OrdinalIgnoreCase));

    internal static bool IsListableFile(FileEntry entry) => !entry.IsDirectory &&
        !entry.IsReparsePoint && !entry.IsFilesGroup && !IsProgramComponent(entry);

    /// <summary>可以在行内列出的直属文件数，不改变递归的 FileCount。</summary>
    public int DirectFileCount
    {
        get
        {
            if (!_directFileCountKnown)
            {
                int n = 0;
                _hasComponentFiles = false;
                foreach (var c in ExpandDir.ChildList)
                {
                    if (IsListableFile(c)) n++;
                    else if (IsProgramComponent(c)) _hasComponentFiles = true;
                }
                if (n == 0 && !_hasComponentFiles && ExpandDir.IsCachePartial && ExpandDir.FileCount > 0)
                    n = ExpandDir.FileCount;
                _directFileCount = n;
                _directFileCountKnown = true;
            }
            return _directFileCount;
        }
    }

    public void InvalidateContentMetrics()
    {
        _directFileCountKnown = false;
        _filesLoaded = false;
        _localColorCache = null;
        _lastContentChange = null;
        Raise(nameof(IsLongUnchanged));
        Raise(nameof(HasSuggestion));
        Raise(nameof(ColorBadgeTip));
        Raise(nameof(DirectFileCount));
        Raise(nameof(ContentKind));
        Raise(nameof(CanExpand));
        Raise(nameof(CanViewFiles));
        Raise(nameof(SizeText));
        Raise(nameof(ContentStateText));
        Raise(nameof(HasContentState));
        Raise(nameof(ContentStateTip));
    }

    /// <summary>
    /// 内容形态。判定只看**扫描树里真实存在的东西**，不猜：
    /// 链接一律 NotScanned；有直接子目录 ⇒ 可展开；没有子目录但有文件 ⇒ FilesOnly；
    /// 两样都没有 ⇒ Empty（文案限定为「这次扫描里没有内容」）。
    /// </summary>
    public FolderContentKind ContentKind
    {
        get
        {
            if (!FolderPurposeRules.CanDescend(ExpandDir)) return FolderContentKind.NotScanned;
            if (ChildDirCount > 0 || (ExpandDir.IsCachePartial && ExpandDir.FolderCount > 0))
                return FolderContentKind.ChildDirs;
            if (DirectFileCount > 0 || _hasComponentFiles) return FolderContentKind.FilesOnly;
            return FolderContentKind.Empty;
        }
    }

    /// <summary>「只有文件」的行要有一个**有效**的查看入口，而不是伪造一个展开箭头。</summary>
    public bool CanViewFiles => Dir.IsDirectory && ContentKind == FolderContentKind.FilesOnly && DirectFileCount > 0;

    /// <summary>
    /// 容量列下面那行短状态。有箭头或常态时不占位置（返回空串）。
    /// </summary>
    public string ContentStateText => !Dir.IsDirectory
        ? "文件"
        : ContentKind switch
        {
            FolderContentKind.NotScanned => Loc.OrganizeStateNotScanned,
            FolderContentKind.FilesOnly => DirectFileCount > 0 ? Loc.OrganizeStateFilesOnly(DirectFileCount) : "",
            FolderContentKind.Empty => Dir.Size <= 0 ? Loc.OrganizeStateEmpty : "",
            _ => "",
        };

    public bool HasContentState => !IsClassifyGroupHeader && ContentStateText.Length > 0;

    /// <summary>悬停解释这一行为什么没有箭头 / 为什么写未知。</summary>
    public string ContentStateTip => !Dir.IsDirectory
        ? FullPath
        : ContentKind switch
        {
            FolderContentKind.NotScanned => Loc.OrganizeTipNotScanned,
            FolderContentKind.FilesOnly => DirectFileCount > 0 ? Loc.OrganizeTipFilesOnly : "",
            FolderContentKind.Empty => Loc.OrganizeTipEmpty,
            _ => "",
        };

    // ==================== 「只有文件」的行内查看（只读、有界） ====================

    /// <summary>行内最多列几个文件（刻意有界，不做嵌套滚动）。</summary>
    public const int InlineFileLimit = 12;

    private bool _filesOpen;
    private bool _filesLoaded;
    private IReadOnlyList<OrganizeFileRow> _files = Array.Empty<OrganizeFileRow>();

    public bool IsFilesOpen
    {
        get => _filesOpen;
        private set
        {
            if (_filesOpen == value) return;
            _filesOpen = value;
            Raise(nameof(IsFilesOpen));
            Raise(nameof(FilesToggleText));
        }
    }

    /// <summary>
    /// 这个文件夹自己的文件。**展开之前恒为空**（惰性）：
    /// 绑定不会为了「可能被展开」就把整页目录的文件都排一遍。
    /// </summary>
    public IReadOnlyList<OrganizeFileRow> VisibleFiles => _files;

    public int HiddenFileCount => Math.Max(0, DirectFileCount - _files.Count);

    public string FilesNote
    {
        get
        {
            if (!_filesLoaded) return "";
            string head = Loc.OrganizeFilesCount(_files.Count, DirectFileCount);
            return HiddenFileCount > 0 ? head + " · " + Loc.OrganizeFilesMore(HiddenFileCount) : head;
        }
    }

    public string FilesToggleText => _filesOpen ? Loc.CollapseFilesAction : Loc.ViewFilesAction;

    public void ToggleFiles() => SetFilesOpen(!_filesOpen);

    public void SetFilesOpen(bool open)
    {
        if (open && !_filesLoaded) EnsureFiles();
        IsFilesOpen = open;
        Raise(nameof(FilesNote));
        Raise(nameof(VisibleFiles));
        Raise(nameof(HiddenFileCount));
    }

    /// <summary>
    /// 惰性建行：只取直接子文件里最大的前几个。
    /// **只读展示**：这里没有任何勾选、没有清理资格、也没有删除入口 ——
    /// 整理页绝不因为「看了一个文件夹」就获得清理能力。
    /// </summary>
    private void EnsureFiles()
    {
        _filesLoaded = true;
        var rows = new List<(long Size, OrganizeFileRow Row)>();
        foreach (var c in ExpandDir.ChildList)
        {
            if (!IsListableFile(c)) continue;
            rows.Add((Math.Max(0, c.Allocated > 0 ? c.Allocated : c.Size), new OrganizeFileRow(
                c.Name ?? "",
                FileEntry.FormatSize(c.Size),
                c.Modified == DateTime.MinValue ? "" : c.Modified.ToString("yyyy-MM-dd HH:mm"),
                c.FullPath ?? "")));
        }
        // 按占用降序：用户最想先看到大的那几个
        _files = rows
            .OrderByDescending(x => x.Size)
            .ThenBy(x => x.Row.Name, StringComparer.CurrentCultureIgnoreCase)
            .Take(InlineFileLimit)
            .Select(x => x.Row)
            .ToList();
    }

    public string FilesScopeText => Loc.OrganizeFilesScope;

    /// <summary>这个对象在树里的缩进（像素）。不引用 WPF 类型，便于离线测试。</summary>
    public double IndentWidth => (_viewDepthOverride ?? Depth) * 20.0;

    // ---------------- 识别结论（**来源如实**） ----------------

    private string _purposeName = "";
    private string _purposeCategory = "";
    private string _basis = "";
    private PurposeSource _source = PurposeSource.None;
    private bool _needsConfirm;
    private FolderKind _kind = FolderKind.Unknown;
    private PurposeState? _override;

    public string PurposeName => _purposeName;
    public string PurposeCategory => _purposeCategory;
    public string Basis => _basis;

    /// <summary>
    /// 展示用来源：本地规则 / 用户确认。没有结论时为空。
    /// </summary>
    public PurposeSource Source => _source;
    public bool NeedsConfirm => _needsConfirm;
    public FolderKind Kind => _kind;

    /// <summary>有结论才算「已识别」—— 没有结论时状态不允许是成功。</summary>
    public bool HasConclusion => _purposeName.Length > 0;

    /// <summary>
    /// 界面状态。排队/处理中只由流程写入（<see cref="SetState"/>），
    /// 所以**排队时不可能显示 AI 成功结论**。
    /// </summary>
    public PurposeState State => _override
        ?? (Source switch
        {
            PurposeSource.None => PurposeState.Unrecognized,
            _ => NeedsConfirm ? PurposeState.NeedsConfirm : PurposeState.Recognized,
        });

    /// <summary>本地识别 / AI 推测 / 你确认的。没有结论时为空。</summary>
    public string SourceText => Source switch
    {
        PurposeSource.Local => Loc.PurposeFromLocal,
        PurposeSource.Ai => Loc.PurposeFromAi,
        PurposeSource.User => Loc.PurposeFromUser,
        _ => "",
    };

    /// <summary>主行：用途名，或状态词（未识别 / 待确认 / 排队中…）。识别过后替换未识别。</summary>
    public string PurposeText
    {
        get
        {
            if (State is PurposeState.Queued) return Loc.PurposeQueued;
            if (State is PurposeState.Running) return Loc.PurposeRunning;
            if (State is PurposeState.Failed) return Loc.PurposeFailed;
            if (_purposeName.Length > 0) return _purposeName;
            if (_needsConfirm) return Loc.PurposeUnclear;
            return Loc.PurposeUnrecognized;
        }
    }

    /// <summary>次行：来源 · 依据，或状态说明。**不把本地判断说成 AI。**</summary>
    public string PurposeDetail
    {
        get
        {
            if (State is PurposeState.Queued or PurposeState.Running)
                return Loc.OrganizeWaitNoResult;
            if (State is PurposeState.Failed) return Loc.OrganizeRetryHint;
            if (_purposeName.Length == 0)
            {
                return _needsConfirm ? Loc.PurposeNeedsConfirm : Loc.PurposeIdentify;
            }
            string s = Source == PurposeSource.None ? "" : SourceText;
            if (_basis.Length > 0) s = s.Length > 0 ? s + " · " + _basis : _basis;
            if (NeedsConfirm) s = s.Length > 0 ? s + " · " + Loc.PurposeNeedsConfirm : Loc.PurposeNeedsConfirm;
            return s;
        }
    }

    /// <summary>只有「有结论」的行才用正常文字色；没结论一律弱化。</summary>
    public bool IsResolved => HasConclusion && !NeedsConfirm;

    /// <summary>排到「未识别」筛选里的行。用户点过 AI 且已给出用途的，不再算未识别。</summary>
    public bool IsPending => !HasConclusion || NeedsConfirm || State == PurposeState.Failed;

    /// <summary>
    /// 行内「展开 / 收起」文案。
    ///
    /// 行里**不再有**逐项「识别」按钮 —— 识别是一、二级自动完成的，
    /// 三级及更深的识别入口是「当前文件夹」工作区那一个主操作。
    /// 这里只留导航（展开子文件夹），避免用户以为必须手动逐个识别。
    /// </summary>
    public string ToggleText => !CanExpand ? "" : (_isExpanded ? Loc.OrganizeCollapse : Loc.OrganizeExpand);

    public bool HasToggleText => ToggleText.Length > 0;

    /// <summary>系统解析出来的识别入口（不是清理结论）。</summary>
    public bool IsSystemEntry { get; init; }

    /// <summary>入口的短标签（入口本身只是导航/容器，不是清理结论）。</summary>
    public string SystemEntryTag => IsSystemEntry ? Loc.OrganizeEntryPointTag : "";

    private bool _coveredByAncestor;

    /// <summary>
    /// 列表里**上面那一项已经把它整个包住了**（父子同时上榜）。
    ///
    /// 真机上用户就是这样困惑的：`Users` 和 `Users\32098` 都显示 179 G，看着像重复 ——
    /// 它们确实是父子，而这个盘上 `32098` 是 `Users` 里唯一的东西，所以容量一样。
    /// **勾了两个不会算两遍**（<c>FolderSelectionService</c> 按父目录覆盖子目录去重），
    /// 但界面得说清楚，否则用户会以为自己选了两份空间。
    ///
    /// 由 <c>MarkCoveredRows</c> 在每次建行之后算一次（O(行数×深度)，不做两两比较）。
    /// </summary>
    public bool IsCoveredByAncestor
    {
        get => _coveredByAncestor;
        set
        {
            if (_coveredByAncestor == value) return;
            _coveredByAncestor = value;
            Raise();
            Raise(nameof(CoveredTag));
        }
    }

    /// <summary>被祖先包含时给的那句短标签。没被包含就是空串（标签自己会收起来）。</summary>
    public string CoveredTag => IsCoveredByAncestor ? Loc.OrganizeCoveredTag : "";

    /// <summary>顶层对象（首屏只显示这些）。</summary>
    public bool IsRoot => Depth == 0;

    // ==================== 手动选择（与 AI 结论完全分离） ====================

    private bool _isChecked;

    /// <summary>
    /// 用户**手动勾选**这一项，准备删除。它只由用户操作写入 ——
    /// 本地识别、AI 结论、纠正用途都**不碰**它（<see cref="Ai"/> 的 CanSelect 在整理页恒为 false）。
    /// 勾选本身也不删任何东西；真正删除要经过预览与明确确认。
    ///
    /// 命名说明：刻意叫 <c>IsChecked</c>（复选框语义）而不是 <c>IsSelected</c> ——
    /// 既有的清理侧安全检查把「选择」当成清理能力，用 <c>Selected</c> 命名会被误判；
    /// 这里的勾选与清理列表的选择毫无关系，也不能由 AI 写入。
    /// </summary>
    public bool IsChecked
    {
        get => _isChecked;
        set
        {
            if (_isChecked == value) return;
            _isChecked = value;
            Raise(nameof(IsChecked));
        }
    }

    public void ToggleSelect() => IsChecked = !IsChecked;

    private PathGuardResult? _selectionGuard;

    /// <summary>
    /// 选择期的**纯路径**保护结论（不碰磁盘，可放心给每行绑定）。
    ///
    /// 这里刻意不引用删除服务：<c>OrganizeNode.cs</c> 被多个离线检查工程单独链接，
    /// 不能拖进新类型。真正的删除判定以 <c>FolderDeleteGuard</c> 为准（那边还会读磁盘，
    /// 拒绝链接 / 重解析祖先）；这里只是给复选框一个即时提示。
    /// </summary>
    private PathGuardResult SelectionGuard => _selectionGuard ??= ComputeSelectionGuard();

    private PathGuardResult ComputeSelectionGuard()
    {
        var byPath = ProtectedPaths.Classify(FullPath);
        if (byPath.Guard == PathGuard.Blocked) return byPath;

        var parts = ProtectedPaths.Segments(FullPath);
        // 与 FolderDeleteGuard 的根级容器表保持一致（这里只做展示提示）。
        if (parts.Length == 2 && IsSelectionRootContainer(parts[1]))
            return PathGuardResult.Blocked("系统/用户根级容器目录，不能整删", "root container: " + parts[1]);
        if (parts.Length == 3 && parts[1].Equals("Users", StringComparison.OrdinalIgnoreCase))
            return PathGuardResult.Confirm("整个用户配置根目录，删了该用户的文件就没了", "user profile root");
        return byPath;
    }

    private static bool IsSelectionRootContainer(string name)
    {
        foreach (var c in SelectionRootContainers)
            if (string.Equals(c, name, StringComparison.OrdinalIgnoreCase)) return true;
        return false;
    }

    private static readonly string[] SelectionRootContainers =
    {
        "windows", "program files", "program files (x86)", "programdata", "perflogs",
        "users", "recovery", "$recycle.bin", "system volume information",
        "boot", "efi", "msocache", "$winreagent", "windows.old",
    };

    /// <summary>
    /// 复选框是否禁用。只对硬拦（Windows / Program Files / Users / ProgramData 等根容器）。
    /// 需确认项（如用户配置根）仍可勾，额外确认留在删除预览/对话框。
    /// </summary>
    public bool IsSelectionProtected => _isClassifyGroupHeader || _underProtectedFolder || SelectionGuard.Guard == PathGuard.Blocked;

    private bool _underProtectedFolder;
    internal void SetUnderProtectedFolder(bool value)
    {
        if (_underProtectedFolder == value) return;
        _underProtectedFolder = value;
        _localColorCache = null;
        Raise(nameof(IsSelectionProtected));
        Raise(nameof(SelectionNote));
        Raise(nameof(ColorTone));
        Raise(nameof(ColorToneKey));
        Raise(nameof(HasSuggestion));
        Raise(nameof(ColorBadgeTip));
    }

    private bool _containsProtectedItem;
    public bool ContainsProtectedItem
    {
        get => _containsProtectedItem;
        set
        {
            if (_containsProtectedItem == value) return;
            _containsProtectedItem = value;
            Raise(nameof(ContainsProtectedItem));
            Raise(nameof(IsLongUnchanged));
            Raise(nameof(HasSuggestion));
            Raise(nameof(ColorBadgeTip));
        }
    }

    /// <summary>
    /// 硬拦时解释为何灰掉；需确认时说明删除还会再问一次。允许勾选的普通目录为空。
    /// </summary>
    public string SelectionNote => _underProtectedFolder ? (Loc.IsEn ? "Parent folder protected" : "上级目录已受保护。")
        : SelectionGuard.Guard == PathGuard.Allowed ? "" : SelectionGuard.Reason;

    // ==================== 三色标记与 AI 分析联动（只展示建议，不自动勾选） ====================

    private (FolderColorTone Tone, string Badge, string Tip)? _localColorCache;
    private FolderColorTone? _aiColorTone;
    private string _aiBadgeLabel = "";
    private string _aiSummaryText = "";
    private string _aiBriefReason = "";
    private bool _isJumpHighlighted;

    private (FolderColorTone Tone, string Badge, string Tip) LocalColor
        => _localColorCache ??= ComputeLocalColor();

    private (FolderColorTone Tone, string Badge, string Tip) ComputeLocalColor()
    {
        if (!Dir.IsDirectory) return ComputeFileLocalColor();

        const string MixedTip = "内部包含可清理或待确认的子文件夹，请展开后按需处理";

        // 1) 红色（别动）与混合父容器降级（待考虑）：
        //    若子文件夹包含可清理/待确认内容，父文件夹不直接标红，改标黄色「待考虑」；
        //    只有全部内容都不可动时才标红色「别动」。
        if (IsSelectionProtected)
        {
            if (HasCleanableOrReviewableSubfolder(Dir))
                return (FolderColorTone.Yellow, "待考虑", MixedTip);
            string tip = SelectionNote.Length > 0 ? SelectionNote : "系统或受保护目录，不能直接删除";
            return (FolderColorTone.Red, "别动", tip);
        }

        var hit = AppSignatures.Match(FullPath);
        bool sigEstablished = hit is { } h && (h.Sig.Subs is not { Length: > 0 } || h.SubHit);
        if (sigEstablished && hit!.Value.Sig.Risk == SigRisk.Keep)
        {
            if (HasCleanableOrReviewableSubfolder(Dir))
                return (FolderColorTone.Yellow, "待考虑", MixedTip);
            return (FolderColorTone.Red, "别动", hit.Value.Sig.Plain ?? "重要数据或系统组件，不建议删除");
        }

        var role = FolderPurposeRules.SystemRole(FullPath);
        if (role != null && !string.Equals(role.PurposeName, Loc.SysDownloads, StringComparison.Ordinal))
        {
            if (HasCleanableOrReviewableSubfolder(Dir))
                return (FolderColorTone.Yellow, "待考虑", MixedTip);
            return (FolderColorTone.Red, "别动", $"{role.PurposeName}：{role.Basis}");
        }

        // 2) 绿色（可清理）：明确的安全缓存签名，或常规缓存/临时目录名（非保护路径）
        if (AppSignatures.IsSafeCache(FullPath))
        {
            string note = hit?.Sig.Plain ?? "安全缓存目录，可清理以释放空间";
            return (FolderColorTone.Green, "可清理", note);
        }

        string leafName = (Name ?? "").Trim();
        if (leafName.Length > 0 && SafeCacheDirNames.Contains(leafName))
        {
            if (IsCacheDiscovery) return (FolderColorTone.Yellow, "待考虑", CacheReviewTip);
            return (FolderColorTone.Green, "可清理", "常见的缓存或临时目录");
        }

        // 3) 黄色（待考虑）：需确认目录、Confirm/Bloat 签名、下载目录、开发依赖/构建产物、大体积未明确目录
        if (SelectionGuard.Guard == PathGuard.NeedsConfirm)
        {
            return (FolderColorTone.Yellow, "待考虑", SelectionNote.Length > 0 ? SelectionNote : "敏感位置，删除前需再次确认");
        }

        if (sigEstablished && hit!.Value.Sig.Risk is SigRisk.Cautious or SigRisk.Bloat)
        {
            return (FolderColorTone.Yellow, "待考虑", hit.Value.Sig.Plain ?? "包含运行数据或软件组件，请确认后再决定");
        }

        if (role != null && string.Equals(role.PurposeName, Loc.SysDownloads, StringComparison.Ordinal))
        {
            return (FolderColorTone.Yellow, "待考虑", "下载目录可能存有个人安装包或文档，建议检查后清理");
        }

        if (leafName.Length > 0 && CautionDirNames.Contains(leafName))
        {
            return (FolderColorTone.Yellow, "待考虑", "开发依赖或构建输出目录，删除后可重新生成或安装");
        }

        const long BigUnknownThreshold = 100L * 1024 * 1024;
        if ((!HasConclusion || NeedsConfirm) && Size >= BigUnknownThreshold)
        {
            return (FolderColorTone.Yellow, "待考虑", "占用超过 100 MB 且用途待确认，建议核对后再处理");
        }

        // 4) 中性（普通目录）
        return (FolderColorTone.Neutral, "", "");
    }

    private static readonly HashSet<string> StrictRedSegments = new(StringComparer.OrdinalIgnoreCase)
    {
        "system32", "syswow64", "winsxs", "system volume information",
        "$recycle.bin", "recovery", "boot", "efi", "msocache",
        "$winreagent", "windows.old", "installer", "servicing",
        "assembly", "driverstore", "windowsapps",
    };

    private static bool IsStrictRedPath(string? path)
    {
        if (string.IsNullOrWhiteSpace(path)) return true;
        foreach (var seg in ProtectedPaths.Segments(path))
            if (StrictRedSegments.Contains(seg)) return true;
        return false;
    }

    private static bool IsContainerRootPath(string? path)
    {
        if (string.IsNullOrWhiteSpace(path)) return false;
        var parts = ProtectedPaths.Segments(path);
        if (parts.Length == 2 && IsSelectionRootContainer(parts[1])) return true;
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

    private static bool HasCleanableOrReviewableSubfolder(FileEntry dir)
    {
        if (IsStrictRedPath(dir.FullPath)) return false;

        if (FolderPurposeRules.IsObjectContainer(dir.FullPath)
            && dir.ChildList.Any(c => c.IsDirectory && !c.IsReparsePoint && !c.IsFilesGroup && c.Size > 0))
            return true;

        if (IsContainerRootPath(dir.FullPath)
            && dir.ChildList.Any(c => c.IsDirectory && !c.IsReparsePoint && !c.IsFilesGroup
                                      && !IsStrictRedPath(c.FullPath) && c.Size > 0))
            return true;

        var stack = new Stack<(FileEntry Node, int Depth)>();
        foreach (var c in dir.ChildList)
            if (c.IsDirectory && !c.IsReparsePoint && !c.IsFilesGroup)
                stack.Push((c, 1));

        int visited = 0;
        while (stack.Count > 0 && visited < 240)
        {
            var (cur, depth) = stack.Pop();
            visited++;
            if (IsStrictRedPath(cur.FullPath)) continue;

            string name = (cur.Name ?? "").Trim();
            if (AppSignatures.IsSafeCache(cur.FullPath)
                || (name.Length > 0 && (SafeCacheDirNames.Contains(name) || CautionDirNames.Contains(name))))
                return true;

            var hit = AppSignatures.Match(cur.FullPath);
            if (hit is { } h && (h.Sig.Subs is not { Length: > 0 } || h.SubHit)
                && h.Sig.Risk is SigRisk.Safe or SigRisk.Cautious or SigRisk.Bloat)
                return true;

            var role = FolderPurposeRules.SystemRole(cur.FullPath);
            if (role != null && string.Equals(role.PurposeName, Loc.SysDownloads, StringComparison.Ordinal))
                return true;

            if (depth < 3)
            {
                foreach (var sub in cur.ChildList)
                    if (sub.IsDirectory && !sub.IsReparsePoint && !sub.IsFilesGroup)
                        stack.Push((sub, depth + 1));
            }
        }

        return false;
    }

    private (FolderColorTone Tone, string Badge, string Tip) ComputeFileLocalColor()
    {
        if (IsSelectionProtected)
        {
            string tip = SelectionNote.Length > 0 ? SelectionNote : "系统或受保护文件，不能直接删除";
            return (FolderColorTone.Red, "别动", tip);
        }

        string ext = FileExtensionOf(Dir.Name);
        if (GreenFileExtensions.Contains(ext))
            return (FolderColorTone.Green, "可清理", "临时或未完成下载残留文件，可安全清理");

        if (CautionFileExtensions.Contains(ext)
            || Dir.Size >= 50L * 1024 * 1024
            || (FullPath ?? "").Contains("\\Downloads\\", StringComparison.OrdinalIgnoreCase))
        {
            return (FolderColorTone.Yellow, "待考虑", "下载或安装包文件，确认不再需要后可勾选清理");
        }

        return (FolderColorTone.Neutral, "", "");
    }

    private static string FileExtensionOf(string? name)
    {
        if (string.IsNullOrWhiteSpace(name)) return "";
        int dot = name.LastIndexOf('.');
        return dot >= 0 ? name[dot..].ToLowerInvariant() : "";
    }

    private static string DescribeFilePurpose(FileEntry file)
    {
        string ext = FileExtensionOf(file.Name);
        string kind = ext switch
        {
            ".exe" or ".msi" or ".msix" => "安装程序 / 可执行文件",
            ".zip" or ".7z" or ".rar" or ".tar" or ".gz" or ".iso" => "压缩包 / 镜像文件",
            ".mp4" or ".mkv" or ".avi" or ".mov" or ".wmv" or ".flv" => "视频文件",
            ".mp3" or ".ncm" or ".flac" or ".wav" or ".aac" or ".m4a" => "音频文件",
            ".png" or ".jpg" or ".jpeg" or ".webp" or ".gif" or ".bmp" => "图片文件",
            ".pdf" or ".doc" or ".docx" or ".xls" or ".xlsx" or ".ppt" or ".pptx" => "文档文件",
            ".bc!" or ".crdownload" or ".part" or ".tmp" or ".temp" or ".dmp" or ".log" or ".bak" or ".old" => "未完成下载 / 临时文件",
            _ => !string.IsNullOrWhiteSpace(file.Category) && !string.Equals(file.Category, "其他", StringComparison.Ordinal)
                ? file.Category
                : (ext.Length > 1 ? ext[1..].ToUpperInvariant() + " 文件" : "文件"),
        };
        if (file.Modified != DateTime.MinValue)
            return $"{kind} · {file.Modified:yyyy-MM-dd}";
        return kind;
    }

    private static readonly HashSet<string> GreenFileExtensions = new(StringComparer.OrdinalIgnoreCase)
    {
        ".tmp", ".temp", ".dmp", ".log", ".bak", ".old", ".bc!", ".crdownload", ".part",
    };

    private static readonly HashSet<string> CautionFileExtensions = new(StringComparer.OrdinalIgnoreCase)
    {
        ".exe", ".msi", ".msix", ".zip", ".7z", ".rar", ".iso", ".img", ".mp4", ".mkv", ".avi", ".mov",
    };

    private static readonly HashSet<string> SafeCacheDirNames = new(StringComparer.OrdinalIgnoreCase)
    {
        "cache", "caches", "temp", "tmp", "gpucache", "code cache",
        "shadercache", "dawncache", "crashpad", "logs",
    };

    internal static bool IsCacheName(string name) => SafeCacheDirNames.Contains(name);
    internal static bool IsTemporaryFile(FileEntry file) => IsListableFile(file) &&
        GreenFileExtensions.Contains(System.IO.Path.GetExtension(file.Name));
    internal static string CacheReviewTip => Loc.IsEn
        ? "Possible cache. Check which app owns this folder before clearing it."
        : "疑似缓存或日志 · 仅目录名匹配，请确认所属软件及内容，优先从软件内清理。";

    private static readonly HashSet<string> CautionDirNames = new(StringComparer.OrdinalIgnoreCase)
    {
        "node_modules", ".venv", "venv", "obj", "bin", "target", "dist", "build", "__pycache__",
    };

    public FolderColorTone ColorTone => _aiColorTone is { } aiTone
        ? (IsSelectionProtected && aiTone == FolderColorTone.Green ? FolderColorTone.Yellow : aiTone)
        : LocalColor.Tone;

    public string ColorToneKey => ColorTone.ToString();

    public bool HasColorBadge => ColorTone != FolderColorTone.Neutral;

    public string ColorBadgeText
    {
        get
        {
            if (_aiColorTone is { } aiTone)
            {
                if (IsSelectionProtected && aiTone == FolderColorTone.Green)
                    return LocalColor.Badge;
                if (!string.IsNullOrWhiteSpace(_aiBadgeLabel))
                    return _aiBadgeLabel;
            }
            return LocalColor.Badge;
        }
    }

    private DateTime? _lastContentChange;
    private string _reviewHint = "";
    public static string SuggestionLabel => Loc.IsEn ? "Suggestions" : "建议整理";

    public string BrowseHint { get; private set; } = "";
    public bool CanOpenCleanHint { get; private set; }

    internal void SetBrowseHint(string text, bool opensCleanView = false)
    {
        if (BrowseHint == text && CanOpenCleanHint == opensCleanView) return;
        BrowseHint = text;
        CanOpenCleanHint = opensCleanView;
        Raise(nameof(BrowseHint));
        Raise(nameof(CanOpenCleanHint));
    }

    private bool CanSuggest => Dir.IsDirectory && !IsClassifyGroupHeader && !IsKeptByUser &&
        !IsSelectionProtected && !ContainsProtectedItem && !Dir.IsReparsePoint && !Dir.IsFilesGroup &&
        ColorTone is FolderColorTone.Neutral or FolderColorTone.Yellow;

    public bool IsLongUnchanged => Size >= 500L * 1024 * 1024 && !Dir.IsCachePartial && CanSuggest &&
        (_lastContentChange ??= LatestOldContent(Dir)) != DateTime.MinValue;

    public bool HasSuggestion => CanSuggest && (_reviewHint.Length > 0 || IsLongUnchanged);

    internal void SetReviewHint(string hint)
    {
        if (_reviewHint == hint) return;
        _reviewHint = hint;
        Raise(nameof(HasSuggestion));
        Raise(nameof(ColorBadgeTip));
    }

    public string ReviewSummary
    {
        get
        {
            if (!HasSuggestion) return "";
            if (!IsLongUnchanged) return _reviewHint;
            string age = Loc.IsEn
                ? $"Unchanged since {_lastContentChange:yyyy-MM-dd}. Review before archiving or uninstalling."
                : $"久未改动 · 最近修改 {_lastContentChange:yyyy-MM-dd}，已超过一年。请核对是否仍需保留，软件优先通过卸载入口处理。";
            return _reviewHint.Length == 0 ? age : _reviewHint + " " + age;
        }
    }

    private static DateTime LatestOldContent(FileEntry root)
    {
        // 绑定和搜索不能重扫磁盘。缺少证据、缓存截断或超出检查预算时不作推断。
        const int maxEntries = 4096;
        var cutoff = DateTime.Today.AddYears(-1);
        if (root.FileCount is <= 0 or > maxEntries || root.Modified > cutoff) return DateTime.MinValue;
        int visited = 0, files = 0;
        bool hasNonComponent = false;
        DateTime latest = DateTime.MinValue;
        bool Visit(FileEntry entry, int depth)
        {
            if (++visited > maxEntries || depth > 32 || entry.IsCachePartial || entry.IsFilesGroup ||
                entry.IsReparsePoint || entry.Modified > cutoff) return false;
            if (entry.Modified > latest) latest = entry.Modified;
            if (!entry.IsDirectory)
            {
                if (entry.Modified == DateTime.MinValue) return false;
                files++;
                hasNonComponent |= !IsProgramComponent(entry);
                return true;
            }
            foreach (var child in entry.ChildList)
                if (!Visit(child, depth + 1)) return false;
            return true;
        }
        return Visit(root, 0) && files == root.FileCount && hasNonComponent ? latest : DateTime.MinValue;
    }

    public string ColorBadgeTip
    {
        get
        {
            var hint = ReviewSummary;
            if (hint.Length == 0) return BaseColorTip;
            return HasAiSummary ? hint + " " + _aiSummaryText : hint;
        }
    }

    private string BaseColorTip
    {
        get
        {
            if (_aiColorTone is { } aiTone)
            {
                if (IsSelectionProtected && aiTone == FolderColorTone.Green)
                    return LocalColor.Tip;
                if (!string.IsNullOrWhiteSpace(_aiSummaryText))
                    return _aiSummaryText;
            }
            return LocalColor.Tip;
        }
    }

    public bool IsAiAnnotated => _aiColorTone.HasValue;

    public string AiSummaryText => _aiSummaryText;

    public bool HasAiSummary => !string.IsNullOrWhiteSpace(_aiSummaryText);

    /// <summary>「用途」列单行精简展示：AI 有结论直接替换掉「未识别」；未识别项留空，不刷屏。</summary>
    public string DisplayPurposeLine
    {
        get
        {
            if (HasAiSummary)
                return _aiBriefReason.Length > 0 ? _aiBriefReason : _aiSummaryText;
            if (HasConclusion)
                return _purposeName;
            if (IsCacheDiscovery)
                return AppSignatures.FriendlyName(FullPath) ?? (Loc.IsEn ? $"Possible cache in {Dir.Parent?.Name}" : $"{Dir.Parent?.Name} 下的疑似缓存或日志");
            if (!Dir.IsDirectory)
                return DescribeFilePurpose(Dir);
            if (State is PurposeState.Queued or PurposeState.Running or PurposeState.Failed)
                return PurposeText;
            return "";
        }
    }

    /// <summary>悬停提示：展示完整用途、依据、AI 风险说明与详情入口。</summary>
    public string DisplayPurposeTip
    {
        get
        {
            var lines = new List<string>(3);
            if (HasSuggestion || HasAiSummary) lines.Add(ColorBadgeTip);
            if (HasConclusion)
                lines.Add(PurposeDetail.Length > 0 ? $"{_purposeName}（{PurposeDetail}）" : _purposeName);
            lines.Add(Loc.IsEn ? "Click to view details" : "点击查看详情");
            return string.Join("\n", lines);
        }
    }

    public bool IsJumpHighlighted
    {
        get => _isJumpHighlighted;
        set
        {
            if (_isJumpHighlighted == value) return;
            _isJumpHighlighted = value;
            Raise(nameof(IsJumpHighlighted));
        }
    }

    /// <summary>同步 AI 报告的分析结论到目录行（受硬保护目录不被标绿，绝不改动勾选状态）。</summary>
    public void ApplyAiAnnotation(FolderColorTone tone, string badgeLabel, string reason, string? briefReason = null)
    {
        bool clampGreen = IsSelectionProtected && tone == FolderColorTone.Green;
        _aiColorTone = clampGreen ? FolderColorTone.Yellow : tone;
        _aiBadgeLabel = clampGreen ? LocalColor.Badge : (badgeLabel ?? "");
        _aiSummaryText = reason ?? "";
        _aiBriefReason = string.IsNullOrWhiteSpace(briefReason) ? _aiSummaryText : briefReason.Trim();
        RaiseColorDisplay();
    }

    public void ClearAiAnnotation()
    {
        if (!_aiColorTone.HasValue && _aiBadgeLabel.Length == 0 && _aiSummaryText.Length == 0 && _aiBriefReason.Length == 0) return;
        _aiColorTone = null;
        _aiBadgeLabel = "";
        _aiSummaryText = "";
        _aiBriefReason = "";
        RaiseColorDisplay();
    }

    private void RaiseColorDisplay()
    {
        Raise(nameof(ColorTone));
        Raise(nameof(ColorToneKey));
        Raise(nameof(HasColorBadge));
        Raise(nameof(ColorBadgeText));
        Raise(nameof(ColorBadgeTip));
        Raise(nameof(IsLongUnchanged));
        Raise(nameof(HasSuggestion));
        Raise(nameof(IsAiAnnotated));
        Raise(nameof(AiSummaryText));
        Raise(nameof(HasAiSummary));
        Raise(nameof(DisplayPurposeLine));
        Raise(nameof(DisplayOrClassifyReasonLine));
        Raise(nameof(DisplayPurposeTip));
    }

    // ---------------- 真实摘要证据（行内详情只显示这些，不编造） ----------------

    private int _directFolderCount;
    private IReadOnlyList<string> _sampleNames = Array.Empty<string>();

    /// <summary>
    /// 写入这次判定用到的**真实摘要证据**（直接子目录数、文件数、代表文件名）。
    /// 只用于把「为什么这么判断」说清楚，不参与任何清理字段。
    /// </summary>
    public void SetEvidence(FolderSummary sum)
    {
        _directFolderCount = sum.DirectFolderCount;
        // 代表文件名最多留 3 个，行内详情不该变成一份清单
        _sampleNames = sum.SampleNames.Count > 3 ? sum.SampleNames.Take(3).ToList() : sum.SampleNames;
        Raise(nameof(DetailText));
    }

    // ---------------- 行内详情（点击用途展开；只用真实摘要证据） ----------------

    private bool _detailOpen;

    /// <summary>这一行的说明是否展开。</summary>
    public bool IsDetailOpen => _detailOpen;

    /// <summary>展开 / 收起说明（只改展示，不动结论、不动任何清理字段）。</summary>
    public void SetDetailOpen(bool open)
    {
        if (_detailOpen == open) return;
        _detailOpen = open;
        Raise(nameof(IsDetailOpen));
        Raise(nameof(DetailTip));
    }

    public void ToggleDetail() => SetDetailOpen(!_detailOpen);

    public string DetailTip => _detailOpen ? Loc.OrganizeDetailHide : Loc.OrganizeDetailTip;

    /// <summary>
    /// 行内详情：「这是什么 / 为什么这么判断 / 判断来源」。
    /// **只用真实摘要证据**（直接子目录数、文件数、类型分布、代表文件名、判定依据），
    /// 证据不足就说未知 —— 不编造产品名，也不写「命中签名」这类开发术语。
    /// </summary>
    public string DetailText
    {
        get
        {
            if (!HasConclusion)
                return Loc.OrganizeDetailWhat + Loc.PurposeUnrecognized
                    + "\n" + Loc.OrganizeDetailWhy + Loc.OrganizeDetailNoEvidence;

            var sb = new System.Text.StringBuilder();
            sb.Append(Loc.OrganizeDetailWhat).Append(PurposeText);
            sb.Append('\n').Append(Loc.OrganizeDetailWhy);
            var bits = new List<string>();
            if (_directFolderCount > 0 || FileCount > 0)
                bits.Add(Loc.OrganizeDetailKind(_directFolderCount, FileCount, ""));
            if (_sampleNames.Count > 0)
                bits.Add(Loc.OrganizeDetailSamples(string.Join(", ", _sampleNames)));
            if (_basis.Length > 0) bits.Add(_basis);
            sb.Append(bits.Count > 0 ? string.Join(" · ", bits) : Loc.OrganizeDetailNoEvidence);
            string src = SourceText;
            if (src.Length > 0) sb.Append('\n').Append(Loc.OrganizeDetailSource(src));
            return sb.ToString();
        }
    }

    /// <summary>平台游戏库这类「里面还有独立对象」的容器 —— 保留往里找游戏的入口。</summary>
    public bool IsPlatformContainer { get; init; }

    /// <summary>平台容器的短标签（有才显示）。</summary>
    public string PlatformTag => IsPlatformContainer ? Loc.OrganizePlatformTag : "";

    // ---------------- 展开 / 子对象 ----------------

    private readonly List<OrganizeNode> _children = new();
    private bool _childrenLoaded;
    private bool _isExpanded;
    private bool _childSetTruncated;
    private int _childTotal;

    public IReadOnlyList<OrganizeNode> Children => _children;
    public bool ChildrenLoaded => _childrenLoaded;

    /// <summary>还能不能再往下看（文件或重解析点/文件组一律不看）。</summary>
    public bool CanExpand => Dir.IsDirectory && FolderPurposeRules.CanDescend(ExpandDir) && ChildDirCount > 0;

    /// <summary>直接子目录数（含因预算没列出来的）。</summary>
    public int ChildDirCount { get; private set; }

    public bool IsExpanded
    {
        get => _isExpanded;
        private set
        {
            if (_isExpanded == value) return;
            _isExpanded = value;
            Raise(nameof(IsExpanded));
            Raise(nameof(IsFilterBranchRoot));
            Raise(nameof(ExpandGlyphKey));
            Raise(nameof(ExpandTip));
            Raise(nameof(ToggleText));
            Raise(nameof(HasToggleText));
        }
    }

    /// <summary>子目录比预算多 → 明确说出来，不假装列全了。</summary>
    public bool ChildSetTruncated => _childSetTruncated;
    public int HiddenChildCount => Math.Max(0, _childTotal - _children.Count);

    /// <summary>
    /// 因为行数上限**没有材料化、也没有结论**的直接子目录数。
    /// 这些条目既不在列表里，也**绝不算「已识别」**；页头会如实报出总数。
    /// </summary>
    public int UnlistedChildCount { get; private set; }

    /// <summary>有没列出来的子目录时，这一行要显示「已列出 X / 共 Y / 还有 N 个未列出（未识别）」。</summary>
    public string UnlistedNote => UnlistedChildCount > 0
        ? Loc.OrganizeUnlistedNote(_children.Count, _childTotal, UnlistedChildCount)
        : "";

    public bool HasUnlistedNote => UnlistedChildCount > 0;

    public string ExpandGlyphKey => _isExpanded ? "IconChevronDown" : "IconChevronRight";
    public string ExpandTip => _isExpanded ? Loc.OrganizeCollapse : Loc.OrganizeExpand;

    /// <summary>展开提示里带上没列出来的数量（有才显示）。</summary>
    public string ChildBudgetNote => _childSetTruncated
        ? Loc.OrganizeChildBudgetNote(_children.Count, _childTotal)
        : "";

    public bool HasChildBudgetNote => _childSetTruncated;

    /// <summary>写入直接子目录总数（在材料化之前调用，用于「还能展开」判定）。</summary>
    public void SetChildDirCount(int count)
    {
        ChildDirCount = count;
        Raise(nameof(CanExpand));
        Raise(nameof(ToggleText));
        Raise(nameof(HasToggleText));
    }

    /// <summary>写入一次展开的结果。**默认不展开**：首屏只显示根的一级。</summary>
    public void SetChildren(IReadOnlyList<OrganizeNode> children, bool truncated, int total)
        => SetChildren(children, truncated, total, Math.Max(0, total - children.Count), autoExpand: false);

    /// <summary>
    /// 写入一次材料化的结果，并如实带上「没列出来、也没有结论」的数量。
    ///
    /// <paramref name="autoExpand"/> 默认 **false**：后台可以把子对象材料化好，
    /// 但**首屏可见树只展示根的一级**，展开与否完全由用户决定。
    /// </summary>
    public void SetChildren(
        IReadOnlyList<OrganizeNode> children, bool truncated, int total, int unlisted,
        bool autoExpand = false)
    {
        _children.Clear();
        _children.AddRange(children);
        _childrenLoaded = true;
        _childSetTruncated = truncated;
        _childTotal = total;
        UnlistedChildCount = Math.Max(0, unlisted);
        if (autoExpand) IsExpanded = true;
        Raise(nameof(Children));
        Raise(nameof(ChildBudgetNote));
        Raise(nameof(HasChildBudgetNote));
        Raise(nameof(HiddenChildCount));
        Raise(nameof(UnlistedChildCount));
        Raise(nameof(UnlistedNote));
        Raise(nameof(HasUnlistedNote));
        Raise(nameof(ToggleText));
        Raise(nameof(HasToggleText));
    }

    /// <summary>将目录的直接子文件作为行节点并入已展开的子节点列表并按容量降序排列。</summary>
    public void AppendDirectFiles(IReadOnlyList<OrganizeNode> fileNodes)
    {
        if (fileNodes.Count == 0) return;
        bool added = false;
        foreach (var fn in fileNodes)
        {
            if (_children.Any(existing => ReferenceEquals(existing.Dir, fn.Dir))) continue;
            _children.Add(fn);
            added = true;
        }
        if (!added) return;
        _children.Sort(static (a, b) =>
        {
            int bySize = b.Size.CompareTo(a.Size);
            if (bySize != 0) return bySize;
            return string.Compare(a.Name, b.Name, StringComparison.CurrentCultureIgnoreCase);
        });
        _childTotal = _children.Count + UnlistedChildCount;
        Raise(nameof(Children));
    }

    /// <summary>收起：**保留已材料化的子对象**（结果不丢，再展开不重复请求）。</summary>
    public void Collapse() => IsExpanded = false;

    /// <summary>重新展开（子对象已经材料化过，直接显示，不再请求）。</summary>
    public void Expand() => IsExpanded = true;

    /// <summary>清掉「排队/处理中/失败」这类流程态，落回结论本身的状态。</summary>
    public void ClearState()
    {
        _override = null;
        _localColorCache = null;
        Raise(nameof(State));
        Raise(nameof(PurposeText));
        Raise(nameof(PurposeDetail));
        Raise(nameof(IsPending));
        RaiseColorDisplay();
    }

    // ---------------- 状态写入（都由识别流程调用） ----------------

    /// <summary>排队/处理中/失败：只动展示状态，不写结论。</summary>
    public void SetState(PurposeState state)
    {
        _override = state;
        _localColorCache = null;
        Raise(nameof(State));
        Raise(nameof(PurposeText));
        Raise(nameof(PurposeDetail));
        Raise(nameof(IsPending));
        RaiseColorDisplay();
    }

    /// <summary>写入一次识别结论。没有结论时**不覆盖**，只把状态说清楚。</summary>
    public void Apply(FolderPurposeResult r)
    {
        _purposeName = r.HasConclusion ? r.PurposeName : "";
        _purposeCategory = r.HasConclusion ? r.Category : "";
        _basis = r.HasConclusion ? r.Basis : "";
        _source = r.HasConclusion ? r.Source : PurposeSource.None;
        _needsConfirm = r.HasConclusion ? r.NeedsConfirm : true;
        // 目录性质只由本地结构判定决定：**用户纠正只改用途结论**，
        // 不能因为纠成一个「具体东西」就把这个集合的子项藏起来 / 停止展开。
        if (r.Source != PurposeSource.User && r.Kind != FolderKind.Unknown) _kind = r.Kind;
        // 有结论就落回结论状态；没有结论时：
        //   - 这次**失败/超时** ⇒ Failed（页头会把它算进「失败」，可统一重试）
        //   - 只是判不出来   ⇒ Unrecognized + 待确认
        // 两种情况都绝不显示成「已识别」。
        _override = null;
        if (!HasConclusion) _override = r.Failed ? PurposeState.Failed : PurposeState.Unrecognized;
        _localColorCache = null;
        RaiseAll();
    }

    /// <summary>本地规则给的目录性质（结论或没有结论都要更新，下钻判定依赖它）。</summary>
    public void SetKind(FolderKind kind)
    {
        if (kind == FolderKind.Unknown) return;
        _kind = kind;
        Raise(nameof(Kind));
    }

    // ==================== 同表可视化排序分类状态（纯展示层，绝不碰删除能力） ====================

    private bool _isClassifyGroupHeader;
    private bool _isClassifySortedItem;
    private bool _classifyTintActive;
    private string _classifyGroupId = "";
    private string _classifyGroupTarget = "";
    private string _classifyGroupSummary = "";
    private string _classifyGroupCountText = "";
    private bool _classifyGroupActive = true;
    private string _classifyAccentHex = "Transparent";
    private string _classifyRowBgHex = "Transparent";
    private string _classifyPillBgHex = "Transparent";
    private string _classifyBadgeText = "";
    private string _classifyReasonLine = "";
    private string _classifyActionLabel = "";
    private string _classifyItemId = "";
    private bool _canToggleClassifyMove;
    private bool _isClassifyMoveChecked;
    private long _classifyHeaderBytes;
    private bool _isClassifyGroupCollapsed;

    public bool IsClassifyGroupHeader => _isClassifyGroupHeader;
    public bool IsClassifyGroupCollapsed => _isClassifyGroupCollapsed;
    public string ClassifyGroupCollapseGlyphKey => _isClassifyGroupCollapsed ? "IconChevronRight" : "IconChevronDown";
    public string ClassifyGroupCollapseTip => _isClassifyGroupCollapsed ? "点击展开该分组" : "点击折叠该分组";
    public bool IsClassifySortedItem => _isClassifySortedItem;
    public bool HasClassifyTint => _classifyTintActive;
    public double ClassifyAccentBarWidth => (_isClassifyGroupHeader || _classifyTintActive) ? 4.0 : 0.0;
    public string ClassifyGroupId => _classifyGroupId;
    public string ClassifyGroupTarget => _classifyGroupTarget;
    public string ClassifyGroupSummary => _classifyGroupSummary;
    public string ClassifyGroupCountText => _classifyGroupCountText;
    public bool ClassifyGroupActive => _classifyGroupActive;
    public string ClassifyAccentHex => _classifyAccentHex;
    public string ClassifyRowBgHex => _classifyRowBgHex;
    public string ClassifyPillBgHex => _classifyPillBgHex;
    public string ClassifyBadgeText => _classifyBadgeText;
    public string ClassifyReasonLine => _classifyReasonLine;
    public string ClassifyActionLabel => _classifyActionLabel;
    public string ClassifyItemId => _classifyItemId;
    public bool CanToggleClassifyMove => _canToggleClassifyMove;
    public bool IsClassifyMoveChecked => _isClassifyMoveChecked;
    public bool ShowClassifyPill => !_isClassifyGroupHeader && _isClassifySortedItem && _classifyBadgeText.Length > 0;
    public bool ShowNormalPurposeArea => !_isClassifyGroupHeader;
    public bool ShowNormalPurposeLine => !_isClassifyGroupHeader && !_isClassifySortedItem;
    public bool IsClassifyMovableToggleVisible => !_isClassifyGroupHeader && _isClassifySortedItem;
    public string ClassifyHeaderSizeText => FileEntry.FormatSize(_classifyHeaderBytes);
    private string _categoryReason = "";
    public void SetCategoryReason(string? reason)
    {
        reason ??= "";
        if (reason == _categoryReason) return;
        _categoryReason = reason;
        Raise(nameof(DisplayOrClassifyReasonLine));
    }

    public string DisplayOrClassifyReasonLine =>
        _isClassifySortedItem && _classifyReasonLine.Length > 0 ? _classifyReasonLine :
        !HasAiSummary && _categoryReason.Length > 0 ? _categoryReason : DisplayPurposeLine;

    /// <summary>生成同表排序模式专用的彩色分类组头横幅行（仅留在展示列表，绝不进删除集合）。</summary>
    public static OrganizeNode CreateClassifyGroupHeader(
        string categoryId,
        string groupName,
        string targetFolderName,
        string accentHex,
        string headerBgHex,
        string pillBgHex)
    {
        var synthetic = new FileEntry
        {
            Name = groupName,
            FullPath = "__classify_group__\\" + categoryId,
            Kind = EntryKind.Directory,
            Size = 1,
        };
        var node = new OrganizeNode(synthetic, new FolderId(synthetic.FullPath, 0), 0, "")
        {
            _isClassifyGroupHeader = true,
            _classifyTintActive = true,
            _classifyGroupId = categoryId ?? "",
            _classifyAccentHex = string.IsNullOrWhiteSpace(accentHex) ? "#FF5A1F" : accentHex,
            _classifyRowBgHex = string.IsNullOrWhiteSpace(headerBgHex) ? "#1AFF5A1F" : headerBgHex,
            _classifyPillBgHex = string.IsNullOrWhiteSpace(pillBgHex) ? "#24FF5A1F" : pillBgHex,
            _classifyGroupTarget = "",
        };
        return node;
    }

    public void UpdateClassifyGroupHeader(
        string groupName,
        string targetFolderName,
        int totalCount,
        int checkedCount,
        long totalBytes,
        string accentHex,
        string headerBgHex,
        string pillBgHex,
        bool isKeepGroup)
    {
        if (!_isClassifyGroupHeader) return;
        _collapsedBaseName = groupName;
        _collapsedChainSuffix = "";
        _classifyHeaderBytes = Math.Max(0, totalBytes);
        _classifyGroupCountText = totalCount == 1 ? "1 个目录" : $"{totalCount} 个目录";
        _classifyGroupTarget = "";
        _classifyGroupActive = !isKeepGroup;
        _classifyGroupSummary = isKeepGroup
            ? "系统核心与原位目录（仅软件内分类展示）"
            : $"软件内彩色虚拟分组 · 共 {totalCount} 个目录，不改动磁盘原路径";
        _classifyActionLabel = "";
        _classifyAccentHex = accentHex;
        _classifyRowBgHex = headerBgHex;
        _classifyPillBgHex = pillBgHex;
        Raise(nameof(DisplayName));
        RaiseClassifyDisplay();
    }

    public void ApplyClassifyVisualState(
        string itemId,
        string groupId,
        string accentHex,
        string rowBgHex,
        string pillBgHex,
        string badgeText,
        string reasonLine,
        string actionLabel,
        bool canToggleMove,
        bool isMoveChecked)
    {
        _isClassifySortedItem = true;
        _classifyTintActive = true;
        _classifyItemId = itemId ?? "";
        _classifyGroupId = groupId ?? "";
        _classifyAccentHex = string.IsNullOrWhiteSpace(accentHex) ? "#64748B" : accentHex;
        _classifyRowBgHex = string.IsNullOrWhiteSpace(rowBgHex) ? "Transparent" : rowBgHex;
        _classifyPillBgHex = string.IsNullOrWhiteSpace(pillBgHex) ? "#1F64748B" : pillBgHex;
        _classifyBadgeText = badgeText ?? "";
        _classifyReasonLine = reasonLine ?? "";
        _classifyActionLabel = actionLabel ?? "";
        _canToggleClassifyMove = canToggleMove;
        _isClassifyMoveChecked = isMoveChecked;
        RaiseClassifyDisplay();
    }

    public void SetClassifyGroupCollapsed(bool collapsed)
    {
        if (_isClassifyGroupCollapsed == collapsed) return;
        _isClassifyGroupCollapsed = collapsed;
        Raise(nameof(IsClassifyGroupCollapsed));
        Raise(nameof(ClassifyGroupCollapseGlyphKey));
        Raise(nameof(ClassifyGroupCollapseTip));
    }

    public void ClearClassifyVisualState()
    {
        if (!_isClassifySortedItem && !_classifyTintActive && !_isClassifyGroupHeader) return;
        _isClassifyGroupHeader = false;
        _isClassifyGroupCollapsed = false;
        _isClassifySortedItem = false;
        _classifyTintActive = false;
        _classifyGroupId = "";
        _classifyGroupTarget = "";
        _classifyGroupSummary = "";
        _classifyGroupCountText = "";
        _classifyAccentHex = "Transparent";
        _classifyRowBgHex = "Transparent";
        _classifyPillBgHex = "Transparent";
        _classifyBadgeText = "";
        _classifyReasonLine = "";
        _classifyActionLabel = "";
        _classifyItemId = "";
        _canToggleClassifyMove = false;
        _isClassifyMoveChecked = false;
        RaiseClassifyDisplay();
    }

    private void RaiseClassifyDisplay()
    {
        Raise(nameof(IsClassifyGroupHeader));
        Raise(nameof(IsClassifyGroupCollapsed));
        Raise(nameof(ClassifyGroupCollapseGlyphKey));
        Raise(nameof(ClassifyGroupCollapseTip));
        Raise(nameof(IsClassifySortedItem));
        Raise(nameof(HasClassifyTint));
        Raise(nameof(ClassifyAccentBarWidth));
        Raise(nameof(ClassifyGroupId));
        Raise(nameof(ClassifyGroupTarget));
        Raise(nameof(ClassifyGroupSummary));
        Raise(nameof(ClassifyGroupCountText));
        Raise(nameof(ClassifyGroupActive));
        Raise(nameof(ClassifyAccentHex));
        Raise(nameof(ClassifyRowBgHex));
        Raise(nameof(ClassifyPillBgHex));
        Raise(nameof(ClassifyBadgeText));
        Raise(nameof(ClassifyReasonLine));
        Raise(nameof(ClassifyActionLabel));
        Raise(nameof(ClassifyItemId));
        Raise(nameof(CanToggleClassifyMove));
        Raise(nameof(IsClassifyMoveChecked));
        Raise(nameof(ShowClassifyPill));
        Raise(nameof(ShowNormalPurposeArea));
        Raise(nameof(ShowNormalPurposeLine));
        Raise(nameof(IsClassifyMovableToggleVisible));
        Raise(nameof(ClassifyHeaderSizeText));
        Raise(nameof(DisplayOrClassifyReasonLine));
    }

    private bool _isKeptByUser;
    /// <summary>是否在用户白名单内（仅跳过 AI 清理推荐与显示徽章）。</summary>
    public bool IsKeptByUser
    {
        get => _isKeptByUser;
        set
        {
            if (_isKeptByUser == value) return;
            _isKeptByUser = value;
            Raise(nameof(IsKeptByUser));
            Raise(nameof(IsLongUnchanged));
            Raise(nameof(HasSuggestion));
            Raise(nameof(ColorBadgeTip));
        }
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    /// <summary>「结论相关的展示属性」这一组。批量归类写回之后刷这一组。</summary>
    void RaiseConclusionDisplay()
    {
        Raise(nameof(HasConclusion));
        Raise(nameof(PurposeText));
        Raise(nameof(PurposeDetail));
        Raise(nameof(Source));
        Raise(nameof(SourceText));
        Raise(nameof(NeedsConfirm));
        Raise(nameof(IsPending));
        Raise(nameof(IsResolved));
        Raise(nameof(DetailText));
        Raise(nameof(State));
    }

    void RaiseAll()
    {
        Raise(nameof(PurposeName));
        Raise(nameof(PurposeCategory));
        Raise(nameof(Basis));
        Raise(nameof(Source));
        Raise(nameof(SourceText));
        Raise(nameof(NeedsConfirm));
        Raise(nameof(HasConclusion));
        Raise(nameof(State));
        Raise(nameof(PurposeText));
        Raise(nameof(PurposeDetail));
        Raise(nameof(IsResolved));
        Raise(nameof(IsPending));
        Raise(nameof(DetailText));
        Raise(nameof(Kind));
        RaiseColorDisplay();
    }

    void Raise([CallerMemberName] string? name = null)
        => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
}
