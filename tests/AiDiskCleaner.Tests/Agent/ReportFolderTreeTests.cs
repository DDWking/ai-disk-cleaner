using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using AiDiskCleaner.Services.Agent;
using Xunit;

namespace AiDiskCleaner.Tests.Agent;

public class ReportFolderTreeTests
{
    private static ReportItem Item(string id, string relativePath, long size) => new()
    {
        FolderId = id, Title = "Demo", RelPath = relativePath, SizeBytes = size,
    };

    [Fact]
    public void SharedPathGroupsVersionsWithoutMergingIdenticalTitles()
    {
        var first = Item("a", @"Apps\Demo\Cache\v1", 10);
        var second = Item("b", @"Apps\Demo\Cache\v2", 30);
        var unrelated = Item("c", @"Apps2\Demo", 20);
        var tree = ReportFolderTree.Build([unrelated, first, second, first], _ => null);

        Assert.Equal(3, tree.Count);
        Assert.Equal(60, tree.Bytes);
        Assert.Equal(2, tree.Children.Count);
        var cache = tree.Children[0];
        Assert.Equal(@"Apps\Demo\Cache", cache.Label);
        Assert.Empty(cache.Items);
        Assert.Equal(40, cache.Bytes);
        Assert.Same(second, Assert.Single(cache.Children[0].Items));
        Assert.Same(first, Assert.Single(cache.Children[1].Items));
        Assert.Same(unrelated, Assert.Single(tree.Children[1].Items));
    }

    [Fact]
    public void StandaloneItemsGroupByUseWhileParentFoldersKeepTheirContentsAndTotals()
    {
        var steam = Item("a", "SteamLibrary", 10);
        var riot = Item("b", "Riot Games", 34);
        var backup = Item("c", "backup.zip", 12);
        var tree = ReportFolderTree.Build([steam, riot, backup, Item("d", @"Games\one", 20),
            Item("e", @"Games\two", 15), steam], _ => null);
        var rules = ClassifyCategoryRule.DefaultPresets();
        tree.GroupStandaloneItems(item =>
        {
            var id = FolderClassificationService.SuggestCategoryByName(item.RelPath, rules);
            return (id, rules.Single(c => c.Id == id).Name);
        });

        Assert.Equal(5, tree.Count);
        Assert.Equal(91, tree.Bytes);
        Assert.Equal(3, tree.Children.Count);
        var games = tree.Children[0];
        Assert.Equal("games", games.CategoryId);
        Assert.Equal(44, games.Bytes);
        Assert.Equal(2, games.Count);
        Assert.Empty(games.Items);
        Assert.Same(riot, Assert.Single(games.Children[0].Items));
        Assert.Same(steam, Assert.Single(games.Children[1].Items));
        Assert.Null(tree.Children[1].CategoryId);
        Assert.Equal("Games", tree.Children[1].Label);
        Assert.Equal(35, tree.Children[1].Bytes);
        Assert.Equal("installers", tree.Children[2].CategoryId);
        Assert.Same(backup, Assert.Single(Assert.Single(tree.Children[2].Children).Items));
    }

    [Theory]
    [InlineData("Mypintos", "dev")]
    [InlineData("BaiduNetdiskDownload", "installers")]
    [InlineData("notes.PDF", "docs")]
    [InlineData("video.mp4", "media")]
    [InlineData("本地资源库", ClassifyCategoryRule.KeepId)]
    public void ReportFallbackUsesExistingNameAndFileTypeRules(string name, string expected)
    {
        var rules = ClassifyCategoryRule.DefaultPresets();
        Assert.Equal(expected, FolderClassificationService.SuggestCategoryByName(name, rules));
    }

    [Fact]
    public void RealParentKeepsItsOwnActionButDoesNotDoubleCountDescendants()
    {
        var parent = Item("p", @"Apps\Demo", 100);
        var sub = Item("s", @"Apps\Demo\Log", 40);
        var tree = ReportFolderTree.Build([sub, parent], i => @"X:\" + i.RelPath);

        var branch = Assert.Single(tree.Children);
        Assert.Same(parent, Assert.Single(branch.Items));
        Assert.Same(sub, Assert.Single(Assert.Single(branch.Children).Items));
        Assert.Equal(100, tree.Bytes);
        Assert.Equal(2, tree.Count);
    }

    [Fact]
    public void RedactedAccountNamesHaveSeparateBranchesAndSafeLabels()
    {
        var a = Item("a", @"Users\%USER%\AppData\Demo", 40);
        var b = Item("b", a.RelPath, 40);
        var tree = ReportFolderTree.Build([a, b], i => $@"X:\Users\{i.FolderId}\AppData\Demo");

        var users = Assert.Single(tree.Children);
        Assert.Equal(2, users.Children.Count);
        Assert.NotEqual(users.Children[0].Key, users.Children[1].Key);
        Assert.All(users.Children, x => Assert.Equal(@"%USER%\AppData\Demo", x.Label));
        Assert.Equal(80, users.Bytes);
    }
}
