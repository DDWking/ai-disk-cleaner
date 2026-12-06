using System.Globalization;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Data;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using AiDiskCleaner.Services;
using AiDiskCleaner.ViewModels;

namespace AiDiskCleaner;

public sealed class InvertBoolConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture) => value is not true;
    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture) => value is not true;
}

public sealed class InvertBoolToVisibilityConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
        => value is true ? Visibility.Collapsed : Visibility.Visible;

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
        => Binding.DoNothing;
}

public sealed class NullToCollapsedConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
        => value is null || (value is string s && string.IsNullOrWhiteSpace(s))
            ? Visibility.Collapsed
            : Visibility.Visible;

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
        => Binding.DoNothing;
}

public sealed class NullToVisibleConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
        => value is null || (value is string s && string.IsNullOrWhiteSpace(s))
            ? Visibility.Visible
            : Visibility.Collapsed;

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
        => Binding.DoNothing;
}

public sealed class ZeroToCollapsedConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
        => value is int count && count > 0 ? Visibility.Visible : Visibility.Collapsed;

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
        => Binding.DoNothing;
}

public sealed class RatioToGridLengthConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
        => new GridLength(value is double d && d > 0 ? d : 0.0, GridUnitType.Star);

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
        => Binding.DoNothing;
}

public sealed class DriveSelectedConverter : IMultiValueConverter
{
    public object Convert(object[] values, Type targetType, object parameter, CultureInfo culture)
        => values.Length >= 2 && values[0] is string a && values[1] is string b
            && string.Equals(a, b, StringComparison.OrdinalIgnoreCase);

    public object[] ConvertBack(object value, Type[] targetTypes, object parameter, CultureInfo culture)
        => [Binding.DoNothing, Binding.DoNothing];
}

public sealed class FilterTabEqualsConverter : IValueConverter
{
    public object Convert(object value, Type targetType, object parameter, CultureInfo culture)
        => value is not null && parameter is string name
            && string.Equals(value.ToString(), name, StringComparison.OrdinalIgnoreCase);

    public object ConvertBack(object value, Type targetType, object parameter, CultureInfo culture)
        => Binding.DoNothing;
}

public partial class MainWindow : Window
{
    private readonly MainWorkbenchViewModel _vm;
    private readonly bool _showStartupElevationPrompt;
    private Action? _modalConfirmAction;
    private HwndSource? _hwndSource;
    private bool _syncingApiKey;
    private bool _apiKeyRevealed;

    public MainWindow() : this(new MainWorkbenchViewModel(), showStartupElevationPrompt: true)
    {
    }

    public MainWindow(MainWorkbenchViewModel viewModel, bool showStartupElevationPrompt = false)
    {
        _vm = viewModel ?? throw new ArgumentNullException(nameof(viewModel));
        _showStartupElevationPrompt = showStartupElevationPrompt;
        InitializeComponent();
        DataContext = _vm;

        _vm.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(MainWorkbenchViewModel.IsAiConfigDialogOpen) && _vm.IsAiConfigDialogOpen)
            {
                SyncApiKeyToInputs();
            }
        };
        _vm.ElevationRestartSucceeded += () =>
        {
            Dispatcher.BeginInvoke(() =>
            {
                Close();
                Application.Current?.Shutdown();
            });
        };

        SourceInitialized += (_, _) =>
        {
            IntPtr hwnd = new WindowInteropHelper(this).Handle;
            _hwndSource = HwndSource.FromHwnd(hwnd);
            _hwndSource?.AddHook(WndProc);
        };
        StateChanged += (_, _) =>
        {
            MaxButton.Content = WindowState == WindowState.Maximized ? "❐" : "□";
            BorderThickness = WindowState == WindowState.Maximized ? new Thickness(0) : new Thickness(1);
        };
        Closed += (_, _) =>
        {
            _hwndSource?.RemoveHook(WndProc);
            _hwndSource = null;
            _uninstallCts?.Cancel();
            _uninstallCts?.Dispose();
            if (_uninstallTask is { Finished: false } task)
                task.Aborted = true;
            _uninstallTask?.Dispose();
            _vm.Dispose();
        };

        BorderBrush = ThemeService.Brush("Border");
        BorderThickness = new Thickness(1);
        ApplyThemeRefresh();
        SyncApiKeyToInputs();
        IsUiReady = true;
    }

    public bool IsUiReady { get; private set; }

    public MainWorkbenchViewModel ViewModel => _vm;

    private void Window_Loaded(object sender, RoutedEventArgs e)
    {
        if (_showStartupElevationPrompt)
        {
            _vm.ShowStartupElevationPromptIfNeeded();
        }
    }

    public void ShowCrash(string text)
        => ShowAlert("大扫货", LogRedactor.ScrubAll(text ?? string.Empty));

    public void ApplyUi()
    {
        ApplyThemeRefresh();
    }

    public void ApplyThemeRefresh()
    {
        BorderBrush = ThemeService.Brush("Border");
        bool isDark = ThemeService.CurrentTheme == AppTheme.Dark;
        if (TryFindResource(isDark ? "IconSun" : "IconMoon") is Geometry icon)
        {
            ThemeToggleIcon.Data = icon;
        }
        _vm.ModelSettings.IsDarkTheme = isDark;
        _vm.NotifyThemeChanged();
    }

    private void Window_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key != Key.Escape) return;
        if (ModalAlertOverlay.Visibility == Visibility.Visible)
        {
            CloseModalAlert();
            e.Handled = true;
            return;
        }
        if (_vm.IsElevationPromptOpen && _vm.DismissElevationPromptCommand.CanExecute(null))
        {
            _vm.DismissElevationPromptCommand.Execute(null);
            e.Handled = true;
            return;
        }
        if (_vm.IsConfirmDialogOpen && _vm.CancelConfirmCommand.CanExecute(null))
        {
            _vm.CancelConfirmCommand.Execute(null);
            e.Handled = true;
            return;
        }
        if (_vm.IsQuarantineDrawerOpen)
        {
            _vm.CloseQuarantineDrawerCommand.Execute(null);
            e.Handled = true;
            return;
        }
        if (_vm.IsAiConfigDialogOpen)
        {
            _vm.CloseAiConfigCommand.Execute(null);
            e.Handled = true;
            return;
        }
        if (_vm.IsAppSettingsDialogOpen)
        {
            _vm.CloseAppSettingsCommand.Execute(null);
            e.Handled = true;
        }
    }

    private void SwitchToDiskClean_Click(object sender, RoutedEventArgs e)
        => _vm.SwitchPrimaryTab(PrimaryViewTab.DiskClean);

    private void SwitchToAppUninstall_Click(object sender, RoutedEventArgs e)
    {
        _vm.SwitchPrimaryTab(PrimaryViewTab.AppUninstall);
        EnsureAppsLoaded();
    }

    private void ThemeToggle_Click(object sender, RoutedEventArgs e)
        => App.SaveTheme(ThemeService.CurrentTheme == AppTheme.Dark ? AppTheme.Light : AppTheme.Dark);

    private void DirectoryTreeList_MouseDoubleClick(object sender, MouseButtonEventArgs e)
    {
        if (DirectoryTreeList.SelectedItem is DirectoryNodeViewModel { IsDirectory: true } node
            && _vm.DirectoryBrowser.NavigateToNodeCommand.CanExecute(node))
        {
            _vm.DirectoryBrowser.NavigateToNodeCommand.Execute(node);
        }
    }

    private void SyncApiKeyToInputs()
    {
        _syncingApiKey = true;
        try
        {
            string key = _vm.ModelSettings.ApiKey ?? string.Empty;
            ApiKeyPasswordBox.Password = key;
            ApiKeyPlainBox.Text = key;
        }
        finally
        {
            _syncingApiKey = false;
        }
    }

    private void ApiKeyPasswordBox_PasswordChanged(object sender, RoutedEventArgs e)
    {
        if (_syncingApiKey) return;
        _syncingApiKey = true;
        try
        {
            _vm.ModelSettings.ApiKey = ApiKeyPasswordBox.Password;
            ApiKeyPlainBox.Text = ApiKeyPasswordBox.Password;
        }
        finally
        {
            _syncingApiKey = false;
        }
    }

    private void ApiKeyPlainBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncingApiKey) return;
        _syncingApiKey = true;
        try
        {
            _vm.ModelSettings.ApiKey = ApiKeyPlainBox.Text;
            ApiKeyPasswordBox.Password = ApiKeyPlainBox.Text;
        }
        finally
        {
            _syncingApiKey = false;
        }
    }

    private void ToggleApiKeyReveal_Click(object sender, RoutedEventArgs e)
    {
        _apiKeyRevealed = !_apiKeyRevealed;
        ApiKeyPasswordBox.Visibility = _apiKeyRevealed ? Visibility.Collapsed : Visibility.Visible;
        ApiKeyPlainBox.Visibility = _apiKeyRevealed ? Visibility.Visible : Visibility.Collapsed;
        if (TryFindResource(_apiKeyRevealed ? "IconEyeOff" : "IconEye") is Geometry icon)
        {
            ApiKeyEyeIcon.Data = icon;
        }
    }

    private void ShowAlert(string title, string message)
    {
        _modalConfirmAction = null;
        ModalAlertTitle.Text = title;
        ModalAlertBody.Text = message;
        ModalAlertCancelBtn.Visibility = Visibility.Collapsed;
        ModalAlertOverlay.Visibility = Visibility.Visible;
    }

    private void AskConfirm(string title, string message, Action onConfirm)
    {
        _modalConfirmAction = onConfirm;
        ModalAlertTitle.Text = title;
        ModalAlertBody.Text = message;
        ModalAlertCancelBtn.Visibility = Visibility.Visible;
        ModalAlertOverlay.Visibility = Visibility.Visible;
    }

    private void ModalAlertOk_Click(object sender, RoutedEventArgs e)
    {
        var action = _modalConfirmAction;
        CloseModalAlert();
        action?.Invoke();
    }

    private void ModalAlertCancel_Click(object sender, RoutedEventArgs e) => CloseModalAlert();

    private void CloseModalAlert()
    {
        _modalConfirmAction = null;
        ModalAlertOverlay.Visibility = Visibility.Collapsed;
    }

    private void MinButton_Click(object sender, RoutedEventArgs e) => WindowState = WindowState.Minimized;

    private void MaxButton_Click(object sender, RoutedEventArgs e)
        => WindowState = WindowState == WindowState.Maximized ? WindowState.Normal : WindowState.Maximized;

    private void CloseButton_Click(object sender, RoutedEventArgs e) => Close();

    private const int WmGetMinMaxInfo = 0x0024;
    private const uint MonitorDefaultToNearest = 0x00000002;

    private IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (msg == WmGetMinMaxInfo && lParam != IntPtr.Zero)
        {
            var mmi = Marshal.PtrToStructure<MinMaxInfo>(lParam);
            var dpi = VisualTreeHelper.GetDpi(this);
            double scaleX = dpi.DpiScaleX > 0 ? dpi.DpiScaleX : 1.0;
            double scaleY = dpi.DpiScaleY > 0 ? dpi.DpiScaleY : 1.0;

            if (MinWidth > 0 && !double.IsInfinity(MinWidth) && !double.IsNaN(MinWidth))
            {
                mmi.ptMinTrackSize.X = Math.Max(mmi.ptMinTrackSize.X, (int)Math.Ceiling(MinWidth * scaleX));
            }
            if (MinHeight > 0 && !double.IsInfinity(MinHeight) && !double.IsNaN(MinHeight))
            {
                mmi.ptMinTrackSize.Y = Math.Max(mmi.ptMinTrackSize.Y, (int)Math.Ceiling(MinHeight * scaleY));
            }
            if (MaxWidth > 0 && !double.IsInfinity(MaxWidth) && !double.IsNaN(MaxWidth))
            {
                int maxW = (int)Math.Ceiling(MaxWidth * scaleX);
                mmi.ptMaxTrackSize.X = mmi.ptMaxTrackSize.X > 0 ? Math.Min(mmi.ptMaxTrackSize.X, maxW) : maxW;
            }
            if (MaxHeight > 0 && !double.IsInfinity(MaxHeight) && !double.IsNaN(MaxHeight))
            {
                int maxH = (int)Math.Ceiling(MaxHeight * scaleY);
                mmi.ptMaxTrackSize.Y = mmi.ptMaxTrackSize.Y > 0 ? Math.Min(mmi.ptMaxTrackSize.Y, maxH) : maxH;
            }

            IntPtr monitor = MonitorFromWindow(hwnd, MonitorDefaultToNearest);
            if (monitor != IntPtr.Zero)
            {
                var info = new MonitorInfo { cbSize = Marshal.SizeOf<MonitorInfo>() };
                if (GetMonitorInfo(monitor, ref info))
                {
                    mmi.ptMaxPosition.X = info.rcWork.Left - info.rcMonitor.Left;
                    mmi.ptMaxPosition.Y = info.rcWork.Top - info.rcMonitor.Top;
                    mmi.ptMaxSize.X = info.rcWork.Right - info.rcWork.Left;
                    mmi.ptMaxSize.Y = info.rcWork.Bottom - info.rcWork.Top;
                    Marshal.StructureToPtr(mmi, lParam, true);
                    handled = true;
                }
            }
        }
        return IntPtr.Zero;
    }

    [DllImport("user32.dll")]
    private static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint dwFlags);

    [DllImport("user32.dll", CharSet = CharSet.Auto)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetMonitorInfo(IntPtr hMonitor, ref MonitorInfo lpmi);

    [StructLayout(LayoutKind.Sequential)]
    private struct NativePoint { public int X; public int Y; }

    [StructLayout(LayoutKind.Sequential)]
    private struct MinMaxInfo
    {
        public NativePoint ptReserved;
        public NativePoint ptMaxSize;
        public NativePoint ptMaxPosition;
        public NativePoint ptMinTrackSize;
        public NativePoint ptMaxTrackSize;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct NativeRect { public int Left; public int Top; public int Right; public int Bottom; }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Auto)]
    private struct MonitorInfo
    {
        public int cbSize;
        public NativeRect rcMonitor;
        public NativeRect rcWork;
        public int dwFlags;
    }
}
