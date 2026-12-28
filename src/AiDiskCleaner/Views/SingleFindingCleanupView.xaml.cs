using System.Windows;
using System.Windows.Controls;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services;
using AiDiskCleaner.Services.Agent;
using AiDiskCleaner.ViewModels;

namespace AiDiskCleaner.Views;

public partial class SingleFindingCleanupView : UserControl
{
    public SingleFindingCleanupView()
        : this(new DeletionCoordinator())
    {
    }

    public SingleFindingCleanupView(DeletionCoordinator deletionCoordinator)
    {
        InitializeComponent();
        ViewModel = new SingleFindingCleanupViewModel(deletionCoordinator);
        DataContext = ViewModel;
    }

    public SingleFindingCleanupViewModel ViewModel { get; }

    public event EventHandler<SingleFindingCleanupCompletedEventArgs>? CleanupCompleted
    {
        add => ViewModel.CleanupCompleted += value;
        remove => ViewModel.CleanupCompleted -= value;
    }

    public void ShowFinding(ReportItem finding, ScanSession session)
        => ViewModel.LoadFinding(finding, session);

    private async void PrepareCleanup_Click(object sender, RoutedEventArgs e)
        => await ViewModel.PrepareCleanupAsync();

    private async void ConfirmCleanup_Click(object sender, RoutedEventArgs e)
        => await ViewModel.ConfirmAndExecuteAsync();

    private void ReturnToDetails_Click(object sender, RoutedEventArgs e)
        => ViewModel.ReturnToDetails();
}
