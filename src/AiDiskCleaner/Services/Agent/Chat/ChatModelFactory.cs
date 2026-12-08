using System.Net.Http;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.Services.Agent;

/// <summary>
/// 根据供应商配置或显式协议构造 <see cref="IChatModel"/>（统一路由到四协议适配器）。
/// </summary>
public static class ChatModelFactory
{
    public static string NormalizeEndpoint(string? baseUrl)
    {
        string url = (baseUrl ?? "").Trim().TrimEnd('/');
        if (url.Length == 0) return "";
        if (url.EndsWith("/chat/completions", StringComparison.OrdinalIgnoreCase)) return url;
        return url + "/chat/completions";
    }

    public static IChatModel Create(
        AiProviderCfg provider,
        string? modelId = null,
        HttpMessageHandler? httpHandler = null)
    {
        ArgumentNullException.ThrowIfNull(provider);
        string url = provider.ResolveBaseUrl();
        string model = string.IsNullOrWhiteSpace(modelId) ? provider.ModelLabel : modelId.Trim();
        if (url.Length == 0 || model.Length == 0)
            throw new InvalidOperationException(Loc.AiNeedConfig);

        var config = new SingleModelConfig(
            BaseUrl: url,
            ApiKey: provider.ApiKey ?? "",
            ModelId: model,
            PreferredProtocol: provider.ResolveWireProtocol());
        return new UnifiedChatModelAdapter(config, httpHandler);
    }

    public static IChatModel Create(
        string? baseUrl,
        string? model,
        string? apiKey,
        HttpClient? http = null,
        LlmWireProtocol protocol = LlmWireProtocol.OpenAiCompletions)
    {
        string rawUrl = (baseUrl ?? "").Trim().TrimEnd('/');
        string name = (model ?? "").Trim();
        if (rawUrl.Length == 0 || name.Length == 0)
            throw new InvalidOperationException(Loc.AiNeedConfig);

        if (http != null && protocol == LlmWireProtocol.OpenAiCompletions)
            return new OpenAiCompatChatModel(http, NormalizeEndpoint(rawUrl), name, apiKey ?? "");

        var config = new SingleModelConfig(
            BaseUrl: rawUrl,
            ApiKey: apiKey ?? "",
            ModelId: name,
            PreferredProtocol: protocol);
        return new UnifiedChatModelAdapter(config);
    }
}
