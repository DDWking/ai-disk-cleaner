using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Security.Principal;

namespace AiDiskCleaner.Services;

public static class ElevationHelper
{
    internal const string NoElevateArgument = "--no-elevate";

    // A handoff appends --no-elevate. Never widen a requested folder scan to a drive scan.
    internal static string? StartupFolder(string[] args) => args switch
    {
        ["--folder", var folder] => folder,
        ["--folder", var folder, var marker] when marker.Equals(NoElevateArgument, StringComparison.OrdinalIgnoreCase) => folder,
        _ when args.Contains("--folder", StringComparer.OrdinalIgnoreCase) => throw new ArgumentException("请指定一个扫描目录。"),
        _ => null
    };

    internal static bool TryElevateOnStartup(bool enabled, bool isAdministrator,
        IReadOnlyList<string> args, bool suppressPrompt, Func<bool> restart)
    {
        if (!enabled || isAdministrator || suppressPrompt
            || args.Contains(NoElevateArgument, StringComparer.OrdinalIgnoreCase)) return false;
        return restart();
    }

    public static bool IsAdministrator()
    {
        try
        {
            using var identity = WindowsIdentity.GetCurrent();
            return new WindowsPrincipal(identity).IsInRole(WindowsBuiltInRole.Administrator);
        }
        catch { return false; }
    }

    public static bool TryRestartAsAdministrator(out string? errorMessage)
    {
        if (string.IsNullOrWhiteSpace(Environment.ProcessPath))
        {
            errorMessage = "无法定位当前程序路径。";
            return false;
        }
        try
        {
            string? entryName = Assembly.GetEntryAssembly()?.GetName().Name;
            string? entryDll = entryName == null ? null : Path.Combine(AppContext.BaseDirectory, entryName + ".dll");
            var startInfo = BuildElevatedStartInfo(Environment.ProcessPath,
                Environment.GetCommandLineArgs(), entryDll, Environment.CurrentDirectory);
            // 即使系统策略使新进程仍是普通权限，也不能循环请求 UAC。
            if (!startInfo.ArgumentList.Contains(NoElevateArgument, StringComparer.OrdinalIgnoreCase))
                startInfo.ArgumentList.Add(NoElevateArgument);
            using var process = Process.Start(startInfo);
            errorMessage = process is null ? "无法启动管理员进程。" : null;
            return process is not null;
        }
        catch (Win32Exception ex) when (ex.NativeErrorCode == 1223)
        {
            errorMessage = "已取消管理员权限请求。请重试或退出程序。";
            return false;
        }
        catch (Exception ex)
        {
            AppLog.Record("Elevation", ex, "restart elevated");
            errorMessage = "无法以管理员身份重新启动。请重试或退出程序。";
            return false;
        }
    }

    internal static ProcessStartInfo BuildElevatedStartInfo(string? processPath, IReadOnlyList<string> commandLineArgs,
        string? entryAssemblyLocation, string workingDirectory)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(processPath);
        var info = new ProcessStartInfo(processPath)
        {
            UseShellExecute = true,
            Verb = "runas",
            WorkingDirectory = workingDirectory,
        };
        if (string.Equals(Path.GetFileNameWithoutExtension(processPath), "dotnet", StringComparison.OrdinalIgnoreCase))
        {
            string? entry = commandLineArgs.Count > 0 ? commandLineArgs[0] : null;
            if (!string.Equals(Path.GetExtension(entry), ".dll", StringComparison.OrdinalIgnoreCase))
                entry = entryAssemblyLocation;
            if (string.IsNullOrWhiteSpace(entry)) throw new ArgumentException("Cannot locate managed entry assembly.");
            info.ArgumentList.Add(Path.ChangeExtension(entry, ".dll"));
        }
        foreach (string arg in commandLineArgs.Skip(1)) info.ArgumentList.Add(arg);
        return info;
    }
}
