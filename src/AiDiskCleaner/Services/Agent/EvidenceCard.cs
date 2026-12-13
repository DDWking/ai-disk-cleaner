using System.Globalization;
using System.IO;
using System.Text.RegularExpressions;
using AiDiskCleaner.Core.Firewall;
using AiDiskCleaner.Models;

namespace AiDiskCleaner.Services.Agent;

/// <summary>扩展名 × 数量 × 字节（证据卡里的 typeMix 项）。</summary>
public sealed record TypeMixEntry(string Ext, int Count, long Bytes);

/// <summary>隐藏/系统/重解析点。重解析点单独列出，避免模型误以为普通目录。</summary>
public sealed record CardAttrs(bool Hidden, bool System, bool Reparse);

/// <summary>本地规则命中（P0 先留结构，P1 接 CleanReport 后填）。</summary>
public sealed record CardRuleRef(string Id, double Confidence);

/// <summary>
/// 证据卡：唯一允许出站的目录事实。
///
/// 同一 scanId + folderId + cardVersion 保持确定性。
/// </summary>
public sealed record EvidenceCard(
    string FolderId,
    string? RelPath,
    int Depth,
    long SizeBytes,
    long AllocatedBytes,
    int FileCount,
    int FolderCount,
    int DirectFolderCount,
    string Modified,
    int AgeDays,
    IReadOnlyList<TypeMixEntry> TypeMix,
    IReadOnlyList<string> Samples,
    IReadOnlyList<string> SampleDirs,
    string ProductHint,
    CardAttrs Attrs,
    IReadOnlyList<CardRuleRef> Rules,
    bool Truncated,
    string CardVersion,
    string? FullPath = null)
{
    /// <summary>本地软件签名 key（AppSignatures.Classify 的 Key），用于校验 app: 证据引用。</summary>
    public string? AppKey { get; init; }
    public string? ClassificationHint { get; init; }

    /// <summary>目录及一层子项内检测到的工程/模型标识（如 .git、package.json、.safetensors）。</summary>
    public IReadOnlyList<string> ProjectMarkers { get; init; } = Array.Empty<string>();

    /// <summary>按体积降序排列的头部子目录摘要（name + 格式化体积）。</summary>
    public IReadOnlyList<string> TopSubDirs { get; init; } = Array.Empty<string>();

    /// <summary>本地结构与活跃信号标签（如 recent:&lt;7d、has-exe、game-marker、keep-sig）。</summary>
    public IReadOnlyList<string> ActiveSignals { get; init; } = Array.Empty<string>();
}

public enum CardPrivacyMode
{
    /// <summary>默认：只出相对路径，用户名替换为 %USER%，并经出站防火墙脱敏。</summary>
    Relative,

    /// <summary>出完整路径（需用户显式开启）。</summary>
    Full,

    /// <summary>不出路径。</summary>
    Off,
}

public sealed class EvidenceCardOptions
{
    public CardPrivacyMode Privacy { get; init; } = CardPrivacyMode.Relative;

    public string CardVersion { get; init; } = "card-v1";

    /// <summary>可选规则来源（P1 注入 CleanReport 的命中；P0 为空）。</summary>
    public Func<FileEntry, IReadOnlyList<CardRuleRef>>? Rules { get; init; }
    public Func<FileEntry, string?>? ReadProduct { get; init; }
}

/// <summary>证据卡构建器：纯函数，只读内存树，不碰文件系统。</summary>
public static class EvidenceCardBuilder
{
    public const int MaxTypeMix = 8;
    public const int MaxSamples = 6;
    public const int MaxSampleDirs = 5;
    public const int MaxProjectMarkers = 6;
    public const int MaxTopSubDirs = 6;

    private static readonly Regex UserSegment = new(
        @"(^|\\)Users\\([^\\]+)(?=\\|$)",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);

    private static readonly HashSet<string> ExactMarkerNames = new(StringComparer.OrdinalIgnoreCase)
    {
        ".git", "package.json", "Cargo.toml", "pyproject.toml", "pyvenv.cfg",
        "go.mod", "pom.xml", "build.gradle", "build.gradle.kts", "CMakeLists.txt",
        "Dockerfile", "tsconfig.json", "requirements.txt",
    };

    private static readonly HashSet<string> MarkerExtensions = new(StringComparer.OrdinalIgnoreCase)
    {
        ".sln", ".csproj", ".fsproj", ".safetensors", ".gguf",
    };

    private static readonly HashSet<string> GameSignals = new(StringComparer.OrdinalIgnoreCase)
    {
        "steamapps", "steam_api64.dll", "steam_api.dll", "UnityPlayer.dll", "UnrealEngine",
    };

    internal static bool IsUsefulSample(string name) =>
        Path.GetExtension(name).ToLowerInvariant() is not (".dll" or ".pdb" or ".obj" or ".lib" or ".tmp" or ".log");

    internal static int SampleRank(string name) =>
        name.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) ? 0 :
        ExactMarkerNames.Contains(name) || MarkerExtensions.Contains(Path.GetExtension(name)) ? 1 : 2;

    public static EvidenceCard Build(ScanSession session, FolderIndex index, FileEntry dir, EvidenceCardOptions? options = null)
    {
        options ??= new EvidenceCardOptions();

        var files = new List<FileEntry>();
        var dirs = new List<FileEntry>();
        foreach (var child in dir.ChildList)
        {
            if (child.IsDirectory)
            {
                if (!child.IsFilesGroup) dirs.Add(child);
            }
            else
            {
                files.Add(child);
            }
        }

        var typeMix = BuildTypeMix(files);
        var rankedFiles = files
            .Where(f => IsUsefulSample(f.Name))
            .OrderBy(f => SampleRank(f.Name))
            .ThenByDescending(f => f.Size)
            .ThenBy(f => f.Name, StringComparer.Ordinal)
            .Take(MaxSamples)
            .ToList();
        var samples = rankedFiles
            .Select(f => SanitizeOutbound(f.Name, options.Privacy))
            .ToList();
        string product = AppSignatures.FriendlyName(dir.FullPath) ?? "";
        if (options.ReadProduct != null && rankedFiles.FirstOrDefault() is { } exe
            && SampleRank(exe.Name) == 0 && !exe.IsReparsePoint && !dir.IsReparsePoint)
        {
            string? info = options.ReadProduct(exe);
            if (!string.IsNullOrWhiteSpace(info))
                product = SanitizeOutbound(info, CardPrivacyMode.Relative);
        }

        var orderedDirs = dirs
            .OrderByDescending(d => d.Size)
            .ThenBy(d => d.Name, StringComparer.Ordinal)
            .ToList();

        var sampleDirs = orderedDirs
            .Take(MaxSampleDirs)
            .Select(d => SanitizeOutbound(d.Name, options.Privacy))
            .ToList();

        var topSubDirs = orderedDirs
            .Take(MaxTopSubDirs)
            .Select(d => $"{SanitizeOutbound(d.Name, options.Privacy)} ({FileEntry.FormatSize(d.Size)})")
            .ToList();

        string relPath = index.GetRelPath(dir);
        string? outboundRel = options.Privacy switch
        {
            CardPrivacyMode.Off => null,
            CardPrivacyMode.Full => relPath,
            _ => Redact(SanitizeOutbound(relPath, CardPrivacyMode.Relative)),
        };

        int ageDays = AgeDays(session, dir.Modified);
        var (markers, signals) = InspectSignalsFromMemoryTree(dir, ageDays);

        return new EvidenceCard(
            FolderId: index.GetFolderId(dir) ?? FolderIndex.MakeFolderId(relPath),
            RelPath: outboundRel,
            Depth: index.GetDepth(dir),
            SizeBytes: dir.Size,
            AllocatedBytes: dir.Allocated,
            FileCount: dir.FileCount,
            FolderCount: dir.FolderCount,
            DirectFolderCount: dirs.Count,
            Modified: FormatModified(dir.Modified),
            AgeDays: ageDays,
            TypeMix: typeMix,
            Samples: samples,
            SampleDirs: sampleDirs,
            ProductHint: product,
            Attrs: new CardAttrs(dir.IsHidden, dir.IsSystem, dir.IsReparsePoint),
            Rules: options.Rules?.Invoke(dir) ?? Array.Empty<CardRuleRef>(),
            Truncated: files.Count > MaxSamples || dirs.Count > MaxSampleDirs || CountExtensions(files) > MaxTypeMix,
            CardVersion: options.CardVersion,
            FullPath: options.Privacy == CardPrivacyMode.Full ? dir.FullPath : null)
        {
            AppKey = AppSignatures.Classify(dir.FullPath)?.Key,
            ProjectMarkers = markers,
            TopSubDirs = topSubDirs,
            ActiveSignals = signals,
        };
    }

    private static (IReadOnlyList<string> Markers, IReadOnlyList<string> Signals) InspectSignalsFromMemoryTree(FileEntry dir, int ageDays)
    {
        var markers = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        bool hasExe = false;
        bool hasGame = false;

        void InspectEntry(FileEntry entry)
        {
            string name = (entry.Name ?? "").Trim();
            if (name.Length == 0 || entry.IsFilesGroup) return;

            if (ExactMarkerNames.Contains(name))
                markers.Add(name);

            string ext = Path.GetExtension(name);
            if (MarkerExtensions.Contains(ext))
                markers.Add("*" + ext.ToLowerInvariant());

            if (GameSignals.Contains(name) || ext.Equals(".pak", StringComparison.OrdinalIgnoreCase))
                hasGame = true;

            if (!entry.IsDirectory && (ext.Equals(".exe", StringComparison.OrdinalIgnoreCase) || ext.Equals(".msi", StringComparison.OrdinalIgnoreCase)))
                hasExe = true;
        }

        InspectEntry(dir);
        foreach (var child in dir.ChildList)
        {
            InspectEntry(child);
            if (child.IsDirectory && !child.IsReparsePoint && child.ChildList.Count > 0)
            {
                int scanned = 0;
                foreach (var grand in child.ChildList)
                {
                    if (++scanned > 64) break;
                    InspectEntry(grand);
                }
            }
        }

        var signals = new List<string>(5);
        if (ageDays <= 7) signals.Add("recent:<7d");
        if (hasExe) signals.Add("has-exe");
        if (hasGame) signals.Add("game-marker");
        if (dir.IsReparsePoint) signals.Add("reparse");
        if (AppSignatures.Classify(dir.FullPath)?.Risk == CleanRisk.Keep) signals.Add("keep-sig");

        var sortedMarkers = markers
            .OrderBy(m => m, StringComparer.OrdinalIgnoreCase)
            .Take(MaxProjectMarkers)
            .ToList();

        return (sortedMarkers, signals);
    }

    private static string SanitizeOutbound(string? value, CardPrivacyMode privacy)
    {
        if (string.IsNullOrEmpty(value)) return "";
        if (privacy == CardPrivacyMode.Full) return value;
        return OutboundSanitizer.SanitizeInner(value, out _);
    }

    /// <summary>把用户目录名换掉：C:\Users\Alice\x → C:\Users\%USER%\x。</summary>
    public static string Redact(string? path)
    {
        if (string.IsNullOrEmpty(path)) return "";
        string redacted = UserSegment.Replace(path, m => m.Groups[1].Value + @"Users\%USER%");

        string machine = Environment.MachineName;
        if (!string.IsNullOrEmpty(machine))
        {
            redacted = redacted.Replace(@"\" + machine + @"\", @"\%PC%\", StringComparison.OrdinalIgnoreCase);
        }

        return redacted;
    }

    public static int AgeDays(ScanSession session, DateTime modified)
    {
        var modifiedOffset = modified.Kind == DateTimeKind.Unspecified
            ? new DateTimeOffset(modified, session.ScannedAt.Offset)
            : new DateTimeOffset(modified);
        double days = (session.ScannedAt - modifiedOffset).TotalDays;
        if (days < 0) return 0;
        return days > 36500 ? 36500 : (int)days;
    }

    public static string FormatModified(DateTime modified)
        => new DateTimeOffset(modified).ToString("yyyy-MM-dd'T'HH:mm:sszzz", CultureInfo.InvariantCulture);

    private static List<TypeMixEntry> BuildTypeMix(List<FileEntry> files)
    {
        var stats = new Dictionary<string, (int Count, long Bytes)>(StringComparer.Ordinal);
        foreach (var file in files)
        {
            string ext = ExtensionOf(file.Name);
            stats.TryGetValue(ext, out var item);
            stats[ext] = (item.Count + 1, item.Bytes + file.Size);
        }

        return stats
            .OrderByDescending(kv => kv.Value.Count)
            .ThenBy(kv => kv.Key, StringComparer.Ordinal)
            .Take(MaxTypeMix)
            .Select(kv => new TypeMixEntry(kv.Key, kv.Value.Count, kv.Value.Bytes))
            .ToList();
    }

    private static int CountExtensions(List<FileEntry> files)
    {
        var set = new HashSet<string>(StringComparer.Ordinal);
        foreach (var file in files) set.Add(ExtensionOf(file.Name));
        return set.Count;
    }

    private static string ExtensionOf(string name)
    {
        int dot = name.LastIndexOf('.');
        if (dot <= 0 || dot == name.Length - 1) return "noext";
        return name[(dot + 1)..].ToLowerInvariant();
    }
}
