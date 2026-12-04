using System.Collections.Concurrent;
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
/// auto-detects and caches gateway wire protocols per (BaseUrl, ModelId), and applies HTTP 400 parameter downgrades.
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
    private readonly GatewayProtocolProbe _probe;
    private readonly ConcurrentDictionary<ProtocolCacheKey, LlmWireProtocol> _protocolCache = new();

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
        _probe = new GatewayProtocolProbe(_httpClient, _rateGate, _adapters);
    }

    public string Name => "UnifiedLlmClient";
    public string DisplayName => "Unified Multi-Protocol LLM Client";

    public int CurrentAnalysisConcurrency => _rateGate.MaxConcurrency;

    public LlmRateGate RateGate => _rateGate;

    public void ConfigureAnalysisConcurrency(int deviceLimit) => _rateGate.ConfigureAnalysisConcurrency(deviceLimit, probeProviderCapacity: true);

    public IReadOnlyDictionary<LlmWireProtocol, IUnifiedProtocolAdapter> Adapters => _adapters;

    public bool TryGetCachedProtocol(string baseUrl, string modelId, out LlmWireProtocol protocol)
        => _protocolCache.TryGetValue(ProtocolCacheKey.Create(baseUrl, modelId), out protocol);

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

        var result = await _probe.ProbeAsync(config, ct).ConfigureAwait(false);
        if (result.Success && result.ResolvedProtocol != LlmWireProtocol.AutoDetect)
        {
            _protocolCache[ProtocolCacheKey.Create(config.BaseUrl, config.ModelId)] = result.ResolvedProtocol;
        }

        return result;
    }

    public async Task<UnifiedLlmResponse> CompleteAsync(
        SingleModelConfig config,
        UnifiedLlmRequest request,
        CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(config);
        ArgumentNullException.ThrowIfNull(request);

        var candidates = ResolveProtocolCandidates(config);
        LlmTransportException? lastUnsupported = null;

        foreach (var protocol in candidates)
        {
            if (!_adapters.TryGetValue(protocol, out var adapter))
            {
                continue;
            }

            try
            {
                var response = await ExecuteWithAdapterAsync(adapter, config, request, ct).ConfigureAwait(false);
                if (config.PreferredProtocol == LlmWireProtocol.AutoDetect)
                {
                    _protocolCache[ProtocolCacheKey.Create(config.BaseUrl, config.ModelId)] = protocol;
                }

                return response;
            }
            catch (LlmTransportException ex) when (
                config.PreferredProtocol == LlmWireProtocol.AutoDetect &&
                ex.Kind == LlmErrorKind.UnsupportedProtocol)
            {
                lastUnsupported = ex;
            }
        }

        throw lastUnsupported ?? new LlmTransportException(
            $"No supported wire protocol resolved for model '{config.ModelId}'.",
            LlmErrorKind.UnsupportedProtocol);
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

    private IReadOnlyList<LlmWireProtocol> ResolveProtocolCandidates(SingleModelConfig config)
    {
        if (config.PreferredProtocol != LlmWireProtocol.AutoDetect)
        {
            return [config.PreferredProtocol];
        }

        var ordered = GatewayProtocolProbe.GetProtocolOrder(config.ModelId);
        if (_protocolCache.TryGetValue(ProtocolCacheKey.Create(config.BaseUrl, config.ModelId), out var cached) &&
            cached != LlmWireProtocol.AutoDetect)
        {
            if (ordered[0] == cached)
            {
                return ordered;
            }

            var list = new List<LlmWireProtocol>(ordered.Count) { cached };
            foreach (var item in ordered)
            {
                if (item != cached)
                {
                    list.Add(item);
                }
            }

            return list;
        }

        return ordered;
    }

    private readonly record struct ProtocolCacheKey(string BaseUrl, string ModelId)
    {
        public static ProtocolCacheKey Create(string baseUrl, string modelId)
        {
            string normBase = (baseUrl ?? string.Empty).Trim().TrimEnd('/').ToUpperInvariant();
            string normModel = (modelId ?? string.Empty).Trim().ToUpperInvariant();
            return new ProtocolCacheKey(normBase, normModel);
        }
    }
}
