using AiDiskCleaner.Models;

namespace AiDiskCleaner.Services.Agent;

/// <summary>一个候选目录（本地生成，模型看不到未入候选的节点）。</summary>
public sealed record CandidateItem(
    string FolderId,
    string RelPath,
    long SizeBytes,
    double Score,
    int Depth,
    string? AppHint);

public sealed record CandidateSet(IReadOnlyList<CandidateItem> Items, bool Truncated, int Considered);

public sealed class CandidateOptions
{
    /// <summary>太小的目录不值得占用一次模型注意力。</summary>
    public long MinSizeBytes { get; init; } = 10L * 1024 * 1024;

    /// <summary>首轮普通目录到三级；集合目录和独立对象允许延伸到 MaxDepth。</summary>
    public int FirstPassDepth { get; init; } = 3;
    public int MaxDepth { get; init; } = 6;

    /// <summary>0 或负数表示不限总数，全量参与分析。</summary>
    public int MaxCandidates { get; init; } = 0;

    /// <summary>同一父目录下最多几个候选（0 或负数表示不限）。</summary>
    public int MaxPerParent { get; init; } = 0;

    public int OldAgeDays { get; init; } = 180;

    public long OldMinSizeBytes { get; init; } = 500L * 1024 * 1024;

    /// <summary>可选「记住并保留」判定：命中则节点及整棵子树都不进候选。</summary>
    public Func<string, bool>? IsUserKept { get; init; }

    public CandidateOptions CloneWithUserKept(Func<string, bool>? isUserKept) => new()
    {
        MinSizeBytes = MinSizeBytes,
        FirstPassDepth = FirstPassDepth,
        MaxDepth = MaxDepth,
        MaxCandidates = MaxCandidates,
        MaxPerParent = MaxPerParent,
        OldAgeDays = OldAgeDays,
        OldMinSizeBytes = OldMinSizeBytes,
        IsUserKept = IsUserKept ?? isUserKept,
    };
}

/// <summary>
/// 候选集：纯本地、确定性、不依赖 AI。
///
/// 保护路径（<see cref="ProtectedPaths"/> 判为 Blocked）或用户显式保留目录（<see cref="CandidateOptions.IsUserKept"/>）
/// 整棵子树都不进候选，也不继续下钻。默认取消候选总数与单父数量硬截断。
/// </summary>
public static class CandidateSelector
{
    private static readonly HashSet<string> Collections = new(StringComparer.OrdinalIgnoreCase)
    {
        "Applications", "Apps", "Programs", "Tools", "Projects", "Downloads", "Games",
        "软件", "工具", "项目", "下载", "游戏", "SteamLibrary", "steamapps", "common",
        "Epic Games", "WeGameApps", "XboxGames", "AppData", "Local", "LocalLow", "Roaming",
    };

    private static readonly HashSet<string> PersonalData = new(StringComparer.OrdinalIgnoreCase)
    {
        "saves", "save", "saved", "saved games", "userdata", "user data", "profiles",
        "backup", "backups", "db_storage", "sessions", "credentials", "存档", "备份",
    };

    private static readonly HashSet<string> CacheNames = new(StringComparer.OrdinalIgnoreCase)
    {
        "cache", "caches", "code cache", "gpucache", "logs", "log", "temp", "tmp", "缓存",
    };

    private static readonly HashSet<string> Components = new(StringComparer.OrdinalIgnoreCase)
    {
        "bin", "lib", "libs", "bin64", "x64", "x86", "win64", "win32", "binaries",
        "runtime", "runtimes", "plugins", "plug-ins", "resources", "locales", "package",
        "packages", "node_modules", ".git", ".venv", "obj", "redist", "engine",
    };

    internal static bool IsCollection(FileEntry node) => Collections.Contains(node.Name) || IsContainerRoot(node);

    internal static bool IsPersonalData(FileEntry node) => PersonalData.Contains(node.Name);

    internal static bool IsIndependentData(FileEntry node) =>
        IsPersonalData(node) || CacheNames.Contains(node.Name) || AppSignatures.IsSafeCache(node.FullPath);

    internal static bool HasIdentity(FileEntry dir)
    {
        foreach (var file in dir.ChildList)
        {
            if (file.IsReparsePoint || file.IsFilesGroup) continue;
            if (file.IsDirectory)
            {
                if (file.Name.Equals(".git", StringComparison.OrdinalIgnoreCase)) return true;
                continue;
            }
            if (file.Name.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)
                || file.Name.EndsWith(".sln", StringComparison.OrdinalIgnoreCase)
                || file.Name.EndsWith(".csproj", StringComparison.OrdinalIgnoreCase)
                || file.Name.Equals("package.json", StringComparison.OrdinalIgnoreCase)
                || file.Name.Equals("pyproject.toml", StringComparison.OrdinalIgnoreCase)
                || file.Name.Equals("Cargo.toml", StringComparison.OrdinalIgnoreCase)) return true;
        }
        return false;
    }

    internal static bool IsComponent(FileEntry dir) =>
        Components.Contains(dir.Name) || dir.Name.EndsWith("_Data", StringComparison.OrdinalIgnoreCase);

    private static readonly HashSet<string> ContainerRoots = new(StringComparer.OrdinalIgnoreCase)
    {
        "Program Files",
        "Program Files (x86)",
        "ProgramData",
        "Users",
        "PerfLogs",
        "Windows",
        "Recovery",
    };

    public static CandidateSet Select(ScanSession session, FolderIndex index, CandidateOptions? options = null)
    {
        options ??= new CandidateOptions();

        var considered = new List<CandidateItem>();
        var stack = new Stack<(FileEntry Node, int Depth, bool InsideApp)>();

        foreach (var child in session.Root.ChildList)
        {
            if (!FolderIndex.IsRealFolder(child)) continue;
            if (ProtectedPaths.IsCleanupBlocked(child)) continue;
            if (options.IsUserKept?.Invoke(child.FullPath) == true) continue;
            stack.Push((child, 1, false));
        }

        Dictionary<FileEntry, bool>? hasKeptSubtreeMemo = options.IsUserKept != null
            ? new Dictionary<FileEntry, bool>(ReferenceEqualityComparer.Instance)
            : null;

        bool HasKeptInSubtree(FileEntry dir)
        {
            if (hasKeptSubtreeMemo == null || options.IsUserKept == null) return false;
            if (hasKeptSubtreeMemo.TryGetValue(dir, out bool cached)) return cached;

            bool hit = options.IsUserKept(dir.FullPath);
            if (!hit)
            {
                foreach (var c in dir.ChildList)
                {
                    if (FolderIndex.IsRealFolder(c) && HasKeptInSubtree(c))
                    {
                        hit = true;
                        break;
                    }
                }
            }

            hasKeptSubtreeMemo[dir] = hit;
            return hit;
        }

        while (stack.Count > 0)
        {
            var (node, depth, insideApp) = stack.Pop();

            if (ProtectedPaths.IsCleanupBlocked(node)) continue;
            if (options.IsUserKept?.Invoke(node.FullPath) == true) continue;
            if (node.Size < options.MinSizeBytes) continue;

            bool collection = IsCollection(node);
            bool special = IsIndependentData(node);
            bool component = insideApp && IsComponent(node);
            bool identity = !component && HasIdentity(node);
            bool internalPart = insideApp && !special && !collection && !identity;

            if (!internalPart
                && !ProtectedPaths.IsDriveRoot(node.FullPath)
                && !IsContainerRoot(node)
                && !HasKeptInSubtree(node))
            {
                considered.Add(new CandidateItem(
                    FolderId: index.GetFolderId(node) ?? FolderIndex.MakeFolderId(index.GetRelPath(node)),
                    RelPath: EvidenceCardBuilder.Redact(index.GetRelPath(node)),
                    SizeBytes: node.Size,
                    Score: Score(session, node),
                    Depth: depth,
                    AppHint: AppSignatures.Classify(node.FullPath)?.Name));
            }

            if (depth >= options.MaxDepth || IsPersonalData(node)) continue;
            // 只沿容器、应用边界和有独立意义的分支延伸；内部组件本身不生成卡片。
            bool app = internalPart || (identity && !collection);
            bool expand = !app && (depth < options.FirstPassDepth || collection);
            foreach (var child in node.ChildList)
            {
                if (!FolderIndex.IsRealFolder(child) || child.Size < options.MinSizeBytes) continue;
                if (expand || IsIndependentData(child) || IsCollection(child)
                    || (!IsComponent(child) && HasIdentity(child))
                    || (app && !component))
                    stack.Push((child, depth + 1, app));
            }
        }

        // 按顶级目录分组排序：保证相邻同组目录落入同一批（组按最高分降序，组内按 Score 降序 + RelPath 升序）
        var groupMaxScore = new Dictionary<string, double>(StringComparer.OrdinalIgnoreCase);
        foreach (var item in considered)
        {
            string group = TopGroupOf(item.RelPath);
            if (!groupMaxScore.TryGetValue(group, out double best) || item.Score > best)
                groupMaxScore[group] = item.Score;
        }

        var ranked = considered
            .OrderByDescending(c => groupMaxScore[TopGroupOf(c.RelPath)])
            .ThenBy(c => TopGroupOf(c.RelPath), StringComparer.OrdinalIgnoreCase)
            .ThenByDescending(c => c.Score)
            .ThenBy(c => c.RelPath, StringComparer.Ordinal)
            .ToList();

        bool hasTotalCap = options.MaxCandidates > 0;
        bool hasParentCap = options.MaxPerParent > 0;
        if (!hasTotalCap && !hasParentCap)
            return new CandidateSet(ranked, false, considered.Count);

        var kept = new List<CandidateItem>(hasTotalCap ? Math.Min(ranked.Count, options.MaxCandidates) : ranked.Count);
        var perParent = hasParentCap ? new Dictionary<FileEntry, int>(ReferenceEqualityComparer.Instance) : null;
        bool truncated = false;

        foreach (var item in ranked)
        {
            if (hasTotalCap && kept.Count >= options.MaxCandidates)
            {
                truncated = true;
                break;
            }

            if (perParent != null)
            {
                var node = index.TryGet(item.FolderId, out var entry) ? entry : null;
                var parent = node?.Parent;
                if (parent is not null)
                {
                    perParent.TryGetValue(parent, out int count);
                    if (count >= options.MaxPerParent)
                    {
                        truncated = true;
                        continue;
                    }
                    perParent[parent] = count + 1;
                }
            }

            kept.Add(item);
        }

        return new CandidateSet(kept, truncated, considered.Count);
    }

    private static string TopGroupOf(string? relPath)
    {
        if (string.IsNullOrWhiteSpace(relPath)) return "";
        string s = relPath.TrimStart('\\');
        if (s.Length >= 3 && s[1] == ':' && s[2] == '\\') s = s[3..];
        int slash = s.IndexOf('\\');
        return slash > 0 ? s[..slash] : s;
    }

    private static bool IsContainerRoot(FileEntry node)
    {
        if (node.Parent is null) return false;
        if (node.Parent.Parent is not null) return false;
        return ContainerRoots.Contains(node.Name);
    }

    public static double Score(ScanSession session, FileEntry node)
    {
        double age = Math.Min(EvidenceCardBuilder.AgeDays(session, node.Modified), 730) / 365.0;
        double appHint = 0;
        double ruleConfidence = 0;

        var signature = AppSignatures.Classify(node.FullPath);
        if (signature is { } hit)
        {
            appHint = 1.0;
            if (hit.Risk != CleanRisk.Keep) ruleConfidence = 0.5;
        }

        double systemPenalty = node.IsSystem ? 1.0 : 0.0;
        return 1.0 * Math.Log10(Math.Max(node.Size, 1))
               + 0.8 * age
               + 1.2 * ruleConfidence
               + 0.6 * appHint
               - 3.0 * systemPenalty;
    }
}
