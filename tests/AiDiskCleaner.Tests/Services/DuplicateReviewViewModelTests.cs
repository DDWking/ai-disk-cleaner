using AiDiskCleaner.Models;
using AiDiskCleaner.Services.CleanRules;
using AiDiskCleaner.Views.Duplicates;
using Xunit;

namespace AiDiskCleaner.Tests.Services;

public sealed class DuplicateReviewViewModelTests
{
    [Fact]
    public void ReviewStartsUndecidedAndConfirmationContainsOnlyExplicitCandidates()
    {
        using var fixture = DuplicateFixture.Create();
        var outcome = fixture.Scan();
        var viewModel = new DuplicateReviewViewModel(outcome);
        var group = Assert.Single(viewModel.Groups);
        var keepFile = group.Files[0];
        var cleanupFile = group.Files[1];

        Assert.All(group.Files, file =>
        {
            Assert.Equal(DuplicateReviewDecision.Undecided, file.Decision);
            Assert.False(file.Item.Selected);
        });
        Assert.False(group.CandidateCommand.CanExecute(cleanupFile));

        group.KeepCommand.Execute(keepFile);

        Assert.True(keepFile.IsKeep);
        Assert.True(group.CandidateCommand.CanExecute(cleanupFile));
        group.CandidateCommand.Execute(cleanupFile);

        var confirmation = viewModel.CreateConfirmation();

        Assert.Equal(1, confirmation.SelectedCount);
        Assert.Equal(fixture.FileSize, confirmation.SelectedBytes);
        Assert.Equal(cleanupFile.FullPath, Assert.Single(confirmation.SelectedItems).FullPath);
        Assert.True(cleanupFile.Item.Selected);
        Assert.False(keepFile.Item.Selected);
        Assert.Equal(1, Assert.Single(confirmation.Groups).Files.Count);
    }

    [Fact]
    public void LastExplicitKeepCannotBeUnsetWhileCleanupCandidateExists()
    {
        using var fixture = DuplicateFixture.Create();
        var viewModel = new DuplicateReviewViewModel(fixture.Scan());
        var group = Assert.Single(viewModel.Groups);
        var keepFile = group.Files[0];
        var cleanupFile = group.Files[1];

        group.KeepCommand.Execute(keepFile);
        group.CandidateCommand.Execute(cleanupFile);
        group.ResetCommand.Execute(keepFile);

        Assert.True(keepFile.IsKeep);
        Assert.True(cleanupFile.IsCleanupCandidate);
        Assert.Equal(1, group.KeepCount);
    }

    [Fact]
    public void UntouchedCopiesAreExcludedFromConfirmation()
    {
        using var fixture = DuplicateFixture.Create();
        var viewModel = new DuplicateReviewViewModel(fixture.Scan());
        var group = Assert.Single(viewModel.Groups);

        group.KeepCommand.Execute(group.Files[0]);
        var confirmation = viewModel.CreateConfirmation();

        Assert.Empty(confirmation.SelectedItems);
        Assert.Empty(confirmation.Groups);
        Assert.False(confirmation.HasCandidates);
    }

    [Fact]
    public void IncompleteScanWarningSurvivesIntoConfirmation()
    {
        using var fixture = DuplicateFixture.Create();
        var complete = fixture.Scan();
        var partial = new DuplicateScanService.Outcome(
            complete.Items,
            new DuplicateScanResult
            {
                Groups = complete.Result.Groups,
                Stats = complete.Result.Stats,
                Complete = false,
                Truncated = true,
            },
            complete.Elapsed);
        var viewModel = new DuplicateReviewViewModel(partial);
        var group = Assert.Single(viewModel.Groups);

        group.KeepCommand.Execute(group.Files[0]);
        group.CandidateCommand.Execute(group.Files[1]);
        var confirmation = viewModel.CreateConfirmation();

        Assert.False(viewModel.ScanComplete);
        Assert.Contains("未完整", viewModel.ScanStatusText);
        Assert.False(confirmation.ScanComplete);
        Assert.Contains("未完整", confirmation.ConfirmationNote);
    }

    private sealed class DuplicateFixture : IDisposable
    {
        private const int FileLength = (int)DuplicateDetector.MinSize;
        private readonly string _directory;
        private readonly IReadOnlyList<FileEntry> _entries;

        private DuplicateFixture(string directory, IReadOnlyList<FileEntry> entries)
        {
            _directory = directory;
            _entries = entries;
        }

        public long FileSize => FileLength;

        public static DuplicateFixture Create()
        {
            string directory = Path.Combine(Path.GetTempPath(), "AiDiskCleaner-DuplicateReview-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(directory);

            byte[] contents = new byte[FileLength];
            Random.Shared.NextBytes(contents);
            var entries = new List<FileEntry>(2);

            foreach (string name in new[] { "copy-a.bin", "copy-b.bin" })
            {
                string path = Path.Combine(directory, name);
                File.WriteAllBytes(path, contents);
                entries.Add(new FileEntry
                {
                    Name = name,
                    FullPath = path,
                    Size = contents.LongLength,
                    Kind = EntryKind.File,
                    Modified = File.GetLastWriteTime(path),
                });
            }

            return new DuplicateFixture(directory, entries);
        }

        public DuplicateScanService.Outcome Scan()
            => new DuplicateScanService(_ => null).Run(_entries, CancellationToken.None);

        public void Dispose()
        {
            try { Directory.Delete(_directory, recursive: true); }
            catch { }
        }
    }
}
