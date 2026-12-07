using System.IO;
using AiDiskCleaner.Core.Agent;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Graph;
using AiDiskCleaner.Core.Scan;
using AiDiskCleaner.Core.Storage;

namespace AiDiskCleaner.Core.Execution;

/// <summary>Rechecks scan rules against live metadata while each traversed directory remains pinned.</summary>
internal sealed class LiveTreeProtectionFence(
    IExecutionPathFence inner, CleanupProtectionContext context, SqliteCatalogStore catalog) : IExecutionPathFence
{
    private readonly LiveAnchorMap _anchors = LiveAnchorMap.Build(context.ActiveAnchors.Where(a => !a.IsGhostRegistry).ToArray());
    private readonly WindowsPathOverlapIndex _anchorRoots = new(context.ActiveAnchors.Where(a => !a.IsGhostRegistry)
        .SelectMany(a => new[] { a.InstallPath, a.ExecutablePath }).OfType<string>().Where(p => !string.IsNullOrWhiteSpace(p)));
    private readonly Dictionary<string, string[]> _directoryNames = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, string?> _ancestorReasons = new(StringComparer.OrdinalIgnoreCase);
    private WindowsPathOverlapIndex? _keeps;
    internal int KeepReadCount { get; private set; }
    internal int DirectoryEnumerationCount { get; private set; }
    internal int AncestorRuleEvaluationCount { get; private set; }

    public PathFenceResult Evaluate(string rawPath, ExecutorAction action) => inner.Evaluate(rawPath, action);
    public PathFenceResult CheckAncestorsOnly(string rawPath) => inner.CheckAncestorsOnly(rawPath);

    public PathFenceResult CheckProtectedDescendants(string path, ExecutorAction action, CancellationToken ct = default)
    {
        try
        {
            using var root = RetainedPathHandle.Open(path);
            return CheckRetained(root, ct);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return PathFenceResult.Block(path, "无法安全核对实时目录：" + ex.Message);
        }
    }

    internal PathFenceResult CheckRetained(RetainedPathHandle root, CancellationToken ct, bool refresh = true)
    {
        string path = root.CanonicalPath;
        try
        {
            if (refresh)
            {
                _directoryNames.Clear();
                _ancestorReasons.Clear();
                _keeps = ReadKeeps();
            }
            else
            {
                _directoryNames.Remove(path); // Catch entries added during deletion without rescanning every ancestor.
                _ancestorReasons.Remove(path);
            }
            if (KeepReason(path) is { } keep) return PathFenceResult.Block(path, keep);
            // The retained root pins its ancestors; entity-only ancestors still permit safe children.
            for (string? parent = Path.GetDirectoryName(path); parent is not null; parent = Path.GetDirectoryName(parent))
            {
                ct.ThrowIfCancellationRequested();
                if (!_ancestorReasons.TryGetValue(parent, out var reason))
                {
                    if (!ExecutionNative.TryGetAttributes(parent, out var attributes, out _))
                        return PathFenceResult.Block(path, "无法核对父目录属性。");
                    AncestorRuleEvaluationCount++;
                    reason = RuleReason(parent, attributes, 0, Names(Path.GetDirectoryName(parent)), Names(parent), ancestor: true);
                    _ancestorReasons[parent] = reason;
                }
                if (reason is not null)
                    return PathFenceResult.Block(path, reason);
            }
            var stack = new Stack<(RetainedPathHandle Target, IEnumerator<string> Children, string[] Names)>();
            try
            {
                if (Enter(root, Names(Path.GetDirectoryName(path))) is { } rootReason)
                    return PathFenceResult.Block(path, rootReason);
                while (stack.TryPeek(out var current))
                {
                    ct.ThrowIfCancellationRequested();
                    if (!current.Children.MoveNext())
                    {
                        current.Children.Dispose();
                        stack.Pop();
                        if (!ReferenceEquals(current.Target, root)) current.Target.Dispose();
                        continue;
                    }
                    var child = current.Target.OpenChild(current.Children.Current, deleteAccess: false);
                    try
                    {
                        if (Enter(child, current.Names) is { } reason) return PathFenceResult.Block(path, reason);
                        if (child.IsDirectory) child = null!; // The traversal stack now owns the pin.
                    }
                    finally { child?.Dispose(); }
                }
                return PathFenceResult.Allow(path);

                string? Enter(RetainedPathHandle target, string[] siblings)
                {
                    ct.ThrowIfCancellationRequested();
                    var children = target.IsDirectory ? Names(target.CanonicalPath) : [];
                    var reason = RuleReason(target.CanonicalPath, target.Attributes, target.ReparseTag, siblings, children);
                    if (reason is null && target.IsDirectory)
                        stack.Push((target, ((IEnumerable<string>)children).GetEnumerator(), children));
                    return reason;
                }
            }
            finally
            {
                foreach (var frame in stack)
                {
                    frame.Children.Dispose();
                    if (!ReferenceEquals(frame.Target, root)) frame.Target.Dispose();
                }
            }
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return PathFenceResult.Block(path, "无法安全核对实时目录：" + ex.Message);
        }
    }

    public string? GetProtectedDescendantReason(string path, uint attributes, uint reparseTag) =>
        KeepReason(path) ?? RuleReason(path, attributes, reparseTag, Names(Path.GetDirectoryName(path)),
            (attributes & ExecutionNative.FILE_ATTRIBUTE_DIRECTORY) != 0 &&
            (attributes & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) == 0 && !ExecutionNative.IsCloudPlaceholderAttributes(attributes)
                ? Names(path) : []);

    internal void BeginDeletion()
    {
        _directoryNames.Clear();
        _ancestorReasons.Clear();
    }

    internal IEnumerable<string> GetDirectoryEntries(RetainedPathHandle directory) =>
        Names(directory.CanonicalPath).Select(name => Path.Combine(directory.CanonicalPath, name));

    private WindowsPathOverlapIndex ReadKeeps()
    {
        KeepReadCount++;
        return new(PersistentKeepPolicy.ReadPaths(catalog));
    }

    private string? KeepReason(string path) => (_keeps ??= ReadKeeps()).Overlaps(path)
        ? "路径受用户 Keep 保护：" + path : null;

    private string? RuleReason(string path, uint attributes, uint tag, string[] siblings, string[] children, bool ancestor = false)
    {
        if ((attributes & ExecutionNative.FILE_ATTRIBUTE_REPARSE_POINT) != 0 || ExecutionNative.IsCloudPlaceholderAttributes(attributes))
            return "实时路径包含重解析点或云占位文件：" + path;
        var guard = UnifiedPathGuard.Default.Evaluate(path, attributes, tag);
        if (!ancestor && (inner.GetProtectedDescendantReason(path, attributes, tag) is { } || guard.Policy != PathGuardPolicy.Allowed ||
                !guard.CanRecycle || guard.MinimumRiskTier >= RiskTier.T3ProtectedAsset) ||
            ancestor && guard.Policy is PathGuardPolicy.BlockSubtree or PathGuardPolicy.SpecialManagedBucket)
            return "实时路径受安全规则保护：" + path;
        bool active = _anchors.TryMatchPath(path, out _);
        var match = context.EffectiveRules.Evaluate(path, siblings, children, allowDiskMarkerProbe: false, hasVerifiedAppContext: active);
        if (match is { IsProtectedSubMatch: true } or { EffectiveRiskTier: >= RiskTier.T3ProtectedAsset } &&
            (!ancestor || match.IsProtectedSubMatch || match.Rule.SafeSubs is not { Count: > 0 }))
            return "实时路径受安全规则保护：" + path;
        if (!ancestor && (_anchorRoots.ContainsOrHasDescendant(path) ||
            active && match is not { IsSafeSubMatch: true } && match is not { DirectDeleteEligible: true }))
            return "实时路径受在用应用保护：" + path;
        return null;
    }

    private string[] Names(string? directory)
    {
        if (directory is null) return [];
        if (_directoryNames.TryGetValue(directory, out var names)) return names;
        DirectoryEnumerationCount++;
        names = Directory.EnumerateFileSystemEntries(directory).Select(Path.GetFileName).OfType<string>().ToArray();
        _directoryNames.Add(directory, names);
        return names;
    }
}
