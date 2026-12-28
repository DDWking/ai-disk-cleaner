using System.Windows;
using System.Windows.Controls;

namespace AiDiskCleaner.Views.Duplicates;

public partial class DuplicateCleanupConfirmationView : UserControl
{
    public DuplicateCleanupConfirmationView(DuplicateCleanupConfirmationViewModel viewModel)
    {
        ArgumentNullException.ThrowIfNull(viewModel);
        InitializeComponent();
        DataContext = viewModel;
    }

    public event EventHandler? BackRequested;
    public event EventHandler<DuplicateConfirmationRequestedEventArgs>? ConfirmRequested;

    private DuplicateCleanupConfirmationViewModel ViewModel
        => (DuplicateCleanupConfirmationViewModel)DataContext;

    private void Back_Click(object sender, RoutedEventArgs e)
        => BackRequested?.Invoke(this, EventArgs.Empty);

    private void Confirm_Click(object sender, RoutedEventArgs e)
    {
        if (ViewModel.HasCandidates)
            ConfirmRequested?.Invoke(this,
                new DuplicateConfirmationRequestedEventArgs(ViewModel));
    }
}
