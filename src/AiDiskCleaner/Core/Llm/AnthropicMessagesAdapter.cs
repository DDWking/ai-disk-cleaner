using System.IO;
using System.Net.Http;
using System.Text;
using System.Text.Json;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.Core.Llm;

/// <summary>
/// Stateless wire adapter for Anthropic /v1/messages API supporting extended thinking,
/// multi-chunk signature_delta accumulation, redacted_thinking, strict alternating turns,
/// and 3-4 ephemeral prompt cache breakpoints (Block 0, Block 1, and tail checkpoint/message).
/// </summary>
public sealed class AnthropicMessagesAdapter : IUnifiedProtocolAdapter
{
    private const string AnthropicVersion = "2023-06-01";

    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
    };

    public string Name => "AnthropicMessagesAdapter";
    public string DisplayName => "Anthropic Messages Adapter";
    public string ProtocolKey => "anthropic-messages";
    public LlmWireProtocol WireProtocol => LlmWireProtocol.AnthropicMessages;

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
        bool enableThinking = config.EnableThinking &&
                              request.EnableThinking &&
                              options.IncludeThinking &&
                              !options.SuppressThinkingConfiguration;
        int maxTokens = ProtocolAdapterSupport.ResolveMaxTokens(config, request);
        bool useCache = options.IncludePromptCacheControl;

        var payload = new Dictionary<string, object?>
        {
            ["model"] = config.ModelId,
        };

        // Anthropic extended thinking requires budget_tokens >= 1024 AND max_tokens > budget_tokens.
        if (enableThinking && maxTokens > 1024)
        {
            int budgetTokens = Math.Min(4096, Math.Max(1024, maxTokens / 2));
            if (maxTokens <= budgetTokens)
            {
                maxTokens = budgetTokens + 1;
            }

            payload["max_tokens"] = maxTokens;
            payload["thinking"] = new Dictionary<string, object?>
            {
                ["type"] = "enabled",
                ["budget_tokens"] = budgetTokens,
            };
            // Anthropic forbids temperature whenever extended thinking is enabled.
        }
        else
        {
            payload["max_tokens"] = maxTokens;
            if (options.IncludeTemperature)
            {
                payload["temperature"] = 0.2;
            }
        }

        payload["stream"] = effectiveStream;

        // Block 0: system[0] with cache_control (covers canonical tools + system prompt prefix)
        var systemBlock = new Dictionary<string, object?>
        {
            ["type"] = "text",
            ["text"] = request.SystemPromptBlock0 ?? string.Empty,
        };
        if (useCache)
        {
            systemBlock["cache_control"] = CreateEphemeralCacheControl();
        }

        payload["system"] = new object[] { systemBlock };

        if (request.CanonicalToolsBlock0.Count > 0)
        {
            var tools = new List<object>(request.CanonicalToolsBlock0.Count);
            foreach (var tool in request.CanonicalToolsBlock0)
            {
                tools.Add(new Dictionary<string, object?>
                {
                    ["name"] = tool.Name,
                    ["description"] = tool.Description,
                    ["input_schema"] = ProtocolAdapterSupport.ParseJsonElementOrEmptyObject(tool.CanonicalParametersJson),
                });
            }

            payload["tools"] = tools;
        }

        payload["messages"] = BuildMessages(request, translatedHistory, useCache);

        string endpoint = ResolveMessagesEndpoint(config.BaseUrl);
        var httpRequest = new HttpRequestMessage(HttpMethod.Post, endpoint)
        {
            Content = new StringContent(JsonSerializer.Serialize(payload, JsonOptions), Encoding.UTF8, "application/json"),
        };

        if (!string.IsNullOrWhiteSpace(config.ApiKey))
        {
            httpRequest.Headers.TryAddWithoutValidation("x-api-key", config.ApiKey);
        }

        httpRequest.Headers.TryAddWithoutValidation("anthropic-version", AnthropicVersion);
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

        if (options.IncludePromptCacheControl && ProtocolAdapterSupport.ContainsToken(combined, "cache_control"))
        {
            options = options with { IncludePromptCacheControl = false };
            return true;
        }

        if (options.IncludeThinking && ProtocolAdapterSupport.ContainsToken(combined, "thinking"))
        {
            options = options with { IncludeThinking = false };
            return true;
        }

        if (!options.ForceNonStreaming && ProtocolAdapterSupport.ContainsToken(combined, "stream"))
        {
            options = options with { ForceNonStreaming = true };
            return true;
        }

        return false;
    }

    private static string ResolveMessagesEndpoint(string baseUrl)
    {
        string normalized = ProtocolAdapterSupport.NormalizeBaseUrl(baseUrl);
        if (normalized.EndsWith("/v1/messages", StringComparison.OrdinalIgnoreCase) ||
            normalized.EndsWith("/messages", StringComparison.OrdinalIgnoreCase))
        {
            return normalized;
        }

        if (normalized.EndsWith("/v1", StringComparison.OrdinalIgnoreCase))
        {
            return normalized + "/messages";
        }

        return normalized + "/v1/messages";
    }

    private static List<Dictionary<string, object?>> BuildMessages(
        UnifiedLlmRequest request,
        TranslatedHistory translatedHistory,
        bool useCache)
    {
        var history = translatedHistory.Messages;
        int latestCheckpointIdx = -1;
        for (int i = 0; i < history.Count; i++)
        {
            if (history[i].IsCompactionCheckpoint)
            {
                latestCheckpointIdx = i;
            }
        }

        int tailTargetIdx = history.Count - 1;
        // Budget: Block 0 (1) + Block 1 (1) + up to 2 breakpoints in Block 2 (latest checkpoint + final message) <= 4 total.
        bool hasBlock1 = !string.IsNullOrEmpty(request.ImmutableSnapshotBlock1);

        var wireMessages = new List<Dictionary<string, object?>>();

        if (hasBlock1)
        {
            var block1Content = new List<Dictionary<string, object?>>();
            var block1Part = new Dictionary<string, object?>
            {
                ["type"] = "text",
                ["text"] = request.ImmutableSnapshotBlock1,
            };
            if (useCache)
            {
                block1Part["cache_control"] = CreateEphemeralCacheControl();
            }

            block1Content.Add(block1Part);
            wireMessages.Add(new Dictionary<string, object?>
            {
                ["role"] = "user",
                ["content"] = block1Content,
            });
        }

        for (int i = 0; i < history.Count; i++)
        {
            var msg = history[i];
            string wireRole = MessageTranslator.IsAssistantMessage(msg) ? "assistant" : "user";
            var contentBlocks = ConvertMessageToBlocks(msg);
            if (contentBlocks.Count == 0)
            {
                continue;
            }

            bool applyCacheControl = useCache && (i == latestCheckpointIdx || i == tailTargetIdx);
            if (applyCacheControl)
            {
                AttachCacheControlToLastCacheableBlock(contentBlocks);
            }

            if (wireMessages.Count > 0 &&
                string.Equals((string?)wireMessages[^1]["role"], wireRole, StringComparison.Ordinal))
            {
                // Maintain strict alternating user/assistant roles by appending into the prior same-role
                // message without mutating Block 1's own content[0] block.
                var existingBlocks = (List<Dictionary<string, object?>>)wireMessages[^1]["content"]!;
                existingBlocks.AddRange(contentBlocks);
            }
            else
            {
                wireMessages.Add(new Dictionary<string, object?>
                {
                    ["role"] = wireRole,
                    ["content"] = contentBlocks,
                });
            }
        }

        return wireMessages;
    }

    private static List<Dictionary<string, object?>> ConvertMessageToBlocks(UnifiedChatMessage msg)
    {
        var blocks = new List<Dictionary<string, object?>>(msg.Parts.Count);
        bool isAssistant = MessageTranslator.IsAssistantMessage(msg);

        foreach (var part in msg.Parts)
        {
            switch (part.Kind)
            {
                case UnifiedPartKind.Thinking:
                    if (!isAssistant)
                    {
                        break;
                    }

                    if (part.IsRedactedThinking && !string.IsNullOrEmpty(part.Signature))
                    {
                        blocks.Add(new Dictionary<string, object?>
                        {
                            ["type"] = "redacted_thinking",
                            ["data"] = part.Signature,
                        });
                    }
                    else if (!string.IsNullOrEmpty(part.Signature))
                    {
                        blocks.Add(new Dictionary<string, object?>
                        {
                            ["type"] = "thinking",
                            ["thinking"] = part.Text ?? string.Empty,
                            ["signature"] = part.Signature,
                        });
                    }

                    break;

                case UnifiedPartKind.Text:
                    if (!string.IsNullOrEmpty(part.Text))
                    {
                        blocks.Add(new Dictionary<string, object?>
                        {
                            ["type"] = "text",
                            ["text"] = part.Text,
                        });
                    }

                    break;

                case UnifiedPartKind.ToolCall:
                    blocks.Add(new Dictionary<string, object?>
                    {
                        ["type"] = "tool_use",
                        ["id"] = part.ToolCallId ?? string.Empty,
                        ["name"] = part.ToolName ?? string.Empty,
                        ["input"] = ProtocolAdapterSupport.ParseJsonElementOrEmptyObject(part.ArgumentsJson),
                    });
                    break;

                case UnifiedPartKind.ToolResult:
                {
                    var resultBlock = new Dictionary<string, object?>
                    {
                        ["type"] = "tool_result",
                        ["tool_use_id"] = part.ToolCallId ?? string.Empty,
                        ["content"] = part.Text ?? string.Empty,
                    };
                    if (part.IsToolError)
                    {
                        resultBlock["is_error"] = true;
                    }

                    blocks.Add(resultBlock);
                    break;
                }
            }
        }

        return blocks;
    }

    private static void AttachCacheControlToLastCacheableBlock(List<Dictionary<string, object?>> blocks)
    {
        // Anthropic prohibits cache_control on thinking / redacted_thinking blocks.
        for (int i = blocks.Count - 1; i >= 0; i--)
        {
            string? blockType = blocks[i].TryGetValue("type", out var t) ? t as string : null;
            if (blockType is "text" or "tool_use" or "tool_result")
            {
                blocks[i]["cache_control"] = CreateEphemeralCacheControl();
                return;
            }
        }
    }

    private static Dictionary<string, object?> CreateEphemeralCacheControl()
        => new() { ["type"] = "ephemeral" };

    private static UnifiedLlmResponse ParseJsonBody(string body, string apiKey)
    {
        using var doc = JsonDocument.Parse(body);
        var root = doc.RootElement;
        if (root.TryGetProperty("type", out var rootType) &&
            string.Equals(rootType.GetString(), "error", StringComparison.Ordinal))
        {
            throw ProtocolAdapterSupport.MapHttpError(System.Net.HttpStatusCode.BadRequest, body, apiKey);
        }

        if (!root.TryGetProperty("content", out var content) || content.ValueKind != JsonValueKind.Array)
        {
            throw new LlmTransportException(
                "Invalid Anthropic Messages JSON response: missing 'content' array.",
                LlmErrorKind.Protocol,
                rawResponseBody: body, apiKey: apiKey);
        }

        var parts = new List<UnifiedContentPart>();
        {
            foreach (var block in content.EnumerateArray())
            {
                string? type = ProtocolAdapterSupport.GetStringOrNull(block, "type");
                switch (type)
                {
                    case "thinking":
                        parts.Add(new UnifiedContentPart(
                            UnifiedPartKind.Thinking,
                            Text: ProtocolAdapterSupport.GetStringOrNull(block, "thinking") ?? string.Empty,
                            Signature: ProtocolAdapterSupport.GetStringOrNull(block, "signature")));
                        break;

                    case "redacted_thinking":
                        parts.Add(new UnifiedContentPart(
                            UnifiedPartKind.Thinking,
                            Signature: ProtocolAdapterSupport.GetStringOrNull(block, "data"),
                            IsRedactedThinking: true));
                        break;

                    case "text":
                        string text = ProtocolAdapterSupport.GetStringOrNull(block, "text") ?? string.Empty;
                        if (!string.IsNullOrEmpty(text))
                        {
                            parts.Add(new UnifiedContentPart(UnifiedPartKind.Text, Text: text));
                        }

                        break;

                    case "tool_use":
                        string argsJson = block.TryGetProperty("input", out var inputEl)
                            ? inputEl.GetRawText()
                            : "{}";
                        parts.Add(new UnifiedContentPart(
                            UnifiedPartKind.ToolCall,
                            ToolCallId: ProtocolAdapterSupport.GetStringOrNull(block, "id"),
                            ToolName: ProtocolAdapterSupport.GetStringOrNull(block, "name"),
                            ArgumentsJson: argsJson));
                        break;
                }
            }
        }

        var usage = ParseUsageObject(root, "usage");
        string? rawStop = ProtocolAdapterSupport.GetStringOrNull(root, "stop_reason");
        bool hasTools = parts.Any(static p => p.Kind == UnifiedPartKind.ToolCall);
        string stopReason = ProtocolAdapterSupport.NormalizeStopReason(rawStop, hasTools);

        return new UnifiedLlmResponse(
            new UnifiedChatMessage("assistant", parts),
            usage,
            stopReason,
            LlmWireProtocol.AnthropicMessages);
    }

    private static async Task<UnifiedLlmResponse> ParseSseStreamAsync(HttpResponseMessage response, string apiKey, CancellationToken ct)
    {
        await using var stream = await response.Content.ReadAsStreamAsync(ct).ConfigureAwait(false);
        var blocks = new SortedDictionary<int, AnthropicBlockAccumulator>();
        int inputTokens = 0;
        int outputTokens = 0;
        int cachedInputTokens = 0;
        string? rawStop = null;
        bool seenValidEvent = false;
        bool seenTerminal = false;
        bool stopStream = false;

        await foreach (var frame in SseFrameReader.ReadFramesAsync(stream, ct).ConfigureAwait(false))
        {
            if (string.IsNullOrWhiteSpace(frame.Data))
            {
                continue;
            }

            JsonDocument doc;
            try
            {
                doc = JsonDocument.Parse(frame.Data);
            }
            catch (JsonException ex)
            {
                throw new LlmTransportException(
                    "Invalid JSON in Anthropic Messages SSE stream.",
                    LlmErrorKind.Protocol,
                    rawResponseBody: frame.Data, apiKey: apiKey,
                    innerException: ex);
            }

            using (doc)
            {
                var root = doc.RootElement;
                string eventType = frame.EventType
                    ?? ProtocolAdapterSupport.GetStringOrNull(root, "type")
                    ?? string.Empty;

                if (string.Equals(eventType, "error", StringComparison.Ordinal))
                {
                    throw ProtocolAdapterSupport.MapHttpError(System.Net.HttpStatusCode.BadRequest, frame.Data, apiKey);
                }

                switch (eventType)
                {
                    case "message_start":
                        seenValidEvent = true;
                        if (root.TryGetProperty("message", out var msgObj) && msgObj.ValueKind == JsonValueKind.Object)
                        {
                            var startUsage = ParseUsageObject(msgObj, "usage");
                            inputTokens = Math.Max(inputTokens, startUsage.InputTokens);
                            outputTokens = Math.Max(outputTokens, startUsage.OutputTokens);
                            cachedInputTokens = Math.Max(cachedInputTokens, startUsage.CachedInputTokens);
                        }

                        break;

                    case "content_block_start":
                        seenValidEvent = true;
                        {
                            int index = ProtocolAdapterSupport.GetIntOrDefault(root, "index", blocks.Count);
                            if (root.TryGetProperty("content_block", out var cb) && cb.ValueKind == JsonValueKind.Object)
                            {
                                string blockType = ProtocolAdapterSupport.GetStringOrNull(cb, "type") ?? "text";
                                var acc = new AnthropicBlockAccumulator { BlockType = blockType };

                                switch (blockType)
                                {
                                    case "text":
                                        string? initialText = ProtocolAdapterSupport.GetStringOrNull(cb, "text");
                                        if (!string.IsNullOrEmpty(initialText))
                                        {
                                            acc.Text.Append(initialText);
                                        }

                                        break;

                                    case "thinking":
                                        string? initialThink = ProtocolAdapterSupport.GetStringOrNull(cb, "thinking");
                                        if (!string.IsNullOrEmpty(initialThink))
                                        {
                                            acc.Text.Append(initialThink);
                                        }

                                        string? initialSig = ProtocolAdapterSupport.GetStringOrNull(cb, "signature");
                                        if (!string.IsNullOrEmpty(initialSig))
                                        {
                                            acc.Signature.Append(initialSig);
                                        }

                                        break;

                                    case "redacted_thinking":
                                        string? data = ProtocolAdapterSupport.GetStringOrNull(cb, "data");
                                        if (!string.IsNullOrEmpty(data))
                                        {
                                            acc.Signature.Append(data);
                                        }

                                        break;

                                    case "tool_use":
                                        acc.ToolCallId = ProtocolAdapterSupport.GetStringOrNull(cb, "id");
                                        acc.ToolName = ProtocolAdapterSupport.GetStringOrNull(cb, "name");
                                        if (cb.TryGetProperty("input", out var inputObj) &&
                                            inputObj.ValueKind == JsonValueKind.Object &&
                                            inputObj.EnumerateObject().Any())
                                        {
                                            acc.InitialToolInputJson = inputObj.GetRawText();
                                        }

                                        break;
                                }

                                blocks[index] = acc;
                            }

                            break;
                        }

                    case "content_block_delta":
                        seenValidEvent = true;
                        {
                            int index = ProtocolAdapterSupport.GetIntOrDefault(root, "index", 0);
                            if (!blocks.TryGetValue(index, out var acc))
                            {
                                acc = new AnthropicBlockAccumulator { BlockType = "text" };
                                blocks[index] = acc;
                            }

                            if (root.TryGetProperty("delta", out var delta) && delta.ValueKind == JsonValueKind.Object)
                            {
                                string? deltaType = ProtocolAdapterSupport.GetStringOrNull(delta, "type");
                                switch (deltaType)
                                {
                                    case "text_delta":
                                        acc.Text.Append(ProtocolAdapterSupport.GetStringOrNull(delta, "text"));
                                        break;
                                    case "thinking_delta":
                                        acc.Text.Append(ProtocolAdapterSupport.GetStringOrNull(delta, "thinking"));
                                        break;
                                    case "signature_delta":
                                        acc.Signature.Append(ProtocolAdapterSupport.GetStringOrNull(delta, "signature"));
                                        break;
                                    case "input_json_delta":
                                        acc.Arguments.Append(ProtocolAdapterSupport.GetStringOrNull(delta, "partial_json"));
                                        break;
                                }
                            }

                            break;
                        }

                    case "content_block_stop":
                        seenValidEvent = true;
                        break;

                    case "message_delta":
                        seenValidEvent = true;
                        if (root.TryGetProperty("delta", out var msgDelta) && msgDelta.ValueKind == JsonValueKind.Object)
                        {
                            string? stop = ProtocolAdapterSupport.GetStringOrNull(msgDelta, "stop_reason");
                            if (!string.IsNullOrEmpty(stop))
                            {
                                rawStop = stop;
                                seenTerminal = true;
                            }
                        }

                        var deltaUsage = ParseUsageObject(root, "usage");
                        if (deltaUsage.InputTokens > 0)
                        {
                            inputTokens = Math.Max(inputTokens, deltaUsage.InputTokens);
                        }

                        if (deltaUsage.OutputTokens > 0)
                        {
                            outputTokens = deltaUsage.OutputTokens;
                        }

                        if (deltaUsage.CachedInputTokens > 0)
                        {
                            cachedInputTokens = Math.Max(cachedInputTokens, deltaUsage.CachedInputTokens);
                        }

                        break;

                    case "message_stop":
                        seenValidEvent = true;
                        seenTerminal = true;
                        stopStream = true;
                        break;
                }
            }

            if (stopStream)
            {
                break;
            }
        }

        if (!seenValidEvent || !seenTerminal)
        {
            throw new LlmTransportException(
                !seenValidEvent
                    ? "Anthropic Messages stream contained no valid SSE events."
                    : "Anthropic Messages SSE stream terminated prematurely without message_stop.",
                LlmErrorKind.Protocol,
                isRetryable: true);
        }

        var parts = new List<UnifiedContentPart>(blocks.Count);
        foreach (var acc in blocks.Values)
        {
            switch (acc.BlockType)
            {
                case "thinking":
                    parts.Add(new UnifiedContentPart(
                        UnifiedPartKind.Thinking,
                        Text: acc.Text.ToString(),
                        Signature: acc.Signature.Length > 0 ? acc.Signature.ToString() : null));
                    break;

                case "redacted_thinking":
                    parts.Add(new UnifiedContentPart(
                        UnifiedPartKind.Thinking,
                        Signature: acc.Signature.Length > 0 ? acc.Signature.ToString() : null,
                        IsRedactedThinking: true));
                    break;

                case "tool_use":
                    string argsJson = acc.Arguments.Length > 0
                        ? acc.Arguments.ToString()
                        : (acc.InitialToolInputJson ?? "{}");
                    parts.Add(new UnifiedContentPart(
                        UnifiedPartKind.ToolCall,
                        ToolCallId: acc.ToolCallId,
                        ToolName: acc.ToolName,
                        ArgumentsJson: argsJson));
                    break;

                default:
                    if (acc.Text.Length > 0)
                    {
                        parts.Add(new UnifiedContentPart(UnifiedPartKind.Text, Text: acc.Text.ToString()));
                    }

                    break;
            }
        }

        bool hasTools = parts.Any(static p => p.Kind == UnifiedPartKind.ToolCall);
        string stopReason = ProtocolAdapterSupport.NormalizeStopReason(rawStop, hasTools);

        return new UnifiedLlmResponse(
            new UnifiedChatMessage("assistant", parts),
            new UnifiedTokenUsage(inputTokens, outputTokens, cachedInputTokens),
            stopReason,
            LlmWireProtocol.AnthropicMessages);
    }

    private static UnifiedTokenUsage ParseUsageObject(JsonElement parent, string propertyName)
    {
        if (!parent.TryGetProperty(propertyName, out var usage) || usage.ValueKind != JsonValueKind.Object)
        {
            return UnifiedTokenUsage.Zero;
        }

        int freshInput = ProtocolAdapterSupport.GetIntOrDefault(usage, "input_tokens");
        int cacheRead = ProtocolAdapterSupport.GetIntOrDefault(usage, "cache_read_input_tokens");
        int cacheCreate = ProtocolAdapterSupport.GetIntOrDefault(usage, "cache_creation_input_tokens");
        int totalInput = freshInput + cacheRead + cacheCreate;
        int output = ProtocolAdapterSupport.GetIntOrDefault(usage, "output_tokens");
        return new UnifiedTokenUsage(totalInput, output, cacheRead);
    }

    private sealed class AnthropicBlockAccumulator
    {
        public string BlockType { get; set; } = "text";
        public string? ToolCallId { get; set; }
        public string? ToolName { get; set; }
        public string? InitialToolInputJson { get; set; }
        public StringBuilder Text { get; } = new();
        public StringBuilder Signature { get; } = new();
        public StringBuilder Arguments { get; } = new();
    }
}
