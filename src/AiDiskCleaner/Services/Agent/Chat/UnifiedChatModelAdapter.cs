using System.Net;
using System.Net.Http;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Firewall;
using AiDiskCleaner.Core.Llm;

namespace AiDiskCleaner.Services.Agent;

/// <summary>
/// 统一四协议 AI 适配器：底层走 <see cref="UnifiedLlmClient"/> + 共享 <see cref="LlmRateGate"/>，
/// 支持 OpenAI Chat Completions / OpenAI Responses / Anthropic Messages / Gemini 原生协议。
/// 发往外部的文本与 JSON 字符串字段在出站前统一经过 <see cref="OutboundSanitizer"/> 脱敏，
/// 同时完整保留 JSON 结构、数字字段与 <c>folderId</c>。
/// </summary>
public sealed class UnifiedChatModelAdapter : IChatModel
{
    private static readonly LlmRateGate SharedGate = new(maxConcurrency: 4, maxRetries: 3);
    private static readonly Regex EmbeddedJsonRegex = new(
        @"(\{[\s\S]*\}|\[[\s\S]*\])",
        RegexOptions.Compiled | RegexOptions.CultureInvariant);

    private readonly UnifiedLlmClient _client;
    private readonly SingleModelConfig _config;

    public UnifiedChatModelAdapter(
        SingleModelConfig config,
        HttpMessageHandler? httpHandler = null,
        LlmRateGate? rateGate = null,
        bool useStreaming = true)
    {
        ArgumentNullException.ThrowIfNull(config);
        _config = config;
        _client = new UnifiedLlmClient(
            httpHandler: httpHandler,
            rateGate: rateGate ?? SharedGate,
            defaultConfig: config,
            useStreaming: useStreaming);
    }

    public string ModelId => _config.ModelId;

    public LlmWireProtocol WireProtocol => _config.PreferredProtocol;

    public string Describe()
    {
        string proto = AiConfigurationService.ToProtocolKey(_config.PreferredProtocol);
        string host = Uri.TryCreate(_config.BaseUrl, UriKind.Absolute, out var uri)
            ? uri.Host
            : _config.BaseUrl;
        return $"{proto} | {host} | {ModelId}";
    }

    public async Task<ChatResponse> CompleteAsync(ChatRequest request, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(request);

        var effectiveConfig = _config with
        {
            MaxOutputTokens = Math.Max(64, request.MaxTokens),
            EnableThinking = !request.JsonMode || IsReasoningModel(_config.ModelId),
        };

        var unifiedRequest = BuildUnifiedRequest(request, effectiveConfig.EnableThinking);

        try
        {
            var response = await _client.CompleteAsync(effectiveConfig, unifiedRequest, ct).ConfigureAwait(false);
            string content = "";
            string reasoning = "";

            foreach (var part in response.AssistantMessage.Parts)
            {
                switch (part.Kind)
                {
                    case UnifiedPartKind.Text when !string.IsNullOrEmpty(part.Text):
                        content += part.Text;
                        break;
                    case UnifiedPartKind.Thinking when !string.IsNullOrEmpty(part.Text):
                        reasoning += part.Text;
                        break;
                }
            }

            return new ChatResponse
            {
                Content = content,
                Reasoning = reasoning,
                Model = ModelId,
                FinishReason = response.StopReason,
                Usage = new ChatUsage(response.Usage.InputTokens, response.Usage.OutputTokens),
                Streamed = false,
            };
        }
        catch (LlmTransportException ex)
        {
            throw MapException(ex);
        }
    }

    private static UnifiedLlmRequest BuildUnifiedRequest(ChatRequest request, bool enableThinking)
    {
        string systemPrompt = "";
        var history = new List<UnifiedChatMessage>();

        foreach (var msg in request.Messages)
        {
            if (msg.Role == ChatRole.System)
            {
                string part = msg.Content ?? "";
                systemPrompt = string.IsNullOrEmpty(systemPrompt)
                    ? part
                    : systemPrompt + "\n" + part;
                continue;
            }

            string role = msg.Role switch
            {
                ChatRole.Assistant => "assistant",
                _ => "user",
            };
            string sanitized = SanitizeOutboundTextKeepingJson(msg.Content ?? "");
            history.Add(new UnifiedChatMessage(role, [new UnifiedContentPart(UnifiedPartKind.Text, Text: sanitized)]));
        }

        if (request.JsonMode)
        {
            systemPrompt += "\n\n输出要求：只输出合法 JSON 对象，不要 markdown 代码块围栏，也不要附加解释文字。";
        }

        return new UnifiedLlmRequest(
            SystemPromptBlock0: systemPrompt.Trim(),
            CanonicalToolsBlock0: Array.Empty<UnifiedToolDefinition>(),
            ImmutableSnapshotBlock1: "",
            AppendOnlyHistoryBlock2: history,
            MaxOutputTokens: Math.Max(64, request.MaxTokens),
            EnableThinking: enableThinking);
    }

    /// <summary>
    /// 对发往模型的用户消息做脱敏：如果消息包含嵌入的 JSON（例如证据卡批），
    /// 仅对 JSON 内部的所有字符串值逐条运行 <see cref="OutboundSanitizer.SanitizeInner"/>，
    /// 保持 JSON 键名与数值字节（如 sizeBytes）不被数字正则破坏；非 JSON 前后缀文本也同步脱敏。
    /// </summary>
    internal static string SanitizeOutboundTextKeepingJson(string input)
    {
        if (string.IsNullOrEmpty(input)) return "";

        var match = EmbeddedJsonRegex.Match(input);
        if (match.Success)
        {
            string candidate = match.Value;
            try
            {
                var node = JsonNode.Parse(candidate);
                if (node != null)
                {
                    SanitizeJsonStrings(node);
                    string prefix = OutboundSanitizer.SanitizeInner(input[..match.Index], out _);
                    string suffix = OutboundSanitizer.SanitizeInner(input[(match.Index + match.Length)..], out _);
                    return prefix + node.ToJsonString() + suffix;
                }
            }
            catch (JsonException)
            {
                // 非完整 JSON：回退整段脱敏
            }
        }

        return OutboundSanitizer.SanitizeInner(input, out _);
    }

    private static void SanitizeJsonStrings(JsonNode node)
    {
        switch (node)
        {
            case JsonObject obj:
                foreach (var key in obj.Select(static kv => kv.Key).ToList())
                {
                    var child = obj[key];
                    if (child is null) continue;
                    if (child is JsonValue val && val.TryGetValue<string>(out var raw))
                    {
                        // folderId (如 f_0001) 是纯内部随机标识，原样保留；其余字符串全部过防火墙。
                        if (!string.Equals(key, "folderId", StringComparison.OrdinalIgnoreCase)
                            && !string.Equals(key, "scanId", StringComparison.OrdinalIgnoreCase))
                        {
                            obj[key] = OutboundSanitizer.SanitizeInner(raw, out _);
                        }
                    }
                    else
                    {
                        SanitizeJsonStrings(child);
                    }
                }
                break;

            case JsonArray arr:
                for (int i = 0; i < arr.Count; i++)
                {
                    var child = arr[i];
                    if (child is null) continue;
                    if (child is JsonValue val && val.TryGetValue<string>(out var raw))
                        arr[i] = OutboundSanitizer.SanitizeInner(raw, out _);
                    else
                        SanitizeJsonStrings(child);
                }
                break;
        }
    }

    internal static ChatModelException MapException(LlmTransportException ex)
    {
        var kind = ex.Kind switch
        {
            LlmErrorKind.Auth or LlmErrorKind.Forbidden => ChatErrorKind.Auth,
            LlmErrorKind.Quota or LlmErrorKind.PlanRestricted => ChatErrorKind.Quota,
            LlmErrorKind.RateLimited => ChatErrorKind.RateLimited,
            LlmErrorKind.Timeout => ChatErrorKind.Timeout,
            LlmErrorKind.Network or LlmErrorKind.TlsInterception => ChatErrorKind.Network,
            _ => ChatErrorKind.Protocol,
        };

        string combined = (ex.Message ?? "") + "\n" + (ex.RawResponseBody ?? "");
        if (ex.StatusCode == HttpStatusCode.PaymentRequired || LooksLikeQuotaText(combined))
            kind = ChatErrorKind.Quota;
        else if (ex.StatusCode == HttpStatusCode.Unauthorized && kind != ChatErrorKind.Quota)
            kind = ChatErrorKind.Auth;
        else if (ex.StatusCode == HttpStatusCode.TooManyRequests)
            kind = ChatErrorKind.RateLimited;

        return new ChatModelException(ex.Message ?? "LLM transport error", kind, retryable: ex.IsRetryable, inner: ex);
    }

    private static bool LooksLikeQuotaText(string text)
        => text.Contains("insufficient balance", StringComparison.OrdinalIgnoreCase)
        || text.Contains("insufficient_quota", StringComparison.OrdinalIgnoreCase)
        || text.Contains("quota exceeded", StringComparison.OrdinalIgnoreCase)
        || text.Contains("余额不足", StringComparison.Ordinal)
        || text.Contains("额度不足", StringComparison.Ordinal);

    private static bool IsReasoningModel(string? modelId)
        => !string.IsNullOrWhiteSpace(modelId)
        && (modelId.Contains("reasoner", StringComparison.OrdinalIgnoreCase)
            || modelId.Contains("thinking", StringComparison.OrdinalIgnoreCase)
            || modelId.Contains("-r1", StringComparison.OrdinalIgnoreCase));
}
