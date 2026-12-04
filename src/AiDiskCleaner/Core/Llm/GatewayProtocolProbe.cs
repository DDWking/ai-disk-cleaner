using System.Diagnostics;
using System.IO;
using System.Net.Http;
using System.Text.RegularExpressions;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.Core.Llm;

/// <summary>
/// Lightweight gateway &amp; model protocol probe supporting model-heuristic ordering,
/// MaxOutputTokens=64 connectivity verification (accepting Text or Thinking), and the
/// DSH __dsh_probe_invalid__ sentinel test for SupportsReasoningEffort detection.
/// </summary>
public sealed class GatewayProtocolProbe
{
    public const string InvalidEffortSentinel = "__dsh_probe_invalid__";
    public const int ProbeMaxOutputTokens = 64;

    private static readonly string[] KnownEfforts =
    [
        "off", "none", "minimal", "low", "medium", "high", "xhigh", "max",
    ];

    private static readonly Regex ExpectedOneOfRegex = new(
        @"expected\s+one\s+of\s*:?\s*(.+)",
        RegexOptions.IgnoreCase | RegexOptions.Singleline | RegexOptions.Compiled);

    private static readonly Regex GenericOneOfRegex = new(
        @"one\s+of\s*:?\s*([a-z0-9_| ,""'`\-:]+)",
        RegexOptions.IgnoreCase | RegexOptions.Compiled);

    private static readonly Regex EffortTokenRegex = new(
        @"[a-z][a-z0-9_\-]*",
        RegexOptions.Compiled);

    private readonly HttpClient _httpClient;
    private readonly LlmRateGate _rateGate;
    private readonly IReadOnlyDictionary<LlmWireProtocol, IUnifiedProtocolAdapter> _adapters;
    private readonly TimeSpan _probeTimeout;

    public GatewayProtocolProbe(
        HttpClient httpClient,
        LlmRateGate rateGate,
        IReadOnlyDictionary<LlmWireProtocol, IUnifiedProtocolAdapter> adapters,
        TimeSpan? probeTimeout = null)
    {
        _httpClient = httpClient ?? throw new ArgumentNullException(nameof(httpClient));
        _rateGate = rateGate ?? throw new ArgumentNullException(nameof(rateGate));
        _adapters = adapters ?? throw new ArgumentNullException(nameof(adapters));
        _probeTimeout = probeTimeout ?? TimeSpan.FromSeconds(30);
        if (_probeTimeout <= TimeSpan.Zero || _probeTimeout > TimeSpan.FromMinutes(2))
            throw new ArgumentOutOfRangeException(nameof(probeTimeout));
    }

    public static IReadOnlyList<LlmWireProtocol> GetProtocolOrder(
        string? modelId,
        LlmWireProtocol preferredProtocol = LlmWireProtocol.AutoDetect)
    {
        if (preferredProtocol != LlmWireProtocol.AutoDetect)
        {
            return [preferredProtocol];
        }

        string m = (modelId ?? string.Empty).Trim().ToLowerInvariant();
        if (m.StartsWith("claude", StringComparison.Ordinal) || m.Contains("claude", StringComparison.Ordinal))
        {
            return
            [
                LlmWireProtocol.AnthropicMessages,
                LlmWireProtocol.OpenAiCompletions,
                LlmWireProtocol.OpenAiResponses,
                LlmWireProtocol.GeminiGenerateContent,
            ];
        }

        if (m.StartsWith("gemini", StringComparison.Ordinal) || m.Contains("gemini", StringComparison.Ordinal))
        {
            return
            [
                LlmWireProtocol.GeminiGenerateContent,
                LlmWireProtocol.OpenAiCompletions,
                LlmWireProtocol.OpenAiResponses,
                LlmWireProtocol.AnthropicMessages,
            ];
        }

        if (m.StartsWith("gpt-5", StringComparison.Ordinal)
            || m.StartsWith("o1", StringComparison.Ordinal)
            || m.StartsWith("o3", StringComparison.Ordinal)
            || m.StartsWith("o4", StringComparison.Ordinal)
            || m.StartsWith("codex", StringComparison.Ordinal)
            || m.Contains("codex", StringComparison.Ordinal))
        {
            return
            [
                LlmWireProtocol.OpenAiResponses,
                LlmWireProtocol.OpenAiCompletions,
                LlmWireProtocol.AnthropicMessages,
                LlmWireProtocol.GeminiGenerateContent,
            ];
        }

        return
        [
            LlmWireProtocol.OpenAiCompletions,
            LlmWireProtocol.OpenAiResponses,
            LlmWireProtocol.AnthropicMessages,
            LlmWireProtocol.GeminiGenerateContent,
        ];
    }

    public static IReadOnlyList<string> ParseAllowedEfforts(string? errorText)
    {
        if (string.IsNullOrWhiteSpace(errorText))
        {
            return Array.Empty<string>();
        }

        Match match = ExpectedOneOfRegex.Match(errorText);
        if (!match.Success)
        {
            match = GenericOneOfRegex.Match(errorText);
        }

        if (!match.Success)
        {
            return Array.Empty<string>();
        }

        string tail = match.Groups[1].Value.ToLowerInvariant();
        var allowed = new List<string>();
        foreach (Match tokenMatch in EffortTokenRegex.Matches(tail))
        {
            string token = tokenMatch.Value;
            if (Array.IndexOf(KnownEfforts, token) >= 0 && !allowed.Contains(token, StringComparer.Ordinal))
            {
                allowed.Add(token);
            }
        }

        return allowed;
    }

    public async Task<GatewayProbeResult> ProbeAsync(SingleModelConfig config, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(config);
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
        timeout.CancelAfter(_probeTimeout);
        var clock = Stopwatch.StartNew();
        try
        {
            return await ProbeCoreAsync(config, timeout.Token).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested && timeout.IsCancellationRequested)
        {
            return new GatewayProbeResult(false, config.PreferredProtocol, false, false,
                clock.ElapsedMilliseconds, "Gateway probe timed out.");
        }
    }

    private async Task<GatewayProbeResult> ProbeCoreAsync(SingleModelConfig config, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(config);

        if (string.IsNullOrWhiteSpace(config.BaseUrl) || string.IsNullOrWhiteSpace(config.ModelId))
        {
            return new GatewayProbeResult(
                Success: false,
                ResolvedProtocol: LlmWireProtocol.AutoDetect,
                SupportsTools: false,
                SupportsReasoningEffort: false,
                LatencyMs: 0,
                DiagnosticMessage: "BaseUrl and ModelId are required.");
        }

        var sw = Stopwatch.StartNew();
        var candidates = GetProtocolOrder(config.ModelId, config.PreferredProtocol);
        var probeRequest = BuildMinimalProbeRequest(includeMinimalTool: true);
        var baseProbeOptions = new ProtocolRequestOptions
        {
            ForceNonStreaming = true,
            SuppressThinkingConfiguration = true,
        };

        string lastDiagnostic = "No protocol candidate succeeded.";
        LlmWireProtocol lastAttempted = candidates[0];

        foreach (var protocol in candidates)
        {
            ct.ThrowIfCancellationRequested();
            lastAttempted = protocol;

            if (!_adapters.TryGetValue(protocol, out var adapter))
            {
                continue;
            }

            var translated = MessageTranslator.Translate(
                probeRequest.AppendOnlyHistoryBlock2,
                protocol,
                config.ModelId);

            bool supportsTools = true;
            var activeProbeRequest = probeRequest;
            var activeOptions = baseProbeOptions with
            {
                ReasoningEffortOverride = protocol == LlmWireProtocol.OpenAiResponses && config.EnableThinking
                    ? config.ReasoningEffort : null,
            };
            bool connected = false;

            for (int downgradeAttempt = 0; downgradeAttempt <= 3; downgradeAttempt++)
            {
                LeasedHttpResponse leased;
                try
                {
                    leased = await _rateGate.SendAndLeaseWithRetryAsync(
                        _ => Task.FromResult(adapter.BuildRequest(
                            config,
                            activeProbeRequest,
                            translated,
                            stream: false,
                            activeOptions)),
                        (req, token) => _httpClient.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, token),
                        ct, apiKey: config.ApiKey).ConfigureAwait(false);
                }
                catch (LlmTransportException ex)
                {
                    sw.Stop();
                    if (ex.Kind is LlmErrorKind.TlsInterception or LlmErrorKind.Auth or LlmErrorKind.Quota)
                    {
                        return new GatewayProbeResult(
                            Success: false,
                            ResolvedProtocol: protocol,
                            SupportsTools: false,
                            SupportsReasoningEffort: false,
                            LatencyMs: sw.ElapsedMilliseconds,
                            DiagnosticMessage: ProtocolAdapterSupport.ScrubDiagnostic(ex.Message, config.ApiKey));
                    }

                    lastDiagnostic = ProtocolAdapterSupport.ScrubDiagnostic(ex.Message, config.ApiKey);
                    break;
                }

                using (leased)
                {
                    var response = leased.Response;
                    if (!response.IsSuccessStatusCode)
                    {
                        string errBody = await response.Content.ReadAsStringAsync(ct).ConfigureAwait(false);
                        int statusCode = (int)response.StatusCode;

                        if (statusCode == 400 && downgradeAttempt < 3)
                        {
                            if (supportsTools && ProtocolAdapterSupport.ContainsToken(errBody, "tool"))
                            {
                                supportsTools = false;
                                activeProbeRequest = BuildMinimalProbeRequest(includeMinimalTool: false);
                                continue;
                            }

                            if (adapter.TryApply400Downgrade(statusCode, errBody, ref activeOptions))
                            {
                                continue;
                            }
                        }

                        var mapped = ProtocolAdapterSupport.MapHttpError(response.StatusCode, errBody, config.ApiKey);
                        lastDiagnostic = mapped.Message;

                        if (mapped.Kind is LlmErrorKind.Auth or LlmErrorKind.Quota or LlmErrorKind.PlanRestricted or LlmErrorKind.Forbidden)
                        {
                            sw.Stop();
                            return new GatewayProbeResult(
                                Success: false,
                                ResolvedProtocol: protocol,
                                SupportsTools: false,
                                SupportsReasoningEffort: false,
                                LatencyMs: sw.ElapsedMilliseconds,
                                DiagnosticMessage: mapped.Message);
                        }

                        break;
                    }

                    UnifiedLlmResponse parsed;
                    try
                    {
                        parsed = await adapter.ParseResponseAsync(response, config, ct).ConfigureAwait(false);
                    }
                    catch (Exception ex) when (ex is not OperationCanceledException)
                    {
                        lastDiagnostic = ProtocolAdapterSupport.ScrubDiagnostic(ex.Message, config.ApiKey);
                        break;
                    }

                    bool hasOutput = parsed.AssistantMessage.Parts.Any(static p =>
                        (p.Kind is UnifiedPartKind.Text or UnifiedPartKind.Thinking or UnifiedPartKind.ToolCall) &&
                        (!string.IsNullOrWhiteSpace(p.Text) || !string.IsNullOrWhiteSpace(p.ToolName)));

                    if (!hasOutput)
                    {
                        lastDiagnostic = $"Protocol {adapter.ProtocolKey} returned an empty probe reply.";
                        break;
                    }

                    connected = true;
                    break;
                }
            }

            if (!connected)
            {
                continue;
            }

            bool supportsReasoningEffort = await ProbeReasoningEffortAsync(
                adapter,
                protocol,
                config,
                BuildMinimalProbeRequest(includeMinimalTool: false),
                translated,
                ct).ConfigureAwait(false);

            sw.Stop();
            return new GatewayProbeResult(
                Success: true,
                ResolvedProtocol: protocol,
                SupportsTools: supportsTools,
                SupportsReasoningEffort: supportsReasoningEffort,
                LatencyMs: sw.ElapsedMilliseconds,
                DiagnosticMessage: $"Connected via {adapter.ProtocolKey}.");
        }

        sw.Stop();
        return new GatewayProbeResult(
            Success: false,
            ResolvedProtocol: lastAttempted,
            SupportsTools: false,
            SupportsReasoningEffort: false,
            LatencyMs: sw.ElapsedMilliseconds,
            DiagnosticMessage: lastDiagnostic);
    }

    private async Task<bool> ProbeReasoningEffortAsync(
        IUnifiedProtocolAdapter adapter,
        LlmWireProtocol protocol,
        SingleModelConfig config,
        UnifiedLlmRequest probeRequest,
        TranslatedHistory translated,
        CancellationToken ct)
    {
        if (protocol == LlmWireProtocol.GeminiGenerateContent)
        {
            return config.ModelId.Contains("gemini-2.5", StringComparison.OrdinalIgnoreCase)
                || config.ModelId.Contains("gemini-3", StringComparison.OrdinalIgnoreCase)
                || config.ModelId.Contains("thinking", StringComparison.OrdinalIgnoreCase);
        }

        if (protocol == LlmWireProtocol.AnthropicMessages)
        {
            return false;
        }

        var sentinelOptions = new ProtocolRequestOptions
        {
            ForceNonStreaming = true,
            SuppressThinkingConfiguration = true,
            IncludeReasoningEffort = true,
            ReasoningEffortOverride = InvalidEffortSentinel,
        };

        try
        {
            using var leased = await _rateGate.SendAndLeaseWithRetryAsync(
                _ => Task.FromResult(adapter.BuildRequest(config, probeRequest, translated, stream: false, sentinelOptions)),
                (req, token) => _httpClient.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, token),
                ct, apiKey: config.ApiKey).ConfigureAwait(false);
            var sentinelRes = leased.Response;

            if ((int)sentinelRes.StatusCode != 400)
            {
                return false;
            }

            string body = await sentinelRes.Content.ReadAsStringAsync(ct).ConfigureAwait(false);
            string msg = ProtocolAdapterSupport.ExtractErrorMessage(body);
            var allowed = ParseAllowedEfforts(string.IsNullOrEmpty(msg) ? body : msg);
            return allowed.Any(static e => !string.Equals(e, "off", StringComparison.OrdinalIgnoreCase));
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            return false;
        }
    }

    private static UnifiedLlmRequest BuildMinimalProbeRequest(bool includeMinimalTool)
    {
        IReadOnlyList<UnifiedToolDefinition> tools = includeMinimalTool
            ? [new UnifiedToolDefinition("probe_noop", "No-op connectivity tool.", """{"type":"object","properties":{}}""")]
            : Array.Empty<UnifiedToolDefinition>();

        return new UnifiedLlmRequest(
            SystemPromptBlock0: "You are a connectivity probe. Reply with OK.",
            CanonicalToolsBlock0: tools,
            ImmutableSnapshotBlock1: string.Empty,
            AppendOnlyHistoryBlock2:
            [
                new UnifiedChatMessage(
                    "user",
                    [new UnifiedContentPart(UnifiedPartKind.Text, Text: "Reply with the single word OK.")]),
            ],
            MaxOutputTokens: ProbeMaxOutputTokens,
            EnableThinking: false);
    }
}
