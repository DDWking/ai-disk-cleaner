using AiDiskCleaner.Services;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;

namespace AiDiskCleaner;

internal static class Program
{
    [STAThread]
    private static int Main(string[] args)
    {
        // Resolve UAC before WinUI starts pumping messages, loading settings or creating a window.
        if (!ElevationHelper.IsAdministrator())
        {
            bool started = ElevationHelper.TryElevateOnStartup(true, false, args, false,
                () => ElevationHelper.TryRestartAsAdministrator(out _));
            return started ? 0 : 1;
        }

        WinRT.ComWrappersSupport.InitializeComWrappers();
        Application.Start(_ =>
        {
            var queue = DispatcherQueue.GetForCurrentThread();
            SynchronizationContext.SetSynchronizationContext(new DispatcherQueueSynchronizationContext(queue));
            new App();
        });
        return 0;
    }
}
