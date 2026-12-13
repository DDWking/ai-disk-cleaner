using System;
using System.IO;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;

namespace AiDiskCleaner;

/// <summary>
/// 磁盘占用分区、实时扫描及选择预览。
/// 全程仅驱动静态冻结几何的 StrokeDashOffset / RotateTransform / ScaleTransform / Opacity，零逐帧几何分配、稳定 60fps。
/// </summary>
public partial class MainWindow
{
    private const double RingScanCircumferenceDash = 22.515;

    private long _radialGreenBytes;
    private long _radialYellowBytes;
    private long _radialRedBytes;
    private long _radialFreeBytes;
    private bool _topBeamSweeping;

    private bool _scanRingActive;
    private bool _scanRingSpinning;
    private double _scanRingFraction;
    private bool _scanIndeterminate;
    private bool _aiRingRotating;
    private const double SelectionCircumference = 106.814; // 2π × 68 DIP / 4 DIP

    private void UpdateRadialRing(long greenBytes, long yellowBytes, long redBytes, long freeBytes)
    {
        _radialGreenBytes = Math.Max(0, greenBytes);
        _radialYellowBytes = Math.Max(0, yellowBytes);
        _radialRedBytes = Math.Max(0, redBytes);
        _radialFreeBytes = Math.Max(0, freeBytes);

        if (_scanRingActive) return;
        UpdateRadialStaticArcGeometries();
        SetStaticRingArcsOpacityImmediate(1.0);
        UpdateSelectionArc();
        UpdateRadialCenterText();
    }

    private void UpdateRadialStaticArcGeometries()
    {
        if (RingArcOrange == null || RingArcYellow == null || RingArcRed == null || RingArcFree == null)
            return;

        long total = _radialGreenBytes + _radialYellowBytes + _radialRedBytes + _radialFreeBytes;
        if (total <= 0)
        {
            RingArcOrange.Data = Geometry.Empty;
            RingArcYellow.Data = Geometry.Empty;
            RingArcRed.Data = Geometry.Empty;
            RingArcFree.Data = CreateArcGeometry(108, 108, 86, -90, 269.5);
            return;
        }

        double[] raw =
        {
            _radialGreenBytes > 0 ? Math.Max(_radialGreenBytes / (double)total, 0.04) : 0,
            _radialYellowBytes > 0 ? Math.Max(_radialYellowBytes / (double)total, 0.05) : 0,
            _radialRedBytes > 0 ? Math.Max(_radialRedBytes / (double)total, 0.05) : 0,
            _radialFreeBytes > 0 ? Math.Max(_radialFreeBytes / (double)total, 0.05) : 0,
        };
        int activeCount = 0;
        double sum = 0;
        for (int i = 0; i < 4; i++)
        {
            if (raw[i] > 0) activeCount++;
            sum += raw[i];
        }

        const double gapDeg = 3.4;
        double usableDeg = activeCount > 1 ? 360.0 - activeCount * gapDeg : 359.6;

        System.Windows.Shapes.Path[] arcs = { RingArcOrange, RingArcYellow, RingArcRed, RingArcFree };
        double cursorDeg = -90.0;

        for (int i = 0; i < 4; i++)
        {
            if (raw[i] <= 0 || sum <= 0)
            {
                arcs[i].Data = Geometry.Empty;
                continue;
            }
            double sweep = (raw[i] / sum) * usableDeg;
            double endDeg = cursorDeg + sweep;
            arcs[i].Data = CreateArcGeometry(108, 108, 86, cursorDeg, endDeg);
            cursorDeg = endDeg + (activeCount > 1 ? gapDeg : 0);
        }
    }

    private void SetStaticRingArcsOpacityImmediate(double opacity)
    {
        System.Windows.Shapes.Path?[] arcs = { RingArcOrange, RingArcYellow, RingArcRed, RingArcFree };
        foreach (var arc in arcs)
        {
            if (arc == null) continue;
            arc.BeginAnimation(OpacityProperty, null);
            arc.Opacity = opacity;
        }
    }

    private void FadeStaticRingArcsTo(double targetOpacity, int durationMs, int beginMs = 0)
    {
        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        System.Windows.Shapes.Path?[] arcs = { RingArcOrange, RingArcYellow, RingArcRed, RingArcFree };
        foreach (var arc in arcs)
        {
            if (arc == null) continue;
            int epoch = NextMotionEpoch(arc);
            var anim = new DoubleAnimation(targetOpacity, TimeSpan.FromMilliseconds(durationMs))
            {
                BeginTime = beginMs > 0 ? TimeSpan.FromMilliseconds(beginMs) : TimeSpan.Zero,
                EasingFunction = ease,
            };
            anim.Completed += (_, _) =>
            {
                if (!IsMotionEpoch(arc, epoch)) return;
                arc.BeginAnimation(OpacityProperty, null);
                arc.Opacity = targetOpacity;
            };
            arc.BeginAnimation(OpacityProperty, anim);
        }
    }

    private void UpdateRadialCenterText()
    {
        if (RadialHeroValue == null || RadialHeroCaption == null) return;
        if (_scanRingActive) return;

        if (RadialDriveMeta != null)
        {
            string driveName = DriveBox?.SelectedItem?.ToString()?.TrimEnd('\\') ?? "C:";
            try
            {
                if (_volumeTotal > 0)
                {
                    long free = Math.Max(0, _volumeTotal - _volumeUsed);
                    RadialDriveMeta.Text = Loc.IsEn
                        ? $"{driveName}  ·  {FileEntry.FormatSize(free)} free"
                        : $"{driveName}  ·  余 {FileEntry.FormatSize(free)}";
                }
                else
                {
                    RadialDriveMeta.Text = driveName;
                }
            }
            catch
            {
                RadialDriveMeta.Text = driveName;
            }
        }

        if (_folderCheckedBytes > 0 && FolderDelete.HasSelection)
        {
            RadialHeroValue.Text = FileEntry.FormatSize(_folderCheckedBytes);
            RadialHeroValue.Foreground = ThemeService.Brush("BrandAccent");
            RadialHeroCaption.Text = Loc.IsEn
                ? $"{_folderCheckedCount} selected" : $"已选 {_folderCheckedCount} 项";
            return;
        }

        if (_radialGreenBytes > 0)
        {
            RadialHeroValue.Text = FileEntry.FormatSize(_radialGreenBytes);
            RadialHeroValue.Foreground = ThemeService.Brush("Text");
            RadialHeroCaption.Text = Loc.IsEn ? "Cleanable" : "可清理";
            return;
        }

        if (_volumeUsed > 0)
        {
            RadialHeroValue.Text = FileEntry.FormatSize(_volumeUsed);
            RadialHeroValue.Foreground = ThemeService.Brush("Text");
            RadialHeroCaption.Text = Loc.IsEn ? "Used space" : "已用空间";
            return;
        }

        RadialHeroValue.Text = "—";
        RadialHeroValue.Foreground = ThemeService.Brush("TextDim");
        RadialHeroCaption.Text = Loc.IsEn ? "Ready" : "准备就绪";
    }

    private void UpdateSelectionArc()
    {
        if (RingSelectionArc == null) return;
        long total = _volumeTotal > 0 ? _volumeTotal : _root?.Size ?? 0;
        bool show = !_scanRingActive && FolderDelete.HasSelection && _folderCheckedBytes > 0 && total > 0;
        double target = show ? SelectionCircumference * (1 - Math.Clamp(_folderCheckedBytes / (double)total, 0, 1))
            : SelectionCircumference;
        if ((double)RingSelectionArc.GetAnimationBaseValue(Shape.StrokeDashOffsetProperty) == target &&
            (RingSelectionArc.Visibility == Visibility.Visible) == show) return;
        double start = RingSelectionArc.StrokeDashOffset;
        RingSelectionArc.BeginAnimation(Shape.StrokeDashOffsetProperty, null);
        RingSelectionArc.StrokeDashOffset = target;
        RingSelectionArc.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        if (show && CanAnimate && RingSelectionArc.IsVisible)
            RingSelectionArc.BeginAnimation(Shape.StrokeDashOffsetProperty, UiMotion.Ease(start, target, 190));
    }

    private void BeginRadialScanGrowth()
    {
        if (RingArcOrange == null || RingArcYellow == null || RingArcRed == null
            || RingArcFree == null || RingScanArc == null)
            return;

        _aiRingRotating = false;
        _scanRingActive = true;
        _scanRingSpinning = false;
        _scanRingFraction = 0;
        _scanIndeterminate = true;
        HideScanArcsImmediate();
        UpdateSelectionArc();

        NextMotionEpoch(RingScanArc);
        if (RingScanTrailArc != null) NextMotionEpoch(RingScanTrailArc);
        if (RingTrackBase != null) NextMotionEpoch(RingTrackBase);

        SetStaticRingArcsOpacityImmediate(0.0);

        if (RingTrackBase != null)
        {
            RingTrackBase.BeginAnimation(OpacityProperty, null);
            RingTrackBase.Visibility = Visibility.Visible;
            RingTrackBase.Opacity = 0.28;
        }

        double initDash = RingScanCircumferenceDash * (1.0 - 0.04);
        double initTrailDash = RingScanCircumferenceDash * (1.0 - 0.08);

        if (RingScanTrailArc != null)
        {
            RingScanTrailArc.BeginAnimation(OpacityProperty, null);
            RingScanTrailArc.BeginAnimation(Shape.StrokeDashOffsetProperty, null);
            RingScanTrailArc.Opacity = 0.28;
            RingScanTrailArc.StrokeDashOffset = initTrailDash;
            RingScanTrailArc.Visibility = Visibility.Visible;
        }
        if (RingScanTrailRotate != null)
        {
            RingScanTrailRotate.BeginAnimation(RotateTransform.AngleProperty, null);
            RingScanTrailRotate.Angle = -30;
        }

        RingScanArc.BeginAnimation(OpacityProperty, null);
        RingScanArc.BeginAnimation(Shape.StrokeDashOffsetProperty, null);
        RingScanArc.Opacity = 1.0;
        RingScanArc.StrokeDashOffset = initDash;
        RingScanArc.Visibility = Visibility.Visible;
        if (RingScanRotate != null)
        {
            RingScanRotate.BeginAnimation(RotateTransform.AngleProperty, null);
            RingScanRotate.Angle = 0;
        }

        if (RadialHeroValue != null)
        {
            RadialHeroValue.Text = "…";
            RadialHeroValue.Foreground = ThemeService.Brush("BrandAccent");
        }
        if (RadialHeroCaption != null)
            RadialHeroCaption.Text = Loc.IsEn ? "Scanning..." : "正在扫描";

        RefreshActivityMotion();
    }

    private void StartLiveScanRingSpin()
    {
        if (!CanAnimate || _scanRingSpinning || !RadialRingHost.IsVisible) return;
        _scanRingSpinning = true;
        RingScanRotate.BeginAnimation(RotateTransform.AngleProperty,
            new DoubleAnimation(0, 360, TimeSpan.FromSeconds(1.6)) { RepeatBehavior = RepeatBehavior.Forever });
        RingScanTrailRotate.BeginAnimation(RotateTransform.AngleProperty,
            new DoubleAnimation(-28, 332, TimeSpan.FromSeconds(1.6)) { RepeatBehavior = RepeatBehavior.Forever });
    }

    private void StopScanSpin()
    {
        _scanRingSpinning = false;
        RingScanRotate.BeginAnimation(RotateTransform.AngleProperty, null);
        RingScanTrailRotate.BeginAnimation(RotateTransform.AngleProperty, null);
        RingScanRotate.Angle = RingScanTrailRotate.Angle = 0;
    }

    private void AnimateScanDashTo(double fraction, int durationMs = 240)
    {
        if (RingScanArc == null) return;
        double clamped = Math.Clamp(fraction, 0.04, 1.0);
        _scanRingFraction = clamped;
        double targetOffset = RingScanCircumferenceDash * (1.0 - clamped);
        double trailOffset = RingScanCircumferenceDash * (1.0 - Math.Min(1.0, clamped + 0.05));

        if (!CanAnimate)
        {
            RingScanArc.BeginAnimation(Shape.StrokeDashOffsetProperty, null);
            RingScanArc.StrokeDashOffset = targetOffset;
            if (RingScanTrailArc != null)
            {
                RingScanTrailArc.BeginAnimation(Shape.StrokeDashOffsetProperty, null);
                RingScanTrailArc.StrokeDashOffset = trailOffset;
            }
            return;
        }

        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        RingScanArc.BeginAnimation(Shape.StrokeDashOffsetProperty,
            new DoubleAnimation(targetOffset, TimeSpan.FromMilliseconds(durationMs)) { EasingFunction = ease });
        if (RingScanTrailArc != null)
        {
            RingScanTrailArc.BeginAnimation(Shape.StrokeDashOffsetProperty,
                new DoubleAnimation(trailOffset, TimeSpan.FromMilliseconds(durationMs + 50)) { EasingFunction = ease });
        }
    }

    private void UpdateRadialScanGrowth(int percent, long fileCount)
    {
        if (!_scanRingActive) return;
        _scanIndeterminate = percent < 0;
        if (percent >= 0)
        {
            if (_scanRingSpinning) StopScanSpin();
            int shown = Math.Clamp(percent, 0, 100);
            AnimateScanDashTo(shown / 100.0, 145);
            RadialHeroValue.Text = $"{shown}%";
            RadialHeroCaption.Text = Loc.IsEn ? $"{fileCount:N0} files scanned" : $"已扫描 {fileCount:N0} 项";
        }
        else
        {
            StartLiveScanRingSpin();
            if (_scanRingFraction != 0.16) AnimateScanDashTo(0.16, 160);
            RadialHeroValue.Text = $"{fileCount:N0}";
            RadialHeroCaption.Text = Loc.IsEn ? "Files scanned" : "已扫描文件";
        }
    }

    private void CompleteRadialScanGrowth()
        => CompleteRadialScanGrowthCore(fastSnap: false);

    private void CompleteRadialScanGrowthImmediate()
        => CompleteRadialScanGrowthCore(fastSnap: true);

    private void CompleteRadialScanGrowthCore(bool fastSnap)
    {
        if (!_scanRingActive) return;
        _scanRingActive = false;
        StopScanSpin();
        UpdateRadialStaticArcGeometries();
        UpdateRadialCenterText();
        UpdateSelectionArc();
        if (fastSnap || !CanAnimate || !RadialRingHost.IsVisible)
        {
            HideScanArcsImmediate();
            SetStaticRingArcsOpacityImmediate(1);
            return;
        }
        int epoch = NextMotionEpoch(RingScanArc);
        FadeStaticRingArcsTo(1, 190);
        var fade = new DoubleAnimation(0, TimeSpan.FromMilliseconds(170));
        fade.Completed += (_, _) =>
        {
            if (!_scanRingActive && IsMotionEpoch(RingScanArc, epoch)) HideScanArcsImmediate();
        };
        RingScanArc.BeginAnimation(OpacityProperty, fade);
        RingScanTrailArc.BeginAnimation(OpacityProperty, new DoubleAnimation(0, TimeSpan.FromMilliseconds(140)));
    }

    private void HideScanArcsImmediate()
    {
        if (RingScanArc != null)
        {
            RingScanArc.BeginAnimation(OpacityProperty, null);
            RingScanArc.BeginAnimation(Shape.StrokeDashOffsetProperty, null);
            RingScanArc.Visibility = Visibility.Collapsed;
            RingScanArc.Opacity = 1.0;
        }
        if (RingScanTrailArc != null)
        {
            RingScanTrailArc.BeginAnimation(OpacityProperty, null);
            RingScanTrailArc.BeginAnimation(Shape.StrokeDashOffsetProperty, null);
            RingScanTrailArc.Visibility = Visibility.Collapsed;
            RingScanTrailArc.Opacity = 0.26;
        }
        if (RingScanRotate != null)
        {
            RingScanRotate.BeginAnimation(RotateTransform.AngleProperty, null);
            RingScanRotate.Angle = 0;
        }
        if (RingScanTrailRotate != null)
        {
            RingScanTrailRotate.BeginAnimation(RotateTransform.AngleProperty, null);
            RingScanTrailRotate.Angle = -30;
        }
        if (RingTrackBase != null)
        {
            RingTrackBase.BeginAnimation(OpacityProperty, null);
            RingTrackBase.Visibility = Visibility.Collapsed;
            RingTrackBase.Opacity = 0;
        }
    }

    private void SetRadialAiRotating(bool active)
    {
        if (active && _scanRingActive) CompleteRadialScanGrowthImmediate();
        _aiRingRotating = active;
        RefreshActivityMotion();
    }

    private void RefreshActivityMotion()
    {
        if (AiActivityArc == null || RadialRingHost == null) return;
        bool animate = CanAnimate && RadialRingHost.IsVisible;
        AiActivityRotation.BeginAnimation(RotateTransform.AngleProperty, null);
        AiActivityArc.Visibility = _aiRingRotating ? Visibility.Visible : Visibility.Collapsed;
        if (animate && _aiRingRotating)
            AiActivityRotation.BeginAnimation(RotateTransform.AngleProperty,
                new DoubleAnimation(0, 360, TimeSpan.FromSeconds(2)) { RepeatBehavior = RepeatBehavior.Forever });
        if (!animate && _scanRingSpinning) StopScanSpin();
        if (animate && _scanRingActive && _scanIndeterminate) StartLiveScanRingSpin();
    }

    private static Geometry CreateArcGeometry(double cx, double cy, double r, double startDeg, double endDeg)
    {
        double sweep = endDeg - startDeg;
        if (sweep <= 0.2) return Geometry.Empty;
        if (sweep >= 359.9) sweep = 359.5;

        double startRad = startDeg * Math.PI / 180.0;
        double endRad = (startDeg + sweep) * Math.PI / 180.0;

        var startPt = new Point(cx + r * Math.Cos(startRad), cy + r * Math.Sin(startRad));
        var endPt = new Point(cx + r * Math.Cos(endRad), cy + r * Math.Sin(endRad));

        var seg = new ArcSegment(endPt, new Size(r, r), 0, sweep > 180.0, SweepDirection.Clockwise, true);
        var fig = new PathFigure(startPt, new[] { seg }, false);
        var geo = new PathGeometry(new[] { fig });
        geo.Freeze();
        return geo;
    }

    private void SetTopScanBeam(bool active, double percent = -1)
    {
        if (TopScanBeamHost == null || TopScanBeamBar == null || TopScanBeamSweep == null || TopScanSweepTranslate == null)
            return;

        if (!active)
        {
            _topBeamSweeping = false;
            TopScanSweepTranslate.BeginAnimation(TranslateTransform.XProperty, null);
            TopScanBeamSweep.Opacity = 0;

            if (!CanAnimate)
            {
                TopScanBeamBar.BeginAnimation(WidthProperty, null);
                TopScanBeamBar.Width = 0;
                TopScanBeamBar.Opacity = 0;
                return;
            }

            double hostW = TopScanBeamHost.ActualWidth > 0 ? TopScanBeamHost.ActualWidth : Math.Max(400, ActualWidth);
            TopScanBeamBar.BeginAnimation(WidthProperty, new DoubleAnimation(hostW, TimeSpan.FromMilliseconds(160))
            {
                EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut },
            });
            var fade = new DoubleAnimation(TopScanBeamBar.Opacity, 0, TimeSpan.FromMilliseconds(260))
            {
                BeginTime = TimeSpan.FromMilliseconds(120),
                EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut },
            };
            fade.Completed += (_, _) =>
            {
                if (_topBeamSweeping) return;
                TopScanBeamBar.BeginAnimation(OpacityProperty, null);
                TopScanBeamBar.BeginAnimation(WidthProperty, null);
                TopScanBeamBar.Opacity = 0;
                TopScanBeamBar.Width = 0;
            };
            TopScanBeamBar.BeginAnimation(OpacityProperty, fade);
            return;
        }

        double totalW = TopScanBeamHost.ActualWidth > 0 ? TopScanBeamHost.ActualWidth : Math.Max(400, ActualWidth);

        if (percent >= 0)
        {
            if (_topBeamSweeping)
            {
                _topBeamSweeping = false;
                TopScanSweepTranslate.BeginAnimation(TranslateTransform.XProperty, null);
                TopScanBeamSweep.Opacity = 0;
            }
            TopScanBeamBar.BeginAnimation(OpacityProperty, null);
            TopScanBeamBar.Opacity = 1;
            double targetW = Math.Clamp(percent, 2, 100) / 100.0 * totalW;
            if (!CanAnimate)
            {
                TopScanBeamBar.Width = targetW;
                return;
            }
            TopScanBeamBar.BeginAnimation(WidthProperty, new DoubleAnimation(targetW, TimeSpan.FromMilliseconds(140))
            {
                EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut },
            });
            return;
        }

        TopScanBeamBar.BeginAnimation(OpacityProperty, null);
        TopScanBeamBar.Opacity = 0;
        TopScanBeamSweep.Opacity = 0.92;
        if (_topBeamSweeping || !CanAnimate) return;
        _topBeamSweeping = true;

        var sweep = new DoubleAnimation(-260, totalW + 40, TimeSpan.FromMilliseconds(1350))
        {
            RepeatBehavior = RepeatBehavior.Forever,
            EasingFunction = new SineEase { EasingMode = EasingMode.EaseInOut },
        };
        TopScanSweepTranslate.BeginAnimation(TranslateTransform.XProperty, sweep);
    }
}
