using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;
using AiDiskCleaner.Services;

namespace AiDiskCleaner;

public partial class MainWindow
{
    private bool _launching;
    private readonly List<(Border Badge, TextBlock Mark, TextBlock Label)> _launchSteps = new();
    private int _launchIndex;
    private bool _launchReady;

    private void CreateLaunchSteps()
    {
        string[] labels = Loc.IsEn ? ["Read drive", "Index folders", "Build list"] : ["读取磁盘", "整理目录", "生成列表"];
        for (int i = 0; i < labels.Length; i++)
        {
            var mark = new TextBlock { FontSize = 11, FontWeight = FontWeights.SemiBold,
                HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            var badge = new Border { Width = 18, Height = 18, CornerRadius = new CornerRadius(9), Child = mark };
            var caption = new TextBlock { Text = labels[i], FontSize = 12, Margin = new Thickness(6, 0, 0, 0),
                VerticalAlignment = VerticalAlignment.Center };
            var step = new StackPanel { Orientation = Orientation.Horizontal, Children = { badge, caption } };
            Grid.SetColumn(step, i * 2);
            LaunchSteps.Children.Add(step);
            _launchSteps.Add((badge, mark, caption));
        }
    }

    private void ShowLaunchStep(int index, bool failed = false)
    {
        _launchIndex = index;
        for (int i = 0; i < _launchSteps.Count; i++)
        {
            var (badge, mark, caption) = _launchSteps[i];
            bool active = i == index;
            mark.Text = i < index ? "✓" : active && failed ? "!" : (i + 1).ToString();
            badge.SetResourceReference(Border.BackgroundProperty, active ? "BrandAccent" : i < index ? "BrandAccentSoft" : "BarTrack");
            mark.SetResourceReference(TextBlock.ForegroundProperty, active ? "BrandAccentFg" : i < index ? "BrandAccent" : "TextMuted");
            caption.SetResourceReference(TextBlock.ForegroundProperty, i > index ? "TextMuted" : "Text");
            caption.FontWeight = active ? FontWeights.SemiBold : FontWeights.Normal;
            if (active && IsVisible) UiMotion.To(badge, OpacityProperty, 0.35, 1, 120);
        }
    }
    private Size _workspaceSize;
    private Size _workspaceMinimum;

    internal void PrepareLaunch()
    {
        _launching = true;
        _workspaceSize = new Size(Width, Height);
        _workspaceMinimum = new Size(MinWidth, MinHeight);
        AppRootDock.Visibility = Visibility.Collapsed;
        LaunchPanel.Visibility = Visibility.Visible;
        ResizeMode = ResizeMode.CanMinimize;
        MinWidth = Width = 420;
        MinHeight = Height = 178;
        if (_launchSteps.Count == 0) CreateLaunchSteps();
        _launchReady = false;
        ShowLaunchStep(0);
        LaunchStage.Text = Loc.IsEn ? "Preparing to scan…" : "正在准备扫描…";
    }

    private async Task LaunchWorkspaceAsync()
    {
        try
        {
            await Dispatcher.Yield(DispatcherPriority.Background);
            // Cached trees are for drive switches. Startup waits for this scan and its directory list.
            if (IsLoaded) await RunScanCoreAsync(silentRefresh: false);
        }
        catch (Exception ex)
        {
            AppLog.Record("Scan", ex, "startup");
            if (_root == null) ShowOrganizeState(OrganizeStateKind.Failed);
        }
        finally { await RevealWorkspaceAsync(); }
    }

    private async Task RevealWorkspaceAsync()
    {
        if (!_launching || !IsLoaded) return;
        _launching = false;
        var area = SystemParameters.WorkArea;
        double w = Math.Clamp(_workspaceSize.Width, _workspaceMinimum.Width, Math.Max(_workspaceMinimum.Width, area.Width));
        double h = Math.Clamp(_workspaceSize.Height, _workspaceMinimum.Height, Math.Max(_workspaceMinimum.Height, area.Height));
        double x = Math.Clamp(Left + (Width - w) / 2, area.Left, Math.Max(area.Left, area.Right - w));
        double y = Math.Clamp(Top + (Height - h) / 2, area.Top, Math.Max(area.Top, area.Bottom - h));
        LaunchProgress.IsIndeterminate = false;
        if (_launchReady) LaunchProgress.Value = 100;
        ShowLaunchStep(_launchReady ? 3 : _launchIndex, !_launchReady);
        LaunchStage.Text = !_launchReady ? Loc.ScanFailed : Loc.IsEn ? "Ready" : "目录已就绪";
        AppRootDock.IsHitTestVisible = false;
        // Lay out the grid at its final size only once during the transition.
        AppRootDock.Width = w - 2;
        AppRootDock.Height = h - 2;
        AppRootDock.Visibility = Visibility.Visible;
        if (UiMotion.Enabled && WindowState == WindowState.Normal)
        {
            var duration = TimeSpan.FromMilliseconds(280);
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            void Move(DependencyProperty property, double destination) => BeginAnimation(property,
                new DoubleAnimation(destination, duration) { EasingFunction = ease });
            Move(LeftProperty, x);
            Move(TopProperty, y);
            Move(WidthProperty, w);
            Move(HeightProperty, h);
            // Carry the scan indicator toward the toolbar as the workspace takes over.
            var offset = new System.Windows.Media.TranslateTransform();
            LaunchProgress.RenderTransform = offset;
            LaunchProgress.MaxWidth = 480;
            offset.BeginAnimation(System.Windows.Media.TranslateTransform.YProperty,
                new DoubleAnimation(0, 45 - h / 2, duration) { EasingFunction = ease });
            LaunchPanel.BeginAnimation(OpacityProperty, new DoubleAnimation(1, 0, duration));
            await Task.Delay(duration);
            if (!IsLoaded) return;
            foreach (var dp in new[] { LeftProperty, TopProperty, WidthProperty, HeightProperty }) BeginAnimation(dp, null);
        }
        Left = x;
        Top = y;
        Width = w;
        Height = h;
        MinWidth = _workspaceMinimum.Width;
        MinHeight = _workspaceMinimum.Height;
        AppRootDock.Width = AppRootDock.Height = double.NaN;
        ResizeMode = ResizeMode.CanResize;
        LaunchPanel.Visibility = Visibility.Collapsed;
        AppRootDock.IsHitTestVisible = true;
    }
}
