using System.IO;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using Xunit;

namespace AiDiskCleaner.Tests.Services;

public sealed class RulesAndKeepTests : IDisposable
{
    private readonly string _tempDir;

    public RulesAndKeepTests()
    {
        _tempDir = Path.Combine(Path.GetTempPath(), "DashaoHuoRulesTests_" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(_tempDir);
    }

    public void Dispose()
    {
        try { Directory.Delete(_tempDir, recursive: true); } catch { }
    }

    [Fact]
    public void ModernToolSignaturesAreEnrichedWithoutLockingGamesOrModelsIntoKeep()
    {
        Assert.Equal(SigRisk.Safe, AppSignatures.Match(@"C:\Users\me\AppData\Local\uv\cache\wheels\a.whl")?.Sig.Risk);
        Assert.Equal(SigRisk.Safe, AppSignatures.Match(@"C:\Users\me\AppData\Local\go-build\00\001122")?.Sig.Risk);
        Assert.Equal(SigRisk.Safe, AppSignatures.Match(@"C:\Users\me\.triton\cache\kernel.ptx")?.Sig.Risk);
        Assert.Equal(SigRisk.Safe, AppSignatures.Match(@"D:\WeChat\xwechat_files\wxid_abc\cache\img.dat")?.Sig.Risk);
        Assert.Equal(SigRisk.Keep, AppSignatures.Match(@"D:\WeChat\xwechat_files\wxid_abc\db_storage\message.db")?.Sig.Risk);
        Assert.Equal(SigRisk.Safe, AppSignatures.Match(@"C:\Users\me\.codex\logs\codex.log")?.Sig.Risk);
        Assert.Equal(SigRisk.Keep, AppSignatures.Match(@"C:\Users\me\.codex\sessions\2026\rollout.jsonl")?.Sig.Risk);

        // Games, AI model weights, and Adobe tools MUST stay Cautious (待确认), never locked in Keep
        Assert.Equal(SigRisk.Cautious, AppSignatures.Match(@"C:\Users\me\.ollama\models\blobs\sha256-x")?.Sig.Risk);
        Assert.Equal(SigRisk.Cautious, AppSignatures.Match(@"C:\Users\me\.cache\huggingface\hub\models--llama")?.Sig.Risk);
        Assert.Equal(SigRisk.Cautious, AppSignatures.Match(@"D:\LM Studio\.lmstudio\models\qwen.gguf")?.Sig.Risk);
        Assert.Equal(SigRisk.Cautious, AppSignatures.Match(@"D:\ComfyUI\models\checkpoints\v1.safetensors")?.Sig.Risk);
        Assert.Equal(SigRisk.Cautious, AppSignatures.Match(@"D:\WeGameApps\rail_apps\DeltaForce")?.Sig.Risk);
        Assert.Equal(SigRisk.Cautious, AppSignatures.Match(@"C:\Program Files\Adobe\Adobe Lightroom\Lightroom.exe")?.Sig.Risk);
        Assert.Equal(SigRisk.Cautious, AppSignatures.Match(@"C:\Users\me\pnpm\store\v3\files")?.Sig.Risk);
    }

    [Fact]
    public void FolderClassificationSuggestCategoryRecognizesModernToolsGamesAndAdobeMedia()
    {
        var categories = ClassifyCategoryRule.DefaultPresets();

        static FileEntry MakeDir(string path) => new()
        {
            Name = Path.GetFileName(path),
            FullPath = path,
            Kind = EntryKind.Directory,
            Size = 2L * 1024 * 1024 * 1024,
        };

        static FolderClassificationService.ContentSummary EmptySummary() => new(
            1, 1, false, false, false, false,
            new List<(string, long, int)>(),
            new List<string>(),
            new List<string>(),
            new List<string>(),
            "");

        Assert.Equal("dev", FolderClassificationService.SuggestCategoryLocally(
            MakeDir(@"D:\Models\ollama"), EmptySummary(), ClassifySafetyTier.Safe, "", categories));
        Assert.Equal("dev", FolderClassificationService.SuggestCategoryLocally(
            MakeDir(@"D:\AI\huggingface"), EmptySummary(), ClassifySafetyTier.Safe, "", categories));
        Assert.Equal("games", FolderClassificationService.SuggestCategoryLocally(
            MakeDir(@"D:\XboxGames"), EmptySummary(), ClassifySafetyTier.ReviewGreenApp, "", categories));
        Assert.Equal("media", FolderClassificationService.SuggestCategoryLocally(
            MakeDir(@"D:\Adobe\Adobe Lightroom"), EmptySummary(), ClassifySafetyTier.ReviewGreenApp, "", categories));
    }

    [Fact]
    public void PersistentKeepStoreRoundTripsAndEnforcesDirectoryBoundaries()
    {
        string file = Path.Combine(_tempDir, "keep-list.json");
        var store = new PersistentKeepStore(file);

        Assert.True(store.Add(@"D:/Projects/MyApp/", "工作代码"));
        Assert.Single(store.ListAll());
        Assert.True(store.IsKept(@"D:\Projects\MyApp"));
        Assert.True(store.IsKept(@"D:\Projects\MyApp\bin\Release"));
        Assert.False(store.IsKept(@"D:\Projects\MyApp2"));
        Assert.False(store.IsKept(@"D:\Projects\My"));

        // Reload from disk
        var reloaded = new PersistentKeepStore(file);
        Assert.True(reloaded.IsKept(@"D:\Projects\MyApp\sub"));

        // Remove & Clear
        Assert.True(reloaded.Remove(@"D:\Projects\MyApp"));
        Assert.False(reloaded.IsKept(@"D:\Projects\MyApp"));

        // Corrupt JSON recovers without throwing
        File.WriteAllText(file, "{not-valid-json");
        var recovered = new PersistentKeepStore(file);
        Assert.Empty(recovered.ListAll());
    }

    [Fact]
    public void PreDeleteReminderServiceDetectsOpenFileLockAndNeverBlocksOnBadPaths()
    {
        string lockedFile = Path.Combine(_tempDir, "locked.db");
        using (var fs = new FileStream(lockedFile, FileMode.Create, FileAccess.ReadWrite, FileShare.None))
        {
            fs.WriteByte(1);
            fs.Flush();

            var result = PreDeleteReminderService.Inspect(new[] { _tempDir }, timeoutMs: 800, maxFiles: 32);
            Assert.True(result.HasReminders);
            Assert.NotEmpty(result.LockingProcesses);
            Assert.Contains("占用", result.FormatBannerText(), StringComparison.Ordinal);
        }

        // Running process path + non-existent target check must remain safe and respect boundaries
        string runningTarget = Path.Combine(_tempDir, "AppRoot");
        var injected = PreDeleteReminderService.InspectInternal(
            new[] { runningTarget, @"Z:\Does\Not\Exist\Ever" },
            timeoutMs: 400,
            maxFiles: 16,
            CancellationToken.None,
            processPathsProvider: () => new[] { Path.Combine(runningTarget, "bin", "worker.exe"), @"D:\AppRoot2\other.exe" },
            shortcutDirsProvider: () => Array.Empty<string>());

        Assert.True(injected.HasReminders);
        Assert.Contains("worker.exe", injected.RunningFromTarget);
        Assert.DoesNotContain("other.exe", injected.RunningFromTarget);
    }
}
