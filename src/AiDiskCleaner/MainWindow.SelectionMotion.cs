using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace AiDiskCleaner;

public partial class MainWindow
{
    private StackPanel? _clickedFilter;

    private void SelectSideRow(StackPanel parent, Action select)
    {
        _clickedFilter = parent;
        try { select(); }
        finally { _clickedFilter = null; }
    }

    private void PositionFilterHighlight(StackPanel parent, Button button)
    {
        var highlight = parent == OrganizeFilterBar ? AdviceHighlight : CategoryHighlight;
        var offset = (TranslateTransform)highlight.RenderTransform;
        // The rows share one fixed height. No layout pass is needed when rebuilding the sidebar.
        double y = parent.Children.IndexOf(button) * button.Height;
        bool animate = _clickedFilter == parent && parent.IsVisible && UiMotion.Enabled;
        if (highlight.Visibility != Visibility.Visible)
        {
            highlight.Height = button.Height;
            highlight.Visibility = Visibility.Visible;
            UiMotion.To(offset, TranslateTransform.YProperty, y, y, 0);
            UiMotion.To(highlight, OpacityProperty, 0, 1, animate ? 100 : 0);
        }
        else if ((double)offset.GetAnimationBaseValue(TranslateTransform.YProperty) != y)
        {
            UiMotion.To(offset, TranslateTransform.YProperty, offset.Y, y, animate ? 120 : 0);
        }
    }

    private static UIElement? RowFill(CheckBox box) => box.Template?.FindName("selectionFill", box) as UIElement;

    private void RowCheck_Click(object sender, RoutedEventArgs e)
    {
        OrganizeSelect_Click(sender, e);
        var box = (CheckBox)sender;
        if (!box.IsVisible || RowFill(box) is not { } fill) return;
        double to = box.IsChecked == true ? 1 : 0;
        // A second click reverses the current fade. Bulk updates use the template directly.
        double from = fill.HasAnimatedProperties ? fill.Opacity : 1 - to;
        UiMotion.AnimateFrom(fill, OpacityProperty, from, to, 150,
            () => fill.BeginAnimation(OpacityProperty, null));
    }

    private void RowCheck_Unloaded(object sender, RoutedEventArgs e) =>
        RowFill((CheckBox)sender)?.BeginAnimation(OpacityProperty, null);

    private void RowCheck_Reused(object sender, DependencyPropertyChangedEventArgs e) =>
        RowFill((CheckBox)sender)?.BeginAnimation(OpacityProperty, null);
}
