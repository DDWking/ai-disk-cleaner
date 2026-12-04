using System.Globalization;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Data;
using System.Windows.Input;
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

        StateChanged += (_, _) =>
        {
            MaxButton.Content = WindowState == WindowState.Maximized ? "❐" : "□";
            BorderThickness = WindowState == WindowState.Maximized ? new Thickness(8) : new Thickness(1);
        };
        Closed += (_, _) =>
        {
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
}
