using System.Net.Http;
using System.Net.Http.Headers;
using System.Text.Json;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Llm;

namespace AiDiskCleaner.Services.Agent;

/// <summary>
/// 从上游拉取「可用模型」列表（支持 OpenAI Chat/Responses、Gemini、Anthropic）。
/// 纯只读：GET 模型列表接口，失败一律返回可读中文原因，不阻断手动输入。
/// </summary>
public sealed record ChatModelList(bool Ok, IReadOnlyList<string> Models, string? Error)
{
    public static ChatModelList Fail(string error) => new(false, Array.Empty<string>(), error);
}

public static class ChatModelCatalog
{
    private const int TimeoutSeconds = 15;

    public static string ModelsEndpoint(string? baseUrl, LlmWireProtocol protocol = LlmWireProtocol.OpenAiCompletions)
    {
        string url = (baseUrl ?? "").Trim().TrimEnd('/');
        if (url.Length == 0) return "/models";

        if (protocol == LlmWireProtocol.GeminiGenerateContent)
        {
            if (url.EndsWith("/models", StringComparison.OrdinalIgnoreCase)) return url;
            return url.EndsWith("/v1beta", StringComparison.OrdinalIgnoreCase) || url.EndsWith("/v1", StringComparison.OrdinalIgnoreCase)
                ? url + "/models"
                : url + "/v1beta/models";
        }

        if (protocol == LlmWireProtocol.AnthropicMessages)
        {
            const string msgSuffix = "/messages";
            if (url.EndsWith(msgSuffix, StringComparison.OrdinalIgnoreCase))
                url = url[..^msgSuffix.Length].TrimEnd('/');
            if (url.EndsWith("/models", StringComparison.OrdinalIgnoreCase)) return url;
            return url.EndsWith("/v1", StringComparison.OrdinalIgnoreCase)
                ? url + "/models"
                : url + "/v1/models";
        }

        foreach (var suffix in new[] { "/chat/completions", "/responses" })
        {
            if (url.EndsWith(suffix, StringComparison.OrdinalIgnoreCase))
            {
                url = url[..^suffix.Length].TrimEnd('/');
                break;
            }
        }
        if (url.EndsWith("/models", StringComparison.OrdinalIgnoreCase)) return url;
        return url + "/models";
    }

    public static ChatModelList Parse(string? body, LlmWireProtocol protocol = LlmWireProtocol.OpenAiCompletions)
    {
        JsonDocument doc;
        try
        {
            doc = JsonDocument.Parse(body ?? "");
        }
        catch (JsonException)
        {
            return ChatModelList.Fail("返回内容不是 JSON");
        }

        using (doc)
        {
            var models = new List<string>();
            if (doc.RootElement.ValueKind == JsonValueKind.Array)
            {
                CollectOpenAi(doc.RootElement, models);
            }
            else if (doc.RootElement.ValueKind == JsonValueKind.Object)
            {
                if (protocol == LlmWireProtocol.GeminiGenerateContent
                    && doc.RootElement.TryGetProperty("models", out var geminiModels))
                {
                    CollectGemini(geminiModels, models);
                }
                else if (doc.RootElement.TryGetProperty("data", out var data))
                {
                    CollectOpenAi(data, models);
                }
                else if (doc.RootElement.TryGetProperty("models", out var fallbackModels))
                {
                    CollectGemini(fallbackModels, models);
                }
                else
                {
                    return ChatModelList.Fail("返回内容不是模型列表");
                }
            }
            else
            {
                return ChatModelList.Fail("返回内容不是模型列表");
            }

            if (models.Count == 0) return ChatModelList.Fail("上游没有返回任何模型");

            var sorted = models
                .Distinct(StringComparer.OrdinalIgnoreCase)
                .OrderBy(m => m, StringComparer.OrdinalIgnoreCase)
                .ToList();
            return new ChatModelList(true, sorted, null);
        }
    }

    public static Task<ChatModelList> FetchAsync(
        string baseUrl, string? apiKey, HttpClient? http = null, CancellationToken ct = default)
        => FetchAsync(baseUrl, apiKey, LlmWireProtocol.OpenAiCompletions, http, ct);

    /// <summary>按指定协议请求上游模型列表；任何失败都变成 Ok=false + 可读原因，不抛给界面。</summary>
    public static async Task<ChatModelList> FetchAsync(
        string baseUrl,
        string? apiKey,
        LlmWireProtocol protocol,
        HttpClient? http = null,
        CancellationToken ct = default)
    {
        string endpoint = ModelsEndpoint(baseUrl, protocol);
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
        timeout.CancelAfter(TimeSpan.FromSeconds(TimeoutSeconds));

        try
        {
            using var request = new HttpRequestMessage(HttpMethod.Get, endpoint);
            string trimmedKey = apiKey?.Trim() ?? "";
            if (trimmedKey.Length > 0)
            {
                switch (protocol)
                {
                    case LlmWireProtocol.GeminiGenerateContent:
                        request.Headers.TryAddWithoutValidation("x-goog-api-key", trimmedKey);
                        break;
                    case LlmWireProtocol.AnthropicMessages:
                        request.Headers.TryAddWithoutValidation("x-api-key", trimmedKey);
                        request.Headers.TryAddWithoutValidation("anthropic-version", "2023-06-01");
                        break;
                    default:
                        request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", trimmedKey);
                        break;
                }
            }

            using var response = await (http ?? AiHttp.NoRedirectClient)
                .SendAsync(request, HttpCompletionOption.ResponseHeadersRead, timeout.Token)
                .ConfigureAwait(false);
            string body = await response.Content.ReadAsStringAsync(timeout.Token).ConfigureAwait(false);

            if ((int)response.StatusCode is >= 300 and < 400)
                return ChatModelList.Fail(ProtocolAdapterSupport.ScrubDiagnostic(
                    $"HTTP {(int)response.StatusCode}: 接口返回重定向，为保护 API Key 未自动跟随", trimmedKey));

            if (!response.IsSuccessStatusCode)
                return ChatModelList.Fail(ProtocolAdapterSupport.ScrubDiagnostic(
                    $"HTTP {(int)response.StatusCode}: {ErrorText(body)}", trimmedKey));

            return Parse(body, protocol);
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested)
        {
            return ChatModelList.Fail($"请求超时（{TimeoutSeconds} 秒）");
        }
        catch (Exception ex) when (ex is HttpRequestException)
        {
            return ChatModelList.Fail(ProtocolAdapterSupport.ScrubDiagnostic(ex.Message, apiKey));
        }
    }

    private static void CollectOpenAi(JsonElement array, List<string> models)
    {
        if (array.ValueKind != JsonValueKind.Array) return;
        foreach (var item in array.EnumerateArray())
        {
            string? id = item.ValueKind == JsonValueKind.String
                ? item.GetString()
                : item.ValueKind == JsonValueKind.Object
                  && item.TryGetProperty("id", out var prop)
                  && prop.ValueKind == JsonValueKind.String
                    ? prop.GetString()
                    : null;
            if (!string.IsNullOrWhiteSpace(id)) models.Add(id.Trim());
        }
    }

    private static void CollectGemini(JsonElement array, List<string> models)
    {
        if (array.ValueKind != JsonValueKind.Array) return;
        foreach (var item in array.EnumerateArray())
        {
            if (item.ValueKind != JsonValueKind.Object) continue;
            if (!item.TryGetProperty("name", out var nameProp) || nameProp.ValueKind != JsonValueKind.String) continue;

            if (item.TryGetProperty("supportedGenerationMethods", out var methods)
                && methods.ValueKind == JsonValueKind.Array)
            {
                bool supportsGenerate = false;
                foreach (var m in methods.EnumerateArray())
                {
                    if (m.ValueKind == JsonValueKind.String
                        && string.Equals(m.GetString(), "generateContent", StringComparison.OrdinalIgnoreCase))
                    {
                        supportsGenerate = true;
                        break;
                    }
                }
                if (!supportsGenerate) continue;
            }

            string raw = (nameProp.GetString() ?? "").Trim();
            if (raw.StartsWith("models/", StringComparison.OrdinalIgnoreCase))
                raw = raw["models/".Length..];
            if (raw.Length > 0) models.Add(raw);
        }
    }

    private static string ErrorText(string body)
    {
        try
        {
            using var doc = JsonDocument.Parse(body);
            if (doc.RootElement.ValueKind == JsonValueKind.Object)
            {
                if (doc.RootElement.TryGetProperty("error", out var error))
                {
                    if (error.ValueKind == JsonValueKind.String) return Clip(error.GetString());
                    if (error.ValueKind == JsonValueKind.Object
                        && error.TryGetProperty("message", out var message)
                        && message.ValueKind == JsonValueKind.String)
                        return Clip(message.GetString());
                }
                if (doc.RootElement.TryGetProperty("message", out var top)
                    && top.ValueKind == JsonValueKind.String)
                    return Clip(top.GetString());
            }
        }
        catch (JsonException)
        {
            // 非 JSON 错误页：直接用截断后的原文。
        }
        return Clip(body);
    }

    private static string Clip(string? text)
    {
        string t = (text ?? "").Replace('\r', ' ').Replace('\n', ' ').Trim();
        if (t.Length == 0) return "没有错误详情";
        return t.Length <= 160 ? t : t[..160] + "…";
    }
}
