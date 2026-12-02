using System.IO;
using AiDiskCleaner.Core;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Services;
using Xunit;

namespace AiDiskCleaner.Tests.Integration;

public sealed class V4EndpointCredentialTests : IDisposable
{
    private readonly DirectoryInfo _configDir = Directory.CreateTempSubdirectory();
    private const string Endpoint = "https://gateway.example/TenantA/v1";

    [Fact]
    public void ConfigStoreRoundTripsReasoningEffortAndEndpoint()
    {
        var store = new V4ModelConfigStore(_configDir.FullName);
        Assert.Null(store.Load().ReasoningEffort);

        Assert.True(store.Save(new SingleModelConfig(
            BaseUrl: Endpoint,
            ApiKey: "secret-key",
            ModelId: "model",
            ReasoningEffort: "max"), out var saveError), saveError);

        var loaded = store.Load();
        Assert.Equal(Endpoint, loaded.BaseUrl);
        Assert.Equal("secret-key", loaded.ApiKey);
        Assert.Equal("model", loaded.ModelId);
        Assert.Equal("max", loaded.ReasoningEffort);

        Assert.True(store.Save(loaded with { ReasoningEffort = null }, out var clearError), clearError);
        Assert.Null(store.Load().ReasoningEffort);
    }

    [Fact]
    public void ReloadRejectsDifferentCaseSensitiveRouteAndUnboundKey()
    {
        var store = new V4ModelConfigStore(_configDir.FullName);
        Assert.True(store.Save(new SingleModelConfig(Endpoint, "original", "model"), out var error), error);
        File.WriteAllText(store.ConfigFilePath, File.ReadAllText(store.ConfigFilePath).Replace("TenantA", "tenanta"));
        Assert.Equal(string.Empty, store.Load().ApiKey);

        File.WriteAllText(store.SecretFilePath, SecretProtector.Protect("legacy-raw")!);
        Assert.Equal(string.Empty, store.Load().ApiKey);
    }

    public void Dispose() => _configDir.Delete(recursive: true);
}
