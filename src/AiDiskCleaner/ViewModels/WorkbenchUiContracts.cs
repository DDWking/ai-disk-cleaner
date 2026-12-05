using System.Globalization;
using System.Windows;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.ViewModels;

public enum PrimaryViewTab
{
    DiskClean = 0,
    AppUninstall = 1,
}

public enum CleanFilterTab
{
    All = 0,
    SafeClean = 1,
    ReviewConfirm = 2,
    ProtectedKept = 3,
}

public enum RightInspectorMode
{
    Details = 0,
    DirectoryTree = 1,
}

public enum CleanSortMode
{
    SizeDesc = 0,
    TitleAsc = 1,
}

public enum KeptSubFilter
{
    All = 0,
    UserManual = 1,
    SystemProtected = 2,
}

public interface IUiDispatcher
{
    void Invoke(Action action);
}

public sealed class WpfUiDispatcher : IUiDispatcher
{
    public void Invoke(Action action)
    {
        ArgumentNullException.ThrowIfNull(action);
        if (Application.Current?.Dispatcher is { } dispatcher)
        {
            if (dispatcher.CheckAccess())
            {
                action();
            }
            else
            {
                dispatcher.BeginInvoke(action);
            }

            return;
        }

        action();
    }
}

public static class FormatSizeHelper
{
    private const double KiB = 1024.0;
    private const double MiB = 1048576.0;
    private const double GiB = 1073741824.0;
    private const double TiB = 1099511627776.0;

    public static string FormatBytes(long bytes)
    {
        if (bytes <= 0)
        {
            return "0 B";
        }

        if (bytes >= (long)TiB)
        {
            return string.Create(CultureInfo.InvariantCulture, $"{bytes / TiB:F2} TB");
        }

        if (bytes >= (long)GiB)
        {
            return string.Create(CultureInfo.InvariantCulture, $"{bytes / GiB:F2} GB");
        }

        if (bytes >= (long)MiB)
        {
            return string.Create(CultureInfo.InvariantCulture, $"{bytes / MiB:F1} MB");
        }

        if (bytes >= (long)KiB)
        {
            return string.Create(CultureInfo.InvariantCulture, $"{bytes / KiB:F0} KB");
        }

        return string.Create(CultureInfo.InvariantCulture, $"{bytes} B");
    }

    public static string FormatCompactBytes(long bytes)
    {
        if (bytes <= 0) return "0 B";
        if (bytes >= (long)TiB) return string.Create(CultureInfo.InvariantCulture, $"{bytes / TiB:0.#} TB");
        if (bytes >= (long)GiB) return string.Create(CultureInfo.InvariantCulture, $"{bytes / GiB:0.#} GB");
        if (bytes >= (long)MiB) return string.Create(CultureInfo.InvariantCulture, $"{bytes / MiB:0} MB");
        if (bytes >= (long)KiB) return string.Create(CultureInfo.InvariantCulture, $"{bytes / KiB:0} KB");
        return string.Create(CultureInfo.InvariantCulture, $"{bytes} B");
    }
}

public sealed record DriveOptionItem(
    string RootPath,
    string DisplayLabel,
    string VolumeLabel,
    long TotalBytes,
    long FreeBytes,
    string SummaryText,
    double UsedRatio)
{
    public string ShortLetter => RootPath.Length >= 2 ? RootPath[..2] : RootPath;
    public string FreeShortText => FormatSizeHelper.FormatCompactBytes(FreeBytes) + " 可用";
}

public sealed record StorageBarMetrics(
    long TotalCapacityBytes,
    long UsedBytes,
    long FreeBytes,
    long SafeCleanableBytes,
    long ReviewCandidateBytes,
    long ProtectedSystemBytes,
    double SafeRatio,
    double ReviewRatio,
    double ProtectedRatio,
    double FreeRatio,
    string DriveHeadlineText,
    string CapacityDetailText,
    string SafeLegendText,
    string ReviewLegendText,
    string ProtectedLegendText,
    string FreeLegendText);

public sealed record CleanupConfirmItem(
    string Title,
    string PrimaryPath,
    string ActionBadgeText,
    string SizeText,
    bool IsSafeDirectDelete);

public sealed record CleanupConfirmSummary(
    int TotalCount,
    int DirectDeleteCount,
    int QuarantineCount,
    long ReclaimNowBytes,
    long QuarantineBytes,
    IReadOnlyList<string> PreviewTitles,
    string HeadlineText,
    string DetailText,
    string TotalReclaimText = "",
    string DirectBreakdownText = "",
    string QuarantineBreakdownText = "",
    IReadOnlyList<CleanupConfirmItem>? PreviewItems = null);

public sealed record CleanupOutcomeBanner(
    int SucceededCount,
    int QuarantinedCount,
    int LockedOrSkippedCount,
    int FailedCount,
    long MeasuredReclaimedNowBytes,
    long MovedToQuarantineBytes,
    string HeadlineText,
    IReadOnlyList<string> DetailLines);

public sealed record ModelProtocolOption(LlmWireProtocol Value, string LabelZh);
