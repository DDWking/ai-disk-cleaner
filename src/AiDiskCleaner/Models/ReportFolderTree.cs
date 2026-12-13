using AiDiskCleaner.Services.Agent;

namespace AiDiskCleaner.Models;

/// <summary>仅供浏览的目录树。中间目录没有清理结论，也不能代替子项执行操作。</summary>
internal sealed class ReportFolderTree
{
    private readonly Dictionary<string, ReportFolderTree> _children = new(StringComparer.OrdinalIgnoreCase);
    public List<ReportItem> Items { get; } = new();
    public IReadOnlyList<ReportFolderTree> Children { get; private set; } = [];
    public string Label { get; private set; } = "";
    public string Key { get; private set; } = "";
    public int Count { get; private set; }
    public long Bytes { get; private set; }

    public static ReportFolderTree Build(IEnumerable<ReportItem> items, Func<ReportItem, string?> resolvePath)
    {
        var root = new ReportFolderTree();
        var ids = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var item in items)
        {
            if (item.FolderId.Length > 0 && !ids.Add(item.FolderId)) continue;
            // 用真实路径确定亲缘关系，避免脱敏后同名的用户目录被合并。
            string path = (resolvePath(item) ?? item.RelPath).Replace('/', '\\').Trim('\\');
            if (path.Length >= 2 && path[1] == ':') path = path[2..].TrimStart('\\');
            var segments = path.Split('\\', StringSplitOptions.RemoveEmptyEntries);
            // 禁用外发路径时，报告没有 RelPath；本地浏览仍可使用脱敏的扫描目录名。
            var displayPath = string.IsNullOrWhiteSpace(item.RelPath) ? path : item.RelPath.Replace('/', '\\');
            var labels = EvidenceCardBuilder.Redact(displayPath).Split('\\', StringSplitOptions.RemoveEmptyEntries);
            var node = root;
            for (int i = 0; i < segments.Length; i++)
            {
                string segment = segments[i];
                if (!node._children.TryGetValue(segment, out var child))
                {
                    int labelIndex = labels.Length - segments.Length + i;
                    child = new ReportFolderTree
                    {
                        Label = labelIndex >= 0 ? labels[labelIndex] : "…",
                        Key = node.Key + "\\" + segment,
                    };
                    node._children.Add(segment, child);
                }
                node = child;
            }
            if (node == root)
            {
                string key = $"#{root._children.Count}:{item.FolderId}";
                node = new ReportFolderTree { Label = item.Title, Key = key };
                root._children.Add(key, node);
            }
            node.Items.Add(item);
        }
        root.Summarize();
        return root;
    }

    private void Summarize()
    {
        var branches = new List<ReportFolderTree>(_children.Count);
        foreach (var child in _children.Values)
        {
            child.Summarize();
            // 压缩没有独立结论的单一路径，避免为每一级目录都多点一次。
            if (child.Items.Count == 0 && child.Children.Count == 1)
            {
                var only = child.Children[0];
                only.Label = child.Label + "\\" + only.Label;
                branches.Add(only);
            }
            else branches.Add(child);
        }
        _children.Clear();
        Children = branches.OrderByDescending(b => b.Bytes).ThenBy(b => b.Label, StringComparer.OrdinalIgnoreCase).ToList();
        Count = Items.Count + Children.Sum(c => c.Count);
        long ownBytes = Items.Select(i => i.SizeBytes > 0 ? i.SizeBytes : i.ReclaimableBytes).DefaultIfEmpty().Max();
        Bytes = Math.Max(ownBytes, Children.Sum(c => c.Bytes));
    }
}
