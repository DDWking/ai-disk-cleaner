using System.Windows;
using System.Windows.Automation;
using System.Windows.Media;
using System.Windows.Media.Animation;
using AiDiskCleaner.Services;

namespace AiDiskCleaner;

public partial class MainWindow
{
    private enum Feedback { Idle, Busy, Success, Stopped, Failed }
    private int _feedbackVersion;
    private Feedback _aiFeedback;

    private static void Spin(RotateTransform transform, bool busy)
    {
        var turn = busy && UiMotion.Enabled
            ? new DoubleAnimation(0, 360, TimeSpan.FromMilliseconds(920)) { RepeatBehavior = RepeatBehavior.Forever }
            : null;
        transform.BeginAnimation(RotateTransform.AngleProperty, turn);
    }

    private void ResetFeedback()
    {
        _feedbackVersion++;
        Spin(TaskSpin, false);
        TaskPill.BeginAnimation(OpacityProperty, null);
        TaskPill.Visibility = Visibility.Collapsed;
        SetAiFeedback(Feedback.Idle);
    }

    private void ShowFeedback(string text, Feedback state = Feedback.Busy, bool analysis = false)
    {
        if (_launching) return;
        int version = ++_feedbackVersion;
        if (analysis || _aiFeedback != Feedback.Idle)
            SetAiFeedback(analysis ? state : Feedback.Idle);
        bool opening = TaskPill.Visibility != Visibility.Visible;
        bool busy = state == Feedback.Busy;
        TaskPillIcon.Data = state switch
        {
            Feedback.Success => (Geometry)FindResource("IconCheckmark"),
            Feedback.Stopped => Geometry.Parse("M5,3 V13 M11,3 V13"),
            Feedback.Failed => Geometry.Parse("M8,2 V9 M8,13 v0.4"),
            _ => (Geometry)FindResource("IconSpinnerArc")
        };
        TaskPillIcon.SetResourceReference(System.Windows.Shapes.Shape.StrokeProperty,
            state == Feedback.Failed ? "ToneRedAccent" : "BrandAccent");
        TaskPillText.Text = text;
        AutomationProperties.SetName(TaskPill, text);
        TaskPill.Visibility = Visibility.Visible;
        Spin(TaskSpin, busy);
        UiMotion.To(TaskPillScale, ScaleTransform.ScaleXProperty,
            opening ? 0.24 : TaskPillScale.ScaleX, 1, 180);
        UiMotion.To(TaskPill, OpacityProperty, opening ? 0 : TaskPill.Opacity, 1, 120);
        if (!busy) _ = DismissFeedbackAsync(version);
    }

    private async Task DismissFeedbackAsync(int version)
    {
        await Task.Delay(1350);
        if (version != _feedbackVersion) return;
        SetAiFeedback(Feedback.Idle);
        UiMotion.To(TaskPillScale, ScaleTransform.ScaleXProperty, 1, 0.36, 140);
        UiMotion.To(TaskPill, OpacityProperty, 1, 0, 120, () =>
        {
            if (version == _feedbackVersion) TaskPill.Visibility = Visibility.Collapsed;
        });
    }

    private void SetAiFeedback(Feedback state)
    {
        if (_aiFeedback == state) return;
        _aiFeedback = state;
        bool busy = state == Feedback.Busy;
        bool outlined = busy || state == Feedback.Success;
        AiActionIcon.Data = (Geometry)FindResource(busy ? "IconSpinnerArc" : outlined ? "IconCheckmark" : "IconAi");
        AiActionIcon.Stroke = outlined ? AiReportBtn.Foreground : null;
        AiActionIcon.Fill = outlined ? null : AiReportBtn.Foreground;
        Spin(AiSpin, busy);
        if (busy) AiReportBtn.Opacity = 1;
        else AiReportBtn.ClearValue(OpacityProperty);
        AiReportBtnText.Text = state switch
        {
            Feedback.Busy => Loc.IsEn ? "Working" : "分析中",
            Feedback.Success => Loc.IsEn ? "Done" : "已完成",
            Feedback.Stopped => Loc.IsEn ? "Stopped" : "已停止",
            Feedback.Failed => Loc.IsEn ? "Retry" : "重试分析",
            _ => AiDefaultCaption
        };
        AutomationProperties.SetName(AiReportBtn, AiReportBtnText.Text);
        UiMotion.To(AiActionContent, OpacityProperty, 0.3, 1, 120);
    }

    private string AiDefaultCaption => _lastAgentReport == null
        ? (Loc.IsEn ? "AI analysis" : "AI 分析") : (Loc.IsEn ? "Analyze again" : "重新分析");
}
