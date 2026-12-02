using AiDiskCleaner.Core.Agent;
using Xunit;

namespace AiDiskCleaner.Tests.Agent;

public class WindowsPathOverlapIndexTests
{
    [Theory]
    [InlineData("c:/users/cache", true, true)]
    [InlineData("C:/Users/Cache/child", true, false)]
    [InlineData("C:/Users", true, true)]
    [InlineData("C:/", true, true)]
    [InlineData("C:/Users/Cache2", false, false)]
    [InlineData("D:/folder/sub", true, false)]
    [InlineData("E:/", false, false)]
    public void MatchesOnlyAtDirectoryBoundaries(string path, bool overlaps, bool contains)
    {
        var index = new WindowsPathOverlapIndex(["C:/Users/Cache/", "C:/Users/Cache.bak", "D:/"]);
        Assert.Equal(overlaps, index.Overlaps(path));
        Assert.Equal(contains, index.ContainsOrHasDescendant(path));
    }
}
