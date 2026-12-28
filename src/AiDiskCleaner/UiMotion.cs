using System.Windows;
using System.Windows.Media.Animation;

namespace AiDiskCleaner;

internal static class UiMotion
{
    public static bool Enabled => SystemParameters.ClientAreaAnimation && !SystemParameters.HighContrast;

    // Only for locally owned properties. Template-driven values use AnimateFrom instead.
    internal static void To(IAnimatable target, DependencyProperty property, double from, double to,
        int milliseconds, Action? completed = null)
    {
        ((DependencyObject)target).SetValue(property, to);
        AnimateFrom(target, property, from, to, milliseconds, completed);
    }

    internal static void AnimateFrom(IAnimatable target, DependencyProperty property, double from, double to,
        int milliseconds, Action? completed = null)
    {
        if (!Enabled || milliseconds <= 0 || Math.Abs(from - to) < 0.001)
        {
            target.BeginAnimation(property, null);
            completed?.Invoke();
            return;
        }
        var motion = new DoubleAnimation(from, to, TimeSpan.FromMilliseconds(milliseconds))
        {
            EasingFunction = new QuadraticEase { EasingMode = EasingMode.EaseInOut },
            FillBehavior = FillBehavior.Stop
        };
        var clock = motion.CreateClock();
        if (completed != null) clock.Completed += (_, _) => completed();
        // Sample frame zero now: otherwise WPF can paint the destination before the first tick.
        clock.Controller!.SeekAlignedToLastTick(TimeSpan.Zero, TimeSeekOrigin.BeginTime);
        target.ApplyAnimationClock(property, clock, HandoffBehavior.SnapshotAndReplace);
    }
}
