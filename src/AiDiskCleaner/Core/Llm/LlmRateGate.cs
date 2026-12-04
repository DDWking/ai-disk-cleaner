using System.Globalization;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Net.Sockets;
using System.Security.Authentication;

namespace AiDiskCleaner.Core.Llm;

public enum LlmErrorKind
{
    Unknown = 0,
    Auth = 1,
    Quota = 2,
    PlanRestricted = 3,
    Forbidden = 4,
    ModelMissing = 5,
    UnsupportedProtocol = 6,
    RateLimited = 7,
    TlsInterception = 8,
    ServerError = 9,
    Network = 10,
    Timeout = 11,
    BadRequest = 12,
    Protocol = 13,
}

/// <summary>
/// Structured transport/protocol error preserving HTTP status, sanitized diagnostic detail,
/// and retry/downgrade classification without leaking API keys.
/// </summary>
public sealed class LlmTransportException : Exception
{
    public LlmTransportException(
        string message,
        LlmErrorKind kind,
        HttpStatusCode? statusCode = null,
        string? rawResponseBody = null,
        bool isRetryable = false,
        Exception? innerException = null,
        string? apiKey = null)
        : base(ProtocolAdapterSupport.ScrubDiagnostic(message, apiKey), ProtocolAdapterSupport.ScrubException(innerException, apiKey))
    {
        Kind = kind;
        StatusCode = statusCode;
        RawResponseBody = rawResponseBody is null ? null : ProtocolAdapterSupport.ScrubDiagnostic(rawResponseBody, apiKey);
        IsRetryable = isRetryable;
    }

    public LlmErrorKind Kind { get; }
    public HttpStatusCode? StatusCode { get; }
    public string? RawResponseBody { get; }
    public bool IsRetryable { get; }
}

/// <summary>
/// Holds an <see cref="HttpResponseMessage"/> together with its <see cref="LlmRateGate"/> concurrency permit
/// until response body consumption finishes and this lease is disposed.
/// </summary>
public sealed class LeasedHttpResponse : IDisposable
{
    private LlmRateGate? _gate;

    internal LeasedHttpResponse(HttpResponseMessage response, LlmRateGate gate)
    {
        Response = response;
        _gate = gate;
    }

    public HttpResponseMessage Response { get; }

    internal HttpResponseMessage DetachResponse()
    {
        Interlocked.Exchange(ref _gate, null)?.ReleasePermit();
        return Response;
    }

    public void Dispose()
    {
        try
        {
            Response.Dispose();
        }
        finally
        {
            Interlocked.Exchange(ref _gate, null)?.ReleasePermit();
        }
    }
}

/// <summary>
/// Cooperative retry, backoff, and concurrency gate for outbound LLM HTTP requests.
/// Supports injectable delay and jitter providers for deterministic zero-sleep unit tests.
/// </summary>
public sealed class LlmRateGate
{
    private static readonly TimeSpan DefaultBaseDelay = TimeSpan.FromMilliseconds(500);
    private static readonly TimeSpan DefaultMaxBackoffDelay = TimeSpan.FromSeconds(8);
    private static readonly TimeSpan MaxHeaderRetryAfterDelay = TimeSpan.FromSeconds(60);

    private readonly object _gateLock = new();
    private int _deviceLimit;
    private int _providerLimit = int.MaxValue;
    private int _additiveStep = 1;
    private int _successesPerStep = 8;
    private bool _autoConcurrencyStarted;
    private int _inFlight;
    private int _throttleGeneration;
    private int _successfulRequests;
    private TaskCompletionSource? _capacityChanged;
    private TaskCompletionSource? _limitRaised;
    private readonly Func<TimeSpan, CancellationToken, Task> _delayAsync;
    private readonly Func<double> _jitterProvider;
    private readonly Func<DateTimeOffset> _utcNowProvider;
    private readonly object _cooldownLock = new();
    private DateTimeOffset _cooperativeCooldownUntilUtc = DateTimeOffset.MinValue;

    public LlmRateGate(
        int maxConcurrency = 6,
        int maxRetries = 3,
        TimeSpan? baseDelay = null,
        TimeSpan? maxDelay = null,
        Func<TimeSpan, CancellationToken, Task>? delayAsync = null,
        Func<double>? jitterProvider = null,
        Func<DateTimeOffset>? utcNowProvider = null)
    {
        if (maxConcurrency <= 0)
        {
            throw new ArgumentOutOfRangeException(nameof(maxConcurrency), "Max concurrency must be positive.");
        }

        if (maxRetries < 0)
        {
            throw new ArgumentOutOfRangeException(nameof(maxRetries), "Max retries cannot be negative.");
        }

        _deviceLimit = maxConcurrency;
        MaxRetries = maxRetries;
        BaseDelay = baseDelay ?? DefaultBaseDelay;
        MaxDelay = maxDelay ?? DefaultMaxBackoffDelay;

        _delayAsync = delayAsync ?? (static (delay, ct) => Task.Delay(delay, ct));
        _jitterProvider = jitterProvider ?? (static () => Random.Shared.NextDouble());
        _utcNowProvider = utcNowProvider ?? (static () => DateTimeOffset.UtcNow);
    }

    public int MaxConcurrency { get { lock (_gateLock) return Math.Min(_deviceLimit, _providerLimit); } }
    public int MaxRetries { get; }
    public TimeSpan BaseDelay { get; }
    public TimeSpan MaxDelay { get; }

    public void ConfigureAnalysisConcurrency(int deviceLimit, bool probeProviderCapacity = false)
    {
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(deviceLimit);
        lock (_gateLock)
        {
            _deviceLimit = deviceLimit;
            _additiveStep = 1;
            _successesPerStep = 8;
            if (probeProviderCapacity && !_autoConcurrencyStarted)
            {
                _providerLimit = Math.Min(_providerLimit, Math.Min(2, deviceLimit));
                _successfulRequests = 0;
                _autoConcurrencyStarted = true;
            }
            WakeWaitersIfCapacityAvailable();
            _limitRaised?.TrySetResult();
            _limitRaised = null;
        }
    }

    public void ConfigureWarmupAimd(int initialConcurrency, int maxConcurrency, int additiveStep = 2, int successesPerStep = 2)
    {
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(initialConcurrency);
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(maxConcurrency);
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(additiveStep);
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(successesPerStep);
        lock (_gateLock)
        {
            _deviceLimit = maxConcurrency;
            _providerLimit = Math.Min(initialConcurrency, maxConcurrency);
            _additiveStep = additiveStep;
            _successesPerStep = successesPerStep;
            _successfulRequests = 0;
            _autoConcurrencyStarted = true;
            WakeWaitersIfCapacityAvailable();
            _limitRaised?.TrySetResult();
            _limitRaised = null;
        }
    }

    internal Task WaitForMaxConcurrencyAboveAsync(int observedLimit, CancellationToken ct)
    {
        Task waiter;
        lock (_gateLock)
        {
            if (Math.Min(_deviceLimit, _providerLimit) > observedLimit)
            {
                return Task.CompletedTask;
            }

            _limitRaised ??= new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            waiter = _limitRaised.Task;
        }

        return waiter.WaitAsync(ct);
    }

    private async Task<int> AcquirePermitAsync(CancellationToken ct)
    {
        while (true)
        {
            Task changed;
            lock (_gateLock)
            {
                ct.ThrowIfCancellationRequested();
                if (_inFlight < Math.Min(_deviceLimit, _providerLimit))
                {
                    _inFlight++;
                    return _throttleGeneration;
                }

                _capacityChanged ??= new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
                changed = _capacityChanged.Task;
            }
            await changed.WaitAsync(ct).ConfigureAwait(false);
        }
    }

    internal void ReleasePermit()
    {
        lock (_gateLock)
        {
            _inFlight--;
            WakeWaitersIfCapacityAvailable();
        }
    }

    private void WakeWaitersIfCapacityAvailable()
    {
        if (_capacityChanged is not null && _inFlight < Math.Min(_deviceLimit, _providerLimit))
        {
            _capacityChanged.TrySetResult();
            _capacityChanged = null;
        }
    }

    private void ObserveHttpResponse(HttpStatusCode status, int generation)
    {
        lock (_gateLock)
        {
            // Concurrent 429s from one burst should reduce the limit only once.
            if (generation != _throttleGeneration) return;
            if (status == HttpStatusCode.TooManyRequests)
            {
                _providerLimit = Math.Max(1, Math.Min(_providerLimit, _deviceLimit) / 2);
                _successfulRequests = 0;
                _throttleGeneration++;
            }
            else if ((int)status is >= 200 and < 300 && _providerLimit < _deviceLimit && ++_successfulRequests >= _successesPerStep)
            {
                _providerLimit = Math.Min(_deviceLimit, _providerLimit + _additiveStep);
                _successfulRequests = 0;
                WakeWaitersIfCapacityAvailable();
                _limitRaised?.TrySetResult();
                _limitRaised = null;
            }
        }
    }

    /// <summary>
    /// Executes an HTTP call factory while retaining the concurrency permit until the caller finishes
    /// reading the response stream and disposes the returned <see cref="LeasedHttpResponse"/>.
    /// </summary>
    public async Task<LeasedHttpResponse> SendAndLeaseWithRetryAsync(
        Func<CancellationToken, Task<HttpRequestMessage>> requestFactory,
        Func<HttpRequestMessage, CancellationToken, Task<HttpResponseMessage>> sendAsync,
        CancellationToken ct = default,
        string? apiKey = null)
    {
        ArgumentNullException.ThrowIfNull(requestFactory);
        ArgumentNullException.ThrowIfNull(sendAsync);

        for (int attempt = 0; ; attempt++)
        {
            int generation = await AcquirePermitAsync(ct).ConfigureAwait(false);
            HttpResponseMessage? response = null;
            bool transferredPermit = false;
            try
            {
                // A queued request may have joined before another request received a 429.
                await WaitForCooldownAsync(ct).ConfigureAwait(false);
                using var request = await requestFactory(ct).ConfigureAwait(false);
                response = await sendAsync(request, ct).ConfigureAwait(false)
                    ?? throw new InvalidOperationException("HTTP send delegate returned a null response.");
                ObserveHttpResponse(response.StatusCode, generation);
                if (!response.IsSuccessStatusCode && ShouldRetry(response.StatusCode, response.Headers, attempt, out var delay))
                {
                    // Honor the upstream cooldown even if this request has exhausted its retries.
                    ExtendCooperativeCooldown(delay);
                    if (attempt < MaxRetries)
                    {
                        response.Dispose();
                        continue;
                    }
                }

                transferredPermit = true;
                return new LeasedHttpResponse(response, this);
            }
            catch (Exception ex) when (attempt < MaxRetries && IsRetryableException(ex, ct))
            {
                response?.Dispose();
                ExtendCooperativeCooldown(ComputeBackoffDelay(attempt));
            }
            catch (Exception ex)
            {
                response?.Dispose();
                if (ex is OperationCanceledException && ct.IsCancellationRequested) throw;
                if (IsTlsAuthenticationException(ex))
                {
                    throw new LlmTransportException(
                        "TLS certificate validation failed (possible DNS tampering or proxy interception).",
                        LlmErrorKind.TlsInterception, innerException: ex, apiKey: apiKey);
                }
                if (ex is OperationCanceledException)
                {
                    throw new LlmTransportException("LLM HTTP request timed out.", LlmErrorKind.Timeout, innerException: ex, apiKey: apiKey);
                }
                throw new LlmTransportException("Network error while contacting LLM endpoint: " + ex.Message,
                    LlmErrorKind.Network, innerException: ex, apiKey: apiKey);
            }
            finally
            {
                if (!transferredPermit) ReleasePermit();
            }
        }
    }

    /// <summary>Returns a buffered response, releasing its concurrency permit at the end of the send.</summary>
    public async Task<HttpResponseMessage> SendWithRetryAsync(
        Func<CancellationToken, Task<HttpRequestMessage>> requestFactory,
        Func<HttpRequestMessage, CancellationToken, Task<HttpResponseMessage>> sendAsync,
        CancellationToken ct = default)
    {
        var leased = await SendAndLeaseWithRetryAsync(requestFactory, sendAsync, ct).ConfigureAwait(false);
        return leased.DetachResponse();
    }

    public bool ShouldRetry(
        HttpStatusCode statusCode,
        HttpResponseHeaders? headers,
        int attempt,
        out TimeSpan retryDelay)
    {
        if (!ShouldRetryStatusOrHeaders(statusCode, headers))
        {
            retryDelay = TimeSpan.Zero;
            return false;
        }

        retryDelay = ResolveRetryDelay(headers, attempt);
        return true;
    }

    public static bool ShouldRetryStatusOrHeaders(HttpStatusCode statusCode, HttpResponseHeaders? headers)
    {
        if (TryGetHeaderValue(headers, "x-should-retry", out string? shouldRetryHeader))
        {
            if (string.Equals(shouldRetryHeader, "false", StringComparison.OrdinalIgnoreCase))
            {
                return false;
            }

            if (string.Equals(shouldRetryHeader, "true", StringComparison.OrdinalIgnoreCase))
            {
                return true;
            }
        }

        int code = (int)statusCode;
        return code switch
        {
            401 or 402 or 403 or 404 => false,
            408 or 409 or 429 or 500 or 502 or 503 or 504 or 520 or 529 => true,
            _ => false,
        };
    }

    public TimeSpan ResolveRetryDelay(HttpResponseHeaders? headers, int attempt)
    {
        if (TryGetHeaderValue(headers, "retry-after-ms", out string? retryAfterMsRaw) &&
            double.TryParse(retryAfterMsRaw, NumberStyles.Float, CultureInfo.InvariantCulture, out double ms) &&
            !double.IsNaN(ms) &&
            !double.IsInfinity(ms) &&
            ms >= 0)
        {
            var clampedMs = Math.Min(ms, MaxHeaderRetryAfterDelay.TotalMilliseconds);
            return TimeSpan.FromMilliseconds(clampedMs);
        }

        if (TryGetHeaderValue(headers, "Retry-After", out string? retryAfterRaw))
        {
            if (double.TryParse(retryAfterRaw, NumberStyles.Float, CultureInfo.InvariantCulture, out double seconds) &&
                !double.IsNaN(seconds) &&
                !double.IsInfinity(seconds) &&
                seconds >= 0)
            {
                return TimeSpan.FromSeconds(Math.Min(seconds, MaxHeaderRetryAfterDelay.TotalSeconds));
            }

            if (DateTimeOffset.TryParse(
                    retryAfterRaw,
                    CultureInfo.InvariantCulture,
                    DateTimeStyles.AssumeUniversal | DateTimeStyles.AdjustToUniversal,
                    out DateTimeOffset retryAt))
            {
                TimeSpan delta = retryAt - _utcNowProvider();
                if (delta < TimeSpan.Zero)
                {
                    return TimeSpan.Zero;
                }

                return delta > MaxHeaderRetryAfterDelay ? MaxHeaderRetryAfterDelay : delta;
            }
        }

        return ComputeBackoffDelay(attempt);
    }

    public TimeSpan ComputeBackoffDelay(int attempt)
    {
        double exponent = Math.Pow(2.0, Math.Max(0, attempt));
        double cappedMs = Math.Min(BaseDelay.TotalMilliseconds * exponent, MaxDelay.TotalMilliseconds);
        double rawJitter = _jitterProvider();
        double jitter = double.IsNaN(rawJitter) ? 0.5 : Math.Clamp(rawJitter, 0.0, 1.0);
        double factor = 0.75 + (0.25 * jitter);
        return TimeSpan.FromMilliseconds(cappedMs * factor);
    }

    public static bool IsTlsAuthenticationException(Exception? ex)
    {
        for (var current = ex; current is not null; current = current.InnerException)
        {
            if (current is AuthenticationException)
            {
                return true;
            }
        }

        return false;
    }

    public static bool IsRetryableException(Exception ex, CancellationToken callerCt)
    {
        if (ex is OperationCanceledException)
        {
            return !callerCt.IsCancellationRequested;
        }

        if (IsTlsAuthenticationException(ex))
        {
            return false;
        }

        if (ex is HttpRequestException httpEx)
        {
            if (httpEx.StatusCode is HttpStatusCode code)
            {
                return ShouldRetryStatusOrHeaders(code, headers: null);
            }

            return true;
        }

        return ex is IOException or SocketException;
    }

    private async Task WaitForCooldownAsync(CancellationToken ct)
    {
        DateTimeOffset observed = DateTimeOffset.MinValue;
        while (true)
        {
            DateTimeOffset until;
            lock (_cooldownLock) until = _cooperativeCooldownUntilUtc;
            var remaining = until - _utcNowProvider();
            if (remaining <= TimeSpan.Zero || until <= observed) return;
            observed = until;
            await _delayAsync(remaining, ct).ConfigureAwait(false);
        }
    }

    private void ExtendCooperativeCooldown(TimeSpan delay)
    {
        if (delay <= TimeSpan.Zero)
        {
            return;
        }

        DateTimeOffset candidate = _utcNowProvider() + delay;
        lock (_cooldownLock)
        {
            if (candidate > _cooperativeCooldownUntilUtc)
            {
                _cooperativeCooldownUntilUtc = candidate;
            }
        }
    }

    private static bool TryGetHeaderValue(HttpResponseHeaders? headers, string name, out string? value)
    {
        value = null;
        if (headers is null)
        {
            return false;
        }

        if (headers.TryGetValues(name, out var values))
        {
            foreach (string item in values)
            {
                if (!string.IsNullOrWhiteSpace(item))
                {
                    value = item.Trim();
                    return true;
                }
            }
        }

        return false;
    }
}
