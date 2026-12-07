using System.IO;
using System.Runtime.CompilerServices;
using AiDiskCleaner.Services;

namespace AiDiskCleaner.Tests;

internal static class TestEnvironment
{
    [ModuleInitializer]
    internal static void Initialize()
    {
        var root = Directory.CreateTempSubdirectory("AiDiskCleaner_TestEnvironment_").FullName;
        Environment.SetEnvironmentVariable(AppPaths.ConfigDirEnvVar, Path.Combine(root, "config"));
        AppLog.OverrideDirectory = Path.Combine(root, "logs");
        AppDomain.CurrentDomain.ProcessExit += (_, _) =>
        {
            try { Directory.Delete(root, recursive: true); }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
        };
    }
}
