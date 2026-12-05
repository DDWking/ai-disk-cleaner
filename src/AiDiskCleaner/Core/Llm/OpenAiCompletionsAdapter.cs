using System.IO;
using System.Net.Http;
using System.Text;
using System.Text.Json;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.Core.Llm;

/// <summary>
/// Stateless wire adapter for OpenAI-compatible /chat/completions endpoints
/// (OpenAI, DeepSeek, Ollama, vLLM, and multi-model gateways).
/// </summary>
public sealed class OpenAiCompletionsAdapter : IUnifiedProtocolAdapter
{
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
    };

    public string Name => "OpenAiCompletionsAdapter";
    public string DisplayName => "OpenAI Chat Completions Adapter";
    public string ProtocolKey => "openai-completions";
    public LlmWireProtocol WireProtocol => LlmWireProtocol.OpenAiCompletions;

    public HttpRequestMessage BuildRequest(
        SingleModelConfig config,
        UnifiedLlmRequest request,
        TranslatedHistory translatedHistory,
        bool stream,
        ProtocolRequestOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(config);
        ArgumentNullException.ThrowIfNull(request);
        ArgumentNullException.ThrowIfNull(translatedHistory);

        options ??= new ProtocolRequestOptions();
        bool effectiveStream = stream && !options.ForceNonStreaming;
        bool enableThinking = config.EnableThinking && request.EnableThinking;
        int maxTokens = ProtocolAdapterSupport.ResolveMaxTokens(config, request);

        var messages = BuildMessages(request, translatedHistory);

        var payload = new Dictionary<string, object?>
        {
            ["model"] = config.ModelId,
            ["messages"] = messages,
            ["stream"] = effectiveStream,
        };

        if ((options.UseMaxCompletionTokens || IsOpenAiReasoningModel(config.ModelId)) &&
            !options.StripMaxCompletionTokens)
        {
            payload["max_completion_tokens"] = maxTokens;
        }
        else
        {
            payload["max_tokens"] = maxTokens;
        }

        if (effectiveStream && options.IncludeStreamOptions)
        {
            payload["stream_options"] = new Dictionary<string, object?>
            {
                ["include_usage"] = true,
            };
        }

        if (!options.SuppressThinkingConfiguration)
        {
            if (options.ReasoningEffortOverride is not null)
            {
                if (options.IncludeReasoningEffort)
                {
                    payload["reasoning_effort"] = options.ReasoningEffortOverride;
                }
            }
            else if (enableThinking)
            {
                if (options.IncludeReasoningEffort)
                {
                    payload["reasoning_effort"] = "medium";
                }
            }
            else if (options.IncludeThinking && IsThinkingToggleModel(config.ModelId))
            {
                payload["thinking"] = new Dictionary<string, object?>
                {
                    ["type"] = "disabled",
                };
            }
        }
        else if (options.ReasoningEffortOverride is not null && options.IncludeReasoningEffort)
        {
            payload["reasoning_effort"] = options.ReasoningEffortOverride;
        }

        if (request.CanonicalToolsBlock0.Count > 0)
        {
            var tools = new List<object>(request.CanonicalToolsBlock0.Count);
            foreach (var tool in request.CanonicalToolsBlock0)
            {
                tools.Add(new Dictionary<string, object?>
                {
                    ["type"] = "function",
                    ["function"] = new Dictionary<string, object?>
                    {
                        ["name"] = tool.Name,
                        ["description"] = tool.Description,
                        ["parameters"] = ProtocolAdapterSupport.ParseJsonElementOrEmptyObject(tool.CanonicalParametersJson),
                    },
                });
            }

            payload["tools"] = tools;
        }

        string endpoint = ProtocolAdapterSupport.AppendSegmentIfMissing(config.BaseUrl, "chat/completions");
        var httpRequest = new HttpRequestMessage(HttpMethod.Post, endpoint)
        {
            Content = new StringContent(JsonSerializer.Serialize(payload, JsonOptions), Encoding.UTF8, "application/json"),
        };

        if (!string.IsNullOrWhiteSpace(config.ApiKey))
        {
            httpRequest.Headers.TryAddWithoutValidation("Authorization", "Bearer " + config.ApiKey);
        }

        return httpRequest;
    }

    public async Task<UnifiedLlmResponse> ParseResponseAsync(
        HttpResponseMessage response,
        SingleModelConfig config,
        CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(response);

        if (ProtocolAdapterSupport.IsJsonMediaType(response))
        {
            string body = await response.Content.ReadAsStringAsync(ct).ConfigureAwait(false);
            return ParseJsonBody(body, config.ApiKey);
        }

        return await ParseSseStreamAsync(response, config.ApiKey, ct).ConfigureAwait(false);
    }

    public bool TryApply400Downgrade(
        int statusCode,
        string responseBody,
        ref ProtocolRequestOptions options)
    {
        if (statusCode != 400 || string.IsNullOrWhiteSpace(responseBody))
        {
            return false;
        }

        string errorText = ProtocolAdapterSupport.ExtractErrorMessage(responseBody);
        string combined = string.IsNullOrEmpty(errorText) ? responseBody : errorText + "\n" + responseBody;

        if (options.IncludeStreamOptions && ProtocolAdapterSupport.ContainsToken(combined, "stream_options"))
        {
            options = options with { IncludeStreamOptions = false };
            return true;
        }

        if (options.IncludeReasoningEffort &&
            (ProtocolAdapterSupport.ContainsToken(combined, "reasoning_effort") ||
             ProtocolAdapterSupport.ContainsToken(combined, "reasoning.effort")))
        {
            options = options with { IncludeReasoningEffort = false };
            return true;
        }

        if (options.IncludeThinking && ProtocolAdapterSupport.ContainsToken(combined, "thinking"))
        {
            options = options with { IncludeThinking = false };
            return true;
        }

        bool asksForMaxCompletionTokens =
            ProtocolAdapterSupport.ContainsToken(combined, "max_tokens") &&
            ProtocolAdapterSupport.ContainsToken(combined, "max_completion_tokens") &&
            (ProtocolAdapterSupport.ContainsToken(combined, "use 'max_completion_tokens'") ||
             ProtocolAdapterSupport.ContainsToken(combined, "use \"max_completion_tokens\"") ||
             ProtocolAdapterSupport.ContainsToken(combined, "instead") ||
             ProtocolAdapterSupport.ContainsToken(combined, "unsupported"));

        if (!options.UseMaxCompletionTokens && !options.StripMaxCompletionTokens && asksForMaxCompletionTokens)
        {
            options = options with { UseMaxCompletionTokens = true };
            return true;
        }

        if (!options.StripMaxCompletionTokens && ProtocolAdapterSupport.ContainsToken(combined, "max_completion_tokens"))
        {
            options = options with { StripMaxCompletionTokens = true, UseMaxCompletionTokens = false };
            return true;
        }

        if (!options.UseMaxCompletionTokens &&
            !options.StripMaxCompletionTokens &&
            ProtocolAdapterSupport.ContainsToken(combined, "max_tokens") &&
            ProtocolAdapterSupport.ContainsToken(combined, "unsupported"))
        {
            options = options with { UseMaxCompletionTokens = true };
            return true;
        }

        if (!options.ForceNonStreaming &&
            ProtocolAdapterSupport.ContainsToken(combined, "stream") &&
            !ProtocolAdapterSupport.ContainsToken(combined, "stream_options"))
        {
            options = options with { ForceNonStreaming = true };
            return true;
        }

        if (options.IncludeTemperature && ProtocolAdapterSupport.ContainsToken(combined, "temperature"))
        {
            options = options with { IncludeTemperature = false };
            return true;
        }

        return false;
    }

    private static List<Dictionary<string, object?>> BuildMessages(
        UnifiedLlmRequest request,
        TranslatedHistory translatedHistory)
    {
        var messages = new List<Dictionary<string, object?>>(translatedHistory.Messages.Count + 2)
        {
            // Block 0: deterministic system prompt at index 0
            new()
            {
                ["role"] = "system",
                ["content"] = request.SystemPromptBlock0 ?? string.Empty,
            },
        };

        // Block 1: deterministic immutable snapshot at index 1 (if non-empty)
        if (!string.IsNullOrEmpty(request.ImmutableSnapshotBlock1))
        {
            messages.Add(new Dictionary<string, object?>
            {
                ["role"] = "user",
                ["content"] = request.ImmutableSnapshotBlock1,
            });
        }

        // Block 2: strictly append-only turn history
        for (int i = 0; i < translatedHistory.Messages.Count; i++)
        {
            var msg = translatedHistory.Messages[i];

            if (MessageTranslator.IsToolResultTurn(msg))
            {
                foreach (var part in msg.Parts)
                {
                    if (part.Kind != UnifiedPartKind.ToolResult)
                    {
                        continue;
                    }

                    messages.Add(new Dictionary<string, object?>
                    {
                        ["role"] = "tool",
                        ["tool_call_id"] = part.ToolCallId ?? string.Empty,
                        ["content"] = part.Text ?? string.Empty,
                    });
                }

                continue;
            }

            if (MessageTranslator.IsAssistantMessage(msg))
            {
                var textBuilder = new StringBuilder();
                var thinkingBuilder = new StringBuilder();
                List<Dictionary<string, object?>>? toolCalls = null;

                foreach (var part in msg.Parts)
                {
                    switch (part.Kind)
                    {
                        case UnifiedPartKind.Text:
                            if (!string.IsNullOrEmpty(part.Text))
                            {
                                textBuilder.Append(part.Text);
                            }

                            break;
                        case UnifiedPartKind.Thinking:
                            if (!part.IsRedactedThinking && !string.IsNullOrEmpty(part.Text))
                            {
                                thinkingBuilder.Append(part.Text);
                            }

                            break;
                        case UnifiedPartKind.ToolCall:
                            toolCalls ??= new List<Dictionary<string, object?>>();
                            toolCalls.Add(new Dictionary<string, object?>
                            {
                                ["id"] = part.ToolCallId ?? string.Empty,
                                ["type"] = "function",
                                ["function"] = new Dictionary<string, object?>
                                {
                                    ["name"] = part.ToolName ?? string.Empty,
                                    ["arguments"] = string.IsNullOrWhiteSpace(part.ArgumentsJson) ? "{}" : part.ArgumentsJson,
                                },
                            });
                            break;
                    }
                }

                var assistantObj = new Dictionary<string, object?>
                {
                    ["role"] = "assistant",
                    ["content"] = textBuilder.ToString(),
                };

                // DeepSeek reasoning_content scoping:
                // Replay ONLY on assistant turns inside the active multi-step tool-call turn;
                // strip completely from all prior completed turns.
                if (i >= translatedHistory.ActiveToolTurnStartIndex && thinkingBuilder.Length > 0)
                {
                    assistantObj["reasoning_content"] = thinkingBuilder.ToString();
                }

                if (toolCalls is not null && toolCalls.Count > 0)
                {
                    assistantObj["tool_calls"] = toolCalls;
                }

                messages.Add(assistantObj);
                continue;
            }

            // Standard user or system message inside Block 2
            var contentBuilder = new StringBuilder();
            foreach (var part in msg.Parts)
            {
                if (part.Kind is UnifiedPartKind.Text or UnifiedPartKind.Thinking && !string.IsNullOrEmpty(part.Text))
                {
                    contentBuilder.Append(part.Text);
                }
            }

            messages.Add(new Dictionary<string, object?>
            {
                ["role"] = msg.Role.ToLowerInvariant(),
                ["content"] = contentBuilder.ToString(),
            });
        }

        return messages;
    }

    private static UnifiedLlmResponse ParseJsonBody(string body, string apiKey)
    {
        using var doc = JsonDocument.Parse(body);
        var root = doc.RootElement;
        if (root.TryGetProperty("error", out _))
        {
            throw ProtocolAdapterSupport.MapHttpError(System.Net.HttpStatusCode.BadRequest, body, apiKey);
        }

        var parts = new List<UnifiedContentPart>();
        string? rawFinish = null;

        if (!root.TryGetProperty("choices", out var choices) || choices.ValueKind != JsonValueKind.Array)
        {
            throw new LlmTransportException(
                "Invalid OpenAI Chat Completions JSON response: missing 'choices' array.",
                LlmErrorKind.Protocol,
                rawResponseBody: body, apiKey: apiKey);
        }

        if (choices.GetArrayLength() > 0)
        {
            var first = choices[0];
            if (first.ValueKind != JsonValueKind.Object)
            {
                throw new LlmTransportException(
                    "Invalid OpenAI Chat Completions JSON response: 'choices[0]' must be an object.",
                    LlmErrorKind.Protocol,
                    rawResponseBody: body, apiKey: apiKey);
            }
            rawFinish = ProtocolAdapterSupport.GetStringOrNull(first, "finish_reason");

            if (first.TryGetProperty("message", out var message) && message.ValueKind == JsonValueKind.Object)
            {
                string? reasoning = ProtocolAdapterSupport.GetStringOrNull(message, "reasoning_content")
                    ?? ProtocolAdapterSupport.GetStringOrNull(message, "reasoning");
                if (!string.IsNullOrEmpty(reasoning))
                {
                    parts.Add(new UnifiedContentPart(UnifiedPartKind.Thinking, Text: reasoning));
                }

                string? content = ProtocolAdapterSupport.GetStringOrNull(message, "content");
                if (!string.IsNullOrEmpty(content))
                {
                    parts.Add(new UnifiedContentPart(UnifiedPartKind.Text, Text: content));
                }

                if (message.TryGetProperty("tool_calls", out var toolCalls) && toolCalls.ValueKind == JsonValueKind.Array)
                {
                    foreach (var tc in toolCalls.EnumerateArray())
                    {
                        if (tc.ValueKind != JsonValueKind.Object)
                        {
                            continue;
                        }
                        string? id = ProtocolAdapterSupport.GetStringOrNull(tc, "id");
                        string name = string.Empty;
                        string args = "{}";

                        if (tc.TryGetProperty("function", out var fn) && fn.ValueKind == JsonValueKind.Object)
                        {
                            name = ProtocolAdapterSupport.GetStringOrNull(fn, "name") ?? string.Empty;
                            args = ProtocolAdapterSupport.GetStringOrNull(fn, "arguments") ?? "{}";
                        }

                        parts.Add(new UnifiedContentPart(
                            UnifiedPartKind.ToolCall,
                            ToolCallId: id,
                            ToolName: name,
                            ArgumentsJson: args));
                    }
                }
            }
        }

        var usage = ParseUsage(root);
        bool hasTools = parts.Any(static p => p.Kind == UnifiedPartKind.ToolCall);
        string stopReason = ProtocolAdapterSupport.NormalizeStopReason(rawFinish, hasTools);

        return new UnifiedLlmResponse(
            new UnifiedChatMessage("assistant", parts),
            usage,
            stopReason,
            LlmWireProtocol.OpenAiCompletions);
    }

    private static async Task<UnifiedLlmResponse> ParseSseStreamAsync(HttpResponseMessage response, string apiKey, CancellationToken ct)
    {
        await using var stream = await response.Content.ReadAsStreamAsync(ct).ConfigureAwait(false);
        var textBuilder = new StringBuilder();
        var thinkingBuilder = new StringBuilder();
        var toolCalls = new SortedDictionary<int, ToolCallAccumulator>();
        var usage = UnifiedTokenUsage.Zero;
        string? rawFinish = null;
        bool seenValidFrame = false;
        bool seenTerminal = false;

        await foreach (var frame in SseFrameReader.ReadFramesAsync(stream, ct).ConfigureAwait(false))
        {
            if (string.IsNullOrWhiteSpace(frame.Data))
            {
                continue;
            }

            if (string.Equals(frame.Data.Trim(), "[DONE]", StringComparison.Ordinal))
            {
                seenTerminal = true;
                break;
            }

            JsonDocument doc;
            try
            {
                doc = JsonDocument.Parse(frame.Data);
            }
            catch (JsonException ex)
            {
                throw new LlmTransportException(
                    "Invalid JSON payload inside OpenAI Chat Completions SSE frame.",
                    LlmErrorKind.Protocol,
                    rawResponseBody: frame.Data, apiKey: apiKey,
                    innerException: ex);
            }

            using (doc)
            {
                var root = doc.RootElement;
                if (root.ValueKind != JsonValueKind.Object)
                {
                    throw new LlmTransportException(
                        "Unexpected non-object OpenAI SSE frame.",
                        LlmErrorKind.Protocol,
                        rawResponseBody: frame.Data, apiKey: apiKey);
                }

                if (root.TryGetProperty("error", out _))
                {
                    throw ProtocolAdapterSupport.MapHttpError(System.Net.HttpStatusCode.BadRequest, frame.Data, apiKey);
                }

                if (root.TryGetProperty("choices", out var choices) &&
                    choices.ValueKind == JsonValueKind.Array)
                {
                    seenValidFrame = true;
                    if (choices.GetArrayLength() > 0)
                    {
                        var first = choices[0];
                        string? finish = ProtocolAdapterSupport.GetStringOrNull(first, "finish_reason");
                        if (!string.IsNullOrEmpty(finish))
                        {
                            rawFinish = finish;
                            seenTerminal = true;
                        }

                        if (first.TryGetProperty("delta", out var delta) && delta.ValueKind == JsonValueKind.Object)
                        {
                            string? thinkDelta = ProtocolAdapterSupport.GetStringOrNull(delta, "reasoning_content")
                                ?? ProtocolAdapterSupport.GetStringOrNull(delta, "reasoning");
                            if (!string.IsNullOrEmpty(thinkDelta))
                            {
                                thinkingBuilder.Append(thinkDelta);
                            }

                            string? contentDelta = ProtocolAdapterSupport.GetStringOrNull(delta, "content");
                            if (!string.IsNullOrEmpty(contentDelta))
                            {
                                textBuilder.Append(contentDelta);
                            }

                            if (delta.TryGetProperty("tool_calls", out var tcArray) && tcArray.ValueKind == JsonValueKind.Array)
                            {
                                foreach (var tcDelta in tcArray.EnumerateArray())
                                {
                                    int index = ProtocolAdapterSupport.GetIntOrDefault(tcDelta, "index", 0);
                                    if (!toolCalls.TryGetValue(index, out var acc))
                                    {
                                        acc = new ToolCallAccumulator();
                                        toolCalls[index] = acc;
                                    }

                                    string? id = ProtocolAdapterSupport.GetStringOrNull(tcDelta, "id");
                                    if (!string.IsNullOrEmpty(id))
                                    {
                                        acc.Id = id;
                                    }

                                    if (tcDelta.TryGetProperty("function", out var fn) && fn.ValueKind == JsonValueKind.Object)
                                    {
                                        string? name = ProtocolAdapterSupport.GetStringOrNull(fn, "name");
                                        if (!string.IsNullOrEmpty(name) && string.IsNullOrEmpty(acc.Name))
                                        {
                                            acc.Name = name;
                                        }

                                        string? argsDelta = ProtocolAdapterSupport.GetStringOrNull(fn, "arguments");
                                        if (!string.IsNullOrEmpty(argsDelta))
                                        {
                                            acc.Arguments.Append(argsDelta);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                if (root.TryGetProperty("usage", out var usageEl) && usageEl.ValueKind == JsonValueKind.Object)
                {
                    seenValidFrame = true;
                    usage = ParseUsage(root);
                }
            }
        }

        if (!seenValidFrame || !seenTerminal)
        {
            throw new LlmTransportException(
                !seenValidFrame
                    ? "OpenAI Chat Completions stream contained no valid SSE protocol frames."
                    : "OpenAI Chat Completions SSE stream terminated prematurely without finish_reason or [DONE].",
                LlmErrorKind.Protocol,
                isRetryable: true);
        }

        var parts = new List<UnifiedContentPart>();
        if (thinkingBuilder.Length > 0)
        {
            parts.Add(new UnifiedContentPart(UnifiedPartKind.Thinking, Text: thinkingBuilder.ToString()));
        }

        if (textBuilder.Length > 0)
        {
            parts.Add(new UnifiedContentPart(UnifiedPartKind.Text, Text: textBuilder.ToString()));
        }

        foreach (var acc in toolCalls.Values)
        {
            string argsJson = acc.Arguments.Length > 0 ? acc.Arguments.ToString() : "{}";
            parts.Add(new UnifiedContentPart(
                UnifiedPartKind.ToolCall,
                ToolCallId: acc.Id,
                ToolName: acc.Name,
                ArgumentsJson: argsJson));
        }

        bool hasTools = toolCalls.Count > 0;
        string stopReason = ProtocolAdapterSupport.NormalizeStopReason(rawFinish, hasTools);

        return new UnifiedLlmResponse(
            new UnifiedChatMessage("assistant", parts),
            usage,
            stopReason,
            LlmWireProtocol.OpenAiCompletions);
    }

    private static UnifiedTokenUsage ParseUsage(JsonElement root)
    {
        if (!root.TryGetProperty("usage", out var usage) || usage.ValueKind != JsonValueKind.Object)
        {
            return UnifiedTokenUsage.Zero;
        }

        int input = ProtocolAdapterSupport.GetIntOrDefault(usage, "prompt_tokens");
        if (input == 0)
        {
            input = ProtocolAdapterSupport.GetIntOrDefault(usage, "input_tokens");
        }

        int output = ProtocolAdapterSupport.GetIntOrDefault(usage, "completion_tokens");
        if (output == 0)
        {
            output = ProtocolAdapterSupport.GetIntOrDefault(usage, "output_tokens");
        }

        int cached = ProtocolAdapterSupport.GetIntOrDefault(usage, "cache_read_input_tokens");
        if (cached == 0 &&
            usage.TryGetProperty("prompt_tokens_details", out var promptDetails) &&
            promptDetails.ValueKind == JsonValueKind.Object)
        {
            cached = ProtocolAdapterSupport.GetIntOrDefault(promptDetails, "cached_tokens");
        }

        int reasoning = 0;
        if (usage.TryGetProperty("completion_tokens_details", out var compDetails) &&
            compDetails.ValueKind == JsonValueKind.Object)
        {
            reasoning = ProtocolAdapterSupport.GetIntOrDefault(compDetails, "reasoning_tokens");
        }

        return new UnifiedTokenUsage(input, output, cached, reasoning);
    }

    private static bool IsOpenAiReasoningModel(string? modelId)
    {
        if (string.IsNullOrWhiteSpace(modelId))
        {
            return false;
        }

        string m = modelId.Trim();
        return m.StartsWith("o1", StringComparison.OrdinalIgnoreCase)
            || m.StartsWith("o3", StringComparison.OrdinalIgnoreCase)
            || m.StartsWith("o4", StringComparison.OrdinalIgnoreCase)
            || m.StartsWith("gpt-5", StringComparison.OrdinalIgnoreCase);
    }

    private static bool IsThinkingToggleModel(string? modelId)
    {
        if (string.IsNullOrWhiteSpace(modelId))
        {
            return false;
        }

        return modelId.Contains("deepseek", StringComparison.OrdinalIgnoreCase)
            || modelId.Contains("flash", StringComparison.OrdinalIgnoreCase)
            || modelId.Contains("glm", StringComparison.OrdinalIgnoreCase);
    }

    private sealed class ToolCallAccumulator
    {
        public string Id { get; set; } = string.Empty;
        public string Name { get; set; } = string.Empty;
        public StringBuilder Arguments { get; } = new();
    }
}
