using System.IO;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Windowing;
using Windows.Graphics;
using Windows.System;
using Windows.UI;

namespace AiDiskCleaner;

public sealed partial class MainWindow : Window
{
    private readonly AppSettings _settings = App.Settings;
    private readonly string? _startupFolder;
    private readonly ExplorerSession _session;
    private readonly Dictionary<string, ExplorerDisk> _disks = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, ExplorerRow> _selected = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, ViewState> _views = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, string> _locations = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, Button> _driveTabs = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, (Button Button, TextBlock Bytes)> _filters = new();
    private readonly record struct ViewState(string Filter, string Query, string Sort, bool Desc, double Offset);
    private readonly DispatcherTimer _typing = new() { Interval = TimeSpan.FromMilliseconds(135) };
    private ExplorerDisk? _disk;
    private ExplorerRow? _detail;
    private IReadOnlyList<ExplorerRow> _page = [];
    private ExplorerRow[] _visibleClean = [];
    private CancellationTokenSource _operation = new();
    private bool _busy, _scanning, _closed, _restoring;
    private string _path = "", _root = "", _filter = "全部", _sort = "大小", _tokens = "0 Token";
    private bool _descending = true;
    private int _renderVersion;
    public bool IsUiReady { get; private set; }

    internal MainWindow(string? startupFolder)
    {
        InitializeComponent();
        _startupFolder = startupFolder;
        _session = new ExplorerSession(_settings);
        Workspace.AddHandler(UIElement.PointerPressedEvent, new PointerEventHandler((_, _) => DismissPanel()), true);
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "app.ico"));
        _typing.Tick += (_, _) => { _typing.Stop(); RenderPage(); };
        Closed += (_, _) => { _closed = true; _typing.Stop(); _operation.Cancel(); };
    }

    private async void OnLoaded(object sender, RoutedEventArgs e)
    {
        LayoutRoot.Loaded -= OnLoaded;
        BuildFilters();
        try { await LoadDrivesAsync(); }
        finally { if (!_closed) RevealWorkspace(); }
    }

    private async Task LoadDrivesAsync()
    {
        SetBusy(true, "正在读取磁盘…");
        IsUiReady = true;
        string[] drives;
        try
        {
            drives = _startupFolder != null ? [Path.GetFullPath(_startupFolder)] : await Task.Run(() => DriveInfo.GetDrives()
                .Where(d => d.DriveType is DriveType.Fixed or DriveType.Removable && d.IsReady).Select(d => d.Name).ToArray());
        }
        catch (Exception ex)
        {
            if (_closed) return;
            SetBusy(false, "");
            Notice(AppError.From(ex, "scan").UserMessage);
            return;
        }
        if (_closed) return;
        foreach (var root in drives)
        {
            var tab = Tool(new StackPanel { Orientation = Orientation.Horizontal, Spacing = 7, Children =
                { Icon("\uEDA2"), new TextBlock { Text = _startupFolder != null ? Path.GetFileName(root) : root.TrimEnd('\\'), FontSize = 13 } } });
            tab.Click += async (_, _) => { if (_root != root || (!_busy && _disk == null)) await SwitchAsync(root); };
            Drives.Children.Add(tab);
            _driveTabs.Add(root, tab);
        }
        if (drives.Length > 0) await SwitchAsync(drives[0]);
        else { SetBusy(false, ""); Notice("没有可用的本地磁盘。"); }
    }

    private static FontIcon Icon(string glyph) => new() { Glyph = glyph, FontSize = 15, VerticalAlignment = VerticalAlignment.Center };
    private static Button Tool(object content) => new() { Content = content, Style = (Style)Application.Current.Resources["ToolButton"] };
    private static void Highlight(Button button, bool active)
    {
        button.Background = new SolidColorBrush(active ? Color.FromArgb(255,255,237,228) : Microsoft.UI.Colors.Transparent);
        button.Foreground = new SolidColorBrush(active ? Color.FromArgb(255,191,57,0) : Color.FromArgb(255,36,35,33));
    }
    private void BuildFilters()
    {
        void Heading(string title) => Filters.Children.Add(new TextBlock { Text = title, Margin = new Thickness(10,12,0,5), Style = (Style)Application.Current.Resources["MutedText"] });
        void Add(string name, string glyph)
        {
            if (_filters.ContainsKey(name)) return;
            var content = new Grid { ColumnSpacing = 6 };
            content.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
            content.ColumnDefinitions.Add(new() { Width = new GridLength(1,GridUnitType.Star) });
            content.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
            content.Children.Add(Icon(glyph));
            var text = new TextBlock { Text = name, VerticalAlignment = VerticalAlignment.Center, FontSize = 13, TextTrimming = TextTrimming.CharacterEllipsis };
            Grid.SetColumn(text,1); content.Children.Add(text);
            var bytes = new TextBlock { Style = (Style)Application.Current.Resources["MutedText"], FontSize = 11 };
            Grid.SetColumn(bytes,2); content.Children.Add(bytes);
            var button = Tool(content);
            button.HorizontalAlignment = button.HorizontalContentAlignment = HorizontalAlignment.Stretch;
            button.Click += (_,_) => { _filter = _filter == name ? "全部" : name; RenderPage(); };
            Filters.Children.Add(button);
            _filters.Add(name,(button,bytes));
        }
        Add("全部", "\uE80A"); Heading("清理建议");
        Add("可清理", "\uE74D"); Add("建议整理", "\uE8B7"); Add("待看", "\uE823"); Add("保护", "\uE72E");
        Heading("用途分类");
        foreach (var name in _settings.EffectiveClassifyCategories().Where(x=>x.Enabled).Select(x=>x.Name).Append("未归类"))
            Add(name, name switch { "游戏娱乐" => "\uE7FC", "文档与资料" => "\uE8A5", "影音动漫" => "\uE714", "下载与安装包" => "\uE896", "开发与工具" => "\uE943", _ => "\uE8B7" });
    }

    private static ScrollViewer? FindScroll(DependencyObject parent)
    {
        for(int i = 0; i < VisualTreeHelper.GetChildrenCount(parent); i++)
        {
            var child = VisualTreeHelper.GetChild(parent,i);
            if (child is ScrollViewer scroll) return scroll;
            if (FindScroll(child) is { } nested) return nested;
        }
        return null;
    }
    private void SaveView()
    {
        if (_path.Length != 0) _views[_path] = new(_filter, Search.Text, _sort, _descending, FindScroll(Rows)?.VerticalOffset ?? 0);
    }
    private Task RefreshAsync() => _root.Length == 0 ? LoadDrivesAsync() : SwitchAsync(_root, true);
    private async Task SwitchAsync(string root, bool refresh = false)
    {
        if (root.Length == 0 || (_busy && !_scanning && _root.Length > 0)) return;
        SaveView();
        if (_path.Length > 0) _locations[_root] = _path;
        _typing.Stop();
        _operation.Cancel(); _operation.Dispose();
        var owner = _operation = new CancellationTokenSource();
        var token = owner.Token;
        _root = root; _path = ""; _disk = null; _selected.Clear(); _page = []; _tokens = "0 Token";
        _visibleClean = [];
        Rows.ItemsSource = null; Crumbs.Children.Clear(); DismissPanel(); MessageBar.IsOpen = false;
        _scanning = true; SetBusy(true, "正在扫描 " + root);
        foreach (var tab in _driveTabs) Highlight(tab.Value, root == tab.Key);
        if (refresh) { _disks.Remove(root); _locations.Remove(root); }
        if (_launching)
        {
            LaunchStage.Text = "正在扫描 " + root;
            LaunchStop.IsEnabled = true;
        }
        try
        {
            if (!_disks.TryGetValue(root, out var disk))
            {
                var updates = new Progress<ExplorerProgress>(update =>
                {
                    if (owner != _operation || !_scanning || _closed || _disk != null || token.IsCancellationRequested) return;
                    StatusText.Text = update.Message;
                    if (_launching) ReportLaunch(update);
                });
                disk = await _session.ScanAsync(root, updates, token);
                token.ThrowIfCancellationRequested();
                _disks[root] = disk;
            }
            _disk = disk;
            _tokens = disk.LastAnalysisUsage;
            if (_launching) ReportLaunch(new ExplorerProgress("正在生成列表…", 98, 3, disk.Tree.FileCount));
            foreach (var item in disk.SelectedRows) _selected[item.Path] = item;
            await NavigateAsync(_locations.GetValueOrDefault(root, disk.Root));
        }
        catch (OperationCanceledException) when (token.IsCancellationRequested) { if (owner == _operation && !_closed) EmptyText.Text = "已停止扫描"; }
        catch (Exception ex) { if (owner == _operation && !_closed) Notice(AppError.From(ex,"scan").UserMessage); }
        finally { if (owner == _operation && !_closed) { _scanning = false; SetBusy(false, ""); } }
    }
    private async Task NavigateAsync(string path)
    {
        if (_disk is not { } disk || path == _path || _busy && !_scanning) return;
        if (!_scanning)
        {
            _operation.Dispose();
            _operation = new CancellationTokenSource();
        }
        var token = _operation.Token;
        SaveView(); DismissPanel();
        SetBusy(true,"正在读取目录…");
        try
        {
            var page = await Task.Run(() => disk.List(path, token), token);
            token.ThrowIfCancellationRequested();
            if (disk != _disk || _closed) return;
            _path = path; _page = page;
            var state = _views.GetValueOrDefault(path, new ViewState("全部", "", "大小", true, 0));
            (_filter, _sort, _descending) = (state.Filter, state.Sort, state.Desc);
            _restoring = true; Search.Text = state.Query; _restoring = false;
            Crumbs.Children.Clear();
            var stack = new Stack<string>();
            for(string? p = path; p != null; p = Path.GetDirectoryName(p))
            {
                stack.Push(p);
                if (string.Equals(p,disk.Root,StringComparison.OrdinalIgnoreCase)) break;
            }
            foreach(var crumb in stack)
            {
                if (Crumbs.Children.Count > 0) Crumbs.Children.Add(Icon("\uE76C"));
                var button = Tool(crumb == disk.Root ? crumb : Path.GetFileName(crumb));
                button.Click += async (_,_) => await NavigateAsync(crumb);
                Crumbs.Children.Add(button);
            }
            Crumbs.UpdateLayout(); CrumbScroll.ChangeView(CrumbScroll.ScrollableWidth,null,null,true);
            RenderPage(state.Offset);
        }
        catch (OperationCanceledException) when (token.IsCancellationRequested) { if (_scanning) throw; }
        catch (Exception ex) { if (disk == _disk && !_closed) Notice(AppError.From(ex,"folder").UserMessage); }
        finally { if (disk == _disk && !_scanning && !_closed) SetBusy(false,""); }
    }

    private void RenderPage(double offset = 0)
    {
        _typing.Stop();
        var totals = new Dictionary<string,long>();
        foreach (var item in _page)
        {
            totals["全部"] = totals.GetValueOrDefault("全部") + item.Bytes;
            totals[item.Advice] = totals.GetValueOrDefault(item.Advice) + item.Bytes;
            totals[item.Category] = totals.GetValueOrDefault(item.Category) + item.Bytes;
        }
        foreach(var (name, pair) in _filters)
        {
            Highlight(pair.Button, name == _filter);
            pair.Bytes.Text = FileEntry.FormatSize(totals.GetValueOrDefault(name));
        }
        foreach(var header in new[] {NameHead,UseHead,DateHead,SizeHead})
            header.Content = (Equals(header.Tag,_sort) ? (_descending ? "↓ " : "↑ ") : "") + header.Tag;
        var query = Search.Text.Trim();
        var filtered = _page.Where(r => (_filter == "全部" || r.Advice == _filter || r.Category == _filter)
            && (query.Length == 0 || r.Name.Contains(query,StringComparison.OrdinalIgnoreCase) || r.Purpose.Contains(query,StringComparison.OrdinalIgnoreCase)));
        IOrderedEnumerable<ExplorerRow> Order<T>(Func<ExplorerRow,T> key) => _descending ? filtered.OrderByDescending(key) : filtered.OrderBy(key);
        var sorted = _sort switch { "名称" => Order(r=>r.Name), "用途" => Order(r=>r.Purpose), "最近修改" => Order(r=>r.Entry.Modified), _ => Order(r=>r.Bytes) };
        var rows = sorted.ThenBy(r=>r.Name).ToArray();
        _visibleClean = rows.Where(r => r.CanSelect && r.Advice == "可清理").ToArray();
        Rows.ItemsSource = rows;
        EmptyText.Text = rows.Length > 0 ? "" : _page.Count == 0 ? "此目录没有可显示的项目" : "没有符合条件的项目";
        int version = ++_renderVersion;
        DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () =>
        {
            if (version == _renderVersion && !_closed) FindScroll(Rows)?.ChangeView(null,offset,null,true);
        });
        if (_detail != null && PanelOpen) ShowItem(_detail);
        UpdateSelection();
    }
    private void SetBusy(bool busy, string message)
    {
        _busy = busy;
        Progress.Visibility = StopButton.Visibility = busy ? Visibility.Visible : Visibility.Collapsed;
        StatusText.Text = message;
        if (_scanning && _disk == null) EmptyText.Text = "";
        PanelBody.IsHitTestVisible = !busy;
        Rows.IsEnabled = Search.IsEnabled = ConfigButton.IsEnabled = KeepButton.IsEnabled = !busy;
        foreach (var pair in _filters.Values) pair.Button.IsEnabled = !busy;
        AiButton.IsEnabled = !busy && _disk != null;
        foreach (var button in _driveTabs.Values) button.IsEnabled = !busy || _scanning;
        RefreshButton.IsEnabled = !busy;
        BackButton.IsEnabled = !busy && _disk != null && _path != _disk.Root;
        UpdateSelection();
    }
    private void UpdateSelection()
    {
        if (!_busy) StatusText.Text = _disk == null ? "未扫描" : $"{Rows.Items.Count:N0} 项";
        var selection = FolderSelectionService.Build(_selected.Values.Where(r => r.Selected && r.CanSelect)
            .Select(r => new FolderPick(true, r.Path, r.Name, r.Bytes, r.IsFolder)));
        SelectionText.Text = $"已选 {selection.KeptCount} 项   {FileEntry.FormatSize(selection.TotalBytes)}";
        SelectCleanButton.Visibility = !_busy && _visibleClean.Length != 0 ? Visibility.Visible : Visibility.Collapsed;
        SelectCleanButton.Content = !_busy && _visibleClean.Any(r => !r.Selected) ? "选择可清理项" : "取消可清理项";
        ClearButton.Visibility = _selected.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        ClearButton.IsEnabled = PreviewButton.IsEnabled = !_busy && !selection.IsEmpty;
    }
    private void SelectClean(object sender, RoutedEventArgs e)
    {
        if (_busy) return;
        bool select = _visibleClean.Any(r => !r.Selected);
        foreach (var row in _visibleClean)
        {
            if (!row.CanSelect || row.Advice != "可清理") continue;
            row.Selected = select;
            if (row.Selected) _selected[row.Path] = row;
            else _selected.Remove(row.Path);
        }
        UpdateSelection();
    }
    private void ToggleRow(object sender, RoutedEventArgs args)
    {
        if (sender is not CheckBox { DataContext: ExplorerRow row } box || !row.CanSelect) return;
        row.Selected = box.IsChecked == true;
        if (row.Selected) _selected[row.Path] = row; else _selected.Remove(row.Path);
        UpdateSelection();
    }
    private void Clear(object sender, RoutedEventArgs e)
    {
        foreach(var row in _selected.Values) row.Selected = false;
        _selected.Clear(); UpdateSelection();
    }
    private void RefreshKeepViews()
    {
        foreach(var disk in _disks.Values)
        {
            foreach(var row in disk.SelectedRows.ToArray()) row.Selected = false;
            disk.RefreshProtection();
        }
        _selected.Clear(); RenderPage();
    }
    private void QueryChanged(object sender, TextChangedEventArgs e)
    {
        if (_restoring || _busy || _disk == null) return;
        _typing.Stop(); _typing.Start();
    }
    private void Sort(object sender, RoutedEventArgs e)
    {
        if (_busy) return;
        string column = (string)((Button)sender).Tag;
        _descending = column == _sort ? !_descending : column is "大小" or "最近修改";
        _sort = column; RenderPage();
    }
    private async void OpenItem(object sender, ItemClickEventArgs e)
    {
        if (e.ClickedItem is not ExplorerRow row || _busy) return;
        if (row.IsFolder) await NavigateAsync(row.Path); else ShowItem(row);
    }
    private async void Back(object sender, RoutedEventArgs e)
    {
        if (!_busy && _path != _disk?.Root && Path.GetDirectoryName(_path) is { } parent) await NavigateAsync(parent);
    }
    private async void Refresh(object sender, RoutedEventArgs e) => await RefreshAsync();
    private async void Preview(object sender, RoutedEventArgs e) => await PreviewAsync();
    private async void ManageKeep(object sender, RoutedEventArgs e) => await ManageKeepAsync();
    private async void Configure(object sender, RoutedEventArgs e) => await SettingsAsync();
    private async void AnalyzeDisk(object sender, RoutedEventArgs e) => await AnalyzeAsync(null);
    private void Stop(object sender, RoutedEventArgs e)
    {
        if (_launching) { LaunchStop.IsEnabled = false; LaunchStage.Text = "正在停止扫描…"; }
        _operation.Cancel();
    }
    internal void ShowCrash(string message) => Notice(LogRedactor.ScrubAll(message));
    private void Notice(string message) { MessageBar.Message = message; MessageBar.IsOpen = true; }
}
