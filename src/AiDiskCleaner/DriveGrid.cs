using System.Collections;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace AiDiskCleaner;

/// <summary>切盘只复用已从面板移除的行容器，不保留第二套表格。</summary>
public sealed class DriveGrid : DataGrid
{
    private readonly Stack<DataGridRow> _detached = new();
    private bool _switching;

    internal void ShowRows(IEnumerable rows)
    {
        _switching = true;
        try { ItemsSource = rows; }
        finally { _switching = false; }
    }

    protected override void ClearContainerForItemOverride(DependencyObject element, object item)
    {
        base.ClearContainerForItemOverride(element, item);
        if (_switching && element is DataGridRow row && _detached.Count < 36)
            _detached.Push(row);
    }

    protected override DependencyObject GetContainerForItemOverride()
    {
        while (_detached.TryPop(out var row))
            if (VisualTreeHelper.GetParent(row) == null && row.Parent == null)
                return row;
        return base.GetContainerForItemOverride();
    }
}
