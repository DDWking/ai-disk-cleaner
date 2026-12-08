using System.IO;
using System.Net.Http;
using System.Text;
using System.Text.Json;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.Core.Llm;

/// <summary>
/// Stateless wire adapter for Google Gemini generateContent / streamGenerateContent API.
/// Sends auth via x-goog-api-key header (never query string) and preserves thought + thoughtSignature
/// across Thinking, Text, and ToolCall (functionCall) parts.
/// </summary>
public sealed class GeminiGenerateContentAdapter : IUnifiedProtocolAdapter
{
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
    };

    public string Name => "GeminiGenerateContentAdapter";
    public string DisplayName => "Google Gemini GenerateContent Adapter";
    public string ProtocolKey => "gemini-generate-content";
    public LlmWireProtocol WireProtocol => LlmWireProtocol.GeminiGenerateContent;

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

        var generationConfig = new Dictionary<string, object?>
        {
            ["maxOutputTokens"] = maxTokens,
        };

        if (enableThinking)
        {
            var thinkingConfig = new Dictionary<string, object?>
            {
                ["includeThoughts"] = true,
            };

            if (UsesThinkingLevel(config.ModelId))
            {
                thinkingConfig["thinkingLevel"] = "MEDIUM";
            }
            else
            {
                int budget = maxTokens > 1024
                    ? Math.Min(4096, Math.Max(1024, maxTokens / 2))
                    : Math.Max(128, maxTokens / 2);
                thinkingConfig["thinkingBudget"] = budget;
            }

            generationConfig["thinkingConfig"] = thinkingConfig;
        }

        var payload = new Dictionary<string, object?>
        {
            ["contents"] = BuildContents(config.ModelId, request, translatedHistory),
            ["generationConfig"] = generationConfig,
        };

        if (!string.IsNullOrWhiteSpace(request.SystemPromptBlock0))
        {
            payload["systemInstruction"] = new Dictionary<string, object?>
            {
                ["parts"] = new object[]
                {
                    new Dictionary<string, object?> { ["text"] = request.SystemPromptBlock0 },
                },
            };
        }

        if (request.CanonicalToolsBlock0.Count > 0)
        {
            var declarations = new List<object>(request.CanonicalToolsBlock0.Count);
            foreach (var tool in request.CanonicalToolsBlock0)
            {
                declarations.Add(new Dictionary<string, object?>
                {
                    ["name"] = tool.Name,
                    ["description"] = tool.Description,
                    ["parameters"] = ProtocolAdapterSupport.ParseJsonElementOrEmptyObject(tool.CanonicalParametersJson),
                });
            }

            payload["tools"] = new object[]
            {
                new Dictionary<string, object?>
                {
                    ["functionDeclarations"] = declarations,
                },
            };
        }

        string endpoint = ResolveEndpoint(config.BaseUrl, config.ModelId, effectiveStream);
        var httpRequest = new HttpRequestMessage(HttpMethod.Post, endpoint)
        {
            Content = new StringContent(JsonSerializer.Serialize(payload, JsonOptions), Encoding.UTF8, "application/json"),
        };

        // Security rule: pass API key strictly via header, NEVER in URL query string.
        if (!string.IsNullOrWhiteSpace(config.ApiKey))
        {
            httpRequest.Headers.TryAddWithoutValidation("x-goog-api-key", config.ApiKey);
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

        if (options.IncludeThinking &&
            (ProtocolAdapterSupport.ContainsToken(combined, "thinkingConfig") ||
             ProtocolAdapterSupport.ContainsToken(combined, "thinkingLevel") ||
             ProtocolAdapterSupport.ContainsToken(combined, "thinkingBudget")))
        {
            options = options with { IncludeThinking = false };
            return true;
        }

        return false;
    }

    private static string ResolveEndpoint(string baseUrl, string modelId, bool stream)
    {
        string normalized = ProtocolAdapterSupport.NormalizeBaseUrl(baseUrl);
        string escapedModel = Uri.EscapeDataString((modelId ?? string.Empty).Trim());
        string method = stream ? "streamGenerateContent" : "generateContent";

        if (Uri.TryCreate(normalized, UriKind.Absolute, out var uri))
        {
            string path = uri.AbsolutePath.TrimEnd('/');
            int colonIdx = path.LastIndexOf(':');
            if (colonIdx > 0)
            {
                string suffix = path[(colonIdx + 1)..];
                if (suffix.Equals("generateContent", StringComparison.OrdinalIgnoreCase) ||
                    suffix.Equals("streamGenerateContent", StringComparison.OrdinalIgnoreCase))
                {
                    var builder = new UriBuilder(uri)
                    {
                        Path = path[..colonIdx] + ":" + method,
                        Query = stream ? "alt=sse" : string.Empty,
                    };
                    return builder.Uri.AbsoluteUri;
                }
            }
        }

        string action = stream ? "streamGenerateContent?alt=sse" : "generateContent";
        string prefix = normalized.EndsWith("/v1beta", StringComparison.OrdinalIgnoreCase)
            || normalized.EndsWith("/v1", StringComparison.OrdinalIgnoreCase)
            ? normalized
            : normalized + "/v1beta";

        return $"{prefix}/models/{escapedModel}:{action}";
    }

    private static List<Dictionary<string, object?>> BuildContents(
        string modelId,
        UnifiedLlmRequest request,
        TranslatedHistory translatedHistory)
    {
        var contents = new List<Dictionary<string, object?>>();
        bool omitSyntheticCallId = IsGemini25(modelId);

        if (!string.IsNullOrEmpty(request.ImmutableSnapshotBlock1))
        {
            contents.Add(new Dictionary<string, object?>
            {
                ["role"] = "user",
                ["parts"] = new List<Dictionary<string, object?>>
                {
                    new() { ["text"] = request.ImmutableSnapshotBlock1 },
                },
            });
        }

        foreach (var msg in translatedHistory.Messages)
        {
            string role = MessageTranslator.IsAssistantMessage(msg) ? "model" : "user";
            var parts = new List<Dictionary<string, object?>>(msg.Parts.Count);

            foreach (var part in msg.Parts)
            {
                switch (part.Kind)
                {
                    case UnifiedPartKind.Thinking:
                    {
                        if (part.IsRedactedThinking)
                        {
                            break;
                        }

                        var p = new Dictionary<string, object?>
                        {
                            ["thought"] = true,
                            ["text"] = part.Text ?? string.Empty,
                        };
                        if (!string.IsNullOrEmpty(part.Signature))
                        {
                            p["thoughtSignature"] = part.Signature;
                        }

                        parts.Add(p);
                        break;
                    }

                    case UnifiedPartKind.Text:
                    {
                        var p = new Dictionary<string, object?>
                        {
                            ["text"] = part.Text ?? string.Empty,
                        };
                        if (!string.IsNullOrEmpty(part.Signature))
                        {
                            p["thoughtSignature"] = part.Signature;
                        }

                        parts.Add(p);
                        break;
                    }

                    case UnifiedPartKind.ToolCall:
                    {
                        var fc = new Dictionary<string, object?>
                        {
                            ["name"] = part.ToolName ?? string.Empty,
                            ["args"] = ProtocolAdapterSupport.ParseJsonElementOrEmptyObject(part.ArgumentsJson),
                        };
                        if (!string.IsNullOrEmpty(part.ToolCallId) &&
                            !(omitSyntheticCallId && part.ToolCallId.StartsWith("gem_", StringComparison.Ordinal)))
                        {
                            fc["id"] = part.ToolCallId;
                        }

                        var p = new Dictionary<string, object?>
                        {
                            ["functionCall"] = fc,
                        };
                        if (!string.IsNullOrEmpty(part.Signature))
                        {
                            p["thoughtSignature"] = part.Signature;
                        }

                        parts.Add(p);
                        break;
                    }

                    case UnifiedPartKind.ToolResult:
                    {
                        var fr = new Dictionary<string, object?>
                        {
                            ["name"] = part.ToolName ?? string.Empty,
                        };
                        if (!string.IsNullOrEmpty(part.ToolCallId) &&
                            !(omitSyntheticCallId && part.ToolCallId.StartsWith("gem_", StringComparison.Ordinal)))
                        {
                            fr["id"] = part.ToolCallId;
                        }

                        fr["response"] = part.IsToolError
                            ? new Dictionary<string, object?> { ["error"] = part.Text ?? string.Empty }
                            : new Dictionary<string, object?> { ["output"] = part.Text ?? string.Empty };

                        parts.Add(new Dictionary<string, object?>
                        {
                            ["functionResponse"] = fr,
                        });
                        break;
                    }
                }
            }

            if (parts.Count == 0)
            {
                continue;
            }

            if (contents.Count > 0 && string.Equals((string?)contents[^1]["role"], role, StringComparison.Ordinal))
            {
                var existing = (List<Dictionary<string, object?>>)contents[^1]["parts"]!;
                existing.AddRange(parts);
            }
            else
            {
                contents.Add(new Dictionary<string, object?>
                {
                    ["role"] = role,
                    ["parts"] = parts,
                });
            }
        }

        return contents;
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
        int callSeq = 0;

        bool valid = ParseCandidateFrame(root, parts, ref rawFinish, ref callSeq);
        if (!valid)
        {
            throw new LlmTransportException(
                "Invalid Gemini generateContent JSON response: missing 'candidates'.",
                LlmErrorKind.Protocol,
                rawResponseBody: body, apiKey: apiKey);
        }

        var usage = ParseUsage(root);
        bool hasTools = parts.Any(static p => p.Kind == UnifiedPartKind.ToolCall);
        string stopReason = ProtocolAdapterSupport.NormalizeStopReason(rawFinish, hasTools);

        return new UnifiedLlmResponse(
            new UnifiedChatMessage("assistant", parts),
            usage,
            stopReason,
            LlmWireProtocol.GeminiGenerateContent);
    }

    private static async Task<UnifiedLlmResponse> ParseSseStreamAsync(HttpResponseMessage response, string apiKey, CancellationToken ct)
    {
        await using var stream = await response.Content.ReadAsStreamAsync(ct).ConfigureAwait(false);
        var parts = new List<UnifiedContentPart>();
        var usage = UnifiedTokenUsage.Zero;
        string? rawFinish = null;
        int callSeq = 0;
        bool seenValidFrame = false;

        await foreach (var frame in SseFrameReader.ReadFramesAsync(stream, ct).ConfigureAwait(false))
        {
            if (string.IsNullOrWhiteSpace(frame.Data))
            {
                continue;
            }

            string trimmed = frame.Data.Trim();
            if (string.Equals(trimmed, "[DONE]", StringComparison.Ordinal))
            {
                break;
            }

            JsonDocument doc;
            try
            {
                doc = JsonDocument.Parse(trimmed);
            }
            catch (JsonException ex)
            {
                throw new LlmTransportException(
                    "Invalid JSON in Gemini SSE frame.",
                    LlmErrorKind.Protocol,
                    rawResponseBody: trimmed, apiKey: apiKey,
                    innerException: ex);
            }

            using (doc)
            {
                var root = doc.RootElement;
                if (root.TryGetProperty("error", out _))
                {
                    throw ProtocolAdapterSupport.MapHttpError(System.Net.HttpStatusCode.BadRequest, trimmed, apiKey);
                }

                if (ParseCandidateFrame(root, parts, ref rawFinish, ref callSeq))
                {
                    seenValidFrame = true;
                }

                var chunkUsage = ParseUsage(root);
                if (chunkUsage != UnifiedTokenUsage.Zero)
                {
                    usage = chunkUsage;
                }

                if (seenValidFrame && !string.IsNullOrEmpty(rawFinish) &&
                    root.TryGetProperty("usageMetadata", out var metadata) && metadata.ValueKind == JsonValueKind.Object)
                    break;
            }
        }

        if (!seenValidFrame || string.IsNullOrEmpty(rawFinish))
        {
            throw new LlmTransportException(
                !seenValidFrame
                    ? "Gemini SSE stream contained no valid candidate frames."
                    : "Gemini SSE stream ended prematurely without finishReason.",
                LlmErrorKind.Protocol,
                isRetryable: true);
        }

        bool hasTools = parts.Any(static p => p.Kind == UnifiedPartKind.ToolCall);
        string stopReason = ProtocolAdapterSupport.NormalizeStopReason(rawFinish, hasTools);

        return new UnifiedLlmResponse(
            new UnifiedChatMessage("assistant", parts),
            usage,
            stopReason,
            LlmWireProtocol.GeminiGenerateContent);
    }

    private static bool ParseCandidateFrame(
        JsonElement root,
        List<UnifiedContentPart> parts,
        ref string? rawFinish,
        ref int callSeq)
    {
        if (!root.TryGetProperty("candidates", out var candidates) ||
            candidates.ValueKind != JsonValueKind.Array ||
            candidates.GetArrayLength() == 0)
        {
            return false;
        }

        var first = candidates[0];
        string? finish = ProtocolAdapterSupport.GetStringOrNull(first, "finishReason");
        if (!string.IsNullOrEmpty(finish))
        {
            rawFinish = finish;
        }

        if (!first.TryGetProperty("content", out var content) ||
            content.ValueKind != JsonValueKind.Object ||
            !content.TryGetProperty("parts", out var wireParts) ||
            wireParts.ValueKind != JsonValueKind.Array)
        {
            return true;
        }

        int partIndex = -1;
        foreach (var wirePart in wireParts.EnumerateArray())
        {
            partIndex++;
            if (wirePart.ValueKind != JsonValueKind.Object)
            {
                continue;
            }

            string? thoughtSig = ProtocolAdapterSupport.GetStringOrNull(wirePart, "thoughtSignature")
                ?? ProtocolAdapterSupport.GetStringOrNull(wirePart, "thought_signature");
            bool isThought = wirePart.TryGetProperty("thought", out var thoughtProp) &&
                             thoughtProp.ValueKind == JsonValueKind.True;

            if (wirePart.TryGetProperty("functionCall", out var fc) && fc.ValueKind == JsonValueKind.Object)
            {
                string name = ProtocolAdapterSupport.GetStringOrNull(fc, "name") ?? string.Empty;
                string id = ProtocolAdapterSupport.GetStringOrNull(fc, "id") ?? $"gem_0_{callSeq++}";
                string argsJson = fc.TryGetProperty("args", out var argsEl) ? argsEl.GetRawText() : "{}";

                parts.Add(new UnifiedContentPart(
                    UnifiedPartKind.ToolCall,
                    Signature: thoughtSig,
                    ToolCallId: id,
                    ToolName: name,
                    ArgumentsJson: argsJson));
                continue;
            }

            if (wirePart.TryGetProperty("text", out var textProp) && textProp.ValueKind == JsonValueKind.String)
            {
                string text = textProp.GetString() ?? string.Empty;
                var kind = isThought ? UnifiedPartKind.Thinking : UnifiedPartKind.Text;

                // Only the first part of a new chunk can continue an earlier chunk's open text part.
                if (partIndex == 0 && parts.Count > 0 &&
                    parts[^1].Kind == kind &&
                    string.IsNullOrEmpty(parts[^1].Signature))
                {
                    var prev = parts[^1];
                    parts[^1] = prev with
                    {
                        Text = (prev.Text ?? string.Empty) + text,
                        Signature = thoughtSig,
                    };
                }
                else if (text.Length > 0 || !string.IsNullOrEmpty(thoughtSig))
                {
                    parts.Add(new UnifiedContentPart(kind, Text: text, Signature: thoughtSig));
                }
            }
        }

        return true;
    }

    private static UnifiedTokenUsage ParseUsage(JsonElement root)
    {
        if (!root.TryGetProperty("usageMetadata", out var usage) || usage.ValueKind != JsonValueKind.Object)
        {
            return UnifiedTokenUsage.Zero;
        }

        int input = ProtocolAdapterSupport.GetIntOrDefault(usage, "promptTokenCount");
        int output = ProtocolAdapterSupport.GetIntOrDefault(usage, "candidatesTokenCount");
        int cached = ProtocolAdapterSupport.GetIntOrDefault(usage, "cachedContentTokenCount");
        int reasoning = ProtocolAdapterSupport.GetIntOrDefault(usage, "thoughtsTokenCount");
        return new UnifiedTokenUsage(input, output, cached, reasoning);
    }

    private static bool UsesThinkingLevel(string? modelId)
    {
        if (string.IsNullOrWhiteSpace(modelId))
        {
            return false;
        }

        return modelId.Contains("gemini-3", StringComparison.OrdinalIgnoreCase)
            || modelId.Contains("latest", StringComparison.OrdinalIgnoreCase);
    }

    private static bool IsGemini25(string? modelId)
    {
        return !string.IsNullOrWhiteSpace(modelId)
            && modelId.Contains("gemini-2.5", StringComparison.OrdinalIgnoreCase);
    }
}
