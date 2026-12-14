using AiDiskCleaner.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.System;

namespace AiDiskCleaner;

public sealed partial class MainWindow
{
    private void WindowKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Escape && Drawer.IsPaneOpen) { Drawer.IsPaneOpen = false; e.Handled = true; }
        if (e.Key == VirtualKey.F5 && RefreshButton.IsEnabled) { Refresh(sender,e); e.Handled = true; }
    }
    private void ClosePanel(object sender, RoutedEventArgs e) => Drawer.IsPaneOpen = false;
    private void ClosedDrawer(SplitView sender, object args)
    {
        if (sender.IsPaneOpen) return;
        _detail = null; Drawer.Width = 0; PanelBody.Children.Clear();
    }
    private void ResizePane(object sender, ManipulationDeltaRoutedEventArgs e)
        => Drawer.Width = Drawer.OpenPaneLength = Math.Clamp(Drawer.Width - e.Delta.Translation.X, 285, Math.Max(285,LayoutRoot.ActualWidth * .66));
    private void ResetPane(object sender, DoubleTappedRoutedEventArgs e) => Drawer.Width = Drawer.OpenPaneLength = 344;
    private void Details(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { DataContext: ExplorerRow row }) ShowItem(row);
    }
    private void OpenPanel(string title)
    {
        PanelTitle.Text = title;
        PanelBody.Children.Clear();
        Drawer.Width = Drawer.OpenPaneLength;
        Drawer.IsPaneOpen = true;
    }
    private void Fact(string label, string value)
    {
        PanelBody.Children.Add(new TextBlock { Text = label, Style = (Style)Application.Current.Resources["MutedText"] });
        PanelBody.Children.Add(new TextBlock { Text = value, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0,-7,0,0), IsTextSelectionEnabled = true });
    }
    private void ShowItem(ExplorerRow row)
    {
        _detail = row;
        OpenPanel("项目详情");
        PanelBody.Children.Add(new TextBlock { Text = row.Name, FontSize = 18, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold, TextWrapping = TextWrapping.Wrap });
        Fact("位置", row.Path);
        Fact("用途分类", row.Category);
        Fact("用途", row.Purpose);
        Fact("清理建议", row.Advice + (string.IsNullOrWhiteSpace(row.Reason) || row.Reason == row.Purpose ? "" : " · " + row.Reason));
        Fact("大小 · 最近修改", $"{row.SizeText}  ·  {row.DateText}");
        var reveal = Tool("在资源管理器中打开");
        reveal.Click += async (_,_) =>
        {
            var result = await Task.Run(() => ShellReveal.Reveal(row.Path));
            if (!result.Ok) Notice(result.Message);
        };
        var selected = new CheckBox
        {
            Content = row.IsFolder ? "勾选整个目录" : "勾选此项", DataContext = row,
            IsEnabled = row.CanSelect, IsChecked = false
        };
        selected.SetBinding(CheckBox.IsCheckedProperty, new Microsoft.UI.Xaml.Data.Binding
        {
            Path = new PropertyPath(nameof(ExplorerRow.Selected)), Mode = Microsoft.UI.Xaml.Data.BindingMode.OneWay
        });
        selected.Click += ToggleRow;
        PanelBody.Children.Add(selected);
        var covering = _session.KeepStore.FindCoveringEntry(row.Path);
        var keep = Tool(covering == null ? "加入白名单" :
            string.Equals(covering.Path, row.Path, StringComparison.OrdinalIgnoreCase) ? "移出白名单" : "将上级目录移出白名单");
        if (covering != null) ToolTipService.SetToolTip(keep, covering.Path);
        keep.Click += async (_,_) => { if (!_busy) await KeepAsync(row); };
        PanelBody.Children.Add(reveal); PanelBody.Children.Add(keep);
        if (row.IsFolder && row.CanSelect)
        {
            var analyze = new Button { Content = "分析此文件夹", Style = (Style)Application.Current.Resources["AccentButtonStyle"] };
            analyze.Click += async (_,_) => { if (!_busy) { Drawer.IsPaneOpen = false; await AnalyzeAsync(row); } };
            PanelBody.Children.Add(analyze);
        }
    }
    private void ShowInfo(object sender, RoutedEventArgs e)
    {
        _detail = null;
        OpenPanel("扫描信息");
        Fact("扫描位置", _root);
        Fact("磁盘数据", _disk?.Summary ?? StatusText.Text);
        Fact("最近一次 AI 分析", _tokens);
    }
}
