using System.Net;
using System.Net.Http;
using AiDiskCleaner.Core.Llm;
using Xunit;

namespace AiDiskCleaner.Tests.Agent;

public sealed class AdaptiveLlmRateGateTests
{
    private static readonly TimeSpan TestTimeout = TimeSpan.FromSeconds(5);

    private static Task<HttpRequestMessage> CreateRequest(CancellationToken ct)
        => Task.FromResult(new HttpRequestMessage(HttpMethod.Post, "https://example.test/"));

    private static Task<HttpResponseMessage> Ok(HttpRequestMessage request, CancellationToken ct)
        => Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK));

    [Theory]
    [InlineData(32, 2)]
    [InlineData(1, 1)]
    public async Task AutoAnalysisStartsWithProbeCapacityAndPreservesLearnedLimit(int initialDeviceLimit, int expectedStart)
    {
        var gate = new LlmRateGate();
        var transport = new UnifiedLlmClient(rateGate: gate);
        transport.ConfigureAnalysisConcurrency(initialDeviceLimit);
        Assert.Equal(expectedStart, transport.CurrentAnalysisConcurrency);
        transport.ConfigureAnalysisConcurrency(32);
        var active = await Task.WhenAll(Enumerable.Range(0, expectedStart)
            .Select(_ => gate.SendAndLeaseWithRetryAsync(CreateRequest, Ok))).WaitAsync(TestTimeout);
        var extra = gate.SendWithRetryAsync(CreateRequest, Ok);
        Assert.False(extra.IsCompleted);
        foreach (var stream in active) stream.Dispose();
        using var resumed = await extra.WaitAsync(TestTimeout);

        for (int completed = expectedStart + 1; completed < 8; completed++)
        {
            transport.ConfigureAnalysisConcurrency(32);
            Assert.Equal(expectedStart, transport.CurrentAnalysisConcurrency);
            using var response = await gate.SendWithRetryAsync(CreateRequest, Ok);
        }
        transport.ConfigureAnalysisConcurrency(32);
        Assert.Equal(expectedStart + 1, transport.CurrentAnalysisConcurrency);
    }

    [Fact]
    public async Task DeviceResizePreservesOpenStreamsAndCancellingAWaiterReturnsCapacity()
    {
        var gate = new LlmRateGate(maxConcurrency: 6);
        gate.ConfigureAnalysisConcurrency(8);
        var streams = await Task.WhenAll(Enumerable.Range(0, 8)
            .Select(_ => gate.SendAndLeaseWithRetryAsync(CreateRequest, Ok))).WaitAsync(TestTimeout);

        using var cancellation = new CancellationTokenSource();
        var cancelled = gate.SendAndLeaseWithRetryAsync(CreateRequest, Ok, cancellation.Token);
        Assert.False(cancelled.IsCompleted);
        cancellation.Cancel();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => cancelled.WaitAsync(TestTimeout));

        gate.ConfigureAnalysisConcurrency(1);
        Assert.Equal(1, gate.MaxConcurrency);
        var next = gate.SendAndLeaseWithRetryAsync(CreateRequest, Ok);
        foreach (var stream in streams[..^1])
        {
            Assert.Equal(HttpStatusCode.OK, stream.Response.StatusCode);
            stream.Dispose();
        }
        Assert.False(next.IsCompleted);
        streams[^1].Dispose();
        using var nextStream = await next.WaitAsync(TestTimeout);
        Assert.Equal(HttpStatusCode.OK, nextStream.Response.StatusCode);
    }

    [Fact]
    public async Task Concurrent429sHalveOnlyOnceAndQueuedCallsHonorSharedRetryAfter()
    {
        long clockTicks = 0;
        var retryAfter = TimeSpan.FromSeconds(3);
        var delayStarted = new TaskCompletionSource<TimeSpan>(TaskCreationOptions.RunContinuationsAsynchronously);
        var finishDelay = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var gate = new LlmRateGate(
            maxConcurrency: 4, maxRetries: 0,
            utcNowProvider: () => DateTimeOffset.UnixEpoch.AddTicks(Interlocked.Read(ref clockTicks)),
            delayAsync: async (delay, ct) =>
            {
                delayStarted.TrySetResult(delay);
                await finishDelay.Task.WaitAsync(ct);
                Interlocked.Add(ref clockTicks, delay.Ticks);
            });
        var start429s = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var entered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        int inFlight = 0;
        var wave = Enumerable.Range(0, 4).Select(_ => gate.SendWithRetryAsync(CreateRequest, async (request, ct) =>
        {
            if (Interlocked.Increment(ref inFlight) == 4) entered.SetResult();
            await start429s.Task.WaitAsync(ct);
            var response = new HttpResponseMessage(HttpStatusCode.TooManyRequests);
            response.Headers.RetryAfter = new(retryAfter);
            return response;
        })).ToArray();
        await entered.Task.WaitAsync(TestTimeout);
        var queued = gate.SendWithRetryAsync(CreateRequest, Ok);
        start429s.SetResult();
        foreach (var response in await Task.WhenAll(wave).WaitAsync(TestTimeout))
        {
            using (response) Assert.Equal(HttpStatusCode.TooManyRequests, response.StatusCode);
        }

        Assert.Equal(2, gate.MaxConcurrency);
        gate.ConfigureAnalysisConcurrency(4);
        Assert.Equal(2, gate.MaxConcurrency);
        Assert.Equal(retryAfter, await delayStarted.Task.WaitAsync(TestTimeout));
        Assert.False(queued.IsCompleted);
        finishDelay.SetResult();
        using var resumed = await queued.WaitAsync(TestTimeout);
        Assert.Equal(HttpStatusCode.OK, resumed.StatusCode);

        // The resumed call counts as the first success of the new generation.
        for (int i = 1; i < 8; i++)
        {
            Assert.Equal(2, gate.MaxConcurrency);
            using var response = await gate.SendWithRetryAsync(CreateRequest, Ok).WaitAsync(TestTimeout);
        }
        Assert.Equal(3, gate.MaxConcurrency);
        for (int i = 0; i < 24; i++)
        {
            using var response = await gate.SendWithRetryAsync(CreateRequest, Ok).WaitAsync(TestTimeout);
        }
        Assert.Equal(4, gate.MaxConcurrency);
    }

    [Fact]
    public async Task OneRequestStillGetsThroughAfterRateLimitingAtTheFloor()
    {
        var gate = new LlmRateGate(maxConcurrency: 1, maxRetries: 0);
        using var limited = await gate.SendWithRetryAsync(CreateRequest, (request, ct) =>
        {
            var response = new HttpResponseMessage(HttpStatusCode.TooManyRequests);
            response.Headers.RetryAfter = new(TimeSpan.Zero);
            return Task.FromResult(response);
        });
        Assert.Equal(1, gate.MaxConcurrency);
        using var ok = await gate.SendAndLeaseWithRetryAsync(CreateRequest, Ok).WaitAsync(TestTimeout);
        Assert.Equal(HttpStatusCode.OK, ok.Response.StatusCode);
    }
}
