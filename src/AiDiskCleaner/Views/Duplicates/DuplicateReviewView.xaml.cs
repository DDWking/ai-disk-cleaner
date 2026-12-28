using System.Windows;
using System.Windows.Controls;

namespace AiDiskCleaner.Views.Duplicates;

public sealed class DuplicateConfirmationRequestedEventArgs : EventArgs
{
    public DuplicateConfirmationRequestedEventArgs(DuplicateCleanupConfirmationViewModel confirmation)
        => Confirmation = confirmation;

    public DuplicateCleanupConfirmationViewModel Confirmation { get; }
}

public partial class DuplicateReviewView : UserControl
{
    public DuplicateReviewView(DuplicateReviewViewModel viewModel)
    {
        ArgumentNullException.ThrowIfNull(viewModel);
        InitializeComponent();
        DataContext = viewModel;
    }

    public event EventHandler<DuplicateConfirmationRequestedEventArgs>? ConfirmationRequested;

    private DuplicateReviewViewModel ViewModel => (DuplicateReviewViewModel)DataContext;

    private void PreviousGroup_Click(object sender, RoutedEventArgs e)
        => ViewModel.PreviousGroup();

    private void NextGroup_Click(object sender, RoutedEventArgs e)
        => ViewModel.NextGroup();

    private void ReviewSelected_Click(object sender, RoutedEventArgs e)
    {
        if (!ViewModel.CanCreateConfirmation) return;
        ConfirmationRequested?.Invoke(this,
            new DuplicateConfirmationRequestedEventArgs(ViewModel.CreateConfirmation()));
    }
}
