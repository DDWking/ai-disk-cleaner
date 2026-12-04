using System.IO;
using System.Net.Http;
using System.Text;
using System.Text.Json;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.Core.Llm;

/// <summary>
/// Stateless wire adapter for OpenAI /responses API with store:false,
/// encrypted_content reasoning replay, and dual call_id + item_id preservation.
/// </summary>
public sealed class OpenAiResponsesAdapter : IUnifiedProtocolAdapter
{
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
    };

    public string Name => "OpenAiResponsesAdapter";
    public string DisplayName => "OpenAI Responses Adapter";
    public string ProtocolKey => "openai-responses";
    public LlmWireProtocol WireProtocol => LlmWireProtocol.OpenAiResponses;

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

        var inputItems = BuildInputItems(request, translatedHistory);

        var payload = new Dictionary<string, object?>
        {
            ["model"] = config.ModelId,
            ["store"] = false,
            ["instructions"] = request.SystemPromptBlock0 ?? string.Empty,
            ["input"] = inputItems,
            ["max_output_tokens"] = maxTokens,
            ["stream"] = effectiveStream,
            // store:false continuations need the opaque reasoning even for low/default effort.
            ["include"] = new[] { "reasoning.encrypted_content" },
        };

        if (!options.SuppressThinkingConfiguration && enableThinking)
        {
            if (options.IncludeReasoningEffort)
            {
                payload["reasoning"] = new Dictionary<string, object?>
                {
                    ["effort"] = options.ReasoningEffortOverride ?? config.ReasoningEffort ?? "medium",
                    ["summary"] = "auto",
                };
            }
        }
        else if (options.ReasoningEffortOverride is not null && options.IncludeReasoningEffort)
        {
            payload["reasoning"] = new Dictionary<string, object?>
            {
                ["effort"] = options.ReasoningEffortOverride,
            };
        }
        else if (!options.SuppressThinkingConfiguration &&
                 !enableThinking &&
                 options.IncludeReasoningEffort &&
                 ShouldSendLowEffortWhenThinkingDisabled(config.ModelId))
        {
            payload["reasoning"] = new Dictionary<string, object?>
            {
                ["effort"] = "low",
            };
        }

        if (request.CanonicalToolsBlock0.Count > 0)
        {
            var tools = new List<object>(request.CanonicalToolsBlock0.Count);
            foreach (var tool in request.CanonicalToolsBlock0)
            {
                tools.Add(new Dictionary<string, object?>
                {
                    ["type"] = "function",
                    ["name"] = tool.Name,
                    ["description"] = tool.Description,
                    ["parameters"] = ProtocolAdapterSupport.ParseJsonElementOrEmptyObject(tool.CanonicalParametersJson),
                });
            }

            payload["tools"] = tools;
        }

        string endpoint = ProtocolAdapterSupport.AppendSegmentIfMissing(config.BaseUrl, "responses");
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

        if (options.ReasoningEffortOverride is null && options.IncludeReasoningEffort && ProtocolAdapterSupport.ContainsToken(combined, "reasoning"))
        {
            options = options with { IncludeReasoningEffort = false };
            return true;
        }

        if (!options.ForceNonStreaming && ProtocolAdapterSupport.ContainsToken(combined, "stream"))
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

    private static List<Dictionary<string, object?>> BuildInputItems(
        UnifiedLlmRequest request,
        TranslatedHistory translatedHistory)
    {
        var items = new List<Dictionary<string, object?>>();

        if (!string.IsNullOrEmpty(request.ImmutableSnapshotBlock1))
        {
            items.Add(new Dictionary<string, object?>
            {
                ["role"] = "user",
                ["content"] = request.ImmutableSnapshotBlock1,
            });
        }

        foreach (var msg in translatedHistory.Messages)
        {
            if (MessageTranslator.IsToolResultTurn(msg))
            {
                foreach (var part in msg.Parts)
                {
                    if (part.Kind != UnifiedPartKind.ToolResult)
                    {
                        continue;
                    }

                    items.Add(new Dictionary<string, object?>
                    {
                        ["type"] = "function_call_output",
                        ["call_id"] = part.ToolCallId ?? string.Empty,
                        ["output"] = part.Text ?? string.Empty,
                    });
                }

                continue;
            }

            if (MessageTranslator.IsAssistantMessage(msg))
            {
                var pendingText = new StringBuilder();
                string? pendingMsgItemId = null;

                foreach (var part in msg.Parts)
                {
                    switch (part.Kind)
                    {
                        case UnifiedPartKind.Thinking:
                            FlushAssistantMessageText(items, pendingText, ref pendingMsgItemId);
                            if (!string.IsNullOrEmpty(part.EncryptedContent))
                            {
                                var reasoningItem = new Dictionary<string, object?>
                                {
                                    ["type"] = "reasoning",
                                };
                                if (!string.IsNullOrEmpty(part.ItemId))
                                {
                                    reasoningItem["id"] = part.ItemId;
                                }

                                reasoningItem["encrypted_content"] = part.EncryptedContent;
                                reasoningItem["summary"] = string.IsNullOrEmpty(part.Text)
                                    ? Array.Empty<object>()
                                    : new object[]
                                    {
                                        new Dictionary<string, object?>
                                        {
                                            ["type"] = "summary_text",
                                            ["text"] = part.Text,
                                        },
                                    };
                                items.Add(reasoningItem);
                            }

                            break;

                        case UnifiedPartKind.Text:
                            if (!string.IsNullOrEmpty(part.Text))
                            {
                                pendingText.Append(part.Text);
                                pendingMsgItemId ??= part.ItemId;
                            }

                            break;

                        case UnifiedPartKind.ToolCall:
                            FlushAssistantMessageText(items, pendingText, ref pendingMsgItemId);
                            var callItem = new Dictionary<string, object?>
                            {
                                ["type"] = "function_call",
                            };
                            if (!string.IsNullOrEmpty(part.ItemId))
                            {
                                callItem["id"] = part.ItemId;
                            }

                            callItem["call_id"] = part.ToolCallId ?? string.Empty;
                            callItem["name"] = part.ToolName ?? string.Empty;
                            callItem["arguments"] = string.IsNullOrWhiteSpace(part.ArgumentsJson) ? "{}" : part.ArgumentsJson;
                            items.Add(callItem);
                            break;
                    }
                }

                FlushAssistantMessageText(items, pendingText, ref pendingMsgItemId);
                continue;
            }

            var userBuilder = new StringBuilder();
            foreach (var part in msg.Parts)
            {
                if (part.Kind is UnifiedPartKind.Text or UnifiedPartKind.Thinking && !string.IsNullOrEmpty(part.Text))
                {
                    userBuilder.Append(part.Text);
                }
            }

            items.Add(new Dictionary<string, object?>
            {
                ["role"] = msg.Role.ToLowerInvariant(),
                ["content"] = userBuilder.ToString(),
            });
        }

        return items;
    }

    private static void FlushAssistantMessageText(
        List<Dictionary<string, object?>> items,
        StringBuilder pendingText,
        ref string? pendingMsgItemId)
    {
        if (pendingText.Length == 0)
        {
            return;
        }

        var msgItem = new Dictionary<string, object?>
        {
            ["type"] = "message",
            ["role"] = "assistant",
        };
        if (!string.IsNullOrEmpty(pendingMsgItemId))
        {
            msgItem["id"] = pendingMsgItemId;
        }

        msgItem["content"] = new object[]
        {
            new Dictionary<string, object?>
            {
                ["type"] = "output_text",
                ["text"] = pendingText.ToString(),
            },
        };
        items.Add(msgItem);
        pendingText.Clear();
        pendingMsgItemId = null;
    }

    private static UnifiedLlmResponse ParseJsonBody(string body, string apiKey)
    {
        using var doc = JsonDocument.Parse(body);
        var root = doc.RootElement;
        if (root.TryGetProperty("error", out var err) && err.ValueKind != JsonValueKind.Null)
        {
            throw ProtocolAdapterSupport.MapHttpError(System.Net.HttpStatusCode.BadRequest, body, apiKey);
        }

        if (!root.TryGetProperty("output", out _) && !root.TryGetProperty("status", out _))
        {
            throw new LlmTransportException(
                "Invalid OpenAI Responses JSON payload: missing 'output' and 'status'.",
                LlmErrorKind.Protocol,
                rawResponseBody: body, apiKey: apiKey);
        }

        var parts = ParseOutputArray(root);
        var usage = ParseUsage(root);
        string? status = ProtocolAdapterSupport.GetStringOrNull(root, "status");
        bool hasTools = parts.Any(static p => p.Kind == UnifiedPartKind.ToolCall);
        string stopReason = ProtocolAdapterSupport.NormalizeStopReason(status, hasTools);

        return new UnifiedLlmResponse(
            new UnifiedChatMessage("assistant", parts),
            usage,
            stopReason,
            LlmWireProtocol.OpenAiResponses);
    }

    private static async Task<UnifiedLlmResponse> ParseSseStreamAsync(HttpResponseMessage response, string apiKey, CancellationToken ct)
    {
        await using var stream = await response.Content.ReadAsStreamAsync(ct).ConfigureAwait(false);
        var outputs = new SortedDictionary<int, OutputItemAccumulator>();
        var usage = UnifiedTokenUsage.Zero;
        string? finalStatus = null;
        bool seenValidEvent = false;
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
                    "Invalid JSON payload in OpenAI Responses SSE stream.",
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

                if (string.Equals(eventType, "error", StringComparison.Ordinal) ||
                    string.Equals(eventType, "response.failed", StringComparison.Ordinal))
                {
                    throw ProtocolAdapterSupport.MapHttpError(System.Net.HttpStatusCode.BadRequest, frame.Data, apiKey);
                }

                switch (eventType)
                {
                    case "response.output_item.added":
                        seenValidEvent = true;
                        {
                            int outputIndex = ProtocolAdapterSupport.GetIntOrDefault(root, "output_index", outputs.Count);
                            if (root.TryGetProperty("item", out var item) && item.ValueKind == JsonValueKind.Object)
                            {
                                var acc = GetOrCreateAccumulator(outputs, outputIndex);
                                ApplyItemSnapshot(acc, item);
                            }

                            break;
                        }

                    case "response.output_text.delta":
                        seenValidEvent = true;
                        {
                            int outputIndex = ProtocolAdapterSupport.GetIntOrDefault(root, "output_index", 0);
                            var acc = GetOrCreateAccumulator(outputs, outputIndex, defaultKind: "message");
                            string? delta = ProtocolAdapterSupport.GetStringOrNull(root, "delta");
                            if (!string.IsNullOrEmpty(delta))
                            {
                                acc.Text.Append(delta);
                            }

                            break;
                        }

                    case "response.reasoning_summary_text.delta":
                        seenValidEvent = true;
                        {
                            int outputIndex = ProtocolAdapterSupport.GetIntOrDefault(root, "output_index", 0);
                            var acc = GetOrCreateAccumulator(outputs, outputIndex, defaultKind: "reasoning");
                            string? delta = ProtocolAdapterSupport.GetStringOrNull(root, "delta");
                            if (!string.IsNullOrEmpty(delta))
                            {
                                acc.Text.Append(delta);
                            }

                            break;
                        }

                    case "response.function_call_arguments.delta":
                        seenValidEvent = true;
                        {
                            int outputIndex = ProtocolAdapterSupport.GetIntOrDefault(root, "output_index", 0);
                            var acc = GetOrCreateAccumulator(outputs, outputIndex, defaultKind: "function_call");
                            string? delta = ProtocolAdapterSupport.GetStringOrNull(root, "delta");
                            if (!string.IsNullOrEmpty(delta))
                            {
                                acc.Arguments.Append(delta);
                            }

                            break;
                        }

                    case "response.output_item.done":
                        seenValidEvent = true;
                        {
                            int outputIndex = ProtocolAdapterSupport.GetIntOrDefault(root, "output_index", 0);
                            if (root.TryGetProperty("item", out var item) && item.ValueKind == JsonValueKind.Object)
                            {
                                var acc = GetOrCreateAccumulator(outputs, outputIndex);
                                ApplyItemSnapshot(acc, item);
                            }

                            break;
                        }

                    case "response.completed":
                    case "response.incomplete":
                    case "response.done":
                        seenValidEvent = true;
                        seenTerminal = true;
                        {
                            var responseObj = root.TryGetProperty("response", out var r) && r.ValueKind == JsonValueKind.Object
                                ? r
                                : root;

                            finalStatus = ProtocolAdapterSupport.GetStringOrNull(responseObj, "status") ?? finalStatus;
                            var parsedUsage = ParseUsage(responseObj);
                            if (parsedUsage == UnifiedTokenUsage.Zero && root.TryGetProperty("response", out _))
                            {
                                parsedUsage = ParseUsage(root);
                            }

                            usage = parsedUsage;

                            if (responseObj.TryGetProperty("output", out var output) && output.ValueKind == JsonValueKind.Array)
                            {
                                int index = 0;
                                foreach (var item in output.EnumerateArray())
                                {
                                    if (item.ValueKind == JsonValueKind.Object)
                                        ApplyItemSnapshot(GetOrCreateAccumulator(outputs, index), item);
                                    index++;
                                }
                            }

                            break;
                        }
                }
            }

            if (seenTerminal)
            {
                break;
            }
        }

        if (!seenValidEvent || !seenTerminal)
        {
            throw new LlmTransportException(
                !seenValidEvent
                    ? "OpenAI Responses stream contained no recognized protocol events."
                    : "OpenAI Responses SSE stream terminated prematurely without response.completed.",
                LlmErrorKind.Protocol,
                isRetryable: true);
        }

        var parts = new List<UnifiedContentPart>(outputs.Count);
        foreach (var acc in outputs.Values)
        {
            switch (acc.ItemType)
            {
                case "reasoning":
                    parts.Add(new UnifiedContentPart(
                        UnifiedPartKind.Thinking,
                        Text: acc.Text.ToString(),
                        EncryptedContent: acc.EncryptedContent,
                        ItemId: acc.ItemId));
                    break;
                case "function_call":
                    parts.Add(new UnifiedContentPart(
                        UnifiedPartKind.ToolCall,
                        ToolCallId: acc.CallId,
                        ItemId: acc.ItemId,
                        ToolName: acc.Name,
                        ArgumentsJson: acc.Arguments.Length > 0 ? acc.Arguments.ToString() : "{}"));
                    break;
                default:
                    if (acc.Text.Length > 0)
                    {
                        parts.Add(new UnifiedContentPart(
                            UnifiedPartKind.Text,
                            Text: acc.Text.ToString(),
                            ItemId: acc.ItemId));
                    }

                    break;
            }
        }

        bool hasTools = parts.Any(static p => p.Kind == UnifiedPartKind.ToolCall);
        string stopReason = ProtocolAdapterSupport.NormalizeStopReason(finalStatus, hasTools);

        return new UnifiedLlmResponse(
            new UnifiedChatMessage("assistant", parts),
            usage,
            stopReason,
            LlmWireProtocol.OpenAiResponses);
    }

    private static List<UnifiedContentPart> ParseOutputArray(JsonElement responseObj)
    {
        var parts = new List<UnifiedContentPart>();
        if (!responseObj.TryGetProperty("output", out var outputArray) || outputArray.ValueKind != JsonValueKind.Array)
        {
            return parts;
        }

        foreach (var item in outputArray.EnumerateArray())
        {
            if (item.ValueKind != JsonValueKind.Object)
            {
                continue;
            }

            string? type = ProtocolAdapterSupport.GetStringOrNull(item, "type");
            string? itemId = ProtocolAdapterSupport.GetStringOrNull(item, "id");

            switch (type)
            {
                case "reasoning":
                {
                    string? encrypted = ProtocolAdapterSupport.GetStringOrNull(item, "encrypted_content");
                    string summaryText = ExtractReasoningSummary(item);
                    parts.Add(new UnifiedContentPart(
                        UnifiedPartKind.Thinking,
                        Text: summaryText,
                        EncryptedContent: encrypted,
                        ItemId: itemId));
                    break;
                }

                case "function_call":
                {
                    string? callId = ProtocolAdapterSupport.GetStringOrNull(item, "call_id");
                    string? name = ProtocolAdapterSupport.GetStringOrNull(item, "name");
                    string args = ProtocolAdapterSupport.GetStringOrNull(item, "arguments") ?? "{}";
                    parts.Add(new UnifiedContentPart(
                        UnifiedPartKind.ToolCall,
                        ToolCallId: callId,
                        ItemId: itemId,
                        ToolName: name,
                        ArgumentsJson: args));
                    break;
                }

                case "message":
                {
                    string text = ExtractMessageOutputText(item);
                    if (!string.IsNullOrEmpty(text))
                    {
                        parts.Add(new UnifiedContentPart(
                            UnifiedPartKind.Text,
                            Text: text,
                            ItemId: itemId));
                    }

                    break;
                }
            }
        }

        return parts;
    }

    private static void ApplyItemSnapshot(OutputItemAccumulator acc, JsonElement item)
    {
        string? type = ProtocolAdapterSupport.GetStringOrNull(item, "type");
        if (!string.IsNullOrEmpty(type))
        {
            acc.ItemType = type;
        }

        string? id = ProtocolAdapterSupport.GetStringOrNull(item, "id");
        if (!string.IsNullOrEmpty(id))
        {
            acc.ItemId = id;
        }

        switch (acc.ItemType)
        {
            case "reasoning":
            {
                string? encrypted = ProtocolAdapterSupport.GetStringOrNull(item, "encrypted_content");
                if (!string.IsNullOrEmpty(encrypted))
                {
                    acc.EncryptedContent = encrypted;
                }

                string summary = ExtractReasoningSummary(item);
                if (!string.IsNullOrEmpty(summary))
                    acc.Text.Clear().Append(summary);

                break;
            }

            case "function_call":
            {
                string? callId = ProtocolAdapterSupport.GetStringOrNull(item, "call_id");
                if (!string.IsNullOrEmpty(callId))
                {
                    acc.CallId = callId;
                }

                string? name = ProtocolAdapterSupport.GetStringOrNull(item, "name");
                if (!string.IsNullOrEmpty(name))
                {
                    acc.Name = name;
                }

                string? args = ProtocolAdapterSupport.GetStringOrNull(item, "arguments");
                if (!string.IsNullOrEmpty(args))
                {
                    acc.Arguments.Clear().Append(args);
                }

                break;
            }

            case "message":
            {
                string text = ExtractMessageOutputText(item);
                if (!string.IsNullOrEmpty(text))
                    acc.Text.Clear().Append(text);

                break;
            }
        }
    }

    private static string ExtractReasoningSummary(JsonElement item)
    {
        if (!item.TryGetProperty("summary", out var summary) || summary.ValueKind != JsonValueKind.Array)
        {
            return string.Empty;
        }

        var sb = new StringBuilder();
        foreach (var entry in summary.EnumerateArray())
        {
            string? text = ProtocolAdapterSupport.GetStringOrNull(entry, "text");
            if (!string.IsNullOrEmpty(text))
            {
                sb.Append(text);
            }
        }

        return sb.ToString();
    }

    private static string ExtractMessageOutputText(JsonElement item)
    {
        if (!item.TryGetProperty("content", out var content) || content.ValueKind != JsonValueKind.Array)
        {
            return string.Empty;
        }

        var sb = new StringBuilder();
        foreach (var entry in content.EnumerateArray())
        {
            string? text = ProtocolAdapterSupport.GetStringOrNull(entry, "text");
            if (!string.IsNullOrEmpty(text))
            {
                sb.Append(text);
            }
        }

        return sb.ToString();
    }

    private static UnifiedTokenUsage ParseUsage(JsonElement root)
    {
        if (!root.TryGetProperty("usage", out var usage) || usage.ValueKind != JsonValueKind.Object)
        {
            return UnifiedTokenUsage.Zero;
        }

        int input = ProtocolAdapterSupport.GetIntOrDefault(usage, "input_tokens");
        int output = ProtocolAdapterSupport.GetIntOrDefault(usage, "output_tokens");

        int cached = 0;
        if (usage.TryGetProperty("input_tokens_details", out var inDetails) &&
            inDetails.ValueKind == JsonValueKind.Object)
        {
            cached = ProtocolAdapterSupport.GetIntOrDefault(inDetails, "cached_tokens");
        }

        int reasoning = 0;
        if (usage.TryGetProperty("output_tokens_details", out var outDetails) &&
            outDetails.ValueKind == JsonValueKind.Object)
        {
            reasoning = ProtocolAdapterSupport.GetIntOrDefault(outDetails, "reasoning_tokens");
        }

        return new UnifiedTokenUsage(input, output, cached, reasoning);
    }

    private static bool ShouldSendLowEffortWhenThinkingDisabled(string? modelId)
    {
        if (string.IsNullOrWhiteSpace(modelId))
        {
            return false;
        }

        string m = modelId.Trim();
        return m.Contains("deepseek", StringComparison.OrdinalIgnoreCase)
            || m.Contains("flash", StringComparison.OrdinalIgnoreCase)
            || m.Contains("glm", StringComparison.OrdinalIgnoreCase)
            || m.StartsWith("o1", StringComparison.OrdinalIgnoreCase)
            || m.StartsWith("o3", StringComparison.OrdinalIgnoreCase)
            || m.StartsWith("o4", StringComparison.OrdinalIgnoreCase)
            || m.StartsWith("gpt-5", StringComparison.OrdinalIgnoreCase);
    }

    private static OutputItemAccumulator GetOrCreateAccumulator(
        SortedDictionary<int, OutputItemAccumulator> outputs,
        int index,
        string defaultKind = "message")
    {
        if (!outputs.TryGetValue(index, out var acc))
        {
            acc = new OutputItemAccumulator { ItemType = defaultKind };
            outputs[index] = acc;
        }

        return acc;
    }

    private sealed class OutputItemAccumulator
    {
        public string ItemType { get; set; } = "message";
        public string? ItemId { get; set; }
        public string? EncryptedContent { get; set; }
        public string? CallId { get; set; }
        public string? Name { get; set; }
        public StringBuilder Text { get; } = new();
        public StringBuilder Arguments { get; } = new();
    }
}
