using AiDiskCleaner.Models;
using AiDiskCleaner.Services.Agent;
using Xunit;

namespace AiDiskCleaner.Tests.Agent;

public sealed class ExplorerAdviceTests
{
    private static ExplorerRow Row(string advice, bool corrected = false) =>
        new(new FileEntry { Name = "Fixture", Kind = EntryKind.Directory },
            "manual", "documents", advice, "local", _ => { }, corrected);

    [Fact]
    public void ClassificationAloneCannotOfferDeletionOrOverrideUserCorrections()
    {
        var row = Row("建议整理", corrected: true);
        row.Annotate("replacement", "", "games");
        Assert.Equal("manual", row.Purpose);
        Assert.Equal("documents", row.Category);
        Assert.Equal("建议整理", row.Advice);
        Assert.False(row.Selected);
    }

    [Fact]
    public void ReportsCannotBypassLocalProtectionOrPreselect()
    {
        var blocked = Row("保护");
        blocked.Annotate("cache", "recommendation", null, ReportVerdict.Recommend);
        blocked.Selected = true;
        Assert.False(blocked.CanSelect);
        Assert.False(blocked.Selected);
        Assert.Equal("保护", blocked.Advice);
        Assert.Equal("local", blocked.Reason);

        var review = Row("待看");
        review.Annotate("cache", "recommendation", null, ReportVerdict.Recommend);
        Assert.Equal("可清理", review.Advice);
        Assert.False(review.Selected);
        review.SetKept(false, true);
        Assert.False(review.CanSelect);
        Assert.Equal("保护", review.Advice);
        review.SetKept(false, false);
        Assert.True(review.CanSelect);
        Assert.False(review.Selected);
    }
}
