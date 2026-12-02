using System.Collections.ObjectModel;
using System.Windows.Input;
using AiDiskCleaner.Core.Scan;

namespace AiDiskCleaner.ViewModels;

public sealed record DirectoryNodeViewModel(
    int NodeId,
    string Name,
    string CanonicalPath,
    bool IsDirectory,
    long AllocatedBytes,
    string SizeText,
    string MetaText,
    double ShareRatio);

public sealed record DirectoryBreadcrumbItem(int NodeId, string Label, string CanonicalPath);

public sealed class DirectoryBrowserViewModel : ObservableObject
{
    private ScanArena? _arena;
    private int _currentNodeId = -1;
    private string _currentPath = string.Empty;
    private string _emptyMessage = "未载入扫描结果。";

    public DirectoryBrowserViewModel()
    {
        NavigateUpCommand = new RelayCommand(NavigateUp, () => CanNavigateUp);
        NavigateToNodeCommand = new RelayCommand<object?>(NavigateToNode);
    }

    public bool HasArena => _arena is not null;
    public string CurrentPath => _currentPath;
    public bool CanNavigateUp => _arena is not null && _currentNodeId >= 0 && _arena.GetParentNodeIdx(_currentNodeId) >= 0;
    public ObservableCollection<DirectoryBreadcrumbItem> Breadcrumbs { get; } = [];
    public ObservableCollection<DirectoryNodeViewModel> Children { get; } = [];
    public string EmptyMessage => _emptyMessage;
    public ICommand NavigateUpCommand { get; }
    public ICommand NavigateToNodeCommand { get; }

    public void LoadArena(ScanArena? arena)
    {
        _arena = arena;
        _currentNodeId = arena?.RootNodeIdx ?? -1;
        _currentPath = arena?.RootCanonicalPath ?? string.Empty;
        OnPropertyChanged(nameof(HasArena));
        OnPropertyChanged(nameof(CurrentPath));
        RefreshCurrentNode();
    }

    public void NavigateToPath(string canonicalPath)
    {
        if (_arena is null || string.IsNullOrWhiteSpace(canonicalPath)) return;
        var record = InMemoryVolumeScanService.ResolveNodeByPath(_arena, canonicalPath);
        if (record is null) return;
        _currentNodeId = checked((int)record.NodeId);
        _currentPath = record.CanonicalPath;
        OnPropertyChanged(nameof(CurrentPath));
        RefreshCurrentNode();
    }

    private void NavigateToNode(object? parameter)
    {
        switch (parameter)
        {
            case DirectoryNodeViewModel node: NavigateToPath(node.CanonicalPath); break;
            case DirectoryBreadcrumbItem breadcrumb: NavigateToPath(breadcrumb.CanonicalPath); break;
            case string path: NavigateToPath(path); break;
        }
    }

    private void NavigateUp()
    {
        if (_arena is null || !CanNavigateUp) return;
        int parent = _arena.GetParentNodeIdx(_currentNodeId);
        string parentPath = parent == _arena.RootNodeIdx ? _arena.RootCanonicalPath : GetParentPath(_currentPath);
        var record = InMemoryVolumeScanService.ResolveNodeByPath(_arena, parentPath);
        if (record is null) return;
        _currentNodeId = parent;
        _currentPath = record.CanonicalPath;
        OnPropertyChanged(nameof(CurrentPath));
        RefreshCurrentNode();
    }

    private void RefreshCurrentNode()
    {
        Breadcrumbs.Clear();
        Children.Clear();
        if (_arena is null || _currentNodeId < 0)
        {
            _emptyMessage = "未载入扫描结果。";
            OnPropertyChanged(nameof(EmptyMessage));
            OnPropertyChanged(nameof(CanNavigateUp));
            ((RelayCommand)NavigateUpCommand).RaiseCanExecuteChanged();
            return;
        }

        var current = InMemoryVolumeScanService.ResolveNodeByPath(_arena, _currentPath);
        if (current is null)
        {
            _emptyMessage = "扫描索引中没有此位置。";
            OnPropertyChanged(nameof(EmptyMessage));
            OnPropertyChanged(nameof(CanNavigateUp));
            ((RelayCommand)NavigateUpCommand).RaiseCanExecuteChanged();
            return;
        }

        int index = _currentNodeId;
        string path = current.CanonicalPath;
        while (index >= 0)
        {
            var node = InMemoryVolumeScanService.ResolveNodeByPath(_arena, path);
            if (node is not null)
                Breadcrumbs.Insert(0, new DirectoryBreadcrumbItem(index,
                    index == _arena.RootNodeIdx ? node.CanonicalPath : node.Name, node.CanonicalPath));
            int parent = _arena.GetParentNodeIdx(index);
            if (parent >= 0) path = parent == _arena.RootNodeIdx ? _arena.RootCanonicalPath : GetParentPath(path);
            index = parent;
        }

        var children = InMemoryVolumeScanService.GetChildren(_arena, _currentNodeId, limit: 200);
        long parentBytes = Math.Max(0, current.AllocatedBytes);
        long maxSiblingBytes = children.Count == 0 ? 0 : children.Max(static child => Math.Max(0, child.AllocatedBytes));
        foreach (var child in children)
        {
            long bytes = Math.Max(0, child.AllocatedBytes);
            long denominator = parentBytes > 0 ? parentBytes : maxSiblingBytes;
            double share = denominator <= 0 ? 0 : Math.Clamp((double)bytes / denominator, 0.0, 1.0);
            string meta = child.IsDirectory
                ? $"目录 · {child.FileCount:N0} 个文件 · {child.DirCount:N0} 个子目录"
                : "文件";
            Children.Add(new DirectoryNodeViewModel(checked((int)child.NodeId), child.Name, child.CanonicalPath,
                child.IsDirectory, bytes, FormatSizeHelper.FormatBytes(bytes), meta, share));
        }

        _emptyMessage = Children.Count == 0 ? "当前目录没有子项。" : string.Empty;
        OnPropertyChanged(nameof(EmptyMessage));
        OnPropertyChanged(nameof(CanNavigateUp));
        ((RelayCommand)NavigateUpCommand).RaiseCanExecuteChanged();
    }

    private static string GetParentPath(string path)
    {
        string trimmed = path.TrimEnd('\\');
        int separator = trimmed.LastIndexOf('\\');
        return separator < 0 ? path : trimmed[..separator];
    }
}
