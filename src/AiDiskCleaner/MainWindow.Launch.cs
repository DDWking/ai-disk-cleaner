using System.Windows;
using System.Windows.Media.Animation;
using System.Windows.Threading;
using AiDiskCleaner.Services;

namespace AiDiskCleaner;

public partial class MainWindow
{
    private bool _launching;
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
        MinHeight = Height = 154;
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
        LaunchProgress.Value = 100;
        LaunchStage.Text = _root == null ? Loc.ScanFailed : Loc.IsEn ? "Ready" : "目录已就绪";
        AppRootDock.IsHitTestVisible = false;
        // Lay out the grid at its final size only once during the transition.
        AppRootDock.Width = w - 2;
        AppRootDock.Height = h - 2;
        AppRootDock.Visibility = Visibility.Visible;
        if (SystemParameters.ClientAreaAnimation && WindowState == WindowState.Normal)
        {
            var duration = TimeSpan.FromMilliseconds(280);
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            void Move(DependencyProperty property, double destination) => BeginAnimation(property,
                new DoubleAnimation(destination, duration) { EasingFunction = ease });
            Move(LeftProperty, x);
            Move(TopProperty, y);
            Move(WidthProperty, w);
            Move(HeightProperty, h);
            // Move the scan indicator to the disk meter as the workspace takes over.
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
