using System.IO;
using System.Runtime.InteropServices;
using System.Threading.Channels;
using System.Windows;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using AiDiskCleaner.Core;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Scan;
using AiDiskCleaner.Core.Storage;
using AiDiskCleaner.Services;
using AiDiskCleaner.ViewModels;
using Xunit;

namespace AiDiskCleaner.Tests.ViewModels;

public sealed class MainWindowVisualSmokeTests
{
    private static readonly string[] BannedCopyTokens =
    [
        "CWE",
        "confidence",
        "Tier ",
        "score",
        "DirectDelete",
        "QuarantineAndPurgeAfter7Days",
        "DecisionCardV2",
        "ScanArena",
        "$MFT",
    ];

    [Fact]
    public void MainWindow_renders_offscreen_light_dark_and_overlays_without_prechecked_items()
    {
        string? shotDir = Environment.GetEnvironmentVariable("DASHAOHUO_CAPTURE_UI_SHOTS");
        bool captureShots = !string.IsNullOrWhiteSpace(shotDir);

        StaWpfHost.Invoke(dispatcher =>
        {
            using var harness = new VisualHarness(dispatcher);
            MainWindow? window = null;
            ThemeService.Apply(AppTheme.Light);

            try
            {
                window = new MainWindow(harness.ViewModel)
                {
                    Width = 1240,
                    Height = 740,
                    Left = -10000,
                    Top = -10000,
                    ShowActivated = false,
                    ShowInTaskbar = false,
                    WindowStartupLocation = WindowStartupLocation.Manual,
                };
                harness.BindWindow(window);

                window.Show();
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);

                harness.ViewModel.StartScanCommand.Execute(null);
                PumpUntil(dispatcher, () => !harness.ViewModel.IsBusy && harness.ViewModel.AllCount == 5, TimeSpan.FromSeconds(10));
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);

                // Explicit AI start button triggers AI analysis cleanly after scan
                harness.ViewModel.StartAiAnalysisCommand.Execute(null);
                PumpUntil(dispatcher, () => !harness.ViewModel.IsBusy && harness.ViewModel.AllCount == 12, TimeSpan.FromSeconds(10));
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);

                Assert.True(window.IsUiReady);
                Assert.Equal(12, harness.ViewModel.AllCount);
                Assert.Equal(0, harness.ViewModel.SelectedCount);
                Assert.Equal(2, harness.ViewModel.KeptCount);
                Assert.NotNull(harness.ViewModel.SelectedItem);

                for (int i = 1; i < harness.ViewModel.FilteredItems.Count; i++)
                {
                    Assert.True(harness.ViewModel.FilteredItems[i - 1].DisplayBytes >= harness.ViewModel.FilteredItems[i].DisplayBytes);
                }

                foreach (var item in harness.ViewModel.FilteredItems)
                {
                    Assert.False(item.IsSelected);
                    AssertCleanChineseCopy(item.Title);
                    AssertCleanChineseCopy(item.Subtitle);
                    AssertCleanChineseCopy(item.Card.DeleteConsequenceSummary);
                    AssertCleanChineseCopy(item.Card.RecreationCostSummary);
                }

                harness.ViewModel.SelectAllSafeCommand.Execute(null);
                harness.ViewModel.RequestCleanupCommand.Execute(null);
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                var permanent = FindDescendant<CheckBox>(window, "PermanentDeleteCheck")!;
                var warning = FindDescendant<TextBlock>(window, "PermanentDeleteWarning")!;
                var confirm = FindDescendant<Button>(window, "ConfirmCleanupButton")!;
                var destination = FindDescendant<TextBlock>(window, "ConfirmDestination")!;
                Assert.False(permanent.IsChecked);
                Assert.Equal(Visibility.Collapsed, warning.Visibility);
                Assert.Equal("移入回收站", confirm.Content);
                Assert.Contains("可随时在回收站中还原", destination.Text);
                permanent.IsChecked = true;
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.True(harness.ViewModel.BypassRecycleBinPermanentDelete);
                Assert.Equal(Visibility.Visible, warning.Visibility);
                Assert.Equal("确认永久删除", confirm.Content);
                Assert.Contains("将永久删除", destination.Text);
                Assert.DoesNotContain("可随时在回收站中还原", destination.Text);
                permanent.IsChecked = false;
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.Contains("可随时在回收站中还原", destination.Text);
                Assert.Equal(Visibility.Collapsed, warning.Visibility);
                harness.ViewModel.CancelConfirmCommand.Execute(null);
                harness.ViewModel.RequestCleanupCommand.Execute(null);
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.False(permanent.IsChecked);
                Assert.Equal(Visibility.Collapsed, warning.Visibility);
                Assert.Equal("移入回收站", confirm.Content);
                harness.ViewModel.CancelConfirmCommand.Execute(null);
                harness.ViewModel.ClearSelectionCommand.Execute(null);

                if (!captureShots) return;

                Directory.CreateDirectory(shotDir!);

                // 1. Light Master-Detail (auto-selected largest card in Inspector)
                CaptureWindowPng(window, dispatcher, Path.Combine(shotDir!, "01_main_light.png"));

                // 2. Dark Master-Detail
                ThemeService.Apply(AppTheme.Dark);
                window.ApplyThemeRefresh();
                CaptureWindowPng(window, dispatcher, Path.Combine(shotDir!, "02_main_dark.png"));

                // 3. Light Directory Tree (right pane ScanArena browser)
                ThemeService.Apply(AppTheme.Light);
                window.ApplyThemeRefresh();
                harness.ViewModel.SetTreeModeCommand.Execute(null);
                PumpUntil(dispatcher, () => harness.ViewModel.IsTreeMode && harness.ViewModel.DirectoryBrowser.Children.Count > 0, TimeSpan.FromSeconds(5));
                CaptureWindowPng(window, dispatcher, Path.Combine(shotDir!, "03_tree_light.png"));

                // Switch back to Details mode before opening overlays
                harness.ViewModel.SetDetailsModeCommand.Execute(null);

                // 5. Dark AI Model Config Modal (no theme checkbox)
                ThemeService.Apply(AppTheme.Dark);
                window.ApplyThemeRefresh();
                harness.ViewModel.OpenAiConfigCommand.Execute(null);
                PumpUntil(dispatcher, () => harness.ViewModel.IsAiConfigDialogOpen, TimeSpan.FromSeconds(5));
                CaptureWindowPng(window, dispatcher, Path.Combine(shotDir!, "05_ai_config_dark.png"));

                // 6. Light App Settings Modal
                harness.ViewModel.CloseAiConfigCommand.Execute(null);
                ThemeService.Apply(AppTheme.Light);
                window.ApplyThemeRefresh();
                harness.ViewModel.OpenAppSettingsCommand.Execute(null);
                PumpUntil(dispatcher, () => harness.ViewModel.IsAppSettingsDialogOpen, TimeSpan.FromSeconds(5));
                CaptureWindowPng(window, dispatcher, Path.Combine(shotDir!, "06_app_settings_light.png"));

                // 7. Light App Uninstall Tab (with realistic synthetic rows, 0 selected -> disabled CTA)
                harness.ViewModel.CloseAppSettingsCommand.Execute(null);
                window.SetSampleAppsForVisualTest(
                [
                    new Models.AppUninstallItem
                    {
                        Name = "Visual Studio Code",
                        InstallDate = new DateTime(2025, 11, 14),
                        PurposeSummary = "轻量级代码编辑器",
                        ActualSizeBytes = 640L * 1024 * 1024,
                        HasMeasuredSize = true,
                        CanUninstall = true,
                    },
                    new Models.AppUninstallItem
                    {
                        Name = "Docker Desktop",
                        InstallDate = new DateTime(2025, 9, 2),
                        PurposeSummary = "本地容器开发与镜像运行环境",
                        ActualSizeBytes = 2L * 1024 * 1024 * 1024 + 300L * 1024 * 1024,
                        HasMeasuredSize = true,
                        CanUninstall = true,
                    },
                    new Models.AppUninstallItem
                    {
                        Name = "微信 PC 版",
                        InstallDate = new DateTime(2025, 6, 18),
                        PurposeSummary = "即时通讯桌面客户端",
                        ActualSizeBytes = 412L * 1024 * 1024,
                        HasMeasuredSize = true,
                        CanUninstall = true,
                    },
                ]);
                harness.ViewModel.SwitchPrimaryTab(PrimaryViewTab.AppUninstall);
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                CaptureWindowPng(window, dispatcher, Path.Combine(shotDir!, "07_uninstall_light.png"));
            }
            finally
            {
                window?.Close();
                ThemeService.Apply(AppTheme.Light);
            }
        });
    }

    [Fact]
    public void MainWindow_uninstall_select_all_syncs_and_ignores_protected_items()
    {
        StaWpfHost.Invoke(dispatcher =>
        {
            using var harness = new VisualHarness(dispatcher);
            MainWindow? window = null;
            ThemeService.Apply(AppTheme.Light);

            try
            {
                window = new MainWindow(harness.ViewModel)
                {
                    Width = 1240,
                    Height = 740,
                    Left = -10000,
                    Top = -10000,
                    ShowActivated = false,
                    ShowInTaskbar = false,
                    WindowStartupLocation = WindowStartupLocation.Manual,
                };
                harness.BindWindow(window);
                window.Show();
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);

                var app1 = new Models.AppUninstallItem { Name = "App One", CanUninstall = true, ActualSizeBytes = 1024, HasMeasuredSize = true };
                var app2 = new Models.AppUninstallItem { Name = "App Two", CanUninstall = true, ActualSizeBytes = 2048, HasMeasuredSize = true };
                var sysApp = new Models.AppUninstallItem { Name = "System Core", CanUninstall = false, IsProtected = true, ActualSizeBytes = 4096, HasMeasuredSize = true };
                window.SetSampleAppsForVisualTest([app1, app2, sysApp]);
                harness.ViewModel.SwitchPrimaryTab(PrimaryViewTab.AppUninstall);
                window.UpdateLayout();
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);

                var uninstallCheck = FindDescendant<CheckBox>(window, "UninstallSelectAllCheck");
                var uninstallGrid = FindDescendant<DataGrid>(window, "UninstallGrid")!;
                var headers = Descendants(uninstallGrid).OfType<System.Windows.Controls.Primitives.DataGridColumnHeader>().ToArray();
                Assert.Equal(HorizontalAlignment.Right, headers.Single(h => Equals(h.Content, "占用")).HorizontalContentAlignment);
                Assert.Equal(HorizontalAlignment.Center, headers.Single(h => Equals(h.Content, "操作")).HorizontalContentAlignment);
                var rowActions = Descendants(uninstallGrid).OfType<Button>().Where(b => Equals(b.ToolTip, "打开官方卸载程序")).ToArray();
                Assert.Equal(3, rowActions.Length);
                Assert.All(rowActions, button =>
                {
                    Assert.Equal("卸载", Assert.IsType<TextBlock>(button.Content).Text);
                    Assert.True(double.IsNaN(button.Width));
                    AssertFits(button, uninstallGrid);
                });
                Assert.NotNull(uninstallCheck);
                var uninstallToggle = Assert.IsAssignableFrom<IToggleProvider>(
                    UIElementAutomationPeer.CreatePeerForElement(uninstallCheck!).GetPattern(PatternInterface.Toggle));

                // 1) False -> True via real ToggleButton interaction selects eligible only
                uninstallToggle.Toggle();
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.True(app1.Selected);
                Assert.True(app2.Selected);
                Assert.False(sysApp.Selected);
                Assert.True(uninstallCheck!.IsChecked);

                // 2) Unchecking one eligible row turns header indeterminate (null)
                app1.Selected = false;
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.Null(window.UninstallSelectAllState);
                Assert.Null(uninstallCheck.IsChecked);

                // 3) Clicking indeterminate header (WPF toggles null -> false) MUST select all eligible rows instead of clearing partial selection
                uninstallToggle.Toggle();
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.True(app1.Selected);
                Assert.True(app2.Selected);
                Assert.False(sysApp.Selected);
                Assert.True(window.UninstallSelectAllState);
                Assert.True(uninstallCheck.IsChecked);

                // 4) Clicking checked header deselects all eligible rows
                uninstallToggle.Toggle();
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.False(app1.Selected);
                Assert.False(app2.Selected);
                Assert.False(sysApp.Selected);
                Assert.False(uninstallCheck.IsChecked);

                // 5) Same state transitions hold on JunkGrid SelectAll checkbox
                var junk1 = new Models.JunkItem { AppName = "Residual A", Category = "注册表", Path = @"C:\Temp\a", Safe = true };
                var junk2 = new Models.JunkItem { AppName = "Residual B", Category = "目录", Path = @"C:\Temp\b", Safe = true };
                window.SetSampleJunkForVisualTest([junk1, junk2]);
                window.UpdateLayout();
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);

                var junkCheck = FindDescendant<CheckBox>(window, "JunkSelectAllCheck");
                Assert.NotNull(junkCheck);
                var junkToggle = Assert.IsAssignableFrom<IToggleProvider>(
                    UIElementAutomationPeer.CreatePeerForElement(junkCheck!).GetPattern(PatternInterface.Toggle));

                junkToggle.Toggle();
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.True(junk1.Selected && junk2.Selected);
                Assert.True(junkCheck!.IsChecked);

                junk1.Selected = false;
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.Null(window.JunkSelectAllState);
                Assert.Null(junkCheck.IsChecked);

                junkToggle.Toggle();
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.True(junk1.Selected && junk2.Selected);
                Assert.True(window.JunkSelectAllState);
                Assert.True(junkCheck.IsChecked);

                junkToggle.Toggle();
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.False(junk1.Selected || junk2.Selected);
                Assert.False(junkCheck.IsChecked);
            }
            finally
            {
                window?.Close();
                ThemeService.Apply(AppTheme.Light);
            }
        });
    }

    [Fact]
    public void MainWindow_wm_getminmaxinfo_enforces_min_track_size_and_work_area_max_bounds()
    {
        StaWpfHost.Invoke(dispatcher =>
        {
            using var harness = new VisualHarness(dispatcher);
            MainWindow? window = null;
            ThemeService.Apply(AppTheme.Light);

            try
            {
                window = new MainWindow(harness.ViewModel)
                {
                    Width = 1240,
                    Height = 740,
                    Left = -10000,
                    Top = -10000,
                    ShowActivated = false,
                    ShowInTaskbar = false,
                    WindowStartupLocation = WindowStartupLocation.Manual,
                };
                harness.BindWindow(window);
                window.Show();
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);

                IntPtr hwnd = new WindowInteropHelper(window).Handle;
                Assert.NotEqual(IntPtr.Zero, hwnd);
                var dpi = VisualTreeHelper.GetDpi(window);

                int size = Marshal.SizeOf<TestMinMaxInfo>();
                IntPtr ptr = Marshal.AllocHGlobal(size);
                try
                {
                    var probe = new TestMinMaxInfo
                    {
                        ptMinTrackSize = new TestPoint { X = 112, Y = 27 },
                    };
                    Marshal.StructureToPtr(probe, ptr, false);
                    SendMessage(hwnd, 0x0024, IntPtr.Zero, ptr);
                    var resolved = Marshal.PtrToStructure<TestMinMaxInfo>(ptr);

                    int expectedMinW = (int)Math.Ceiling(window.MinWidth * dpi.DpiScaleX);
                    int expectedMinH = (int)Math.Ceiling(window.MinHeight * dpi.DpiScaleY);
                    Assert.True(resolved.ptMinTrackSize.X >= expectedMinW,
                        $"Expected ptMinTrackSize.X >= {expectedMinW}, got {resolved.ptMinTrackSize.X}");
                    Assert.True(resolved.ptMinTrackSize.Y >= expectedMinH,
                        $"Expected ptMinTrackSize.Y >= {expectedMinH}, got {resolved.ptMinTrackSize.Y}");

                    IntPtr monitor = MonitorFromWindow(hwnd, 2);
                    Assert.NotEqual(IntPtr.Zero, monitor);
                    var info = new TestMonitorInfo { cbSize = Marshal.SizeOf<TestMonitorInfo>() };
                    Assert.True(GetMonitorInfo(monitor, ref info));
                    Assert.Equal(info.rcWork.Right - info.rcWork.Left, resolved.ptMaxSize.X);
                    Assert.Equal(info.rcWork.Bottom - info.rcWork.Top, resolved.ptMaxSize.Y);
                }
                finally
                {
                    Marshal.FreeHGlobal(ptr);
                }
            }
            finally
            {
                window?.Close();
                ThemeService.Apply(AppTheme.Light);
            }
        });
    }

    [Theory]
    [InlineData(AppTheme.Light)]
    [InlineData(AppTheme.Dark)]
    public void ModelPresetsAndFooterFitMinimumWindow(AppTheme theme)
    {
        StaWpfHost.Invoke(dispatcher =>
        {
            using var harness = new VisualHarness(dispatcher);
            var window = new MainWindow(harness.ViewModel)
            {
                Width = 960, Height = 620, Left = -10000, Top = -10000,
                ShowActivated = false, ShowInTaskbar = false, WindowStartupLocation = WindowStartupLocation.Manual,
            };
            try
            {
                ThemeService.Apply(theme);
                window.Show();
                harness.ViewModel.OpenAiConfigCommand.Execute(null);
                var settings = harness.ViewModel.ModelSettings;
                settings.ApiKey = "prefilled-key";
                settings.ApplyPresetCommand.Execute("OpenAI");
                settings.TestConnectionCommand.Execute(null);
                PumpUntil(dispatcher, () => !settings.IsTesting, TimeSpan.FromSeconds(5));
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                var overlay = FindDescendant<Grid>(window, "AiConfigOverlay")!;
                var buttons = Descendants(overlay).OfType<Button>().Where(b => b.IsVisible).ToArray();
                Assert.Equal(6, buttons.Count(b => b.Command == settings.ApplyPresetCommand));
                Assert.Contains(buttons, b => b.Command == settings.SaveCommand);
                Assert.Contains(buttons, b => b.Command == settings.TestConnectionCommand);
                foreach (var button in buttons)
                {
                    var bounds = button.TransformToAncestor(overlay).TransformBounds(new Rect(button.RenderSize));
                    Assert.True(bounds.Top >= 0 && bounds.Bottom <= overlay.ActualHeight, $"Clipped button: {button.Content}, {bounds}");
                    Assert.True(bounds.Left >= 0 && bounds.Right <= overlay.ActualWidth);
                }
                Assert.Equal("prefilled-key", settings.ApiKey);
            }
            finally { window.Close(); ThemeService.Apply(AppTheme.Light); }
        });
    }

    [Theory]
    [InlineData(AppTheme.Light)]
    [InlineData(AppTheme.Dark)]
    public void ReleaseAuditVisualStatesFitAndStaySynchronized(AppTheme theme)
    {
        StaWpfHost.Invoke(dispatcher =>
        {
            ThemeService.Apply(theme);
            using var harness = new VisualHarness(dispatcher);
            var vm = harness.ViewModel;
            var window = new MainWindow(vm)
            {
                Width = 960, Height = 620, Left = -10000, Top = -10000,
                ShowActivated = false, ShowInTaskbar = false,
            };
            harness.BindWindow(window);
            try
            {
                window.Show();
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                var ai = Descendants(window).OfType<Button>().Single(b => b.Command == vm.StartAiAnalysisCommand);
                Assert.False(ai.IsEnabled);
                Assert.Equal(ThemeService.Brush("TextMuted").Color, ((SolidColorBrush)ai.Foreground).Color);
                Assert.Equal(ThemeService.Brush("PanelLeft").Color, ((SolidColorBrush)ai.Background).Color);
                foreach (bool dark in new[] { true, false, true })
                {
                    vm.ModelSettings.IsDarkTheme = dark;
                    PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                    var icon = FindDescendant<System.Windows.Shapes.Path>(window, "ThemeToggleIcon")!;
                    Assert.Same(window.FindResource(dark ? "IconSun" : "IconMoon"), icon.Data);
                    Assert.Equal(dark ? "切换到浅色主题" : "切换到深色主题", FindDescendant<Button>(window, "ThemeToggleBtn")!.ToolTip);
                }
                ThemeService.Apply(theme);
                window.ApplyThemeRefresh();
                vm.StartScanCommand.Execute(null);
                PumpUntil(dispatcher, () => !vm.IsBusy && vm.AllCount == 5, TimeSpan.FromSeconds(10));
                vm.SelectedItem = new WorkbenchItemViewModel(vm.SelectedItem!.Card with
                {
                    ExclusiveFreeableBytes = null, TotalAllocatedBytes = 1024, HardlinkSharedBytes = 512,
                    TargetPaths = Enumerable.Range(0, 12).Select(i => @"X:\Cache\" + new string('a', 100) + i).ToArray(),
                });
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.Equal("约 512 B（含硬链接共享）", vm.SelectedItem.ExclusiveSizeText);
                Assert.Contains(Descendants(window).OfType<TextBlock>(), t => t.IsVisible && t.Text == vm.SelectedItem.ExclusiveSizeText);
                var evidence = FindDescendant<Expander>(window, "CleanEvidenceExpander")!;
                var pathsHeading = FindDescendant<TextBlock>(window, "CleanPathsHeading")!;
                Assert.False(evidence.IsExpanded);
                Assert.True(evidence.TransformToAncestor(window).Transform(new Point()).Y < pathsHeading.TransformToAncestor(window).Transform(new Point()).Y);
                AssertFits(evidence, window);
                var paths = FindDescendant<ItemsControl>(window, "CleanTargetPaths")!;
                foreach (var text in Descendants(paths).OfType<TextBlock>().Where(t => t.Text.StartsWith(@"X:\Cache\", StringComparison.Ordinal)))
                {
                    Assert.Equal(TextTrimming.CharacterEllipsis, text.TextTrimming);
                    Assert.Equal(TextWrapping.NoWrap, text.TextWrapping);
                    Assert.Equal(text.Text, text.ToolTip);
                }
                var legends = FindDescendant<WrapPanel>(window, "StorageLegends")!;
                var status = FindDescendant<Grid>(window, "StorageStatusRow")!;
                Assert.True(legends.TransformToAncestor(window).Transform(new Point(0, legends.ActualHeight)).Y <= status.TransformToAncestor(window).Transform(new Point()).Y);
                foreach (var label in Descendants(legends).OfType<TextBlock>()) AssertFits(label, legends);
                var actionBar = FindDescendant<Border>(window, "CleanupActionBar")!;
                Assert.Equal(Visibility.Visible, actionBar.Visibility);
                vm.SetFilterCommand.Execute("ProtectedKept");
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.Equal(Visibility.Collapsed, actionBar.Visibility);
                vm.ToggleSystemProtectedInKeptCommand.Execute(null);
                Assert.Equal("手动保留 0 项 · 系统保护 2 项", vm.KeptTruncatedNotice);
                vm.SetFilterCommand.Execute("All");
                vm.OpenAiConfigCommand.Execute(null);
                foreach (string preset in new[] { "DeepSeek", "OpenAI", "Anthropic", "Gemini", "Ollama 本地" })
                {
                    vm.ModelSettings.ApplyPresetCommand.Execute(preset);
                    PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                    var pill = Descendants(window).OfType<Button>().Single(b => b.Command == vm.ModelSettings.ApplyPresetCommand && Equals(b.CommandParameter, preset));
                    Assert.Equal(preset, vm.ModelSettings.ActivePresetName);
                    Assert.Equal(FontWeights.SemiBold, pill.FontWeight);
                    Assert.Equal(ThemeService.Brush("BrandAccentSoft").Color, ((SolidColorBrush)pill.Background).Color);
                    Assert.Equal(ThemeService.Brush("BrandAccent").Color, ((SolidColorBrush)pill.BorderBrush).Color);
                }
                var password = Descendants(window).OfType<PasswordBox>().Single();
                Assert.Equal(ThemeService.Brush("BorderStrong").Color, ((SolidColorBrush)password.BorderBrush).Color);
                vm.CloseAiConfigCommand.Execute(null);
                vm.SelectAllSafeCommand.Execute(null);
                vm.RequestCleanupCommand.Execute(null);
                vm.ConfirmCleanupCommand.Execute(null);
                PumpUntil(dispatcher, () => !vm.IsBusy && vm.HasCleanupBanner, TimeSpan.FromSeconds(10));
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.Contains("处理完成", vm.StatusHeadline);
                Assert.Equal(Visibility.Collapsed, FindDescendant<TextBlock>(window, "StorageStatusHeadline")!.Visibility);
                vm.DismissBannerCommand.Execute(null);
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.Equal(Visibility.Visible, FindDescendant<TextBlock>(window, "StorageStatusHeadline")!.Visibility);
            }
            finally { window.Close(); ThemeService.Apply(AppTheme.Light); }
        });
    }

    [Fact]
    public void NonAdminModalHasOnlyRestartAndExitAndEscapeCannotDismissIt()
    {
        StaWpfHost.Invoke(dispatcher =>
        {
            using var harness = new VisualHarness(dispatcher, elevated: false);
            var window = new MainWindow(harness.ViewModel) { Width = 960, Height = 620, Left = -10000, Top = -10000, ShowActivated = false, ShowInTaskbar = false };
            try
            {
                window.Show();
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                var overlay = FindDescendant<Grid>(window, "AdminRequiredOverlay")!;
                Assert.True(overlay.IsVisible);
                Assert.Equal(500, overlay.Children.OfType<Border>().Single(b => b.Child is not null).Width);
                var buttons = Descendants(overlay).OfType<Button>().ToArray();
                Assert.Equal(2, buttons.Length);
                Assert.All(buttons, b => Assert.True(b.IsEnabled));
                Assert.False(FindDescendant<Grid>(window, "AiConfigOverlay")!.IsEnabled);
                Assert.False(harness.ViewModel.OpenAiConfigCommand.CanExecute(null));
                Assert.False(harness.ViewModel.OpenAppSettingsCommand.CanExecute(null));
                Assert.Contains(buttons, b => b.Command == harness.ViewModel.RestartAsAdminCommand);
                Assert.Contains(buttons, b => b.Command == harness.ViewModel.ExitApplicationCommand);
                var escape = new System.Windows.Input.KeyEventArgs(System.Windows.Input.Keyboard.PrimaryDevice,
                    PresentationSource.FromVisual(window), 0, System.Windows.Input.Key.Escape)
                    { RoutedEvent = System.Windows.Input.Keyboard.PreviewKeyDownEvent };
                window.RaiseEvent(escape);
                Assert.True(escape.Handled);
                Assert.True(harness.ViewModel.IsElevationPromptOpen);
                Assert.False(harness.ViewModel.StartScanCommand.CanExecute(null));
            }
            finally { window.Close(); }
        });
    }

    [Theory]
    [InlineData(AppTheme.Light)]
    [InlineData(AppTheme.Dark)]
    public void Phase3KeptInspectorSidebarAndTreeActionsFitMinimumWindow(AppTheme theme)
    {
        StaWpfHost.Invoke(dispatcher =>
        {
            string root = Directory.CreateTempSubdirectory("dsh-tree-visual-").FullName;
            string path = Path.Combine(root, "selected-cache.tmp");
            File.WriteAllText(path, "fixture");
            using var harness = new VisualHarness(dispatcher, treeFixturePath: path);
            var window = new MainWindow(harness.ViewModel)
            {
                Width = 960, Height = 620, Left = -10000, Top = -10000,
                ShowActivated = false, ShowInTaskbar = false, WindowStartupLocation = WindowStartupLocation.Manual,
            };
            try
            {
                ThemeService.Apply(theme);
                window.Show();
                var vm = harness.ViewModel;
                vm.StartScanCommand.Execute(null);
                PumpUntil(dispatcher, () => !vm.IsBusy && vm.AllCount == 5, TimeSpan.FromSeconds(10));
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                var evidence = FindDescendant<Expander>(window, "CleanEvidenceExpander")!;
                Assert.Equal("查看判断依据", evidence.Header);
                Assert.False(evidence.IsExpanded);
                Assert.NotEqual(((SolidColorBrush)evidence.Background).Color, ((SolidColorBrush)evidence.Foreground).Color);
                var copy = Descendants(window).OfType<TextBlock>().Where(t => t.IsVisible).Select(t => t.Text).ToArray();
                Assert.Contains("涉及路径", copy);
                Assert.Contains("影响说明", copy);
                Assert.DoesNotContain("删除后果", copy);
                Assert.DoesNotContain("重建成本", copy);
                Assert.All(copy, AssertCleanChineseCopy);
                Assert.Equal("移入回收站", vm.PrimaryCleanupButtonText);

                vm.SetFilterCommand.Execute("ProtectedKept");
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.Equal("已保留 0", vm.KeptTabLabel);
                Assert.Empty(vm.FilteredKeptItems);
                var toggle = FindDescendant<Button>(window, "SystemProtectedToggle")!;
                Assert.True(toggle.IsVisible);
                toggle.Command.Execute(null);
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.Equal(2, vm.FilteredKeptItems.Count);
                AssertFits(toggle, window);

                vm.SwitchPrimaryTab(PrimaryViewTab.AppUninstall);
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.Equal(Visibility.Collapsed, FindDescendant<Border>(window, "LocalDiskDivider")!.Visibility);
                Assert.Equal(Visibility.Collapsed, FindDescendant<TextBlock>(window, "LocalDiskHeader")!.Visibility);
                var disks = FindDescendant<ScrollViewer>(window, "LocalDiskCards")!;
                Assert.Equal(Visibility.Collapsed, disks.Visibility);
                Assert.Null(disks.ToolTip);
                vm.SwitchPrimaryTab(PrimaryViewTab.DiskClean);
                vm.SetTreeModeCommand.Execute(null);
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.True(disks.IsVisible);
                var tree = FindDescendant<ListBox>(window, "DirectoryTreeList")!;
                tree.SelectedItem = vm.DirectoryBrowser.Children.First(n => n.Name == "Windows");
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.Same(tree.SelectedItem, vm.DirectoryBrowser.SelectedNode);
                var recycle = FindDescendant<Button>(window, "RecycleDirectoryNodeButton")!;
                Assert.False(recycle.IsEnabled);
                Assert.Contains("保护", vm.DirectoryNodeRecycleHint);
                var node = new DirectoryNodeViewModel(999, Path.GetFileName(path), path, false, 7, "7 B", "文件", 0);
                vm.DirectoryBrowser.Children.Add(node);
                tree.SelectedItem = node;
                var protectionCheck = vm.WaitForDirectoryProtectionCheckAsync();
                PumpUntil(dispatcher, () => protectionCheck.IsCompleted, TimeSpan.FromSeconds(10));
                protectionCheck.GetAwaiter().GetResult();
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.Same(node, vm.DirectoryBrowser.SelectedNode);
                Assert.True(recycle.IsEnabled);
                var bar = FindDescendant<Border>(window, "DirectoryTreeActionBar")!;
                AssertFits(bar, window);
                foreach (var button in Descendants(bar).OfType<Button>()) AssertFits(button, bar);
                recycle.Command.Execute(null);
                PumpUntil(dispatcher, () => !vm.IsPreparingRecycle, TimeSpan.FromSeconds(10));
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.True(vm.IsConfirmDialogOpen);
                Assert.False(FindDescendant<CheckBox>(window, "PermanentDeleteCheck")!.IsChecked);
                var confirm = FindDescendant<Button>(window, "ConfirmCleanupButton")!;
                Assert.True(confirm.IsEnabled);
                Assert.Equal("移入回收站", confirm.Content);
                AssertFits(confirm, window);
                vm.CancelConfirmCommand.Execute(null);
                Assert.True(File.Exists(path));
            }
            finally
            {
                window.Close();
                ThemeService.Apply(AppTheme.Light);
                Directory.Delete(root, true);
            }
        });
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void VisiblePreflightCancellationAndEscapeCancelPendingWork(bool escape)
    {
        StaWpfHost.Invoke(dispatcher =>
        {
            string root = Directory.CreateTempSubdirectory("dsh-preflight-ui-").FullName;
            string path = Path.Combine(root, "safe.tmp");
            File.WriteAllText(path, "intact");
            var entered = new TaskCompletionSource<CancellationToken>(TaskCreationOptions.RunContinuationsAsynchronously);
            using var harness = new VisualHarness(dispatcher, treeFixturePath: path, refreshAnchorsAsync: async ct =>
            {
                entered.TrySetResult(ct);
                await Task.Delay(Timeout.Infinite, ct);
                return [];
            });
            var window = new MainWindow(harness.ViewModel)
            {
                Width = 960, Height = 620, Left = -10000, Top = -10000,
                ShowActivated = false, ShowInTaskbar = false, WindowStartupLocation = WindowStartupLocation.Manual,
            };
            try
            {
                window.Show();
                var vm = harness.ViewModel;
                vm.StartScanCommand.Execute(null);
                PumpUntil(dispatcher, () => !vm.IsBusy && vm.DirectoryBrowser.HasArena, TimeSpan.FromSeconds(10));
                vm.SetTreeModeCommand.Execute(null);
                vm.DirectoryBrowser.NavigateToPath(root);
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                var tree = FindDescendant<ListBox>(window, "DirectoryTreeList")!;
                tree.SelectedItem = Assert.Single(vm.DirectoryBrowser.Children);
                var check = vm.WaitForDirectoryProtectionCheckAsync();
                PumpUntil(dispatcher, () => check.IsCompleted, TimeSpan.FromSeconds(10));
                check.GetAwaiter().GetResult();
                Assert.True(vm.CanRecycleDirectoryNode, vm.DirectoryNodeRecycleHint);
                var pending = ((AsyncRelayCommand)vm.RequestRecycleDirectoryNodeCommand).ExecuteAsync();
                PumpUntil(dispatcher, () => entered.Task.IsCompleted, TimeSpan.FromSeconds(10));
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                var cancel = FindDescendant<Button>(window, "CancelPreflightButton")!;
                Assert.True(vm.IsPreparingRecycle);
                Assert.Equal(Visibility.Visible, cancel.Visibility);
                Assert.True(cancel.IsVisible);
                Assert.True(cancel.IsEnabled);
                Assert.Equal("取消核对", System.Windows.Automation.AutomationProperties.GetName(cancel));
                if (escape)
                {
                    var key = new System.Windows.Input.KeyEventArgs(System.Windows.Input.Keyboard.PrimaryDevice,
                        PresentationSource.FromVisual(window), 0, System.Windows.Input.Key.Escape)
                    { RoutedEvent = System.Windows.Input.Keyboard.PreviewKeyDownEvent };
                    window.RaiseEvent(key);
                    Assert.True(key.Handled);
                }
                else
                {
                    var peer = new ButtonAutomationPeer(cancel);
                    ((IInvokeProvider)peer.GetPattern(PatternInterface.Invoke)).Invoke();
                }
                PumpUntil(dispatcher, () => pending.IsCompleted, TimeSpan.FromSeconds(10));
                pending.GetAwaiter().GetResult();
                PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);
                Assert.True(entered.Task.GetAwaiter().GetResult().IsCancellationRequested);
                Assert.False(vm.IsPreparingRecycle);
                Assert.False(vm.IsConfirmDialogOpen);
                Assert.Null(vm.PendingConfirmSummary);
                Assert.Equal(Visibility.Collapsed, cancel.Visibility);
                Assert.Equal("intact", File.ReadAllText(path));
            }
            finally { window.Close(); Directory.Delete(root, true); }
        });
    }

    private static void AssertFits(FrameworkElement element, FrameworkElement container)
    {
        Assert.True(element.IsVisible);
        var bounds = element.TransformToAncestor(container).TransformBounds(new Rect(element.RenderSize));
        Assert.True(bounds.Left >= 0 && bounds.Right <= container.ActualWidth + 1 &&
            bounds.Top >= 0 && bounds.Bottom <= container.ActualHeight + 1, $"Clipped {element.Name}: {bounds}");
    }

    private static IEnumerable<DependencyObject> Descendants(DependencyObject root)
    {
        for (int i = 0; i < VisualTreeHelper.GetChildrenCount(root); i++)
        {
            var child = VisualTreeHelper.GetChild(root, i);
            yield return child;
            foreach (var descendant in Descendants(child)) yield return descendant;
        }
    }

    private static T? FindDescendant<T>(DependencyObject root, string? name = null) where T : FrameworkElement
    {
        int count = VisualTreeHelper.GetChildrenCount(root);
        for (int i = 0; i < count; i++)
        {
            DependencyObject child = VisualTreeHelper.GetChild(root, i);
            if (child is T typed && (name is null || string.Equals(typed.Name, name, StringComparison.Ordinal)))
            {
                return typed;
            }
            var found = FindDescendant<T>(child, name);
            if (found is not null)
            {
                return found;
            }
        }
        return null;
    }

    [DllImport("user32.dll")]
    private static extern IntPtr SendMessage(IntPtr hWnd, int msg, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll")]
    private static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint dwFlags);

    [DllImport("user32.dll", CharSet = CharSet.Auto)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetMonitorInfo(IntPtr hMonitor, ref TestMonitorInfo lpmi);

    [StructLayout(LayoutKind.Sequential)]
    private struct TestPoint { public int X; public int Y; }

    [StructLayout(LayoutKind.Sequential)]
    private struct TestMinMaxInfo
    {
        public TestPoint ptReserved;
        public TestPoint ptMaxSize;
        public TestPoint ptMaxPosition;
        public TestPoint ptMinTrackSize;
        public TestPoint ptMaxTrackSize;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct TestRect { public int Left; public int Top; public int Right; public int Bottom; }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Auto)]
    private struct TestMonitorInfo
    {
        public int cbSize;
        public TestRect rcMonitor;
        public TestRect rcWork;
        public int dwFlags;
    }

    private static void AssertCleanChineseCopy(string? text)
    {
        if (string.IsNullOrWhiteSpace(text)) return;
        foreach (string token in BannedCopyTokens)
        {
            Assert.DoesNotContain(token, text, StringComparison.OrdinalIgnoreCase);
        }
    }

    private static void CaptureWindowPng(Window window, Dispatcher dispatcher, string outputPath)
    {
        window.UpdateLayout();
        PumpDispatcher(dispatcher, DispatcherPriority.Render);
        PumpDispatcher(dispatcher, DispatcherPriority.ApplicationIdle);

        const int width = 1240;
        const int height = 740;
        var rtb = new RenderTargetBitmap(width, height, 96, 96, PixelFormats.Pbgra32);

        var bgVisual = new DrawingVisual();
        using (var dc = bgVisual.RenderOpen())
        {
            dc.DrawRectangle(ThemeService.Brush("Bg"), null, new Rect(0, 0, width, height));
        }
        rtb.Render(bgVisual);
        rtb.Render(window);

        var encoder = new PngBitmapEncoder();
        encoder.Frames.Add(BitmapFrame.Create(rtb));
        using var stream = File.Create(outputPath);
        encoder.Save(stream);
    }

    private static void PumpDispatcher(Dispatcher dispatcher, DispatcherPriority priority)
    {
        var frame = new DispatcherFrame();
        dispatcher.BeginInvoke(priority, new DispatcherOperationCallback(_ =>
        {
            frame.Continue = false;
            return null;
        }), null);
        Dispatcher.PushFrame(frame);
    }

    private static void PumpUntil(Dispatcher dispatcher, Func<bool> predicate, TimeSpan timeout)
    {
        if (predicate()) return;
        var deadline = DateTime.UtcNow + timeout;
        while (!predicate())
        {
            if (DateTime.UtcNow >= deadline)
            {
                throw new TimeoutException($"WPF visual smoke condition timed out after {timeout.TotalSeconds:0.##}s.");
            }
            var frame = new DispatcherFrame();
            var timer = new DispatcherTimer(TimeSpan.FromMilliseconds(15), DispatcherPriority.Background, (_, _) =>
            {
                if (predicate() || DateTime.UtcNow >= deadline)
                {
                    frame.Continue = false;
                }
            }, dispatcher);
            timer.Start();
            try
            {
                Dispatcher.PushFrame(frame);
            }
            finally
            {
                timer.Stop();
            }
        }
    }

    internal static class StaWpfHost
    {
        private static readonly Lazy<Dispatcher> DispatcherHost = new(StartHost, LazyThreadSafetyMode.ExecutionAndPublication);

        public static void Invoke(Action<Dispatcher> action)
        {
            Dispatcher dispatcher = Application.Current?.Dispatcher ?? DispatcherHost.Value;
            Exception? captured = null;
            dispatcher.Invoke(() =>
            {
                if (Application.Current is not null && !Application.Current.Resources.Contains("SearchHintText"))
                {
                    Application.Current.Resources["SearchHintText"] = "搜索路径 / 文件名";
                }
                try
                {
                    action(dispatcher);
                }
                catch (Exception ex)
                {
                    captured = ex;
                }
            });
            if (captured is not null)
            {
                System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(captured).Throw();
            }
        }

        private static Dispatcher StartHost()
        {
            using var ready = new ManualResetEventSlim(false);
            Dispatcher? dispatcher = null;
            var thread = new Thread(() =>
            {
                dispatcher = Dispatcher.CurrentDispatcher;
                SynchronizationContext.SetSynchronizationContext(new DispatcherSynchronizationContext(dispatcher));
                if (Application.Current is null)
                {
                    var app = new Application
                    {
                        ShutdownMode = ShutdownMode.OnExplicitShutdown,
                    };
                    ThemeService.Apply(AppTheme.Light);
                    app.Resources["SearchHintText"] = "搜索路径 / 文件名";
                }
                ready.Set();
                Dispatcher.Run();
            });
            thread.IsBackground = true;
            thread.SetApartmentState(ApartmentState.STA);
            thread.Start();
            ready.Wait();
            return dispatcher!;
        }
    }

    private sealed class VisualHarness : IDisposable
    {
        private readonly string _root = Directory.CreateTempSubdirectory("AiDiskCleaner_UiSmoke_").FullName;
        private readonly InMemoryVolumeScanResult _scanResult;
        private readonly SemanticAggregationResult _aggregation;
        private readonly FastAiAnalysisResult _analysis;
        private MainWindow? _window;

        public VisualHarness(Dispatcher dispatcher, bool elevated = true, string? treeFixturePath = null,
            Func<CancellationToken, Task<IReadOnlyList<LiveAnchorRecord>>>? refreshAnchorsAsync = null)
        {
            Catalog = new SqliteCatalogStore(Path.Combine(_root, "catalog.db"));
            Catalog.InitializeSchema();
            var modelStore = new V4ModelConfigStore(Path.Combine(_root, "model"));
            Assert.True(modelStore.Save(new SingleModelConfig("https://offline.invalid", "sk-offline-demo", "gpt-6.2-sol"), out _));

            _scanResult = BuildSyntheticScan(treeFixturePath);
            var cards = BuildRealisticCards();
            var kept = BuildKeptItems();

            const long gib = 1024L * 1024L * 1024L;
            var accounting = new ZoneAccountingSummary(
                Zone0ProtectedBytes: 245L * gib,
                Zone1KnownRuleAndActiveBytes: 16L * gib + 512L * 1024 * 1024,
                Zone2AiCandidateBytes: 24L * gib + 512L * 1024 * 1024,
                Zone3MicroClusterBytes: 44L * gib,
                TotalIndexedAllocatedBytes: 330L * gib);

            _aggregation = new SemanticAggregationResult(
                "scan-visual-c",
                accounting,
                cards.Where(static c => c.IsDeterministicOfflineRule).ToArray(),
                kept,
                [],
                [],
                [],
                string.Empty,
                0,
                0);

            _analysis = new FastAiAnalysisResult(
                "scan-visual-c",
                cards.Where(static c => !c.IsDeterministicOfflineRule).ToArray(),
                [],
                [],
                UnifiedTokenUsage.Zero,
                2,
                2,
                2,
                120,
                420);

            ViewModel = new MainWorkbenchViewModel(
                (_, progress, _) =>
                {
                    progress?.Report("正在快速构建磁盘内存目录树…");
                    return Task.FromResult(_scanResult);
                },
                _ => Task.FromResult<IReadOnlyList<LiveAnchorRecord>>([]),
                (scanId, _, _, _, _, _) => Task.FromResult(_aggregation with { ScanId = scanId }),
                new FakeAnalyzer(_analysis),
                new FakeExecutor(),
                Catalog,
                modelStore,
                new FakeLlm(),
                new WpfUiDispatcher(),
                () =>
                [
                    new DriveOptionItem("C:\\", "本地磁盘 (C:)", "NTFS", 512L * gib, 148L * gib, "", 0.71),
                    new DriveOptionItem("D:\\", "工作数据 (D:)", "NTFS", 1024L * gib, 460L * gib, "", 0.55),
                ],
                _ => { },
                _ => new RevealResult(RevealKind.OpenedDirectory, "", ""),
                () => ThemeService.CurrentTheme == AppTheme.Dark,
                dark =>
                {
                    ThemeService.Apply(dark ? AppTheme.Dark : AppTheme.Light);
                    _window?.ApplyThemeRefresh();
                }, isElevatedProvider: () => elevated, exitApplication: () => { }, refreshAnchorsAsync: refreshAnchorsAsync);
        }

        public MainWorkbenchViewModel ViewModel { get; }
        public SqliteCatalogStore Catalog { get; }

        public void BindWindow(MainWindow window) => _window = window;

        public void Dispose()
        {
            SqliteCatalogStore.ClearConnectionPools();
            try { Directory.Delete(_root, recursive: true); } catch (DirectoryNotFoundException) { }
        }

        private static InMemoryVolumeScanResult BuildSyntheticScan(string? treeFixturePath = null)
        {
            const long gib = 1024L * 1024L * 1024L;
            const long mib = 1024L * 1024L;
            var arena = new ScanArena("VOL-C", "C:", treeFixturePath is null ? "C:\\" : Path.GetPathRoot(treeFixturePath)!);
            int root = arena.AddRootNode();
            if (treeFixturePath is not null)
            {
                int parent = root;
                ulong id = 200;
                var segments = treeFixturePath[Path.GetPathRoot(treeFixturePath)!.Length..].Split('\\');
                foreach (string segment in segments[..^1]) parent = GetOrAddDir(arena, parent, id++, segment);
                AddFile(arena, parent, id, segments[^1], 7);
            }

            int usersDir = GetOrAddDir(arena, root, 100, "Users");
            int adminDir = GetOrAddDir(arena, usersDir, 101, "Admin");
            int appDataDir = GetOrAddDir(arena, adminDir, 102, "AppData");
            int localDir = GetOrAddDir(arena, appDataDir, 103, "Local");
            int npmDir = GetOrAddDir(arena, localDir, 104, "npm-cache");
            AddFile(arena, npmDir, 105, "cacache-bundle.bin", 3L * gib + 220 * mib);
            int tempDir = GetOrAddDir(arena, localDir, 106, "Temp");
            AddFile(arena, tempDir, 107, "build-staging.tmp", 1L * gib + 420 * mib);

            int docsDir = GetOrAddDir(arena, adminDir, 108, "Documents");
            int wechatDir = GetOrAddDir(arena, docsDir, 109, "WeChat Files");
            int wechatCache = GetOrAddDir(arena, wechatDir, 110, "Cache");
            AddFile(arena, wechatCache, 111, "media-cache.dat", 4L * gib + 640 * mib);

            int modelsDir = GetOrAddDir(arena, adminDir, 112, "Models");
            AddFile(arena, modelsDir, 113, "qwen2.5-14b-q4.gguf", 8L * gib + 920 * mib);

            int progDataDir = GetOrAddDir(arena, root, 120, "ProgramData");
            int nvidiaDir = GetOrAddDir(arena, progDataDir, 121, "NVIDIA Corporation");
            int downloaderDir = GetOrAddDir(arena, nvidiaDir, 122, "Downloader");
            AddFile(arena, downloaderDir, 123, "driver-archive.exe", 2L * gib + 940 * mib);
            int pkgCacheDir = GetOrAddDir(arena, progDataDir, 124, "Package Cache");
            AddFile(arena, pkgCacheDir, 125, "vs_installer_cache.cab", 1L * gib + 930 * mib);

            int progFilesDir = GetOrAddDir(arena, root, 130, "Program Files");
            AddFile(arena, progFilesDir, 131, "visualstudio-core.pak", 98L * gib);

            int windowsDir = GetOrAddDir(arena, root, 140, "Windows");
            int softDistDir = GetOrAddDir(arena, windowsDir, 141, "SoftwareDistribution");
            int downloadDir = GetOrAddDir(arena, softDistDir, 142, "Download");
            AddFile(arena, downloadDir, 143, "cumulative-update.esd", 1L * gib + 840 * mib);
            AddFile(arena, windowsDir, 144, "WinSxS.dat", 42L * gib);

            AddFile(arena, root, 150, "hiberfil.sys", 16L * gib);

            arena.ComputeRollups();
            var reconciliation = new VolumeReconciliation("VOL-C", "C:", 512L * gib, 364L * gib, 148L * gib, 330L * gib, 34L * gib, 0);
            var snapshot = new VolumeScanSnapshot("scan-visual-c", reconciliation, "NTFS", ScanTierMode.MftPrivileged,
                0, 0, DateTimeOffset.UtcNow, arena.BuildRootAndTopNodes(static index => index, 16), []) { HasCompleteNodeIndex = true };
            return new InMemoryVolumeScanResult(snapshot, arena);
        }

        private static int GetOrAddDir(ScanArena arena, int parentIndex, ulong frn, string name)
        {
            for (int c = arena.GetFirstChild(parentIndex); c >= 0; c = arena.GetNextSibling(c))
            {
                if (arena.IsDirectoryNode(c) && string.Equals(arena.GetNodeName(c), name, StringComparison.OrdinalIgnoreCase))
                    return c;
            }
            return AddDir(arena, parentIndex, frn, name);
        }

        private static int AddDir(ScanArena arena, int parentIndex, ulong frn, string name)
        {
            int slot = arena.GetOrAddFileSlot(frn, 0, true, true, 0, 0, 0, 0, 0, 0x10, 0, 1, true, false, false, false);
            return arena.AddTreeLink(parentIndex, slot, name);
        }

        private static void AddFile(ScanArena arena, int parentIndex, ulong frn, string name, long bytes)
        {
            int slot = arena.GetOrAddFileSlot(frn, 0, true, false, bytes, bytes, 0, 0, 0, 0, 0, 1, true, false, false, false);
            arena.AddTreeLink(parentIndex, slot, name);
        }

        private static IReadOnlyList<DecisionCardV2> BuildRealisticCards()
        {
            const long gib = 1024L * 1024L * 1024L;
            const long mib = 1024L * 1024L;
            var dockerEdge = new DependencyEdgeRecord(1, "card-07", null, @"C:\Users\Admin\.docker\config.json",
                DependencyEdgeKind.ConfigPointer, "Docker Desktop 配置文件指向此本地虚拟磁盘镜像。", false);
            var wechatEdge = new DependencyEdgeRecord(2, "card-06", null, @"C:\Program Files\Tencent\Weixin\Weixin.exe",
                DependencyEdgeKind.LiveProcessOrLock, "检测到桌面端通信程序近期曾访问该媒体缓存目录。", false);

            return
            [
                MakeCard("card-01", "npm 全局包缓存", "开发工具包管理器离线缓存", RiskTier.T1SafeRegenerable,
                    [@"C:\Users\Admin\AppData\Local\npm-cache"], 3L * gib + 220 * mib,
                    ["命中标准开发者缓存目录规则", "目录内全部为包索引与压缩归档副本"], [],
                    "删除仅清除本地下载缓存，不影响现有项目中的 node_modules。", "再次安装依赖时会自动按需联网重新拉取。", null,
                    ExecutorAction.RecycleBin, offlineRule: true, ruleId: "rule-npm-cache"),
                MakeCard("card-02", "NVIDIA 驱动安装包残留", "历史显卡安装程序解压目录", RiskTier.T1SafeRegenerable,
                    [@"C:\ProgramData\NVIDIA Corporation\Downloader"], 2L * gib + 940 * mib,
                    ["当前驱动已完成安装，旧版安装镜像处于静置状态", "全部文件超过 45 天未被访问"], [],
                    "不影响当前显卡驱动运行、控制面板或游戏性能。", "若未来需要回滚旧版驱动，可从官网重新下载安装包。", null,
                    ExecutorAction.RecycleBin, offlineRule: true, ruleId: "rule-nvidia-installer"),
                MakeCard("card-03", "Windows 更新下载临时缓存", "已安装补丁遗留的分发文件", RiskTier.T1SafeRegenerable,
                    [@"C:\Windows\SoftwareDistribution\Download"], 1L * gib + 840 * mib,
                    ["系统更新记录显示历史补丁已应用完成", "未检测到正在进行的系统更新会话"], [],
                    "释放更新下载目录占用的空间，不会卸载已安装补丁。", "后续检查系统更新时系统会自动重建所需索引。", null,
                    ExecutorAction.RecycleBin, offlineRule: true, ruleId: "rule-wu-download"),
                MakeCard("card-04", "Visual Studio 安装程序包缓存", "组件安装后保留的本地校验包", RiskTier.T1SafeRegenerable,
                    [@"C:\ProgramData\Package Cache\vs_installer_cache"], 1L * gib + 930 * mib,
                    ["属于已落地安装包的冗余副本目录"], [],
                    "清理后不影响日常编码和编译，部分离线修复功能需联网。", "修改工作负载或离线修复时由安装器按需补下。", null,
                    ExecutorAction.RecycleBin, offlineRule: true, ruleId: "rule-vs-cache"),
                MakeCard("card-05", "编译构建临时目录", "研发构建过程创建的过期暂存区", RiskTier.T1SafeRegenerable,
                    [@"C:\Users\Admin\AppData\Local\Temp\BuildStaging"], 1L * gib + 420 * mib,
                    ["文件命名与时间戳均属于临时构建产出"], [],
                    "直接移出本地暂存，不影响源码仓库和已构建产物。", "再次运行对应打包脚本时会在数秒内重建。", null,
                    ExecutorAction.RecycleBin, offlineRule: true, ruleId: "rule-build-temp"),

                MakeCard("card-06", "微信本地图片与视频缓存", "即时通讯自动接收的媒体副本", RiskTier.T2ReviewConfirm,
                    [@"C:\Users\Admin\Documents\WeChat Files\Cache"], 4L * gib + 640 * mib,
                    ["目录体积持续增长且绝大多数为压缩预览图与媒体缓存"], [wechatEdge],
                    "将移入 7 天本地隔离区；到期前可随时一键还原到原位置。", "过往未手动另存的历史图片缩略图可能无法再次加载。",
                    "可能包含近期未单独导出的聊天图片或小视频，建议先确认关键文件。",
                    ExecutorAction.RecycleBin, offlineRule: false, ruleId: null),
                MakeCard("card-07", "Docker 桌面版虚拟磁盘镜像", "本地容器与镜像共用存储卷", RiskTier.T2ReviewConfirm,
                    [@"C:\Users\Admin\AppData\Local\Docker\wsl\disk\docker_data.vhdx"], 12L * gib + 400 * mib,
                    ["发现单个超大容量虚拟磁盘镜像文件"], [dockerEdge],
                    "移入隔离区后容器工作区将暂不可用，7 天内可完整还原。", "若清理该镜像，本地尚未推送的容器镜像与数据卷会一同移除。",
                    "检测到本地配置仍在引用该虚拟磁盘，请先确认容器数据已备份。",
                    ExecutorAction.RecycleBin, offlineRule: false, ruleId: null),
                MakeCard("card-08", "企业微信离线消息缓存", "历史办公沟通文件与缩略图缓存", RiskTier.T2ReviewConfirm,
                    [@"C:\Users\Admin\Documents\WXWork\Cache"], 2L * gib + 110 * mib,
                    ["仅包含本地离线索引与临时媒体副本"], [],
                    "先放入 7 天安全隔离区，确认聊天记录正常后自动释放。", "较早期企业群消息的本地附件预览需要重新从服务器拉取。",
                    "近期尚未下载完成的工作文件可能随缓存一起迁移至隔离区。",
                    ExecutorAction.RecycleBin, offlineRule: false, ruleId: null),
                MakeCard("card-09", "浏览器图形着色器缓存", "Chrome 页面硬件加速预编译缓存", RiskTier.T2ReviewConfirm,
                    [@"C:\Users\Admin\AppData\Local\Google\Chrome\User Data\Default\Code Cache"], 920L * mib,
                    ["网页渲染产生的脚本与着色器中间缓存"], [],
                    "先移入隔离区观察 7 天，不影响已登录账号、书签或扩展。", "首次打开复杂网页时会略微重新编译静态脚本缓存。",
                    null,
                    ExecutorAction.RecycleBin, offlineRule: false, ruleId: null),
                MakeCard("card-10", "Steam 游戏着色器预缓存", "本地游玩预编译的管线着色器", RiskTier.T2ReviewConfirm,
                    [@"C:\Program Files (x86)\Steam\steamapps\shadercache"], 3L * gib + 450 * mib,
                    ["由图形驱动与游戏平台按游戏 ID 分目录存放"], [],
                    "不影响游戏存档与主程序文件，7 天内可原地恢复。", "启动已安装大型游戏时可能触发一次着色器重新编译。",
                    "近期仍在游玩的游戏清理后首次载入耗时可能短暂增加。",
                    ExecutorAction.RecycleBin, offlineRule: false, ruleId: null),

                MakeCard("card-11", "大型语言模型本地权重文件", "大体积离线推理模型文件", RiskTier.T3ProtectedAsset,
                    [@"C:\Users\Admin\Models\qwen2.5-14b-q4.gguf"], 8L * gib + 920 * mib,
                    ["扩展名识别为本地离线大模型权重文件"], [],
                    "强烈建议先通过隔离区缓冲保留；清理后本地离线模型无法加载。", "重新获取近 9 GB 模型权重需耗费较长下载时间。",
                    "请确认您不再需要此模型文件后再执行隔离或清理。",
                    ExecutorAction.RecycleBin, offlineRule: false, ruleId: null),
                MakeCard("card-12", "旧系统升级回滚镜像快照", "版本更新后留存的本地恢复映像", RiskTier.T3ProtectedAsset,
                    [@"C:\Recovery\ImageSnapshot\install.wim"], 5L * gib + 240 * mib,
                    ["体积较大的系统映像归档文件"], [],
                    "进入 7 天隔离区缓冲，不会立即破坏当前系统的正常运行。", "清理后若需回退历史系统版本，将需要准备外部安装介质。",
                    "系统关键恢复组件受保护提示：操作前请确保当前系统运行稳定。",
                    ExecutorAction.RecycleBin, offlineRule: false, ruleId: null),
            ];
        }

        private static DecisionCardV2 MakeCard(
            string cardId,
            string title,
            string subtitle,
            RiskTier tier,
            IReadOnlyList<string> paths,
            long bytes,
            IReadOnlyList<string> evidence,
            IReadOnlyList<DependencyEdgeRecord> edges,
            string deleteConsequence,
            string recreationCost,
            string? uncertainty,
            ExecutorAction action,
            bool offlineRule,
            string? ruleId)
        {
            const string options = "{}";
            const string actionLabel = "移入回收站";
            const string impactNote = "将移入 Windows 回收站，可随时在回收站中还原";

            return new DecisionCardV2(
                cardId,
                "scan-visual-c",
                cardId,
                title,
                subtitle,
                tier,
                paths,
                bytes,
                bytes,
                0,
                bytes,
                0,
                0,
                EntityLifecycleStatus.ActiveInstalled,
                evidence,
                edges,
                deleteConsequence,
                recreationCost,
                uncertainty,
                action,
                [new DecisionCardActionOption(action, actionLabel, true, 0, bytes, impactNote)],
                false,
                offlineRule,
                ruleId,
                true,
                "已核对路径与依赖关系。",
                options);
        }

        private static IReadOnlyList<KeptTrustItem> BuildKeptItems()
        {
            const long gib = 1024L * 1024L * 1024L;
            return
            [
                new KeptTrustItem(@"C:\Windows\WinSxS", "Windows 系统组件存储", 14L * gib,
                    "受操作系统关键目录硬保护策略守护，绝不纳入清理队列。", "系统保护", DateTimeOffset.UtcNow),
                new KeptTrustItem(@"C:\Users\Admin\.ssh", "本地安全密钥与凭据目录", 24L * 1024 * 1024,
                    "属于用户高敏安全目录，自动加入长期保留名单。", "安全策略", DateTimeOffset.UtcNow),
            ];
        }
    }

    private sealed class FakeAnalyzer(FastAiAnalysisResult result) : IFastDiskAiAnalyzer
    {
        public string Name => "visual-smoke-analyzer";

        public Task<FastAiAnalysisResult> AnalyzeAsync(
            SingleModelConfig modelConfig,
            SemanticAggregationResult aggregation,
            IReadOnlyDictionary<string, ScanArena> liveArenas,
            ChannelWriter<AgentUiEvent>? uiEvents,
            CancellationToken ct)
            => Task.FromResult(result with { ScanId = aggregation.ScanId });
    }

    private sealed class FakeExecutor : IV4CleanupExecutor
    {
        public string Name => "visual-smoke-executor";
        public bool SupportsAction(ExecutorAction action) => true;

        public Task<CleanupBatchReport> ExecuteOrdersAsync(
            IReadOnlyList<SignedCleanupOrder> orders,
            bool dryRunOnly,
            IProgress<string>? progress,
            CancellationToken ct)
            => Task.FromResult(new CleanupBatchReport("txn-smoke", "scan-visual-c", 0, 0, 0, 0,
                orders.SelectMany(order => order.SelectedSubsetPaths.Select(path =>
                    new CleanupItemOutcome(path, order.Action, CleanupDisposition.Executed, order.EstimatedBytes, "合成清理结果"))).ToArray(),
                DateTimeOffset.UtcNow));
    }


    private sealed class FakeLlm : IUnifiedLlmClient
    {
        public string Name => "visual-smoke-llm";
        public string DisplayName => Name;
        public Task<bool> ProbeConnectivityAsync(CancellationToken ct) => Task.FromResult(true);
        public Task<GatewayProbeResult> ProbeSingleModelAsync(SingleModelConfig config, CancellationToken ct)
            => Task.FromResult(new GatewayProbeResult(true, LlmWireProtocol.OpenAiCompletions, false, false, 1, ""));
        public Task<UnifiedLlmResponse> CompleteAsync(SingleModelConfig config, UnifiedLlmRequest request, CancellationToken ct)
            => throw new NotSupportedException();
    }
}
