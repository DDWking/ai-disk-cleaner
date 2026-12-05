using System.Collections.ObjectModel;
using System.Globalization;
using System.IO;
using System.Windows.Input;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.ViewModels;

public sealed record QuarantineEntryViewModel(
    string TransactionId,
    string ItemHash,
    string OriginalPath,
    string DisplayName,
    string SizeText,
    string QuarantinedAtText,
    string ExpiryText,
    bool IsExpired)
{
    public override string ToString() => $"{DisplayName} {SizeText}";
}

public sealed class QuarantineDrawerViewModel : ObservableObject
{
    private readonly IQuarantineVaultService _vaultService;
    private readonly IUiDispatcher _dispatcher;
    private readonly Action? _onMutated;
    private string? _driveLetter;
    private bool _isBusy;
    private string? _statusMessage;

    public QuarantineDrawerViewModel(IQuarantineVaultService vaultService, IUiDispatcher dispatcher, Action? onMutated = null)
    {
        _vaultService = vaultService ?? throw new ArgumentNullException(nameof(vaultService));
        _dispatcher = dispatcher ?? throw new ArgumentNullException(nameof(dispatcher));
        _onMutated = onMutated;
        RefreshCommand = new AsyncRelayCommand(() => RefreshAsync(_driveLetter), () => !IsBusy);
        RestoreEntryCommand = new AsyncRelayCommand<QuarantineEntryViewModel>(RestoreAsync, entry => entry is not null && !IsBusy);
        PurgeEntryCommand = new AsyncRelayCommand<QuarantineEntryViewModel>(PurgeAsync, entry => entry is not null && !IsBusy);
        PurgeExpiredCommand = new AsyncRelayCommand(PurgeExpiredAsync, () => !IsBusy && Entries.Any(static entry => entry.IsExpired));
    }

    public ObservableCollection<QuarantineEntryViewModel> Entries { get; } = [];
    public bool IsBusy { get => _isBusy; private set { if (SetProperty(ref _isBusy, value)) RaiseCommands(); } }
    public bool HasEntries => Entries.Count > 0;
    public int ActiveCount => Entries.Count(static entry => !entry.IsExpired);
    public string SummaryText => Entries.Count == 0 ? "隔离区为空。" : $"共 {Entries.Count} 项，{ActiveCount} 项仍可恢复。";
    public string? StatusMessage { get => _statusMessage; private set => SetProperty(ref _statusMessage, value); }

    public ICommand RefreshCommand { get; }
    public ICommand RestoreEntryCommand { get; }
    public ICommand PurgeEntryCommand { get; }
    public ICommand PurgeExpiredCommand { get; }

    public async Task RefreshAsync(string? driveLetter = null, CancellationToken ct = default, bool clearStatus = true)
    {
        if (!string.IsNullOrWhiteSpace(driveLetter))
        {
            _driveLetter = driveLetter;
        }
        IsBusy = true;
        if (clearStatus) StatusMessage = null;
        try
        {
            string? effectiveDrive = driveLetter ?? _driveLetter;
            var rows = await Task.Run(() => _vaultService.ListActiveEntriesAsync(effectiveDrive, ct), ct);
            DateTimeOffset now = DateTimeOffset.UtcNow;
            var mapped = rows.Select(row => new QuarantineEntryViewModel(
                row.TransactionId,
                row.ItemHash,
                row.OriginalPath,
                Path.GetFileName(row.OriginalPath.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar)) is { Length: > 0 } name
                    ? name : row.OriginalPath,
                FormatSizeHelper.FormatBytes(row.AllocatedBytes),
                row.QuarantinedAtUtc.ToLocalTime().ToString("yyyy-MM-dd HH:mm", CultureInfo.InvariantCulture),
                row.ExpiresAtUtc.ToLocalTime().ToString("yyyy-MM-dd HH:mm", CultureInfo.InvariantCulture),
                row.ExpiresAtUtc <= now)).ToArray();
            _dispatcher.Invoke(() =>
            {
                Entries.Clear();
                foreach (var row in mapped) Entries.Add(row);
                NotifyCounts();
            });
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested)
        {
            throw;
        }
        catch
        {
            StatusMessage = "读取隔离记录失败，请稍后重试。";
        }
        finally { IsBusy = false; }
    }

    private async Task RestoreAsync(QuarantineEntryViewModel? entry)
    {
        if (entry is null) return;
        IsBusy = true;
        try
        {
            bool restored = await Task.Run(() => _vaultService.RestoreFromQuarantineAsync(entry.TransactionId, entry.ItemHash, CancellationToken.None));
            StatusMessage = restored ? "已恢复文件。" : "文件未能恢复，记录可能已变化。";
            if (restored) _onMutated?.Invoke();
            await RefreshAsync(_driveLetter, clearStatus: false);
        }
        catch { StatusMessage = "恢复失败，原文件仍保留在隔离区。"; }
        finally { IsBusy = false; }
    }

    private async Task PurgeAsync(QuarantineEntryViewModel? entry)
    {
        if (entry is null) return;
        IsBusy = true;
        try
        {
            long count = await Task.Run(() => _vaultService.PurgeExpiredOrSelectedAsync([(entry.TransactionId, entry.ItemHash)], false, CancellationToken.None));
            StatusMessage = count > 0 ? "已彻底删除所选文件。" : "所选记录未变化。";
            if (count > 0) _onMutated?.Invoke();
            await RefreshAsync(_driveLetter, clearStatus: false);
        }
        catch { StatusMessage = "删除失败，隔离记录仍保留。"; }
        finally { IsBusy = false; }
    }

    private async Task PurgeExpiredAsync()
    {
        var expiredTargets = Entries
            .Where(static entry => entry.IsExpired)
            .Select(static entry => (entry.TransactionId, entry.ItemHash))
            .ToArray();
        if (expiredTargets.Length == 0)
        {
            StatusMessage = "当前磁盘没有到期文件需要清理。";
            return;
        }

        IsBusy = true;
        try
        {
            long count = await Task.Run(() => _vaultService.PurgeExpiredOrSelectedAsync(expiredTargets, false, CancellationToken.None));
            StatusMessage = count > 0 ? $"已清理 {count} 项到期文件。" : "没有到期文件需要清理。";
            if (count > 0) _onMutated?.Invoke();
            await RefreshAsync(_driveLetter, clearStatus: false);
        }
        catch { StatusMessage = "清理到期文件失败，请稍后重试。"; }
        finally { IsBusy = false; }
    }

    private void NotifyCounts()
    {
        OnPropertyChanged(nameof(HasEntries));
        OnPropertyChanged(nameof(ActiveCount));
        OnPropertyChanged(nameof(SummaryText));
        RaiseCommands();
    }

    private void RaiseCommands()
    {
        ((AsyncRelayCommand)RefreshCommand).RaiseCanExecuteChanged();
        ((AsyncRelayCommand<QuarantineEntryViewModel>)RestoreEntryCommand).RaiseCanExecuteChanged();
        ((AsyncRelayCommand<QuarantineEntryViewModel>)PurgeEntryCommand).RaiseCanExecuteChanged();
        ((AsyncRelayCommand)PurgeExpiredCommand).RaiseCanExecuteChanged();
    }
}
