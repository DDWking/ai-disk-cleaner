using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Graph;
using Xunit;

namespace AiDiskCleaner.Tests.Graph;

public sealed class DependencyEdgeDiskProbeTests
{
    [Fact]
    public void Extract_OrdinaryIndexedNodes_SkipLiveDiskGuards()
    {
        var guard = new CountingGuard();
        var extractor = new DependencyEdgeExtractor(new EmptyWslProvider(), pathGuard: guard);
        var nodes = new[]
        {
            Node(@"D:\synthetic\cache", "cache", true),
            Node(@"D:\synthetic\cache\ordinary.ini", "ordinary.ini", false),
            Node(@"D:\synthetic\cache\payload.bin", "payload.bin", false),
        };

        var result = extractor.Extract(nodes, nodes.ToDictionary(n => n.CanonicalPath),
            new Dictionary<string, PathGuardVerdict>(), [], [], new Dictionary<string, string>(),
            new Dictionary<string, RuleEvaluationMatch>(), new Dictionary<string, LogicalEntitySeed>(),
            gitWorktreeCandidates: new HashSet<string>());

        Assert.Equal(0, guard.Calls);
        Assert.Empty(result.Edges);
    }

    private static ScannedNodeRecord Node(string path, string name, bool directory) =>
        new(1, null, 0, "D", name, path, directory, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            directory ? UnifiedPathGuard.FileAttributeDirectory : 0, 0, 1, false, false, false);

    private sealed class CountingGuard : IUnifiedPathGuard
    {
        public string Name => nameof(CountingGuard);
        public int Calls { get; private set; }

        public PathGuardVerdict Evaluate(string canonicalPath, uint fileAttributes = 0, uint reparseTag = 0,
            bool hasReparseAncestor = false)
        {
            Calls++;
            return UnifiedPathGuard.Default.Evaluate(canonicalPath, fileAttributes, reparseTag, hasReparseAncestor);
        }
    }

    private sealed class EmptyWslProvider : IWslDistroProvider
    {
        public IReadOnlyList<WslDistroRegistration> GetRegisteredDistros() => [];
    }
}
