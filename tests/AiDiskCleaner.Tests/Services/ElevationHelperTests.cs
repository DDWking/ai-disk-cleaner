using AiDiskCleaner.Services;
using Xunit;

namespace AiDiskCleaner.Tests.Services;

public sealed class ElevationHelperTests
{
    [Fact]
    public void AdminHandoffPreservesFolderScopeAndCannotTurnMalformedFolderIntoDiskScan()
    {
        const string path = @"D:\Fixture directory";
        Assert.Equal(path, ElevationHelper.StartupFolder(["--folder", path, "--no-elevate"]));
        Assert.Equal(path, ElevationHelper.StartupFolder(["--folder", path]));
        Assert.Null(ElevationHelper.StartupFolder(["--no-elevate"]));
        Assert.Throws<ArgumentException>(() => ElevationHelper.StartupFolder(["--folder"]));
        Assert.Throws<ArgumentException>(() => ElevationHelper.StartupFolder(["--folder", path, "extra"]));
    }

    [Theory]
    [InlineData(true, false, false, true, 1, true)]
    [InlineData(true, false, false, false, 1, false)]
    [InlineData(true, true, false, true, 0, false)]
    [InlineData(false, false, false, true, 0, false)]
    [InlineData(true, false, true, true, 0, false)]
    public void StartupOnlyHandsOffAfterSuccessfulElevation(bool enabled, bool admin, bool suppressed,
        bool accepted, int expectedCalls, bool expectedHandoff)
    {
        int calls = 0;
        bool handoff = ElevationHelper.TryElevateOnStartup(enabled, admin, [], suppressed,
            () => { calls++; return accepted; });
        Assert.Equal(expectedHandoff, handoff);
        Assert.Equal(expectedCalls, calls);
    }

    [Fact]
    public void RelaunchedProcessNeverRequestsElevationAgainEvenIfStillStandard()
    {
        Assert.False(ElevationHelper.TryElevateOnStartup(true, false, ["--no-elevate"], false,
            () => throw new InvalidOperationException("Unexpected second prompt")));
    }

    [Theory]
    [InlineData(@"C:\Program Files\Fixture\AiDiskCleaner.exe", "AiDiskCleaner.exe", "unused.dll", false)]
    [InlineData(@"C:\Program Files\dotnet\dotnet.exe", @"C:\App Folder\AiDiskCleaner.dll", "unused.dll", true)]
    [InlineData("dotnet", "AiDiskCleaner.dll", "unused.dll", true)]
    [InlineData("dotnet.exe", "dotnet.exe", @"C:\App Folder\AiDiskCleaner.exe", true)]
    public void ElevatedLaunchPreservesManagedEntryAndArgumentBoundaries(string process, string arg0, string entry, bool hosted)
    {
        string[] extras = ["--profile", "value with spaces", "quoted\"value", ""];
        var info = ElevationHelper.BuildElevatedStartInfo(process, new[] { arg0 }.Concat(extras).ToArray(), entry, @"C:\Work Folder");
        Assert.Equal(process, info.FileName);
        Assert.Equal("runas", info.Verb);
        Assert.True(info.UseShellExecute);
        Assert.Equal(@"C:\Work Folder", info.WorkingDirectory);
        Assert.Empty(info.Arguments);
        string[] expected = hosted ? new[] { arg0.EndsWith(".dll", StringComparison.OrdinalIgnoreCase) ? arg0 : System.IO.Path.ChangeExtension(entry, ".dll") }.Concat(extras).ToArray() : extras;
        Assert.Equal(expected, info.ArgumentList);
    }

    [Fact]
    public void HostedLaunchFallsBackWhenCommandLineIsEmptyAndRejectsMissingEntry()
    {
        var info = ElevationHelper.BuildElevatedStartInfo("dotnet", [], "AiDiskCleaner.dll", ".");
        Assert.Equal("AiDiskCleaner.dll", Assert.Single(info.ArgumentList));
        Assert.Throws<ArgumentException>(() => ElevationHelper.BuildElevatedStartInfo("dotnet", [], null, "."));
        Assert.Throws<ArgumentNullException>(() => ElevationHelper.BuildElevatedStartInfo(null, [], null, "."));
    }
}
