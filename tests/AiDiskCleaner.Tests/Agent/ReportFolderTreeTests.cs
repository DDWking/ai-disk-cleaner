using AiDiskCleaner.Models;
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
