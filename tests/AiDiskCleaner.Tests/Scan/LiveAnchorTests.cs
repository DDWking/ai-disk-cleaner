using System.Buffers.Binary;
using System.Diagnostics;
using System.IO;
using System.Text;
using AiDiskCleaner.Core.Agent;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Scan;
using AiDiskCleaner.Native;
using AiDiskCleaner.Tests.Execution;
using Xunit;
using Xunit.Abstractions;

namespace AiDiskCleaner.Tests.Scan;

public sealed class LiveAnchorTests : IDisposable
{
    private readonly ITestOutputHelper _output;
    private readonly string _tempDir;

    public LiveAnchorTests(ITestOutputHelper output)
    {
        _output = output;
        _tempDir = Path.Combine(Path.GetTempPath(), "AiDiskCleaner_LiveAnchor_" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(_tempDir);
    }

    public void Dispose()
    {
        if (Directory.Exists(_tempDir))
        {
            Directory.Delete(_tempDir, recursive: true);
        }
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void ShellShortcutRootsLimitDesktopsButRecurseThroughStartMenus(bool strict)
    {
        var folders = new Dictionary<Environment.SpecialFolder, string>
        {
            [Environment.SpecialFolder.DesktopDirectory] = Path.Combine(_tempDir, "desktop"),
            [Environment.SpecialFolder.CommonDesktopDirectory] = Path.Combine(_tempDir, "common-desktop"),
            [Environment.SpecialFolder.Programs] = Path.Combine(_tempDir, "programs"),
            [Environment.SpecialFolder.CommonPrograms] = Path.Combine(_tempDir, "common-programs"),
        };
        foreach (string path in folders.Values) Directory.CreateDirectory(path);

        var roots = LiveAnchorCollector.GetShellShortcutRoots(folder => folders[folder], strict);

        Assert.Equal(4, roots.Count);
        Assert.Equal(0, roots[LiveAnchorMap.NormalizePath(folders[Environment.SpecialFolder.DesktopDirectory])]);
        Assert.Equal(0, roots[LiveAnchorMap.NormalizePath(folders[Environment.SpecialFolder.CommonDesktopDirectory])]);
        Assert.Equal(int.MaxValue, roots[LiveAnchorMap.NormalizePath(folders[Environment.SpecialFolder.Programs])]);
        Assert.Equal(int.MaxValue, roots[LiveAnchorMap.NormalizePath(folders[Environment.SpecialFolder.CommonPrograms])]);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void ShellShortcutRootsMergeNormalizedPathsUsingMaximumDepth(bool strict)
    {
        var roots = LiveAnchorCollector.GetShellShortcutRoots(folder => folder switch
        {
            Environment.SpecialFolder.DesktopDirectory => _tempDir,
            Environment.SpecialFolder.CommonDesktopDirectory => _tempDir.ToUpperInvariant(),
            Environment.SpecialFolder.Programs => _tempDir.Replace('\\', '/') + "/",
            Environment.SpecialFolder.CommonPrograms => _tempDir.ToLowerInvariant() + "\\",
            _ => throw new ArgumentOutOfRangeException(nameof(folder)),
        }, strict);

        var root = Assert.Single(roots);
        Assert.Equal(LiveAnchorMap.NormalizePath(_tempDir), root.Key);
        Assert.Equal(int.MaxValue, root.Value);
    }

    // =========================================================================
    // BinaryShellLinkParser Tests
    // =========================================================================

    [Theory]
    [InlineData("Scoop", "scoop", "fixture-app", "current/manifest.json", "{\"version\":\"must-not-read\"}")]
    [InlineData("Chocolatey", "choco", "fixture-package", "fixture.nuspec", "<package><metadata><id>must-not-read</id><version>99</version><authors>secret</authors></metadata></package>")]
    [InlineData("npm", "npm", "@fixture/package", "package.json", "{\"name\":\"must-not-read\",\"version\":\"99\",\"author\":\"secret\"}")]
    public void PackageAnchorsUseOnlySafeDirectoryMetadata(string publisher, string source, string name, string manifest, string content)
    {
        string packageDir = Path.Combine(_tempDir, "package");
        string file = Path.Combine(packageDir, manifest);
        Directory.CreateDirectory(Path.GetDirectoryName(file)!);
        File.WriteAllText(file, content);
        var anchors = new List<LiveAnchorRecord>();
        LiveAnchorCollector.AddPackageDirectoryAnchor(packageDir, name, publisher, source, anchors);
        var unlocked = Assert.Single(anchors);
        Assert.Equal(name, unlocked.DisplayName);
        Assert.Equal(publisher, unlocked.Publisher);
        Assert.Null(unlocked.Version);
        Assert.Equal(LiveAnchorMap.NormalizePath(packageDir), unlocked.InstallPath);
        anchors.Clear();
        using (var exclusive = new FileStream(file, FileMode.Open, FileAccess.ReadWrite, FileShare.None))
            LiveAnchorCollector.AddPackageDirectoryAnchor(packageDir, name, publisher, source, anchors);
        Assert.Equal(unlocked, Assert.Single(anchors));
        anchors.Clear();
        LiveAnchorCollector.AddPackageDirectoryAnchor(Path.Combine(_tempDir, "missing"), name, publisher, source, anchors);
        Assert.Empty(anchors);
    }

    [Fact]
    public void BinaryShellLinkParser_ParsesValidAnsiLinkInfoAndStringData()
    {
        byte[] lnkBytes = BuildSyntheticLnk(
            unicodeLinkInfo: false,
            unicodeStrings: false,
            includeIdList: false,
            localBasePath: @"C:\Program Files\ContosoApp\",
            commonPathSuffix: @"\bin\contoso.exe",
            networkShareName: null,
            description: "Contoso Desktop Client",
            relativePath: @"..\ContosoApp\bin\contoso.exe",
            workingDirectory: @"C:\Program Files\ContosoApp\bin",
            arguments: "--profile default --silent",
            iconLocation: @"C:\Program Files\ContosoApp\bin\contoso.exe",
            envVariableTarget: null);

        bool ok = BinaryShellLinkParser.TryParse(lnkBytes, out ParsedShellLink? parsed);

        Assert.True(ok);
        Assert.NotNull(parsed);
        Assert.Equal(@"C:\Program Files\ContosoApp\bin\contoso.exe", parsed.TargetPath);
        Assert.Equal(@"..\ContosoApp\bin\contoso.exe", parsed.RelativePath);
        Assert.Equal(@"C:\Program Files\ContosoApp\bin", parsed.WorkingDirectory);
        Assert.Equal("--profile default --silent", parsed.Arguments);
        Assert.Equal(@"C:\Program Files\ContosoApp\bin\contoso.exe", parsed.IconLocation);
        Assert.Equal("Contoso Desktop Client", parsed.Description);
        Assert.False(parsed.IsNetworkTarget);
    }

    [Fact]
    public void BinaryShellLinkParser_ParsesUnicodeLinkInfoWithIdListSkipAndUnicodeStringData()
    {
        byte[] lnkBytes = BuildSyntheticLnk(
            unicodeLinkInfo: true,
            unicodeStrings: true,
            includeIdList: true,
            localBasePath: @"D:\工具集合\演示应用",
            commonPathSuffix: @"启动器.exe",
            networkShareName: null,
            description: "测试应用快捷方式",
            relativePath: @"演示应用\启动器.exe",
            workingDirectory: @"D:\工具集合\演示应用",
            arguments: "--lang zh-CN --mode fast",
            iconLocation: @"D:\工具集合\演示应用\app.ico",
            envVariableTarget: null);

        bool ok = BinaryShellLinkParser.TryParse(lnkBytes, out ParsedShellLink? parsed);

        Assert.True(ok);
        Assert.NotNull(parsed);
        Assert.Equal(@"D:\工具集合\演示应用\启动器.exe", parsed.TargetPath);
        Assert.Equal("测试应用快捷方式", parsed.Description);
        Assert.Equal(@"演示应用\启动器.exe", parsed.RelativePath);
        Assert.Equal(@"D:\工具集合\演示应用", parsed.WorkingDirectory);
        Assert.Equal("--lang zh-CN --mode fast", parsed.Arguments);
        Assert.Equal(@"D:\工具集合\演示应用\app.ico", parsed.IconLocation);
        Assert.False(parsed.IsNetworkTarget);
    }

    [Fact]
    public void BinaryShellLinkParser_FallsBackToEnvironmentVariableDataBlock_WhenLinkInfoAbsent()
    {
        byte[] lnkBytes = BuildSyntheticLnk(
            unicodeLinkInfo: false,
            unicodeStrings: true,
            includeIdList: false,
            localBasePath: null,
            commonPathSuffix: null,
            networkShareName: null,
            description: null,
            relativePath: null,
            workingDirectory: @"%SystemRoot%\System32",
            arguments: null,
            iconLocation: null,
            envVariableTarget: @"%SystemRoot%\System32\notepad.exe");

        bool ok = BinaryShellLinkParser.TryParse(lnkBytes, out ParsedShellLink? parsed);

        Assert.True(ok);
        Assert.NotNull(parsed);
        string expected = Environment.ExpandEnvironmentVariables(@"%SystemRoot%\System32\notepad.exe");
        Assert.Equal(expected, parsed.TargetPath);
        Assert.False(parsed.IsNetworkTarget);

        // Also verify ANSI-only fallback when Unicode buffer in EnvironmentVariableDataBlock is empty
        byte[] ansiOnlyEnvLnk = BuildSyntheticLnk(
            unicodeLinkInfo: false,
            unicodeStrings: false,
            includeIdList: false,
            localBasePath: null,
            commonPathSuffix: null,
            networkShareName: null,
            description: null,
            relativePath: null,
            workingDirectory: null,
            arguments: null,
            iconLocation: null,
            envVariableTarget: @"%SystemRoot%\System32\calc.exe",
            omitUnicodeInEnvBlock: true);

        Assert.True(BinaryShellLinkParser.TryParse(ansiOnlyEnvLnk, out ParsedShellLink? ansiParsed));
        Assert.NotNull(ansiParsed);
        Assert.Equal(Environment.ExpandEnvironmentVariables(@"%SystemRoot%\System32\calc.exe"), ansiParsed.TargetPath);
    }

    [Fact]
    public void BinaryShellLinkParser_FlagsUncNetworkTarget()
    {
        byte[] lnkBytes = BuildSyntheticLnk(
            unicodeLinkInfo: false,
            unicodeStrings: false,
            includeIdList: false,
            localBasePath: null,
            commonPathSuffix: @"tools\deploy.exe",
            networkShareName: @"\\fileserver\shared",
            description: "Network Tool",
            relativePath: null,
            workingDirectory: null,
            arguments: null,
            iconLocation: null,
            envVariableTarget: null);

        bool ok = BinaryShellLinkParser.TryParse(lnkBytes, out ParsedShellLink? parsed);

        Assert.True(ok);
        Assert.NotNull(parsed);
        Assert.True(parsed.IsNetworkTarget);
        Assert.Equal(@"\\fileserver\shared\tools\deploy.exe", parsed.TargetPath);
    }

    [Fact]
    public void BinaryShellLinkParser_ResolvesRelativePathFromMemoryWithoutOpeningFile()
    {
        string lnkSubDir = Path.Combine(_tempDir, "shortcuts");
        Directory.CreateDirectory(lnkSubDir);
        string lnkFile = Path.Combine(lnkSubDir, "demo.lnk");

        byte[] lnkBytes = BuildSyntheticLnk(
            unicodeLinkInfo: false,
            unicodeStrings: true,
            includeIdList: false,
            localBasePath: null,
            commonPathSuffix: null,
            networkShareName: null,
            description: null,
            relativePath: @"..\bin\tool.exe",
            workingDirectory: null,
            arguments: null,
            iconLocation: null,
            envVariableTarget: null);

        Assert.False(File.Exists(lnkFile));
        bool ok = BinaryShellLinkParser.TryParse(lnkBytes, lnkFile, out ParsedShellLink? parsed);

        Assert.True(ok);
        Assert.NotNull(parsed);
        string expected = Path.GetFullPath(Path.Combine(_tempDir, "bin", "tool.exe"));
        Assert.Equal(expected, parsed.TargetPath);
    }

    [Fact]
    public void BinaryShellLinkParser_TryParseFile_ResolvesRelativePathWhenTargetMissing()
    {
        string lnkSubDir = Path.Combine(_tempDir, "shortcuts");
        Directory.CreateDirectory(lnkSubDir);
        string lnkFile = Path.Combine(lnkSubDir, "demo.lnk");
        byte[] lnkBytes = BuildSyntheticLnk(
            unicodeLinkInfo: false, unicodeStrings: true, includeIdList: false,
            localBasePath: null, commonPathSuffix: null, networkShareName: null,
            description: null, relativePath: @"..\bin\tool.exe", workingDirectory: null,
            arguments: null, iconLocation: null, envVariableTarget: null);
        File.WriteAllBytes(lnkFile, lnkBytes);

        Assert.True(BinaryShellLinkParser.TryParseFile(lnkFile, out ParsedShellLink? parsed));
        string expected = Path.Combine(_tempDir, "bin", "tool.exe");
        Assert.False(File.Exists(expected));
        Assert.Equal(expected, parsed!.TargetPath);
    }

    [Fact]
    public void LocalAnchorReaders_RejectReparseAncestorsAndUseNoRecallFlags()
    {
        uint required = V4ScanNative.FILE_FLAG_OPEN_NO_RECALL | V4ScanNative.FILE_FLAG_OPEN_REPARSE_POINT;
        Assert.Equal(required, V4ScanNative.SAFE_METADATA_OPEN_FLAGS & required);
        string physical = Path.Combine(_tempDir, "physical");
        string junction = Path.Combine(_tempDir, "junction");
        Directory.CreateDirectory(physical);
        File.WriteAllBytes(Path.Combine(physical, "demo.lnk"), BuildMinimalValidHeader(0u));
        File.WriteAllText(Path.Combine(physical, "task"), @"<Task><Actions><Exec><Command>C:\Tools\app.exe</Command></Exec></Actions></Task>");
        Assert.True(BinaryShellLinkParser.TryParseFile(Path.Combine(physical, "demo.lnk"), out _));
        Assert.Equal(@"C:\Tools\app.exe", LiveAnchorCollector.TryExtractTaskXmlCommand(Path.Combine(physical, "task")));
        RetainedHandleRegressionTests.CreateJunction(junction, physical);
        try
        {
            Assert.False(BinaryShellLinkParser.TryParseFile(Path.Combine(junction, "demo.lnk"), out var parsed));
            Assert.Null(parsed);
            Assert.Null(LiveAnchorCollector.TryExtractTaskXmlCommand(Path.Combine(junction, "task")));
        }
        finally
        {
            Directory.Delete(junction);
        }
    }

    [Theory]
    [InlineData(@"<Task xmlns=""http://schemas.microsoft.com/windows/2004/02/mit/task""><Actions><Exec><Command> C:\Tools\app.exe </Command></Exec></Actions></Task>", @"C:\Tools\app.exe")]
    [InlineData(@"<!DOCTYPE Task [<!ENTITY cmd 'C:\Tools\app.exe'>]><Task><Command>&cmd;</Command></Task>", null)]
    [InlineData(@"<!DOCTYPE Task SYSTEM 'file:///nonexistent-task.dtd'><Task><Command>C:\Tools\app.exe</Command></Task>", null)]
    [InlineData(@"<!DOCTYPE Task [<!ENTITY cmd SYSTEM 'file:///nonexistent-command.txt'>]><Task><Command>&cmd;</Command></Task>", null)]
    [InlineData("<Task><Command>", null)]
    [InlineData("", null)]
    public void ScheduledTaskXml_UsesSafeBoundedReaderWithoutDtdResolution(string xml, string? expected)
    {
        string taskFile = Path.Combine(_tempDir, "task");
        File.WriteAllText(taskFile, xml);
        Assert.Equal(expected, LiveAnchorCollector.TryExtractTaskXmlCommand(taskFile));
        if (expected != null)
            Assert.Equal(expected, LiveAnchorCollector.ExtractExecutablePath(expected));
    }

    [Fact]
    public void LocalAnchorReaders_RejectMissingOversizedAndParentlessFiles()
    {
        Assert.False(BinaryShellLinkParser.TryParseFile(Path.Combine(_tempDir, "missing.lnk"), out _));
        Assert.False(BinaryShellLinkParser.TryParseFile("demo.lnk", out _));
        Assert.Null(LiveAnchorCollector.TryExtractTaskXmlCommand(Path.Combine(_tempDir, "missing-task")));
        Assert.Null(LiveAnchorCollector.TryExtractTaskXmlCommand("task"));
        string hugeFile = Path.Combine(_tempDir, "oversized.lnk");
        using (var stream = new FileStream(hugeFile, FileMode.Create, FileAccess.Write))
            stream.SetLength(BinaryShellLinkParser.MaxLnkFileBytes + 1024);
        Assert.False(BinaryShellLinkParser.TryParseFile(hugeFile, out _));
        Assert.Null(LiveAnchorCollector.TryExtractTaskXmlCommand(hugeFile));
    }

    [Fact]
    public void BinaryShellLinkParser_RejectsCorruptTruncatedAndOversizedInputsSafely()
    {
        Assert.False(BinaryShellLinkParser.TryParse(ReadOnlySpan<byte>.Empty, out _));
        Assert.False(BinaryShellLinkParser.TryParse(new byte[32], out _));

        // Wrong HeaderSize
        byte[] badHeaderSize = BuildMinimalValidHeader(0u);
        BinaryPrimitives.WriteUInt32LittleEndian(badHeaderSize.AsSpan(0, 4), 0x40u);
        Assert.False(BinaryShellLinkParser.TryParse(badHeaderSize, out _));

        // Wrong LinkCLSID
        byte[] badClsid = BuildMinimalValidHeader(0u);
        badClsid[4] ^= 0xFF;
        Assert.False(BinaryShellLinkParser.TryParse(badClsid, out _));

        // Truncated IDList
        byte[] truncatedIdList = BuildMinimalValidHeader(0x01u);
        byte[] truncatedIdPayload = new byte[truncatedIdList.Length + 4];
        truncatedIdList.CopyTo(truncatedIdPayload, 0);
        BinaryPrimitives.WriteUInt16LittleEndian(truncatedIdPayload.AsSpan(76, 2), 500);
        Assert.False(BinaryShellLinkParser.TryParse(truncatedIdPayload, out _));

        // Truncated StringData
        byte[] truncatedString = BuildMinimalValidHeader(0x20u | 0x80u);
        byte[] truncatedStrPayload = new byte[truncatedString.Length + 4];
        truncatedString.CopyTo(truncatedStrPayload, 0);
        BinaryPrimitives.WriteUInt16LittleEndian(truncatedStrPayload.AsSpan(76, 2), 100);
        Assert.False(BinaryShellLinkParser.TryParse(truncatedStrPayload, out _));

        Assert.False(BinaryShellLinkParser.TryParse(new byte[BinaryShellLinkParser.MaxLnkFileBytes + 1024], out _));
    }

    // =========================================================================
    // Ghost Registry Detection & Command Path Extraction Tests
    // =========================================================================

    [Fact]
    public void ExtractExecutablePath_ParsesQuotedUnquotedIconIndexAndArguments()
    {
        Assert.Null(LiveAnchorCollector.ExtractExecutablePath(null));
        Assert.Null(LiveAnchorCollector.ExtractExecutablePath("   "));

        Assert.Equal(
            @"C:\Program Files\Contoso App\unins000.exe",
            LiveAnchorCollector.ExtractExecutablePath("\"C:\\Program Files\\Contoso App\\unins000.exe\" /SILENT"));

        Assert.Equal(
            @"C:\Program Files\Contoso App\app.exe",
            LiveAnchorCollector.ExtractExecutablePath("\"C:\\Program Files\\Contoso App\\app.exe\",0"));

        Assert.Equal(
            @"C:\Program Files\Contoso App\app.exe",
            LiveAnchorCollector.ExtractExecutablePath(@"C:\Program Files\Contoso App\app.exe,-101"));

        Assert.Equal(
            @"C:\Program Files\Contoso App\setup.exe",
            LiveAnchorCollector.ExtractExecutablePath(@"C:\Program Files\Contoso App\setup.exe /uninstall /quiet"));

        Assert.Equal(
            @"C:\Program Files\Contoso App\app.exe",
            LiveAnchorCollector.ExtractExecutablePath(@"C:\Program Files\Contoso App\app.exe"));
    }

    [Fact]
    public void EvaluateGhostStatus_DetectsMissingTargetsWithoutFalsePositiveOnPureMsiexec()
    {
        var existingDirs = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        {
            @"C:\Program Files\ExistingApp",
        };
        var existingFiles = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        {
            @"C:\Program Files\IconOnlyApp\app.exe",
        };

        // 1. Missing InstallLocation + missing DisplayIcon/UninstallString binary -> Ghost
        Assert.True(LiveAnchorCollector.EvaluateGhostStatus(
            @"C:\Program Files\DeletedApp",
            @"C:\Program Files\DeletedApp\app.exe,0",
            "\"C:\\Program Files\\DeletedApp\\unins000.exe\" /SILENT",
            existingDirs.Contains,
            existingFiles.Contains));

        // 2. Empty InstallLocation + missing non-msiexec UninstallString -> Ghost
        Assert.True(LiveAnchorCollector.EvaluateGhostStatus(
            null,
            null,
            @"C:\Program Files\DeletedApp\uninstall.exe /S",
            existingDirs.Contains,
            existingFiles.Contains));

        // 3. Existing InstallLocation -> NOT Ghost
        Assert.False(LiveAnchorCollector.EvaluateGhostStatus(
            @"C:\Program Files\ExistingApp",
            @"C:\Program Files\ExistingApp\missing.ico,0",
            null,
            existingDirs.Contains,
            existingFiles.Contains));

        // 4. Missing InstallLocation but existing DisplayIcon binary -> NOT Ghost
        Assert.False(LiveAnchorCollector.EvaluateGhostStatus(
            @"C:\Program Files\MovedOldPath",
            "\"C:\\Program Files\\IconOnlyApp\\app.exe\",0",
            null,
            existingDirs.Contains,
            existingFiles.Contains));

        // 5. Pure msiexec.exe with empty InstallLocation and no DisplayIcon -> NOT Ghost
        Assert.False(LiveAnchorCollector.EvaluateGhostStatus(
            "",
            null,
            @"C:\Windows\System32\msiexec.exe /X{11111111-2222-3333-4444-555555555555}",
            existingDirs.Contains,
            existingFiles.Contains));

        Assert.False(LiveAnchorCollector.EvaluateGhostStatus(
            null,
            null,
            "MsiExec.exe /I{11111111-2222-3333-4444-555555555555}",
            existingDirs.Contains,
            existingFiles.Contains));
    }

    // =========================================================================
    // LiveAnchorMap Index & Path Matching Tests
    // =========================================================================

    [Theory]
    [InlineData(@"C:\WINDOWS\system32\..\SysWOW64\NahimicSvc32.exe", @"C:\WINDOWS\SysWOW64\NahimicSvc32.exe")]
    [InlineData(@"C:\WINDOWS\system32\..\SysWOW64", @"C:\WINDOWS\SysWOW64")]
    [InlineData(@"D:\Apps\.\Bar\app.exe", @"D:\Apps\Bar\app.exe")]
    [InlineData(@"D:\Apps\Bar\.", @"D:\Apps\Bar")]
    [InlineData(@"\\?\D:\Apps\Foo\..\Bar\", @"D:\Apps\Bar")]
    [InlineData("d:/Apps/Foo/../Bar/app.exe", @"d:\Apps\Bar\app.exe")]
    [InlineData(@"d:\Apps\Bar\", @"d:\Apps\Bar")]
    [InlineData(@"c:\", @"C:\")]
    [InlineData("c:", @"C:\")]
    [InlineData(@"c:\Apps\..\", @"C:\")]
    [InlineData(@"\\?\UNC\server\share\", @"\\server\share")]
    [InlineData(@"\\server\share\..\app.exe", @"\\server\share\..\app.exe")]
    [InlineData("sc.exe", "sc.exe")]
    [InlineData("C:\\Apps\\..\\bad\0.exe", "")]
    public void NormalizePathResolvesLocalDotSegmentsWithoutChangingOtherPathForms(string path, string expected)
    {
        Assert.Equal(expected, LiveAnchorMap.NormalizePath(path));
    }

    [Theory]
    [InlineData(null)]
    [InlineData("relative")]
    [InlineData(@"D:relative")]
    [InlineData(@"\relative")]
    [InlineData(@"\\server\share")]
    [InlineData(@"D:\")]
    public void NormalizeNonSharedDirRejectsRelativeNetworkAndDriveRoots(string? path)
    {
        Assert.Null(LiveAnchorCollector.NormalizeNonSharedDir(path));
    }

    [Fact]
    public void NormalizeNonSharedDirResolvesTraversalBeforeCheckingSharedSystemDirectories()
    {
        string windows = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        Assert.Null(LiveAnchorCollector.NormalizeNonSharedDir(Path.Combine(windows, @"system32\..\SysWOW64")));
        Assert.Equal(@"D:\Apps\Bar", LiveAnchorCollector.NormalizeNonSharedDir(@"D:\Apps\Foo\..\Bar"));
    }

    [Fact]
    public void CanonicalLocalRootsFilterInvalidAnchorsAndPreserveTraversalProtection()
    {
        LiveAnchorRecord[] anchors =
        [
            new("nahimic", AnchorKind.WindowsServiceOrTask, "Nahimic", null, null,
                @"C:\WINDOWS\system32\..\SysWOW64", @"C:\WINDOWS\system32\..\SysWOW64\NahimicSvc32.exe"),
            new("upnp", AnchorKind.WindowsServiceOrTask, "UPnPHostConfig", null, null, null, "sc.exe"),
            new("bth", AnchorKind.WindowsServiceOrTask, "UninstallDeviceTask", null, null, null, "BthUdTask.exe"),
            new("app", AnchorKind.WindowsServiceOrTask, "App", null, null, @"D:\Apps\Foo\..\Bar", @"D:\Apps\Foo\..\Bar\app.exe"),
            new("ghost", AnchorKind.Win32RegistryUninstall, "Ghost", null, null, @"D:\Ghost", @"D:\Ghost\app.exe", IsGhostRegistry: true),
            new("drive", AnchorKind.WindowsServiceOrTask, "Drive", null, null, @"D:\", null),
            new("unc", AnchorKind.ShellShortcut, "UNC", null, null, @"\\server\share", @"\\server\share\app.exe"),
            new("relative", AnchorKind.ShellShortcut, "Relative", null, null, @"Apps\Bar", @"D:app.exe"),
            new("invalid", AnchorKind.ShellShortcut, "Invalid", null, null, "D:\\Apps\\bad\0", "D:\\Apps\\..\\bad\0.exe"),
        ];

        string[] roots = LiveAnchorMap.EnumerateCanonicalLocalRoots(anchors).ToArray();
        Assert.Equal(new[] { @"C:\WINDOWS\SysWOW64", @"C:\WINDOWS\SysWOW64\NahimicSvc32.exe", @"D:\Apps\Bar", @"D:\Apps\Bar\app.exe" }, roots);
        var index = new WindowsPathOverlapIndex(roots);
        Assert.True(index.Overlaps(@"C:\WINDOWS\SysWOW64\NahimicSvc32.exe"));
        Assert.True(index.Overlaps(@"D:\Apps\Bar\data"));
        Assert.False(index.Overlaps(@"D:\Apps\Unrelated\safe.tmp"));
    }

    [Fact]
    public void LiveAnchorMap_BuildsIndexesAndMatchesExactAndAncestorPathsWithSegmentBoundaries()
    {
        var anchors = new List<LiveAnchorRecord>
        {
            new(
                AnchorId: "anc_app_1",
                Kind: AnchorKind.Win32RegistryUninstall,
                DisplayName: "Contoso App",
                Publisher: "Contoso",
                Version: "2.1.0",
                InstallPath: @"C:\Program Files\ContosoApp\",
                ExecutablePath: @"C:\Program Files\ContosoApp\bin\contoso.exe",
                IsRunning: true,
                IsGhostRegistry: false),
            new(
                AnchorId: "anc_ghost_1",
                Kind: AnchorKind.Win32RegistryUninstall,
                DisplayName: "Legacy Ghost Tool",
                Publisher: "Contoso",
                Version: "1.0.0",
                InstallPath: @"C:\Program Files\LegacyGhost",
                ExecutablePath: null,
                IsRunning: false,
                IsGhostRegistry: true),
        };

        LiveAnchorMap map = LiveAnchorMap.Build(anchors);

        Assert.Equal(2, map.Anchors.Count);
        Assert.Single(map.GhostEntries);
        Assert.Equal("anc_ghost_1", map.GhostEntries[0].AnchorId);
        Assert.Contains(@"C:\Program Files\ContosoApp\bin", map.ActiveProcessDirectories);
        Assert.True(map.ByNormalizedInstallPath.ContainsKey(@"c:\program files\contosoapp"));

        // Exact and nested child path match
        Assert.True(map.TryMatchPath(@"C:\Program Files\ContosoApp", out LiveAnchorRecord? exactMatch));
        Assert.NotNull(exactMatch);
        Assert.Equal("anc_app_1", exactMatch.AnchorId);

        Assert.True(map.TryMatchPath("c:/program files/contosoapp/cache/temp.bin", out LiveAnchorRecord? childMatch));
        Assert.NotNull(childMatch);
        Assert.Equal("anc_app_1", childMatch.AnchorId);

        // Segment boundary must NOT falsely match ContosoApp2
        Assert.False(map.TryMatchPath(@"C:\Program Files\ContosoApp2\cache\temp.bin", out _));
        Assert.False(map.TryMatchPath(@"D:\Unrelated\Folder", out _));

        // Exact executable match MUST take precedence over shared install-directory ancestor!
        var sharedDirMap = LiveAnchorMap.Build(new[]
        {
            new LiveAnchorRecord("anc_a", AnchorKind.Win32RegistryUninstall, "Tool A", null, null,
                @"C:\Program Files\SharedSuite", @"C:\Program Files\SharedSuite\a.exe"),
            new LiveAnchorRecord("anc_b", AnchorKind.RunningProcess, "Tool B", null, null,
                @"C:\Program Files\SharedSuite", @"C:\Program Files\SharedSuite\b.exe", IsRunning: true),
        });
        Assert.True(sharedDirMap.TryMatchPath(@"C:\Program Files\SharedSuite\b.exe", out LiveAnchorRecord? exeMatch));
        Assert.Equal("anc_b", exeMatch!.AnchorId);
    }

    // =========================================================================
    // Live Integration Test
    // =========================================================================

    [Fact]
    public async Task LiveAnchorCollector_CollectsLiveAnchorsWithCurrentProcessAndUniqueIdsWithinBudget()
    {
        var collector = new LiveAnchorCollector();
        Assert.Equal("V4LiveAnchorCollector", collector.Name);

        var sw = Stopwatch.StartNew();
        IReadOnlyList<LiveAnchorRecord> anchors = await collector.CollectAnchorsAsync(CancellationToken.None);
        sw.Stop();

        _output.WriteLine($"LiveAnchorCollector collected {anchors.Count} anchors in {sw.ElapsedMilliseconds} ms.");

        Assert.NotEmpty(anchors);
        Assert.All(anchors, a =>
        {
            Assert.False(string.IsNullOrWhiteSpace(a.AnchorId));
            Assert.False(string.IsNullOrWhiteSpace(a.DisplayName));
            if (a.Kind is AnchorKind.WindowsServiceOrTask or AnchorKind.ShellShortcut && a.ExecutablePath is { } exe)
            {
                Assert.True(Path.IsPathFullyQualified(exe), exe);
                Assert.False(exe.StartsWith(@"\\", StringComparison.Ordinal), exe);
                Assert.Equal(ReviewTargetIdentity.NormalizeCanonicalPath(exe), exe, ignoreCase: true);
            }
        });

        int uniqueIdCount = anchors.Select(a => a.AnchorId).Distinct(StringComparer.Ordinal).Count();
        Assert.Equal(anchors.Count, uniqueIdCount);

        string? currentExe = Environment.ProcessPath;
        Assert.False(string.IsNullOrWhiteSpace(currentExe));
        string normalizedCurrentExe = LiveAnchorMap.NormalizePath(currentExe);

        Assert.Contains(anchors, a =>
            a.IsRunning &&
            !string.IsNullOrWhiteSpace(a.ExecutablePath) &&
            string.Equals(
                LiveAnchorMap.NormalizePath(a.ExecutablePath),
                normalizedCurrentExe,
                StringComparison.OrdinalIgnoreCase));

        Assert.True(
            sw.ElapsedMilliseconds < 5000,
            $"LiveAnchorCollector took {sw.ElapsedMilliseconds} ms, exceeding 5000 ms CI budget.");
    }

    // =========================================================================
    // Synthetic MS-SHLLINK Binary Builder
    // =========================================================================

    private static byte[] BuildMinimalValidHeader(uint linkFlags)
    {
        byte[] header = new byte[0x4C];
        BinaryPrimitives.WriteUInt32LittleEndian(header.AsSpan(0x00, 4), 0x4Cu);
        var clsid = new Guid(0x00021401u, 0x0000, 0x0000, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46);
        clsid.TryWriteBytes(header.AsSpan(0x04, 16));
        BinaryPrimitives.WriteUInt32LittleEndian(header.AsSpan(0x14, 4), linkFlags);
        return header;
    }

    private static byte[] BuildSyntheticLnk(
        bool unicodeLinkInfo,
        bool unicodeStrings,
        bool includeIdList,
        string? localBasePath,
        string? commonPathSuffix,
        string? networkShareName,
        string? description,
        string? relativePath,
        string? workingDirectory,
        string? arguments,
        string? iconLocation,
        string? envVariableTarget,
        bool omitUnicodeInEnvBlock = false)
    {
        uint flags = 0;
        if (includeIdList) flags |= 0x01u;
        bool hasLinkInfo = localBasePath != null || commonPathSuffix != null || networkShareName != null;
        if (hasLinkInfo) flags |= 0x02u;
        if (description != null) flags |= 0x04u;
        if (relativePath != null) flags |= 0x08u;
        if (workingDirectory != null) flags |= 0x10u;
        if (arguments != null) flags |= 0x20u;
        if (iconLocation != null) flags |= 0x40u;
        if (unicodeStrings) flags |= 0x80u;

        using var ms = new MemoryStream();
        ms.Write(BuildMinimalValidHeader(flags));

        if (includeIdList)
        {
            byte[] dummyIdList = new byte[] { 0x04, 0x00, 0x14, 0x00, 0x1F, 0x50 };
            Span<byte> sizeBuf = stackalloc byte[2];
            BinaryPrimitives.WriteUInt16LittleEndian(sizeBuf, (ushort)dummyIdList.Length);
            ms.Write(sizeBuf);
            ms.Write(dummyIdList);
        }

        if (hasLinkInfo)
        {
            ms.Write(BuildLinkInfo(unicodeLinkInfo, localBasePath, commonPathSuffix, networkShareName));
        }

        WriteStringDataIfPresent(ms, description, unicodeStrings);
        WriteStringDataIfPresent(ms, relativePath, unicodeStrings);
        WriteStringDataIfPresent(ms, workingDirectory, unicodeStrings);
        WriteStringDataIfPresent(ms, arguments, unicodeStrings);
        WriteStringDataIfPresent(ms, iconLocation, unicodeStrings);

        if (!string.IsNullOrEmpty(envVariableTarget))
        {
            byte[] envBlock = new byte[0x314];
            BinaryPrimitives.WriteUInt32LittleEndian(envBlock.AsSpan(0, 4), 0x314u);
            BinaryPrimitives.WriteUInt32LittleEndian(envBlock.AsSpan(4, 4), 0xA0000001u);

            byte[] ansiBytes = Encoding.ASCII.GetBytes(envVariableTarget);
            ansiBytes.AsSpan(0, Math.Min(ansiBytes.Length, 259)).CopyTo(envBlock.AsSpan(8));

            if (!omitUnicodeInEnvBlock)
            {
                byte[] uniBytes = Encoding.Unicode.GetBytes(envVariableTarget);
                uniBytes.AsSpan(0, Math.Min(uniBytes.Length, 518)).CopyTo(envBlock.AsSpan(268));
            }

            ms.Write(envBlock);
        }

        // TerminalBlock
        ms.Write(new byte[4]);
        return ms.ToArray();
    }

    private static byte[] BuildLinkInfo(
        bool unicode,
        string? localBasePath,
        string? commonPathSuffix,
        string? networkShareName)
    {
        uint headerSize = unicode ? 0x24u : 0x1Cu;
        uint linkInfoFlags = 0u;
        if (localBasePath != null) linkInfoFlags |= 0x01u;
        if (networkShareName != null) linkInfoFlags |= 0x02u;

        using var body = new MemoryStream();
        uint localOffset = 0u;
        uint localUnicodeOffset = 0u;
        uint netOffset = 0u;
        uint suffixOffset = 0u;
        uint suffixUnicodeOffset = 0u;

        if (localBasePath != null)
        {
            if (unicode)
            {
                localUnicodeOffset = headerSize + (uint)body.Position;
                body.Write(Encoding.Unicode.GetBytes(localBasePath + '\0'));
            }
            else
            {
                localOffset = headerSize + (uint)body.Position;
                body.Write(Encoding.ASCII.GetBytes(localBasePath + '\0'));
            }
        }

        if (networkShareName != null)
        {
            netOffset = headerSize + (uint)body.Position;
            byte[] netBytes = Encoding.ASCII.GetBytes(networkShareName + '\0');
            uint netSize = 0x14u + (uint)netBytes.Length;
            byte[] netHeader = new byte[0x14];
            BinaryPrimitives.WriteUInt32LittleEndian(netHeader.AsSpan(0x00, 4), netSize);
            BinaryPrimitives.WriteUInt32LittleEndian(netHeader.AsSpan(0x04, 4), 0x02u);
            BinaryPrimitives.WriteUInt32LittleEndian(netHeader.AsSpan(0x08, 4), 0x14u);
            BinaryPrimitives.WriteUInt32LittleEndian(netHeader.AsSpan(0x10, 4), 0x00020000u);
            body.Write(netHeader);
            body.Write(netBytes);
        }

        string suffixValue = commonPathSuffix ?? string.Empty;
        if (unicode)
        {
            suffixUnicodeOffset = headerSize + (uint)body.Position;
            body.Write(Encoding.Unicode.GetBytes(suffixValue + '\0'));
        }
        else
        {
            suffixOffset = headerSize + (uint)body.Position;
            body.Write(Encoding.ASCII.GetBytes(suffixValue + '\0'));
        }

        uint totalSize = headerSize + (uint)body.Length;
        byte[] header = new byte[headerSize];
        BinaryPrimitives.WriteUInt32LittleEndian(header.AsSpan(0x00, 4), totalSize);
        BinaryPrimitives.WriteUInt32LittleEndian(header.AsSpan(0x04, 4), headerSize);
        BinaryPrimitives.WriteUInt32LittleEndian(header.AsSpan(0x08, 4), linkInfoFlags);
        BinaryPrimitives.WriteUInt32LittleEndian(header.AsSpan(0x10, 4), localOffset);
        BinaryPrimitives.WriteUInt32LittleEndian(header.AsSpan(0x14, 4), netOffset);
        BinaryPrimitives.WriteUInt32LittleEndian(header.AsSpan(0x18, 4), suffixOffset);

        if (unicode)
        {
            BinaryPrimitives.WriteUInt32LittleEndian(header.AsSpan(0x1C, 4), localUnicodeOffset);
            BinaryPrimitives.WriteUInt32LittleEndian(header.AsSpan(0x20, 4), suffixUnicodeOffset);
        }

        byte[] result = new byte[totalSize];
        header.CopyTo(result, 0);
        body.ToArray().CopyTo(result, (int)headerSize);
        return result;
    }

    private static void WriteStringDataIfPresent(MemoryStream ms, string? value, bool unicode)
    {
        if (value == null)
        {
            return;
        }

        Span<byte> lenBuf = stackalloc byte[2];
        BinaryPrimitives.WriteUInt16LittleEndian(lenBuf, (ushort)value.Length);
        ms.Write(lenBuf);
        byte[] payload = unicode ? Encoding.Unicode.GetBytes(value) : Encoding.ASCII.GetBytes(value);
        ms.Write(payload);
    }

    [Fact]
    public async Task StrictCollectorCombinesAllSevenChannelsAndReportsCompletion()
    {
        var channels = LiveAnchorCollector.CreateStrictChannels().Select((channel, i) =>
            (channel.Name, (Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>>)(_ =>
                Task.FromResult<IReadOnlyList<LiveAnchorRecord>>([new("", AnchorKind.PackageManager,
                    "fixture-" + i, null, null, null, null, SourceKeyOrPath: "fixture-" + i)])))).ToArray();
        IReadOnlyList<LiveAnchorCollector.ChannelStatus> statuses = [];
        var records = await LiveAnchorCollector.RunStrictChannelsAsync(channels, default, reportStatus: s => statuses = s);
        Assert.Equal(7, records.Count);
        Assert.Equal(7, records.Select(a => a.AnchorId).Distinct().Count());
        Assert.Equal(7, statuses.Count);
        Assert.All(statuses, s => { Assert.True(s.IsComplete); Assert.Equal(1, s.RecordCount); });
    }

    [Theory]
    [InlineData(0, false)]
    [InlineData(1, false)]
    [InlineData(2, false)]
    [InlineData(3, false)]
    [InlineData(4, false)]
    [InlineData(5, false)]
    [InlineData(6, false)]
    [InlineData(0, true)]
    [InlineData(1, true)]
    [InlineData(2, true)]
    [InlineData(3, true)]
    [InlineData(4, true)]
    [InlineData(5, true)]
    [InlineData(6, true)]
    public async Task StrictCollectorFailsClosedForEveryFaultedOrIncompleteChannel(int failed, bool timeout)
    {
        var pending = new TaskCompletionSource<IReadOnlyList<LiveAnchorRecord>>(TaskCreationOptions.RunContinuationsAsynchronously);
        var channels = LiveAnchorCollector.CreateStrictChannels().Select((channel, i) =>
            (channel.Name, (Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>>)(_ => i != failed
                ? Task.FromResult<IReadOnlyList<LiveAnchorRecord>>([])
                : timeout ? pending.Task : throw new IOException("channel unavailable")))).ToArray();
        IReadOnlyList<LiveAnchorCollector.ChannelStatus> statuses = [];
        try
        {
            await Assert.ThrowsAsync<InvalidOperationException>(() => LiveAnchorCollector.RunStrictChannelsAsync(
                channels, default, 50, s => statuses = s));
            Assert.Equal(7, statuses.Count);
            Assert.False(statuses[failed].IsComplete);
            Assert.All(statuses.Where((_, i) => i != failed), s => Assert.True(s.IsComplete));
        }
        finally { pending.TrySetResult([]); }
    }

    [Fact]
    public async Task StrictCollectorPreservesCallerCancellation()
    {
        using var cts = new CancellationTokenSource();
        cts.Cancel();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => new LiveAnchorCollector().CollectAnchorsStrictlyAsync(cts.Token));
    }

    [Fact]
    public async Task StrictCollectorCompletesAllRealOsChannelsOrFailsClosedWithoutElevation()
    {
        var collector = new LiveAnchorCollector();
        var watch = Stopwatch.StartNew();
        bool elevated = AiDiskCleaner.Services.ElevationHelper.IsAdministrator();
        try
        {
            var records = await collector.CollectAnchorsStrictlyAsync(default);
            Assert.NotEmpty(records);
            Assert.Equal(7, collector.LastCollectionStatus.Count);
            Assert.All(collector.LastCollectionStatus, status => Assert.True(status.IsComplete, status.Channel));
        }
        catch (InvalidOperationException) when (!elevated)
        {
            Assert.Contains(collector.LastCollectionStatus, status => !status.IsComplete);
            _output.WriteLine("Unelevated host: incomplete collection correctly rejected.");
        }
        finally
        {
            _output.WriteLine($"Strict OS collection: elevated={elevated}, {watch.ElapsedMilliseconds} ms");
            foreach (var status in collector.LastCollectionStatus) _output.WriteLine(status.ToString());
        }
    }
}
