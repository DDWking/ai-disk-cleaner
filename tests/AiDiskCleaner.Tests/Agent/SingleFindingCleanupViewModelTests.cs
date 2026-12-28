using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using AiDiskCleaner.Services.Agent;
using AiDiskCleaner.ViewModels;
using Xunit;

namespace AiDiskCleaner.Tests.Agent;

public sealed class SingleFindingCleanupViewModelTests
{
    [Fact]
    public async Task LoadingFindingShowsRealScannedFilesAndDoesNotStartCleanup()
    {
        var probe = new FakeProbe();
        var (session, finding) = CreateFinding(@"D:\Projects\Demo\Cache", ReportVerdict.Recommend);
        var vm = CreateViewModel(probe);

        vm.LoadFinding(finding, session);

        Assert.Equal(SingleFindingCleanupStage.Details, vm.Stage);
        Assert.Equal(@"D:\Projects\Demo\Cache", vm.FolderPath);
        Assert.Contains(vm.EvidenceFiles, file => file.FullPath == @"D:\Projects\Demo\Cache\index.bin");
        Assert.Contains(vm.EvidenceFiles, file => file.FullPath == @"D:\Projects\Demo\Cache\nested\cache.tmp");
        Assert.Contains(vm.Citations, citation => citation.Reference == "card:" + finding.FolderId);
        Assert.True(vm.CanPrepareCleanup);
        Assert.Equal(0, probe.RecycleCount);
        Assert.Equal(0, probe.ProbeCount);

        await vm.PrepareCleanupAsync();

        Assert.Equal(SingleFindingCleanupStage.Confirmation, vm.Stage);
        Assert.Equal(0, probe.RecycleCount);
        Assert.True(vm.CanConfirmCleanup);
    }

    [Fact]
    public async Task CleanupRunsOnlyAfterExplicitConfirmationAndReportsResult()
    {
        var probe = new FakeProbe();
        var (session, finding) = CreateFinding(@"D:\Projects\Demo\Cache", ReportVerdict.Consider);
        var vm = CreateViewModel(probe);
        SingleFindingCleanupCompletedEventArgs? completion = null;
        vm.CleanupCompleted += (_, args) => completion = args;
        vm.LoadFinding(finding, session);
        await vm.PrepareCleanupAsync();

        Assert.Equal(0, probe.RecycleCount);
        Assert.Equal(SingleFindingCleanupStage.Confirmation, vm.Stage);

        await vm.ConfirmAndExecuteAsync();

        Assert.Equal(1, probe.RecycleCount);
        Assert.Equal(SingleFindingCleanupStage.Complete, vm.Stage);
        Assert.True(Assert.Single(vm.Results).Succeeded);
        Assert.DoesNotContain("0 KB", vm.ResultSummary, StringComparison.Ordinal);
        Assert.NotNull(completion);
        Assert.Same(finding, completion!.Finding);
        Assert.Equal(DeletionOutcome.Recycled, Assert.Single(completion.Batch.Results).Outcome);
    }

    [Fact]
    public async Task SensitiveDirectoryRequiresSeparateOptInBeforeFinalConfirmation()
    {
        var probe = new FakeProbe();
        var (session, finding) = CreateFinding(@"C:\Program Files\Demo", ReportVerdict.Recommend);
        var vm = CreateViewModel(probe);
        vm.LoadFinding(finding, session);
        await vm.PrepareCleanupAsync();

        Assert.True(vm.HasSensitiveItems);
        Assert.False(vm.AllowSensitive);
        Assert.False(vm.CanConfirmCleanup);
        await vm.ConfirmAndExecuteAsync();
        Assert.Equal(0, probe.RecycleCount);

        vm.AllowSensitive = true;
        Assert.True(vm.CanConfirmCleanup);
        await vm.ConfirmAndExecuteAsync();

        Assert.Equal(1, probe.RecycleCount);
        Assert.Equal(DeletionOutcome.Recycled, Assert.Single(vm.Results).Outcome);
    }

    [Fact]
    public async Task KeepFindingCannotEnterCleanupFlow()
    {
        var probe = new FakeProbe();
        var (session, finding) = CreateFinding(@"D:\Projects\Demo\Cache", ReportVerdict.Keep);
        var vm = CreateViewModel(probe);
        vm.LoadFinding(finding, session);

        Assert.False(vm.CanPrepareCleanup);
        await vm.PrepareCleanupAsync();

        Assert.Equal(SingleFindingCleanupStage.Details, vm.Stage);
        Assert.Null(vm.Plan);
        Assert.Equal(0, probe.ProbeCount);
        Assert.Equal(0, probe.RecycleCount);
    }

    [Fact]
    public void FindingMustResolveToDirectoryInSuppliedScanSession()
    {
        var (session, _) = CreateFinding(@"D:\Projects\Demo\Cache", ReportVerdict.Recommend);
        var vm = CreateViewModel(new FakeProbe());

        var error = Assert.Throws<ArgumentException>(() => vm.LoadFinding(new ReportItem
        {
            FolderId = "f_missing",
            Verdict = ReportVerdict.Recommend,
        }, session));

        Assert.Contains("真实目录", error.Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task ReminderInspectionDoesNotGateTheConfirmationStage()
    {
        var probe = new FakeProbe();
        var reminderGate = new TaskCompletionSource<PreDeleteReminderResult>(TaskCreationOptions.RunContinuationsAsynchronously);
        var vm = new SingleFindingCleanupViewModel(
            new DeletionCoordinator(new DeletionPreflight(probe), new DeletionExecutor(probe)),
            (_, _) => reminderGate.Task);
        var (session, finding) = CreateFinding(@"D:\Projects\Demo\Cache", ReportVerdict.Recommend);
        vm.LoadFinding(finding, session);

        await vm.PrepareCleanupAsync();

        Assert.Equal(SingleFindingCleanupStage.Confirmation, vm.Stage);
        Assert.True(vm.ReminderPending);
        Assert.True(vm.CanConfirmCleanup);
        reminderGate.SetResult(PreDeleteReminderResult.Empty);
    }

    private static SingleFindingCleanupViewModel CreateViewModel(FakeProbe probe)
        => new(
            new DeletionCoordinator(new DeletionPreflight(probe), new DeletionExecutor(probe)),
            (_, _) => Task.FromResult(PreDeleteReminderResult.Empty));

    private static (ScanSession Session, ReportItem Finding) CreateFinding(string path, ReportVerdict verdict)
    {
        var rootPath = Path.GetPathRoot(path)!;
        var root = new FileEntry { Name = rootPath, FullPath = rootPath, Kind = EntryKind.Directory };
        var parentPath = Path.GetDirectoryName(path)!;
        var parent = new FileEntry
        {
            Name = Path.GetFileName(parentPath),
            FullPath = parentPath,
            Kind = EntryKind.Directory,
            Parent = root,
        };
        root.Children.Add(parent);
        var folder = new FileEntry
        {
            Name = Path.GetFileName(path),
            FullPath = path,
            Kind = EntryKind.Directory,
            Parent = parent,
            Size = 4096,
            FileCount = 2,
            Modified = new DateTime(2026, 12, 20, 10, 0, 0, DateTimeKind.Utc),
        };
        parent.Children.Add(folder);
        folder.Children.Add(new FileEntry
        {
            Name = "index.bin",
            FullPath = Path.Combine(path, "index.bin"),
            Kind = EntryKind.File,
            Parent = folder,
            Size = 2048,
            Modified = folder.Modified,
        });
        var nested = new FileEntry
        {
            Name = "nested",
            FullPath = Path.Combine(path, "nested"),
            Kind = EntryKind.Directory,
            Parent = folder,
        };
        folder.Children.Add(nested);
        nested.Children.Add(new FileEntry
        {
            Name = "cache.tmp",
            FullPath = Path.Combine(path, "nested", "cache.tmp"),
            Kind = EntryKind.File,
            Parent = nested,
            Size = 1024,
            Modified = folder.Modified,
        });

        var session = ScanSession.Create(rootPath, root,
            new ScanQuality { Source = ScanSource.Recursive, Complete = true });
        string folderId = session.Index.GetFolderId(folder)!;
        return (session, new ReportItem
        {
            FolderId = folderId,
            Title = "Demo Cache",
            RelPath = session.Index.GetRelPath(folder),
            SizeBytes = folder.Size,
            ReclaimableBytes = folder.Size,
            Verdict = verdict,
            Confidence = 0.82,
            Why = "Contains temporary cache data.",
            Risk = "Review the listed files before cleaning.",
            Evidence = new() { new ReportEvidence { Ref = "card:" + folderId, Label = "Local scan card", Target = "folder" } },
        });
    }

    private sealed class FakeProbe : IFileSystemProbe
    {
        private bool _exists = true;

        public int ProbeCount { get; private set; }
        public int RecycleCount { get; private set; }

        public FileProbeInfo Probe(string path)
        {
            ProbeCount++;
            return _exists
                ? new FileProbeInfo
                {
                    Exists = true,
                    IsDirectory = true,
                    Modified = new DateTime(2026, 12, 20, 10, 0, 0, DateTimeKind.Utc),
                    Identity = new FileIdentity(1, 2, 3),
                }
                : FileProbeInfo.Missing();
        }

        public FileIdentity? TryGetIdentity(string path) => new FileIdentity(1, 2, 3);

        public void SendToRecycle(IReadOnlyList<string> paths)
        {
            Assert.Single(paths);
            RecycleCount++;
            _exists = false;
        }
    }
}
