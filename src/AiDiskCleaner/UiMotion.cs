using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace AiDiskCleaner;

public static class UiMotion
{
    // Inherit the live Windows preference through control and data templates.
    public static readonly DependencyProperty EnabledProperty = DependencyProperty.RegisterAttached(
        "Enabled", typeof(bool), typeof(UiMotion), new FrameworkPropertyMetadata(true, FrameworkPropertyMetadataOptions.Inherits));
    public static bool GetEnabled(DependencyObject target) => (bool)target.GetValue(EnabledProperty);
    public static void SetEnabled(DependencyObject target, bool value) => target.SetValue(EnabledProperty, value);

    public static readonly DependencyProperty GlyphProperty = DependencyProperty.RegisterAttached(
        "Glyph", typeof(string), typeof(UiMotion), new PropertyMetadata("IconChevronRight",
            (target, args) => TurnArrow((FrameworkElement)target, (string?)args.NewValue == "IconChevronDown")));
    public static string GetGlyph(DependencyObject target) => (string)target.GetValue(GlyphProperty);
    public static void SetGlyph(DependencyObject target, string value) => target.SetValue(GlyphProperty, value);

    internal static void TurnArrow(FrameworkElement arrow, bool expanded, bool replay = false)
    {
        var rotation = arrow.RenderTransform as RotateTransform ?? new RotateTransform();
        if (replay && rotation.HasAnimatedProperties) return;
        arrow.RenderTransform = rotation;
        double end = expanded ? 90 : 0;
        double start = replay ? 90 - end : rotation.Angle;
        rotation.BeginAnimation(RotateTransform.AngleProperty, null);
        rotation.Angle = end;
        if (arrow.IsVisible && GetEnabled(arrow) && (replay || arrow.IsLoaded))
            rotation.BeginAnimation(RotateTransform.AngleProperty, Ease(start, end, 145));
    }

    public static readonly DependencyProperty BarWidthProperty = DependencyProperty.RegisterAttached(
        "BarWidth", typeof(double), typeof(UiMotion), new PropertyMetadata(-1d, OnBarWidthChanged));
    public static double GetBarWidth(DependencyObject target) => (double)target.GetValue(BarWidthProperty);
    public static void SetBarWidth(DependencyObject target, double value) => target.SetValue(BarWidthProperty, value);

    private static void OnBarWidthChanged(DependencyObject target, DependencyPropertyChangedEventArgs args)
    {
        var bar = (FrameworkElement)target;
        var scale = bar.RenderTransform as ScaleTransform ?? new ScaleTransform(0, 1);
        bar.RenderTransform = scale;
        double start = scale.ScaleX;
        double end = Math.Clamp((double)args.NewValue / bar.Width, 0, 1);
        scale.BeginAnimation(ScaleTransform.ScaleXProperty, null);
        scale.ScaleX = end;
        if (bar.IsLoaded && bar.IsVisible && GetEnabled(bar))
            scale.BeginAnimation(ScaleTransform.ScaleXProperty, Ease(start, end, 190));
    }

    internal static DoubleAnimation Ease(double from, double to, int ms) =>
        new(from, to, TimeSpan.FromMilliseconds(ms))
        {
            EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut },
            FillBehavior = FillBehavior.Stop,
        };
}
