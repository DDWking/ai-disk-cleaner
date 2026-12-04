using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Security.Principal;

namespace AiDiskCleaner.Services;

public enum ElevationMode
{
    Elevated = 0,
    CanRequestUac = 1,
    RestrictedByParent = 2,
}

public static class ElevationHelper
{
    public const string SkipElevationPromptEnvVar = "DASHAOHUO_SKIP_ELEVATION_PROMPT";
    public const string ElevatedRetryArg = "--elevated-retry";

    private const uint TokenQuery = 0x0008;
    private const int TokenElevationInfoClass = 20;
    private const int TokenIntegrityLevelClass = 25;
    private const int HighMandatoryRid = 0x3000;

    public static ElevationMode GetCurrentElevationMode()
    {
        bool isAdmin = false;
        try
        {
            using var identity = WindowsIdentity.GetCurrent();
            var principal = new WindowsPrincipal(identity);
            isAdmin = principal.IsInRole(WindowsBuiltInRole.Administrator);
        }
        catch
        {
            isAdmin = false;
        }

        if (!TryQueryProcessToken(out int tokenElevation, out int integrityRid))
        {
            return isAdmin ? ElevationMode.Elevated : ElevationMode.CanRequestUac;
        }

        if (isAdmin && integrityRid >= HighMandatoryRid)
        {
            return ElevationMode.Elevated;
        }

        // If TokenElevation is already non-zero while the token is not High-IL Administrator,
        // the launcher stripped privileges/integrity into a split/filtered token where ShellExecuteEx("runas")
        // will bypass UAC and respawn with the same restricted token.
        return tokenElevation == 0
            ? ElevationMode.CanRequestUac
            : ElevationMode.RestrictedByParent;
    }

    public static bool IsCurrentProcessElevated()
        => GetCurrentElevationMode() == ElevationMode.Elevated;

    public static bool ShouldSuppressElevationPrompt()
        => string.Equals(Environment.GetEnvironmentVariable(SkipElevationPromptEnvVar), "1", StringComparison.Ordinal);

    public static bool WasElevationRetryRequested()
        => Environment.GetCommandLineArgs()
            .Skip(1)
            .Any(arg => string.Equals(arg, ElevatedRetryArg, StringComparison.OrdinalIgnoreCase));

    public static bool TryRestartElevated(out string? errorMessage)
    {
        var mode = GetCurrentElevationMode();
        if (mode == ElevationMode.Elevated)
        {
            errorMessage = "当前已以管理员身份运行。";
            return false;
        }

        if (mode == ElevationMode.RestrictedByParent)
        {
            errorMessage = "当前窗口由受限启动器拉起，系统不允许程序内直接提权重启。请点击「定位程序位置」，关闭窗口后右键程序选择「以管理员身份运行」。";
            return false;
        }

        if (WasElevationRetryRequested())
        {
            errorMessage = "管理员提权未生效，请关闭窗口后右键程序图标选择「以管理员身份运行」。";
            return false;
        }

        string? exePath = Environment.ProcessPath;
        if (string.IsNullOrWhiteSpace(exePath))
        {
            errorMessage = "无法定位当前程序路径，请右键程序图标选择「以管理员身份运行」。";
            return false;
        }

        try
        {
            var startInfo = new ProcessStartInfo
            {
                FileName = exePath,
                Arguments = ElevatedRetryArg,
                UseShellExecute = true,
                Verb = "runas",
                WorkingDirectory = Environment.CurrentDirectory,
            };
            Process.Start(startInfo);
            errorMessage = null;
            return true;
        }
        catch (Win32Exception ex) when (ex.NativeErrorCode == 1223)
        {
            errorMessage = "已取消管理员提权请求。你也可以关闭程序后右键选择「以管理员身份运行」。";
            return false;
        }
        catch (Exception ex)
        {
            AppLog.Record("Elevation", ex, "restart elevated");
            errorMessage = "无法启动提权进程，请右键程序图标选择「以管理员身份运行」。";
            return false;
        }
    }

    private static bool TryQueryProcessToken(out int tokenElevation, out int integrityRid)
    {
        tokenElevation = 0;
        integrityRid = 0;
        try
        {
            if (!OpenProcessToken(GetCurrentProcess(), TokenQuery, out IntPtr token) || token == IntPtr.Zero)
                return false;

            IntPtr buffer = Marshal.AllocHGlobal(512);
            try
            {
                if (!GetTokenInformation(token, TokenElevationInfoClass, buffer, 4, out _))
                    return false;
                tokenElevation = Marshal.ReadInt32(buffer);

                if (GetTokenInformation(token, TokenIntegrityLevelClass, buffer, 512, out _))
                {
                    IntPtr sidPtr = Marshal.ReadIntPtr(buffer);
                    if (sidPtr != IntPtr.Zero)
                    {
                        byte subCount = Marshal.ReadByte(sidPtr, 1);
                        if (subCount > 0)
                        {
                            integrityRid = Marshal.ReadInt32(sidPtr, 8 + (subCount - 1) * 4);
                        }
                    }
                }
                return true;
            }
            finally
            {
                Marshal.FreeHGlobal(buffer);
                CloseHandle(token);
            }
        }
        catch
        {
            return false;
        }
    }

    [DllImport("kernel32.dll")]
    private static extern IntPtr GetCurrentProcess();

    [DllImport("advapi32.dll", SetLastError = true)]
    private static extern bool OpenProcessToken(IntPtr processHandle, uint desiredAccess, out IntPtr tokenHandle);

    [DllImport("advapi32.dll", SetLastError = true)]
    private static extern bool GetTokenInformation(IntPtr tokenHandle, int tokenInformationClass,
        IntPtr tokenInformation, int tokenInformationLength, out int returnLength);

    [DllImport("kernel32.dll")]
    private static extern bool CloseHandle(IntPtr handle);
}
