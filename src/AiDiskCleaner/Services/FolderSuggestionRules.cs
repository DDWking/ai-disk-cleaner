using System.IO;
using AiDiskCleaner.Models;

namespace AiDiskCleaner.Services;

/// <summary>只用扫描元数据找出值得复核的内容，不读取文件、改变风险或选择项目。</summary>
internal static class FolderSuggestionRules
{
    private const long MiB = 1024L * 1024;
    private const long MinContentSize = 100 * MiB;
    private const int MaxChildren = 4096;
    private static readonly StringComparer Names = StringComparer.OrdinalIgnoreCase;
    private static readonly HashSet<string> DownloadNames = new(Names)
    {
        "下载", "Downloads", "Download", "BaiduNetdiskDownload", "迅雷下载", "QQ旋风下载",
        "QuarkDownload", "夸克网盘下载", "阿里云盘下载", "WeGameDownload", "IDM下载"
    };

    internal static void Prepare(OrganizeNode node, long? previousBytes = null, string? downloadsPath = null)
    {
        if (node.IsCacheDiscovery)
        {
            node.SetReviewHint(AppSignatures.IsSafeCache(node.FullPath) ? "" : OrganizeNode.CacheReviewTip);
            return;
        }
        string hint = Describe(node.ExpandDir, DateTime.Today, downloadsPath);
        if (previousBytes is >= 0 && node.Size - previousBytes.Value >= 2L * 1024 * MiB)
        {
            string growth = FileEntry.FormatSize(node.Size - previousBytes.Value);
            string change = Loc.IsEn ? $"Grew by {growth} since the last scan. Check recent additions."
                : $"较上次扫描增长 {growth}，建议检查最近新增的内容。";
            hint = hint.Length == 0 ? change : change + " " + hint;
        }
        node.SetReviewHint(hint);
        // 正常扫描在后台预热时间判断；切换筛选时复用结果。
        _ = node.IsLongUnchanged;
    }

    // 在已有扫描树内查找未展开的缓存。只创建命中行，不把中间目录带进自动识别队列。
    internal static IEnumerable<(FileEntry Dir, int Depth)> FindNestedCaches(
        IReadOnlyList<FileEntry> roots, IReadOnlyDictionary<FileEntry, OrganizeNode> known, CancellationToken ct)
    {
        const int maxDepth = 5, maxEntries = 65536, maxPerFolder = 1024;
        var queue = new Queue<(FileEntry Dir, int Depth)>();
        var seen = new HashSet<FileEntry>();
        foreach (var dir in roots)
            if (dir.Size >= 8 * MiB && seen.Add(dir)) queue.Enqueue((dir, 0));
        int visited = 0;
        while (queue.TryDequeue(out var current))
        {
            ct.ThrowIfCancellationRequested();
            var (dir, depth) = current;
            if (dir.IsReparsePoint || dir.IsFilesGroup || !dir.IsDirectory) continue;
            if (known.TryGetValue(dir, out var node) && (node.IsKeptByUser || node.IsSelectionProtected ||
                node.ColorTone is FolderColorTone.Red or FolderColorTone.Green)) continue;
            if (IsCacheFolder(dir))
            {
                if (node == null && !ProtectedPaths.IsCleanupBlocked(dir)) yield return (dir, depth);
                continue;
            }
            if (depth + 1 >= maxDepth) continue;
            var children = dir.ChildList;
            for (int i = 0; i < Math.Min(children.Count, maxPerFolder); i++)
            {
                if (++visited > maxEntries) yield break;
                var child = children[i];
                if (child.IsDirectory && child.Size >= 8 * MiB && seen.Add(child))
                    queue.Enqueue((child, depth + 1));
            }
        }

        static bool IsCacheFolder(FileEntry dir) => OrganizeNode.IsCacheName(dir.Name) &&
            (dir.Size >= 32 * MiB || AppSignatures.IsSafeCache(dir.FullPath));
    }

    internal static List<(FileEntry Entry, int Depth)> FindScopedCleanup(FileEntry scope, HashSet<FileEntry> known,
        PersistentKeepStore keep, int budget, CancellationToken ct)
    {
        var found = new List<(FileEntry, int)>();
        var pending = new Stack<(FileEntry Dir, int Depth)>();
        pending.Push((scope, 0));
        var seen = new HashSet<FileEntry> { scope };
        while (pending.TryPop(out var current))
        {
            ct.ThrowIfCancellationRequested();
            foreach (var child in current.Dir.ChildList)
            {
                ct.ThrowIfCancellationRequested();
                if (child.IsReparsePoint || child.IsFilesGroup || child.IsSystem) continue;
                if (child.IsDirectory)
                {
                    if (!seen.Add(child) || child.IsCachePartial || keep.IsKept(child.FullPath)) continue;
                    if (child.HasChildren) pending.Push((child, current.Depth + 1));
                    if (!OrganizeNode.IsCacheName(child.Name) || !AppSignatures.IsSafeCache(child.FullPath)) continue;
                }
                else if (!OrganizeNode.IsTemporaryFile(child)) continue;
                if (child.Size <= 0 || known.Contains(child) || keep.IsKept(child.FullPath) ||
                    ProtectedPaths.IsCleanupBlocked(child)) continue;
                found.Add((child, current.Depth + 1));
                if (found.Count >= budget) return found;
            }
        }
        return found;
    }

    internal static string Describe(FileEntry dir, DateTime today, string? downloadsPath = null)
    {
        if (!dir.IsDirectory || dir.IsReparsePoint || dir.IsFilesGroup ||
            dir.Size < MinContentSize) return "";

        if (IsDependency(dir.Name))
            return Loc.IsEn ? "Development dependencies. Check the project can restore them first."
                : "开发依赖 · 请先确认项目能重新安装依赖，再考虑清理这个目录。";

        // 缓存和超宽目录只能证明已见的条目，不能据此断言整个目录都很旧。
        bool limited = dir.IsCachePartial || dir.ChildCount > MaxChildren;
        var children = dir.ChildList.Take(MaxChildren);
        HashSet<string>? folders = null;
        HashSet<Version>? versions = null;
        long dependencies = 0;
        foreach (var child in children)
        {
            if (!child.IsDirectory || child.IsReparsePoint || child.IsFilesGroup || child.Size <= 0) continue;
            (folders ??= new(Names)).Add(child.Name);
            if (IsDependency(child.Name)) dependencies += child.Size;
            var name = child.Name.AsSpan();
            if (name.StartsWith("v", StringComparison.OrdinalIgnoreCase)) name = name[1..];
            if (Version.TryParse(name, out var version) && version.Build >= 0)
                (versions ??= new()).Add(version);
        }

        int archives = 0, packages = 0, copies = 0;
        long archiveBytes = 0, packageBytes = 0, copyBytes = 0;
        string? archiveExample = null, copyExample = null;
        Dictionary<string, long>? originals = null;
        var cutoff = today.AddDays(-90);
        var mediaCutoff = today.AddDays(-180);
        var stalledCutoff = today.AddDays(-30);
        FileEntry? oldArchive = null, oldImage = null, oldVideo = null, stalled = null;
        bool downloads = IsDownloadFolder(dir, downloadsPath);
        foreach (var child in children)
        {
            if (child.IsDirectory || child.IsReparsePoint || child.IsFilesGroup || child.Size < 8 * MiB) continue;
            string ext = Path.GetExtension(child.Name).ToLowerInvariant();
            bool old = child.Modified != DateTime.MinValue && child.Modified <= cutoff;
            if (downloads && old &&
                (ext is ".msi" or ".msix" or ".msixbundle" or ".appx" or ".apk" ||
                 ext == ".exe" && (child.Name.Contains("setup", StringComparison.OrdinalIgnoreCase) ||
                                   child.Name.Contains("installer", StringComparison.OrdinalIgnoreCase))))
            {
                packages++;
                packageBytes += child.Size;
            }
            if (OrganizeNode.IsProgramComponent(child)) continue;
            if (child.Modified != DateTime.MinValue && child.Modified <= stalledCutoff &&
                ext is ".crdownload" or ".qkdownloading" or ".bc!" or ".xltd" or ".part" or ".aria2")
                KeepLargest(ref stalled, child);
            if (old && child.Size >= 256 * MiB && ext is ".iso" or ".img" or ".wim" or ".esd")
                KeepLargest(ref oldImage, child);
            if (old && child.Modified <= mediaCutoff && child.Size >= 1024 * MiB &&
                ext is ".mp4" or ".mov" or ".mkv" or ".avi" or ".wmv" or ".webm")
                KeepLargest(ref oldVideo, child);
            if (folders != null && ext is ".zip" or ".rar" or ".7z" or ".tar" &&
                folders.Contains(Path.GetFileNameWithoutExtension(child.Name)))
            {
                archives++;
                archiveBytes += child.Size;
                archiveExample ??= child.Name;
            }
            else if (old && child.Size >= 256 * MiB && ext is ".zip" or ".rar" or ".7z" or ".tar" or ".tgz" or ".gz" or ".xz")
                KeepLargest(ref oldArchive, child);
            if (ext is ".mp4" or ".mkv" or ".mov" or ".avi" or ".iso" or ".zip" or ".7z" or ".rar" or ".pdf")
                (originals ??= new(Names))[child.Name] = child.Size;
        }
        if (originals is { Count: > 1 })
        {
            foreach (var (name, bytes) in originals)
            {
                // 只提示同目录下尺寸相同、带下载副本后缀的文件，不等同于哈希确认。
                var stem = Path.GetFileNameWithoutExtension(name);
                int split = stem.LastIndexOf(" (", StringComparison.Ordinal);
                if (split <= 0 || !stem.EndsWith(')') ||
                    !int.TryParse(stem.AsSpan(split + 2, stem.Length - split - 3), out int index) || index <= 0) continue;
                if (!originals.TryGetValue(stem[..split] + Path.GetExtension(name), out var first) || first != bytes) continue;
                copies++;
                copyBytes += bytes;
                copyExample ??= name;
            }
        }

        List<string>? hints = null;
        void Add(string text) => (hints ??= new()).Add(text);
        void Example(FileEntry? file, string kind, string advice)
        {
            if (file == null) return;
            Add($"{kind} · {file.Name}（{FileEntry.FormatSize(file.Size)}，{file.Modified:yyyy-MM-dd}）。{advice}");
        }
        Example(stalled, Loc.IsEn ? "Unfinished download" : "疑似未完成下载",
            Loc.IsEn ? "Check whether the download can still resume." : "至少 30 天未写入，请在下载器中确认是否还要续传。");
        Example(oldImage, Loc.IsEn ? "Disk image" : "旧镜像",
            Loc.IsEn ? "Check for mounted images and recovery backups." : "请确认未挂载，且不用于系统恢复或备份。");
        Example(oldArchive, Loc.IsEn ? "Large archive" : "旧压缩包",
            Loc.IsEn ? "Check for a complete extracted copy first." : "至少 90 天未修改，请核对是否已解压，保留唯一副本。");
        Example(oldVideo, Loc.IsEn ? "Large video" : "大视频",
            Loc.IsEn ? "Consider archiving this video." : "至少 180 天未修改，可考虑移到归档盘，保留原始素材。");
        if (archives > 0)
            Add(Loc.IsEn ? $"{archives} archives ({FileEntry.FormatSize(archiveBytes)}) have matching folders, including “{archiveExample}”. Verify extraction first."
                : $"{archives} 个压缩包（{FileEntry.FormatSize(archiveBytes)}）旁有同名目录，例如「{archiveExample}」。请先确认已完整解压。");
        if (copies > 0)
            Add(Loc.IsEn ? $"{copies} possible copies ({FileEntry.FormatSize(copyBytes)}), including “{copyExample}”. Compare contents before removing any."
                : $"{copies} 个疑似副本（{FileEntry.FormatSize(copyBytes)}），例如「{copyExample}」。仅名称和大小吻合，请先比对内容。");
        if (packages > 0)
            Add(Loc.IsEn ? $"{packages} installers ({FileEntry.FormatSize(packageBytes)}) unchanged for 90 days. Check whether you still need them."
                : $"{packages} 个安装包（{FileEntry.FormatSize(packageBytes)}）至少 90 天未改动，请单独核对安装包，保留其他下载内容。");
        if (dependencies >= MinContentSize)
            Add(Loc.IsEn ? $"Development dependencies occupy {FileEntry.FormatSize(dependencies)}. Review dependency folders only."
                : $"开发依赖占 {FileEntry.FormatSize(dependencies)}，请先确认能重新安装，仅检查依赖目录，保留项目源码。");
        if (versions is { Count: > 1 })
            Add(Loc.IsEn ? $"{versions.Count} version folders. Check which are in use in the application."
                : $"发现 {versions.Count} 个版本号目录，请通过软件或包管理器核对仍在使用的版本。");
        if (hints == null && dir.Size >= 500 * MiB &&
            (DownloadNames.Contains(dir.Name) || Names.Equals(dir.FullPath, downloadsPath)))
            Add(Loc.IsEn ? "Large download folder. Review completed transfers and installers individually."
                : "大容量下载目录 · 请核对已转存的文件和不再需要的安装包，保留其他下载内容。");
        if (hints == null && dir.Size >= 500 * MiB && (Names.Equals(dir.Name, "Backup") ||
            Names.Equals(dir.Name, "Backups") || dir.Name == "备份" || dir.Name.EndsWith("备份", StringComparison.Ordinal)))
            Add(Loc.IsEn ? "Backup folder. Verify a newer, restorable copy before retiring any old backup."
                : "备份目录 · 请先确认有更新且能还原的副本，再考虑归档旧版本。");
        if (hints == null) return "";
        string prefix = !limited ? "" : Loc.IsEn ? "Partial listing. " : "仅依据已列出的内容。";
        return prefix + string.Join(" ", hints);
    }

    private static void KeepLargest(ref FileEntry? largest, FileEntry candidate)
    {
        if (largest == null || candidate.Size > largest.Size) largest = candidate;
    }

    private static bool IsDownloadFolder(FileEntry dir, string? downloadsPath)
    {
        if (DownloadNames.Contains(dir.Name) ||
            dir.FullPath.Contains(@"\Downloads\", StringComparison.OrdinalIgnoreCase) ||
            dir.FullPath.Contains(@"\下载\", StringComparison.Ordinal)) return true;
        if (string.IsNullOrEmpty(downloadsPath)) return false;
        return dir.FullPath.StartsWith(downloadsPath, StringComparison.OrdinalIgnoreCase) &&
            (dir.FullPath.Length == downloadsPath.Length || dir.FullPath[downloadsPath.Length] == '\\');
    }

    private static bool IsDependency(string name) => Names.Equals(name, "node_modules") ||
        Names.Equals(name, ".venv") || Names.Equals(name, ".npm") || Names.Equals(name, "__pycache__");
}
