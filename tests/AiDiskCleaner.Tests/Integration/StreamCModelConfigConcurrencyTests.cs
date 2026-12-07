using System.Diagnostics;
using System.IO;
using System.Text;
using AiDiskCleaner.Core;
using AiDiskCleaner.Core.Contracts;
using Xunit;

namespace AiDiskCleaner.Tests.Integration;

public sealed class StreamCModelConfigConcurrencyTests : IDisposable
{
    private readonly DirectoryInfo _directory = Directory.CreateTempSubdirectory("ModelConfigStreamC_");
    private static readonly TimeSpan TestTimeout = TimeSpan.FromSeconds(15);
    private static readonly SingleModelConfig Config = new("https://offline.example/same-endpoint", "key-a", "model-a");

    [Theory]
    [InlineData("\"Auto\"")]
    [InlineData("\"AutoDetect\"")]
    [InlineData("0")]
    public void LoadMapsLegacyAutoToCompletionsWithoutLosingConfigOrKey(string legacyProtocol)
    {
        var store = new V4ModelConfigStore(_directory.FullName);
        Assert.True(store.Save(Config, out var error), error);
        string json = File.ReadAllText(store.ConfigFilePath).Replace("\"OpenAiCompletions\"", legacyProtocol, StringComparison.Ordinal);
        File.WriteAllText(store.ConfigFilePath, json);
        var loaded = store.Load();
        Assert.Equal(LlmWireProtocol.OpenAiCompletions, loaded.PreferredProtocol);
        Assert.Equal(Config, loaded);
        Assert.True(store.Save(loaded, out error), error);
        Assert.DoesNotContain("Auto", File.ReadAllText(store.ConfigFilePath));
    }

    [Fact]
    public void MutexIdentityUsesNormalizedDirectoryNotEndpointOrInstance()
    {
        string path = _directory.FullName;
        string expected = V4ModelConfigStore.GetStorageMutexName(path);
        Assert.Equal(expected, V4ModelConfigStore.GetStorageMutexName(path.ToUpperInvariant() + "\\"));
        Assert.Equal(expected, V4ModelConfigStore.GetStorageMutexName(Path.Combine(path, ".")));
        Assert.Equal(expected, V4ModelConfigStore.GetStorageMutexName(@"\\?\" + path));
        Assert.NotEqual(expected, V4ModelConfigStore.GetStorageMutexName(Path.Combine(path, "other")));
    }

    [Theory]
    [InlineData("load")]
    [InlineData("save")]
    [InlineData("clear")]
    public async Task StoreOperationsWaitForMutexHeldByAnotherProcess(string operation)
    {
        var store = new V4ModelConfigStore(_directory.FullName);
        Assert.True(store.Save(Config, out var error), error);
        using var holder = StartMutexHolder();
        Task? pending = null;
        try
        {
            Assert.Equal("locked", await holder.StandardOutput.ReadLineAsync().WaitAsync(TestTimeout));
            using var entered = new ManualResetEventSlim();
            pending = Task.Run(() =>
            {
                var second = new V4ModelConfigStore(_directory.FullName.ToUpperInvariant() + "\\");
                entered.Set();
                switch (operation)
                {
                    case "load": Assert.Equal(Config, second.Load()); break;
                    case "save": Assert.True(second.Save(Config with { ApiKey = "key-b", ModelId = "model-b" }, out var saved), saved); break;
                    default: Assert.True(second.TryClearApiKey(out var cleared), cleared); break;
                }
            });
            Assert.True(entered.Wait(TestTimeout));
            await Task.Delay(150);
            Assert.False(pending.IsCompleted);
        }
        finally
        {
            await ReleaseHolderAsync(holder);
            if (pending is not null) await pending.WaitAsync(TestTimeout);
        }
        var loaded = store.Load();
        Assert.Equal(operation switch { "save" => "key-b", "clear" => "", _ => "key-a" }, loaded.ApiKey);
    }

    [Fact]
    public async Task IndependentStoresNeverReadMixedPairsAtTheSameEndpoint()
    {
        var first = new V4ModelConfigStore(_directory.FullName);
        Assert.True(first.Save(Config, out var error), error);
        var tasks = Enumerable.Range(0, 4).Select(worker => Task.Run(() =>
        {
            var store = new V4ModelConfigStore(_directory.FullName);
            for (int i = 0; i < 20; i++)
            {
                string suffix = $"{worker}-{i}";
                Assert.True(store.Save(Config with { ApiKey = "key-" + suffix, ModelId = "model-" + suffix }, out var saved), saved);
                var loaded = store.Load();
                Assert.Equal("key-" + loaded.ModelId[6..], loaded.ApiKey);
            }
        }));
        await Task.WhenAll(tasks).WaitAsync(TestTimeout);
    }

    [Fact]
    public void FailedConfigReplacementRollsBackSecretBeforeAnotherStoreLoads()
    {
        var store = new V4ModelConfigStore(_directory.FullName);
        Assert.True(store.Save(Config, out var error), error);
        using (var lockedConfig = new FileStream(store.ConfigFilePath, FileMode.Open, FileAccess.Read, FileShare.Read))
        {
            Assert.False(new V4ModelConfigStore(_directory.FullName).Save(Config with { ApiKey = "key-b", ModelId = "model-b" }, out error));
            Assert.False(string.IsNullOrWhiteSpace(error));
        }
        Assert.Equal(Config, new V4ModelConfigStore(_directory.FullName).Load());
    }

    [Fact]
    public async Task AbandonedStorageMutexDoesNotPreventLaterSave()
    {
        using var holder = StartMutexHolder();
        try
        {
            Assert.Equal("locked", await holder.StandardOutput.ReadLineAsync().WaitAsync(TestTimeout));
            // Retain a kernel handle so the abandoned object survives the holder's exit.
            using var observer = new Mutex(false, V4ModelConfigStore.GetStorageMutexName(_directory.FullName));
            await holder.StandardInput.WriteLineAsync("abandon");
            await holder.WaitForExitAsync().WaitAsync(TestTimeout);
            var store = new V4ModelConfigStore(_directory.FullName);
            Assert.True(store.Save(Config, out var error), error);
            Assert.Equal(Config, store.Load());
        }
        finally { await ReleaseHolderAsync(holder); }
    }

    private Process StartMutexHolder()
    {
        string name = V4ModelConfigStore.GetStorageMutexName(_directory.FullName);
        string script = $$"""
            $mutex = [System.Threading.Mutex]::new($false, '{{name}}')
            [void]$mutex.WaitOne()
            [Console]::Out.WriteLine('locked')
            [Console]::Out.Flush()
            if ([Console]::In.ReadLine() -eq 'abandon') { [Environment]::Exit(0) }
            $mutex.ReleaseMutex()
            $mutex.Dispose()
            """;
        var start = new ProcessStartInfo(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System),
            "WindowsPowerShell", "v1.0", "powershell.exe"))
        {
            UseShellExecute = false, CreateNoWindow = true,
            RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true,
        };
        foreach (string arg in new[] { "-NoLogo", "-NoProfile", "-NonInteractive", "-EncodedCommand", Convert.ToBase64String(Encoding.Unicode.GetBytes(script)) })
            start.ArgumentList.Add(arg);
        return Process.Start(start) ?? throw new InvalidOperationException("Could not start the offline mutex fixture.");
    }

    private static async Task ReleaseHolderAsync(Process holder)
    {
        if (holder.HasExited) return;
        await holder.StandardInput.WriteLineAsync("release");
        try { await holder.WaitForExitAsync().WaitAsync(TestTimeout); }
        catch (TimeoutException) { holder.Kill(entireProcessTree: true); await holder.WaitForExitAsync(); }
    }

    public void Dispose() => _directory.Delete(recursive: true);
}
