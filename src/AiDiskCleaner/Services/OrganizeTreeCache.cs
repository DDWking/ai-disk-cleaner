using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;
using AiDiskCleaner.Models;

namespace AiDiskCleaner.Services;

/// <summary>
/// 轻量持久化目录结构缓存（前 5 层主要目录 + 大文件摘要）：
/// 让软件冷启动时在 &lt;100ms 内先秒开完整首页；深度或数量截断的节点会标记 Partial，
/// 在后台 MFT/USN 校准完成前若用户点击展开，也会立即按需从磁盘补全当前目录，不出现“没头了”。
/// </summary>
public static class OrganizeTreeCache
{
    private const int MaxDepth = 5;
    private const int MaxNodes = 8000;
    private const int MaxFilesPerDir = 12;
    private const long MinCachedFileBytes = 1024L * 1024;

    private sealed class CachedDriveTree
    {
        public string Drive { get; set; } = "";
        public DateTime ScannedAtUtc { get; set; }
        public long RootSize { get; set; }
        public long RootAllocated { get; set; }
        public int FileCount { get; set; }
        public int FolderCount { get; set; }
        public CachedDirNode? Root { get; set; }
    }

    private sealed class CachedDirNode
    {
        [JsonPropertyName("n")] public string Name { get; set; } = "";
        [JsonPropertyName("s")] public long Size { get; set; }
        [JsonPropertyName("a")] public long Allocated { get; set; }
        [JsonPropertyName("fc")] public int FileCount { get; set; }
        [JsonPropertyName("dc")] public int FolderCount { get; set; }
        [JsonPropertyName("h")] public bool IsHidden { get; set; }
        [JsonPropertyName("sy")] public bool IsSystem { get; set; }
        [JsonPropertyName("rp")] public bool IsReparsePoint { get; set; }
        [JsonPropertyName("f")] public bool IsFile { get; set; }
        [JsonPropertyName("pt")] public bool Partial { get; set; }
        [JsonPropertyName("m")] public long ModifiedTicks { get; set; }
        [JsonPropertyName("c")] public List<CachedDirNode>? Children { get; set; }
    }

    private static string CachePath(string drive)
    {
        string letter = new string((drive ?? "C").Where(char.IsLetterOrDigit).ToArray());
        if (letter.Length == 0) letter = "disk";
        return Path.Combine(AppPaths.ConfigDirectory, "tree-cache-" + letter + ".json");
    }

    public static FileEntry? TryLoad(string drive, out DateTime scannedAtUtc)
    {
        scannedAtUtc = default;
        try
        {
            string path = CachePath(drive);
            if (!File.Exists(path)) return null;
            string json = File.ReadAllText(path);
            var dto = JsonSerializer.Deserialize<CachedDriveTree>(json);
            if (dto?.Root == null || string.IsNullOrWhiteSpace(dto.Drive))
                return null;

            scannedAtUtc = dto.ScannedAtUtc;
            string rootPath = dto.Drive.EndsWith('\\') ? dto.Drive : dto.Drive + "\\";
            var root = new FileEntry
            {
                Name = rootPath,
                FullPath = rootPath,
                Kind = EntryKind.Directory,
                Size = dto.RootSize,
                Allocated = dto.RootAllocated,
                FileCount = dto.FileCount,
                FolderCount = dto.FolderCount,
                IsCachePartial = dto.Root.Partial,
            };

            if (dto.Root.Children != null)
            {
                foreach (var childDto in dto.Root.Children)
                {
                    var child = MaterializeDir(childDto, root, rootPath, depth: 1);
                    root.Children.Add(child);
                }
            }
            return root;
        }
        catch (Exception ex)
        {
            AppLog.Record("Scan", ex, "load tree cache " + LogRedactor.ScrubPath(CachePath(drive)));
            return null;
        }
    }

    private static FileEntry MaterializeDir(CachedDirNode dto, FileEntry parent, string parentPath, int depth)
    {
        string full = Path.Combine(parentPath, dto.Name);
        if (dto.IsFile)
        {
            return new FileEntry
            {
                Name = dto.Name,
                FullPath = full,
                Kind = EntryKind.File,
                Category = FileClassifier.Classify(dto.Name),
                Parent = parent,
                Size = dto.Size,
                Allocated = dto.Allocated > 0 ? dto.Allocated : dto.Size,
                IsHidden = dto.IsHidden,
                IsSystem = dto.IsSystem,
                IsReparsePoint = dto.IsReparsePoint,
                Modified = dto.ModifiedTicks > 0 ? new DateTime(dto.ModifiedTicks, DateTimeKind.Local) : DateTime.MinValue,
            };
        }

        // fc / dc 是递归总数。比较当前层时，子目录已经代表了它的全部后代。
        long coveredFolders = 0, coveredFiles = 0;
        if (dto.Children != null)
        {
            foreach (var c in dto.Children)
            {
                if (c.IsFile) coveredFiles++;
                else
                {
                    coveredFolders += 1L + c.FolderCount;
                    coveredFiles += c.FileCount;
                }
            }
        }

        bool inferredPartial = dto.FolderCount > coveredFolders || (dto.FileCount > coveredFiles && dto.Size > 0);

        var dir = new FileEntry
        {
            Name = dto.Name,
            FullPath = full,
            Kind = EntryKind.Directory,
            Parent = parent,
            Size = dto.Size,
            Allocated = dto.Allocated,
            FileCount = dto.FileCount,
            FolderCount = dto.FolderCount,
            IsHidden = dto.IsHidden,
            IsSystem = dto.IsSystem,
            IsReparsePoint = dto.IsReparsePoint,
            IsCachePartial = dto.Partial || inferredPartial,
            Modified = dto.ModifiedTicks > 0 ? new DateTime(dto.ModifiedTicks, DateTimeKind.Local) : DateTime.MinValue,
        };

        if (dto.Children != null)
        {
            foreach (var c in dto.Children)
                dir.Children.Add(MaterializeDir(c, dir, full, depth + 1));
        }
        return dir;
    }

    public static void Save(FileEntry root, CancellationToken ct = default)
    {
        if (root == null || string.IsNullOrWhiteSpace(root.FullPath)) return;
        string path = CachePath(root.FullPath);
        string tmp = path + ".tmp";
        try
        {
            ct.ThrowIfCancellationRequested();
            int remaining = MaxNodes;
            var dto = new CachedDriveTree
            {
                Drive = root.FullPath,
                ScannedAtUtc = DateTime.UtcNow,
                RootSize = root.Size,
                RootAllocated = root.Allocated,
                FileCount = root.FileCount,
                FolderCount = root.FolderCount,
                Root = CaptureDir(root, depth: 0, ref remaining, ct),
            };

            string dir = Path.GetDirectoryName(path)!;
            Directory.CreateDirectory(dir);

            string json = JsonSerializer.Serialize(dto, new JsonSerializerOptions
            {
                DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingDefault,
            });
            ct.ThrowIfCancellationRequested();
            File.WriteAllText(tmp, json);
            File.Move(tmp, path, overwrite: true);
        }
        catch (OperationCanceledException)
        {
            TryDelete(tmp);
        }
        catch (Exception ex)
        {
            TryDelete(tmp);
            AppLog.Record("Scan", ex, "save tree cache " + LogRedactor.ScrubPath(path));
        }
    }

    private static CachedDirNode CaptureDir(FileEntry dir, int depth, ref int remaining, CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        var node = new CachedDirNode
        {
            Name = dir.Name,
            Size = dir.Size,
            Allocated = dir.Allocated,
            FileCount = dir.FileCount,
            FolderCount = dir.FolderCount,
            IsHidden = dir.IsHidden,
            IsSystem = dir.IsSystem,
            IsReparsePoint = dir.IsReparsePoint,
            ModifiedTicks = dir.Modified == DateTime.MinValue ? 0 : dir.Modified.Ticks,
        };

        if (!dir.HasChildren) return node;
        if (depth >= MaxDepth || remaining <= 0)
        {
            node.Partial = true;
            return node;
        }

        var subDirs = new List<FileEntry>();
        var largeFiles = new List<FileEntry>();
        foreach (var child in dir.ChildList)
        {
            if (child.IsFilesGroup) continue;
            if (child.IsDirectory)
                subDirs.Add(child);
            else if (child.Size >= MinCachedFileBytes)
                largeFiles.Add(child);
        }

        if (subDirs.Count == 0 && largeFiles.Count == 0)
        {
            node.Partial = dir.FolderCount > 0 || (dir.FileCount > 0 && dir.Size > 0);
            return node;
        }

        subDirs.Sort(static (a, b) => b.Size.CompareTo(a.Size));
        // 有限预算下也要留下大文件线索，避免子目录挤占所有名额。
        int fileSlots = Math.Min(largeFiles.Count, Math.Min(MaxFilesPerDir, remaining / 2));
        int takeDirs = Math.Min(subDirs.Count, Math.Min(depth == 0 ? 120 : 60, remaining - fileSlots));
        remaining -= takeDirs;

        largeFiles.Sort(static (a, b) => b.Size.CompareTo(a.Size));
        int takeFiles = remaining > 0 ? Math.Min(largeFiles.Count, Math.Min(MaxFilesPerDir, remaining)) : 0;
        remaining -= takeFiles;

        node.Partial = takeDirs < subDirs.Count || takeFiles < largeFiles.Count;

        int totalChildren = takeDirs + takeFiles;
        if (totalChildren == 0) return node;

        node.Children = new List<CachedDirNode>(totalChildren);
        // 为后面的盘根目录保留一层摘要，避免前几个大目录耗完 8000 项预算。
        int reserved = 0;
        if (depth == 0)
            for (int i = 0; i < takeDirs; i++) reserved += Math.Min(64, subDirs[i].ChildCount);
        for (int i = 0; i < takeDirs; i++)
        {
            if (depth == 0) reserved -= Math.Min(64, subDirs[i].ChildCount);
            int budget = Math.Max(0, remaining - reserved);
            int available = budget;
            node.Children.Add(CaptureDir(subDirs[i], depth + 1, ref budget, ct));
            remaining -= available - budget;
        }
        for (int i = 0; i < takeFiles; i++)
        {
            var f = largeFiles[i];
            node.Children.Add(new CachedDirNode
            {
                Name = f.Name,
                Size = f.Size,
                Allocated = f.Allocated,
                IsHidden = f.IsHidden,
                IsSystem = f.IsSystem,
                IsReparsePoint = f.IsReparsePoint,
                IsFile = true,
                ModifiedTicks = f.Modified == DateTime.MinValue ? 0 : f.Modified.Ticks,
            });
        }

        return node;
    }

    private static void TryDelete(string path)
    {
        try { if (File.Exists(path)) File.Delete(path); }
        catch { }
    }
}
