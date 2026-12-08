using System.IO;
using System.Net;
using System.Net.Http;
using System.Text.Json;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Services;

namespace AiDiskCleaner.Core.Llm;

/// <summary>
/// Per-attempt protocol request modifiers mutated only during HTTP 400 parameter downgrade or probing.
/// </summary>
public sealed record ProtocolRequestOptions
{
    public bool IncludeStreamOptions { get; init; } = true;
    public bool IncludeReasoningEffort { get; init; } = true;
    public bool IncludeThinking { get; init; } = true;
    public bool UseMaxCompletionTokens { get; init; } = false;
    public bool StripMaxCompletionTokens { get; init; } = false;
    public bool ForceNonStreaming { get; init; } = false;
    public bool IncludePromptCacheControl { get; init; } = true;
    public bool IncludeTemperature { get; init; } = true;
    public bool SuppressThinkingConfiguration { get; init; } = false;
    public string? ReasoningEffortOverride { get; init; }
}

/// <summary>
/// Extended protocol adapter contract exposing wire protocol encoding, decoding, and HTTP 400 parameter downgrade.
/// </summary>
public interface IUnifiedProtocolAdapter
{
    string Name { get; }
    string ProtocolKey { get; }
    LlmWireProtocol WireProtocol { get; }

    HttpRequestMessage BuildRequest(
        SingleModelConfig config,
        UnifiedLlmRequest request,
        TranslatedHistory translatedHistory,
        bool stream,
        ProtocolRequestOptions? options = null);

    Task<UnifiedLlmResponse> ParseResponseAsync(
        HttpResponseMessage response,
        SingleModelConfig config,
        CancellationToken ct);

    bool TryApply400Downgrade(
        int statusCode,
        string responseBody,
        ref ProtocolRequestOptions options);
}

internal static class ProtocolAdapterSupport
{
    internal static string NormalizeBaseUrl(string baseUrl)
    {
        if (string.IsNullOrWhiteSpace(baseUrl))
        {
            throw new ArgumentException("BaseUrl cannot be empty.", nameof(baseUrl));
        }

        return baseUrl.Trim().TrimEnd('/');
    }

    internal static string AppendSegmentIfMissing(string baseUrl, string segment)
    {
        string normalized = NormalizeBaseUrl(baseUrl);
        string cleanSegment = segment.Trim('/');
        if (normalized.EndsWith("/" + cleanSegment, StringComparison.OrdinalIgnoreCase))
        {
            return normalized;
        }

        return normalized + "/" + cleanSegment;
    }

    internal static int ResolveMaxTokens(SingleModelConfig config, UnifiedLlmRequest request)
    {
        if (request.MaxOutputTokens > 0)
        {
            return request.MaxOutputTokens;
        }

        return config.MaxOutputTokens > 0 ? config.MaxOutputTokens : 8_192;
    }

    internal static JsonElement ParseJsonElementOrEmptyObject(string? json)
    {
        if (!string.IsNullOrWhiteSpace(json))
        {
            try
            {
                using var doc = JsonDocument.Parse(json);
                return doc.RootElement.Clone();
            }
            catch (JsonException)
            {
                // Fall back to empty JSON object below when tool schema/arguments are malformed.
            }
        }

        using var empty = JsonDocument.Parse("{}");
        return empty.RootElement.Clone();
    }

    internal static string ExtractErrorMessage(string? body)
    {
        if (string.IsNullOrWhiteSpace(body))
        {
            return string.Empty;
        }

        try
        {
            using var doc = JsonDocument.Parse(body);
            var root = doc.RootElement;
            if (root.TryGetProperty("error", out var error))
            {
                if (error.ValueKind == JsonValueKind.Object)
                {
                    if (TryGetNonEmptyString(error, "message", out string? msg))
                    {
                        return msg;
                    }

                    if (TryGetNonEmptyString(error, "detail", out string? detail))
                    {
                        return detail;
                    }

                    if (TryGetNonEmptyString(error, "type", out string? type))
                    {
                        return type;
                    }
                }
                else if (error.ValueKind == JsonValueKind.String)
                {
                    return error.GetString() ?? string.Empty;
                }
            }

            if (TryGetNonEmptyString(root, "message", out string? topMsg))
            {
                return topMsg;
            }

            if (TryGetNonEmptyString(root, "detail", out string? topDetail))
            {
                return topDetail;
            }
        }
        catch (JsonException)
        {
            // Non-JSON response body (e.g., HTML gateway error page).
        }

        string trimmed = body.Trim();
        return trimmed.Length <= 320 ? trimmed : trimmed[..320];
    }

    internal static string ScrubDiagnostic(string? text, string? apiKey = null)
    {
        string safe = text ?? string.Empty;
        if (!string.IsNullOrEmpty(apiKey))
        {
            safe = safe.Replace(apiKey, LogRedactor.Mask, StringComparison.Ordinal)
                .Replace(JsonSerializer.Serialize(apiKey)[1..^1], LogRedactor.Mask, StringComparison.Ordinal)
                .Replace(Uri.EscapeDataString(apiKey), LogRedactor.Mask, StringComparison.Ordinal);
        }
        return LogRedactor.ScrubAll(safe);
    }

    internal static Exception? ScrubException(Exception? exception, string? apiKey)
    {
        if (exception is null) return null;
        string original = exception.ToString();
        string safe = ScrubDiagnostic(original, apiKey);
        return safe == original ? exception : new Exception(safe);
    }

    internal static LlmTransportException MapHttpError(HttpStatusCode statusCode, string body, string? apiKey = null)
    {
        body = ScrubDiagnostic(body, apiKey);
        string detail = ScrubDiagnostic(ExtractErrorMessage(body), apiKey);
        string lower = detail.ToLowerInvariant();
        int code = (int)statusCode;

        bool quotaLike = code == 402
            || lower.Contains("insufficient_quota", StringComparison.Ordinal)
            || lower.Contains("insufficient balance", StringComparison.Ordinal)
            || lower.Contains("quota exceeded", StringComparison.Ordinal)
            || detail.Contains("余额不足", StringComparison.Ordinal);

        if (quotaLike)
        {
            return new LlmTransportException(
                $"Quota or balance exhausted (HTTP {code}): {detail}",
                LlmErrorKind.Quota,
                statusCode,
                body,
                isRetryable: false);
        }

        if (code == 401)
        {
            return new LlmTransportException(
                $"Authentication failed (HTTP 401): {detail}",
                LlmErrorKind.Auth,
                statusCode,
                body,
                isRetryable: false);
        }

        if (code == 403)
        {
            var kind = lower.Contains("plan", StringComparison.Ordinal)
                       || lower.Contains("upgrade", StringComparison.Ordinal)
                       || lower.Contains("subscription", StringComparison.Ordinal)
                ? LlmErrorKind.PlanRestricted
                : LlmErrorKind.Forbidden;

            return new LlmTransportException(
                $"Access denied (HTTP 403): {detail}",
                kind,
                statusCode,
                body,
                isRetryable: false);
        }

        if (code is 404 or 405)
        {
            var kind = lower.Contains("model", StringComparison.Ordinal)
                ? LlmErrorKind.ModelMissing
                : LlmErrorKind.UnsupportedProtocol;

            return new LlmTransportException(
                $"Endpoint or model unavailable (HTTP {code}): {detail}",
                kind,
                statusCode,
                body,
                isRetryable: false);
        }

        if (code == 429)
        {
            return new LlmTransportException(
                $"Rate limited (HTTP 429): {detail}",
                LlmErrorKind.RateLimited,
                statusCode,
                body,
                isRetryable: true);
        }

        if (code == 400)
        {
            if (lower.Contains("not supported on this endpoint", StringComparison.Ordinal)
                || lower.Contains("unsupported endpoint", StringComparison.Ordinal)
                || lower.Contains("not available on this endpoint", StringComparison.Ordinal)
                || lower.Contains("must be called via", StringComparison.Ordinal)
                || lower.Contains("must be used via", StringComparison.Ordinal)
                || lower.Contains("invalid endpoint", StringComparison.Ordinal))
            {
                return new LlmTransportException(
                    $"Protocol mismatch (HTTP 400): {detail}",
                    LlmErrorKind.UnsupportedProtocol,
                    statusCode,
                    body,
                    isRetryable: false);
            }

            if (lower.Contains("model", StringComparison.Ordinal) &&
                (lower.Contains("not found", StringComparison.Ordinal)
                 || lower.Contains("unknown", StringComparison.Ordinal)
                 || lower.Contains("does not exist", StringComparison.Ordinal)
                 || lower.Contains("invalid model", StringComparison.Ordinal)))
            {
                return new LlmTransportException(
                    $"Model not recognized (HTTP 400): {detail}",
                    LlmErrorKind.ModelMissing,
                    statusCode,
                    body,
                    isRetryable: false);
            }

            return new LlmTransportException(
                $"Bad request (HTTP 400): {detail}",
                LlmErrorKind.BadRequest,
                statusCode,
                body,
                isRetryable: false);
        }

        if (code >= 500)
        {
            return new LlmTransportException(
                $"Upstream server error (HTTP {code}): {detail}",
                LlmErrorKind.ServerError,
                statusCode,
                body,
                isRetryable: true);
        }

        return new LlmTransportException(
            $"HTTP {code}: {detail}",
            LlmErrorKind.Protocol,
            statusCode,
            body,
            isRetryable: false);
    }

    internal static bool IsJsonMediaType(HttpResponseMessage response)
    {
        string mediaType = response.Content.Headers.ContentType?.MediaType ?? string.Empty;
        return mediaType.Contains("json", StringComparison.OrdinalIgnoreCase);
    }

    internal static string NormalizeStopReason(string? rawStopReason, bool hasToolCalls)
    {
        if (!string.IsNullOrWhiteSpace(rawStopReason))
        {
            string normalized = rawStopReason.Trim().ToLowerInvariant() switch
            {
                "stop" or "end_turn" or "completed" => "stop",
                "tool_calls" or "tool_use" or "function_call" => "tool_use",
                "length" or "max_tokens" or "incomplete" => "max_tokens",
                "content_filter" or "safety" or "recitation" or "prohibited_content" or "refusal" => "content_filter",
                var other => other,
            };

            // Never mask explicit truncation / content filtering with tool_use.
            if (normalized is "max_tokens" or "content_filter")
            {
                return normalized;
            }

            return hasToolCalls ? "tool_use" : normalized;
        }

        return hasToolCalls ? "tool_use" : "stop";
    }

    internal static bool ContainsToken(string text, string token)
        => text.Contains(token, StringComparison.OrdinalIgnoreCase);

    internal static bool TryGetNonEmptyString(JsonElement obj, string propertyName, out string value)
    {
        value = string.Empty;
        if (obj.ValueKind == JsonValueKind.Object &&
            obj.TryGetProperty(propertyName, out var prop) &&
            prop.ValueKind == JsonValueKind.String)
        {
            string? s = prop.GetString();
            if (!string.IsNullOrEmpty(s))
            {
                value = s;
                return true;
            }
        }

        return false;
    }

    internal static string? GetStringOrNull(JsonElement obj, string propertyName)
    {
        if (obj.ValueKind == JsonValueKind.Object &&
            obj.TryGetProperty(propertyName, out var prop) &&
            prop.ValueKind == JsonValueKind.String)
        {
            return prop.GetString();
        }

        return null;
    }

    internal static int GetIntOrDefault(JsonElement obj, string propertyName, int defaultValue = 0)
    {
        if (obj.ValueKind == JsonValueKind.Object &&
            obj.TryGetProperty(propertyName, out var prop) &&
            prop.ValueKind == JsonValueKind.Number &&
            prop.TryGetInt32(out int val))
        {
            return val;
        }

        return defaultValue;
    }
}
