using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using Xunit;

namespace AiDiskCleaner.Tests.Services;

public sealed class FolderSuggestionTests
{
    private const long MiB = 1024L * 1024;
    private static readonly DateTime Today = new(2026, 12, 14);

    private static FileEntry Folder(string name) => new()
    {
        Name = name, FullPath = @"X:\" + name, Size = 800 * MiB, Kind = EntryKind.Directory,
    };

    private static FileEntry Add(FileEntry dir, string name, int age = 100, long mb = 100)
    {
        var file = new FileEntry { Name = name, FullPath = dir.FullPath + @"\" + name,
            Modified = Today.AddDays(-age), Size = mb * MiB, Kind = EntryKind.File, Parent = dir };
        dir.Children.Add(file);
        return file;
    }

    [Fact]
    public void OnlyOldDownloadPackagesAreSummarizedAndComponentsAreNotNamed()
    {
        var folder = Folder("Downloads");
        Add(folder, "program-Setup.EXE", 90);
        Add(folder, "program.exe", 100);
        Add(folder, "recent.msi", 89);
        Add(folder, "Unknown.msi").Modified = DateTime.MinValue;
        var text = FolderSuggestionRules.Describe(folder, Today);
        Assert.Contains("1 个安装包", text);
        Assert.DoesNotContain(".EXE", text);
        folder.Name = "App";
        folder.FullPath = @"X:\App";
        Assert.Empty(FolderSuggestionRules.Describe(folder, Today));
    }

    [Fact]
    public void InstallerMatchesRedirectedAndChineseDownloadsButNotSiblingWithSamePrefix()
    {
        var folder = Folder("Tools");
        Add(folder, "old.msi");
        folder.FullPath = @"X:\Incoming\Tools";
        Assert.Contains("安装包", FolderSuggestionRules.Describe(folder, Today, @"x:\incoming"));
        Assert.Empty(FolderSuggestionRules.Describe(folder, Today, @"X:\In"));
        folder.FullPath = @"X:\下载\Tools";
        Assert.Contains("安装包", FolderSuggestionRules.Describe(folder, Today));
    }

    [Fact]
    public void ArchiveAndCopyAreOnlyHintsAndRequireMatchingEvidence()
    {
        var folder = Folder("Media");
        Add(folder, "Show.ZIP");
        var copy = Add(folder, "Show (1).zip", mb: 99);
        var extracted = Folder("show");
        extracted.IsReparsePoint = true;
        folder.Children.Add(extracted);
        Assert.Empty(FolderSuggestionRules.Describe(folder, Today));
        copy.Size = 100 * MiB;
        extracted.IsReparsePoint = false;
        var text = FolderSuggestionRules.Describe(folder, Today);
        Assert.Contains("同名目录", text);
        Assert.Contains("疑似副本", text);
        Assert.Contains("Show.ZIP", text);
        Assert.Contains("Show (1).zip", text);
        folder.IsCachePartial = true;
        Assert.Contains("仅依据已列出的内容", FolderSuggestionRules.Describe(folder, Today));
        folder.Children.Remove(extracted);
        folder.Children.Remove(copy);
        Assert.Empty(FolderSuggestionRules.Describe(folder, Today));
    }

    [Fact]
    public void PartialCacheCanProveAnOldImageButNotTheAgeOfTheWholeFolder()
    {
        var folder = Folder("Images");
        folder.IsCachePartial = true;
        folder.FileCount = 8000;
        Add(folder, "image.iso", 800, 700);
        var row = new OrganizeNode(folder, new FolderId(folder.FullPath, 1), 0, folder.Name);
        FolderSuggestionRules.Prepare(row);
        row.ApplyAiAnnotation(FolderColorTone.Yellow, "", "用途待确认");
        Assert.True(row.HasSuggestion);
        Assert.Contains("image.iso", row.ReviewSummary);
        Assert.False(row.IsLongUnchanged);
        Assert.False(row.IsChecked);
        row.IsKeptByUser = true;
        Assert.False(row.HasSuggestion);
    }

    [Theory]
    [InlineData("movie.mkv", 180, 1024, "大视频")]
    [InlineData("archive.rar", 90, 256, "旧压缩包")]
    [InlineData("image.iso", 90, 256, "旧镜像")]
    [InlineData("item.crdownload", 30, 8, "未完成下载")]
    public void ReviewOnlyFilesWithEnoughEvidence(string name, int days, long mb, string reason)
    {
        var folder = Folder("Storage");
        var file = Add(folder, name, days, mb);
        var hint = FolderSuggestionRules.Describe(folder, Today);
        Assert.Contains(reason, hint);
        Assert.Contains(name, hint);
        Assert.Contains(file.Modified.ToString("yyyy-MM-dd"), hint);
        file.Modified = file.Modified.AddDays(1);
        Assert.Empty(FolderSuggestionRules.Describe(folder, Today));
        file.Modified = DateTime.MinValue;
        Assert.Empty(FolderSuggestionRules.Describe(folder, Today));
    }

    [Fact]
    public void LargeDownloadRootNeedsNoChildListingButAnUnknownFolderGetsNoBlanketAdvice()
    {
        var folder = Folder("BaiduNetdiskDownload");
        folder.IsCachePartial = true;
        Assert.Contains("下载目录", FolderSuggestionRules.Describe(folder, Today));
        folder.Name = "Workspace";
        folder.FullPath = @"X:\Workspace";
        Assert.Empty(FolderSuggestionRules.Describe(folder, Today));
        folder.IsCachePartial = false;
        Add(folder, "bundle.zip", 180, 500);
        for (int i = 0; i < 4100; i++) Add(folder, $"app{i}.dll", 800, 1);
        Assert.Contains("bundle.zip", FolderSuggestionRules.Describe(folder, Today));
    }

    [Fact]
    public void MultipleVersionsNeedDistinctVersionDirectories()
    {
        var folder = Folder("Editor");
        folder.Children.Add(Folder("v2.0.0"));
        folder.Children.Add(Folder("2.0.0"));
        Assert.Empty(FolderSuggestionRules.Describe(folder, Today));
        folder.Children.Add(Folder("1.0.8"));
        Assert.Contains("2 个版本", FolderSuggestionRules.Describe(folder, Today));
    }

    [Fact]
    public void GrowthRequiresBaselineAndCannotOverrideGreenRedOrWhitelist()
    {
        var folder = Folder("Workspace");
        folder.Size = 4096 * MiB;
        var row = new OrganizeNode(folder, new FolderId(folder.FullPath, 1), 0, folder.Name);
        FolderSuggestionRules.Prepare(row);
        Assert.False(row.HasSuggestion);
        FolderSuggestionRules.Prepare(row, 2049 * MiB);
        Assert.False(row.HasSuggestion);
        FolderSuggestionRules.Prepare(row, 2048 * MiB);
        Assert.True(row.HasSuggestion);
        Assert.Contains(FileEntry.FormatSize(2048 * MiB), row.ColorBadgeTip);
        row.IsKeptByUser = true;
        Assert.False(row.HasSuggestion);
        row.IsKeptByUser = false;
        row.ContainsProtectedItem = true;
        Assert.False(row.HasSuggestion);
        row.ContainsProtectedItem = false;
        row.ApplyAiAnnotation(FolderColorTone.Green, "", "");
        Assert.False(row.HasSuggestion);
        row.ApplyAiAnnotation(FolderColorTone.Red, "", "");
        Assert.False(row.HasSuggestion);
        Assert.False(row.IsChecked);
    }
}
