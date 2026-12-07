using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Net.Security;
using System.Net.Sockets;
using System.Security.Authentication;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Services;

namespace AiDiskCleaner.Core.Llm;

/// <summary>
/// DP3 + DP4 unified zero-SDK multi-protocol LLM transport client.
/// Uses a DoH-enabled no-redirect <see cref="SocketsHttpHandler"/> (reusing <see cref="DohResolver"/>)
/// by default so custom API key headers (<c>x-api-key</c>, <c>x-goog-api-key</c>) are never forwarded across redirects,
/// enforces a streaming body deadline, holds rate-gate permits across full stream consumption,
/// uses the explicitly configured protocol, and applies HTTP 400 parameter downgrades to analysis requests.
/// </summary>
public sealed class UnifiedLlmClient : IUnifiedLlmClient
{
    private const int Max400DowngradeAttempts = 3;
    private static readonly TimeSpan DefaultStreamReadTimeout = TimeSpan.FromSeconds(120);
    private static readonly Lazy<HttpClient> SharedNoRedirectClient = new(CreateNoRedirectDohClient);

    private readonly HttpClient _httpClient;
    private readonly LlmRateGate _rateGate;
    private readonly SingleModelConfig? _defaultConfig;
    private readonly bool _useStreaming;
    private readonly TimeSpan _streamReadTimeout;
    private readonly IReadOnlyDictionary<LlmWireProtocol, IUnifiedProtocolAdapter> _adapters;

    public UnifiedLlmClient(
        HttpMessageHandler? httpHandler = null,
        LlmRateGate? rateGate = null,
        SingleModelConfig? defaultConfig = null,
        bool useStreaming = true,
        TimeSpan? streamReadTimeout = null)
    {
        _httpClient = httpHandler is null
            ? SharedNoRedirectClient.Value
            : new HttpClient(httpHandler, disposeHandler: false);
        _rateGate = rateGate ?? new LlmRateGate();
        _defaultConfig = defaultConfig;
        _useStreaming = useStreaming;
        _streamReadTimeout = streamReadTimeout ?? DefaultStreamReadTimeout;

        var adapters = new Dictionary<LlmWireProtocol, IUnifiedProtocolAdapter>
        {
            [LlmWireProtocol.OpenAiCompletions] = new OpenAiCompletionsAdapter(),
            [LlmWireProtocol.OpenAiResponses] = new OpenAiResponsesAdapter(),
            [LlmWireProtocol.AnthropicMessages] = new AnthropicMessagesAdapter(),
            [LlmWireProtocol.GeminiGenerateContent] = new GeminiGenerateContentAdapter(),
        };

        _adapters = adapters;
    }

    public string Name => "UnifiedLlmClient";
    public string DisplayName => "Unified Multi-Protocol LLM Client";

    public int CurrentAnalysisConcurrency => _rateGate.MaxConcurrency;

    public LlmRateGate RateGate => _rateGate;

    public void ConfigureAnalysisConcurrency(int deviceLimit) => _rateGate.ConfigureAnalysisConcurrency(deviceLimit, probeProviderCapacity: true);

    public IReadOnlyDictionary<LlmWireProtocol, IUnifiedProtocolAdapter> Adapters => _adapters;

    public async Task<bool> ProbeConnectivityAsync(CancellationToken ct)
    {
        if (_defaultConfig is null ||
            string.IsNullOrWhiteSpace(_defaultConfig.BaseUrl) ||
            string.IsNullOrWhiteSpace(_defaultConfig.ModelId))
        {
            return false;
        }

        var result = await ProbeSingleModelAsync(_defaultConfig, ct).ConfigureAwait(false);
        return result.Success;
    }

    public async Task<GatewayProbeResult> ProbeSingleModelAsync(SingleModelConfig config, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(config);

        ct.ThrowIfCancellationRequested();
        var clock = Stopwatch.StartNew();
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
        timeout.CancelAfter(_streamReadTimeout);
        try
        {
            if (string.IsNullOrWhiteSpace(config.BaseUrl) || string.IsNullOrWhiteSpace(config.ModelId))
                return Result(false, "BaseUrl and ModelId are required.");
            if (!_adapters.TryGetValue(config.PreferredProtocol, out var adapter))
                return Result(false, "Select a supported wire protocol.");
            var request = new UnifiedLlmRequest("Reply OK.", [], "",
                [new("user", [new(UnifiedPartKind.Text, Text: "ping")])], MaxOutputTokens: 64, EnableThinking: false);
            using var message = adapter.BuildRequest(config, request,
                MessageTranslator.Translate(request.AppendOnlyHistoryBlock2, config.PreferredProtocol, config.ModelId),
                stream: false, new ProtocolRequestOptions
                {
                    ForceNonStreaming = true,
                    SuppressThinkingConfiguration = true,
                    ReasoningEffortOverride = config.PreferredProtocol == LlmWireProtocol.OpenAiResponses ? config.ReasoningEffort : null,
                });
            // A connection test sends exactly once: no rate-gate retries, parameter retries, or protocol fallback.
            using var response = await _httpClient.SendAsync(message, HttpCompletionOption.ResponseHeadersRead, timeout.Token).ConfigureAwait(false);
            if (!response.IsSuccessStatusCode)
            {
                string body = await response.Content.ReadAsStringAsync(timeout.Token).ConfigureAwait(false);
                return Result(false, ProtocolAdapterSupport.ScrubDiagnostic(body, config.ApiKey));
            }
            var parsed = await adapter.ParseResponseAsync(response, config, timeout.Token).ConfigureAwait(false);
            if (!parsed.AssistantMessage.Parts.Any(part => part.Kind switch
                {
                    UnifiedPartKind.Text or UnifiedPartKind.Thinking => !string.IsNullOrWhiteSpace(part.Text),
                    UnifiedPartKind.ToolCall => !string.IsNullOrWhiteSpace(part.ToolName),
                    _ => false,
                }))
                return Result(false, "模型返回空响应，请检查模型名称与协议。");
            return Result(true, "Connection succeeded.");
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested) { throw; }
        catch (OperationCanceledException) { return Result(false, "Connection test timed out."); }
        catch (Exception ex) { return Result(false, ProtocolAdapterSupport.ScrubDiagnostic(ex.Message, config.ApiKey)); }

        GatewayProbeResult Result(bool success, string message) =>
            new(success, config.PreferredProtocol, false, false, clock.ElapsedMilliseconds, message);
    }

    public Task<UnifiedLlmResponse> CompleteAsync(
        SingleModelConfig config,
        UnifiedLlmRequest request,
        CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(config);
        ArgumentNullException.ThrowIfNull(request);

        if (!_adapters.TryGetValue(config.PreferredProtocol, out var adapter))
            throw new LlmTransportException("Select a supported wire protocol.", LlmErrorKind.UnsupportedProtocol);
        return ExecuteWithAdapterAsync(adapter, config, request, ct);
    }

    private async Task<UnifiedLlmResponse> ExecuteWithAdapterAsync(
        IUnifiedProtocolAdapter adapter,
        SingleModelConfig config,
        UnifiedLlmRequest request,
        CancellationToken ct)
    {
        var translated = MessageTranslator.Translate(
            request.AppendOnlyHistoryBlock2,
            adapter.WireProtocol,
            config.ModelId);

        var options = new ProtocolRequestOptions
        {
            ReasoningEffortOverride = adapter.WireProtocol == LlmWireProtocol.OpenAiResponses &&
                config.EnableThinking && request.EnableThinking ? config.ReasoningEffort : null,
        };

        for (int downgradeAttempt = 0; ; downgradeAttempt++)
        {
            ct.ThrowIfCancellationRequested();

            using LeasedHttpResponse leased = await _rateGate.SendAndLeaseWithRetryAsync(
                _ => Task.FromResult(adapter.BuildRequest(
                    config,
                    request,
                    translated,
                    _useStreaming,
                    options)),
                (req, token) => _httpClient.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, token),
                ct, apiKey: config.ApiKey).ConfigureAwait(false);

            var response = leased.Response;
            using var bodyTimeoutCts = CancellationTokenSource.CreateLinkedTokenSource(ct);
            bodyTimeoutCts.CancelAfter(_streamReadTimeout);

            if (response.IsSuccessStatusCode)
            {
                try
                {
                    return await adapter.ParseResponseAsync(response, config, bodyTimeoutCts.Token).ConfigureAwait(false);
                }
                catch (OperationCanceledException ex) when (!ct.IsCancellationRequested)
                {
                    throw new LlmTransportException(
                        "LLM response stream timed out while reading body.",
                        LlmErrorKind.Timeout,
                        isRetryable: true,
                        innerException: ex, apiKey: config.ApiKey);
                }
            }

            string errorBody;
            try
            {
                errorBody = await response.Content.ReadAsStringAsync(bodyTimeoutCts.Token).ConfigureAwait(false);
            }
            catch (OperationCanceledException ex) when (!ct.IsCancellationRequested)
            {
                throw new LlmTransportException(
                    "LLM error response body timed out while reading.",
                    LlmErrorKind.Timeout,
                    isRetryable: true,
                    innerException: ex, apiKey: config.ApiKey);
            }

            int statusCode = (int)response.StatusCode;

            if (statusCode == 400 &&
                downgradeAttempt < Max400DowngradeAttempts &&
                adapter.TryApply400Downgrade(statusCode, errorBody, ref options))
            {
                continue;
            }

            throw ProtocolAdapterSupport.MapHttpError(response.StatusCode, errorBody, config.ApiKey);
        }
    }

    private static HttpClient CreateNoRedirectDohClient()
    {
        var handler = new SocketsHttpHandler
        {
            AllowAutoRedirect = false,
            AutomaticDecompression = DecompressionMethods.All,
            ConnectTimeout = TimeSpan.FromSeconds(15),
            SslOptions = new SslClientAuthenticationOptions
            {
                EnabledSslProtocols = SslProtocols.Tls12 | SslProtocols.Tls13,
            },
            ConnectCallback = ConnectWithDohAsync,
        };
        return new HttpClient(handler) { Timeout = TimeSpan.FromSeconds(90) };
    }

    private static async ValueTask<Stream> ConnectWithDohAsync(SocketsHttpConnectionContext context, CancellationToken ct)
    {
        var endpoint = context.DnsEndPoint;
        string host = endpoint.Host;

        if (IPAddress.TryParse(host, out var literal))
        {
            return await OpenSocketAsync(new IPEndPoint(literal, endpoint.Port), ct).ConfigureAwait(false);
        }

        var candidates = await DohResolver.ResolveAsync(host, ct).ConfigureAwait(false);
        if (candidates.Count == 0)
        {
            var system = await Dns.GetHostAddressesAsync(host, ct).ConfigureAwait(false);
            candidates = system.Where(static x => x.AddressFamily == AddressFamily.InterNetwork).ToList();
            if (candidates.Count == 0)
            {
                candidates = system.ToList();
            }
        }

        Exception? last = null;
        foreach (var ip in candidates)
        {
            try
            {
                return await OpenSocketAsync(new IPEndPoint(ip, endpoint.Port), ct).ConfigureAwait(false);
            }
            catch (Exception ex) when (ex is SocketException or IOException)
            {
                last = ex;
            }
        }

        throw last ?? new SocketException((int)SocketError.HostUnreachable);
    }

    private static async ValueTask<Stream> OpenSocketAsync(IPEndPoint endpoint, CancellationToken ct)
    {
        var socket = new Socket(endpoint.AddressFamily, SocketType.Stream, ProtocolType.Tcp)
        {
            NoDelay = true,
        };
        try
        {
            await socket.ConnectAsync(endpoint, ct).ConfigureAwait(false);
            return new NetworkStream(socket, ownsSocket: true);
        }
        catch
        {
            socket.Dispose();
            throw;
        }
    }

}
