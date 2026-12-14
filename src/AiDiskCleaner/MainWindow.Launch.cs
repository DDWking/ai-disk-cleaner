using System.Runtime.InteropServices;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Animation;
using Windows.Graphics;

namespace AiDiskCleaner;

public sealed partial class MainWindow
{
    private bool _launching;

    [DllImport("user32.dll")]
    private static extern uint GetDpiForWindow(IntPtr hwnd);

    internal void PrepareLaunch()
    {
        _launching = true;
        var dpi = GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this));
        SizeWindow(dpi > 0 ? dpi / 96d : 1d);
    }

    private void SizeWindow(double scale)
    {
        var display = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        int w = Math.Min(display.Width, (int)((_launching ? 420 : 1040) * scale));
        int h = Math.Min(display.Height, (int)((_launching ? 168 : 640) * scale));
        AppWindow.MoveAndResize(new RectInt32(display.X + (display.Width - w) / 2,
            display.Y + (display.Height - h) / 2, w, h));
        if (AppWindow.Presenter is OverlappedPresenter normal)
        {
            normal.IsResizable = normal.IsMaximizable = !_launching;
            if (!_launching)
            {
                normal.PreferredMinimumWidth = Math.Min(w, (int)(800 * scale));
                normal.PreferredMinimumHeight = Math.Min(h, (int)(500 * scale));
            }
        }
    }

    private void ReportLaunch(ExplorerProgress update)
    {
        if (update.Step > 1) LaunchStage.Text = update.Message;
        LaunchStep.Text = $"{update.Step} / 3";
        LaunchCount.Text = update.Count > 0 ? $"{update.Count:N0} 个文件" : update.Step == 1 ? update.Message : "0 个文件";
        LaunchProgress.IsIndeterminate = update.Percent < 0;
        if (update.Percent >= 0) LaunchProgress.Value = update.Percent;
    }

    private void RevealWorkspace()
    {
        _launching = false;
        LaunchProgress.IsIndeterminate = false;
        LaunchPanel.Visibility = Visibility.Collapsed;
        SizeWindow(LayoutRoot.XamlRoot.RasterizationScale);
        Workspace.Visibility = Visibility.Visible;
        if (!new Windows.UI.ViewManagement.UISettings().AnimationsEnabled) return;

        // Keep the native frame and the list at final size during the transition.
        var scale = new ScaleTransform();
        Workspace.RenderTransformOrigin = new Windows.Foundation.Point(.5, .5);
        Workspace.RenderTransform = scale;
        var reveal = new Storyboard();
        void Animate(DependencyObject target, string property, double start)
        {
            var animation = new DoubleAnimation
            {
                From = start, To = 1, Duration = TimeSpan.FromMilliseconds(210),
                EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut }, FillBehavior = FillBehavior.Stop
            };
            Storyboard.SetTarget(animation, target);
            Storyboard.SetTargetProperty(animation, property);
            reveal.Children.Add(animation);
        }
        Animate(scale, "ScaleX", .94);
        Animate(scale, "ScaleY", .90);
        Animate(Workspace, "Opacity", .35);
        reveal.Begin();
    }
}
