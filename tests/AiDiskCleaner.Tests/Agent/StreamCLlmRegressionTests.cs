using System.IO;
using System.Net;
using System.Net.Http;
using System.Text;
using System.Text.Json;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Llm;
using AiDiskCleaner.Services;
using Xunit;

namespace AiDiskCleaner.Tests.Agent;

public sealed class StreamCLlmRegressionTests
{
    private const string Key = "opaque-configured-credential-123";
    private const string LiteralKey = "sk-offlinefixture123456789";
    private static readonly SingleModelConfig Config = new("https://offline.example/v1", Key, "gpt-5.1", LlmWireProtocol.OpenAiCompletions);
    private static readonly UnifiedLlmRequest Request = new("sys", [], "", [new("user", [new(UnifiedPartKind.Text, Text: "ping")])]);
    private static readonly TimeSpan TestTimeout = TimeSpan.FromSeconds(5);

    [Theory]
    [InlineData(400)]
    [InlineData(401)]
    [InlineData(500)]
    public async Task HttpErrorsAndProbeDiagnosticsScrubConfiguredAndRecognizableKeys(int status)
    {
        string body = JsonSerializer.Serialize(new { error = new { message = $"Rejected {Key}; {LiteralKey}" } });
        using var handler = new Handler((_, _) => Task.FromResult(Json(body, (HttpStatusCode)status)));
        var client = new UnifiedLlmClient(handler, new LlmRateGate(maxRetries: 0));

        var error = await Assert.ThrowsAsync<LlmTransportException>(() => client.CompleteAsync(Config, Request, default));
        AssertScrubbed(error.Message + error.RawResponseBody + error);
        Assert.Equal((HttpStatusCode)status, error.StatusCode);
        Assert.Contains("Rejected", error.Message);

        var probe = await client.ProbeSingleModelAsync(Config, default);
        Assert.False(probe.Success);
        AssertScrubbed(probe.DiagnosticMessage);
    }

    [Theory]
    [InlineData(LlmWireProtocol.OpenAiCompletions, false)]
    [InlineData(LlmWireProtocol.OpenAiCompletions, true)]
    [InlineData(LlmWireProtocol.OpenAiResponses, false)]
    [InlineData(LlmWireProtocol.OpenAiResponses, true)]
    [InlineData(LlmWireProtocol.AnthropicMessages, false)]
    [InlineData(LlmWireProtocol.AnthropicMessages, true)]
    [InlineData(LlmWireProtocol.GeminiGenerateContent, false)]
    [InlineData(LlmWireProtocol.GeminiGenerateContent, true)]
    public async Task ProviderErrorsInsideSuccessfulJsonAndSseResponsesAreScrubbed(LlmWireProtocol protocol, bool sse)
    {
        var adapter = Adapter(protocol);
        string body = JsonSerializer.Serialize(new { type = "error", error = new { message = $"Rejected {Key} and {LiteralKey}" } });
        using var response = sse
            ? new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent("event: error\ndata: " + body + "\n\n", Encoding.UTF8, "text/event-stream") }
            : Json(body);

        var error = await Assert.ThrowsAsync<LlmTransportException>(() => adapter.ParseResponseAsync(response, Config, default));

        AssertScrubbed(error.Message + error.RawResponseBody + error);
        Assert.Contains("Rejected", error.Message);
    }

    [Fact]
    public async Task TransportFailuresScrubTheConfiguredKeyIncludingTheInnerException()
    {
        using var handler = new Handler((_, _) => Task.FromException<HttpResponseMessage>(
            new HttpRequestException("rejected " + Key, new IOException("echoed " + LiteralKey))));
        var client = new UnifiedLlmClient(handler, new LlmRateGate(maxRetries: 0));

        var error = await Assert.ThrowsAsync<LlmTransportException>(() => client.CompleteAsync(Config, Request, default));

        Assert.Equal(LlmErrorKind.Network, error.Kind);
        AssertScrubbed(error.ToString());
    }

    [Fact]
    public void StructuredLogFormattingScrubsBothMessages()
    {
        var entry = new LogEntry(DateTime.UnixEpoch, LogLevel.Error, "offline", "", "",
            "technical " + LiteralKey, UserMessage: "echoed password=private-log-value");
        string formatted = entry.Format();
        Assert.DoesNotContain(LiteralKey, formatted);
        Assert.DoesNotContain("private-log-value", formatted);
        Assert.Contains(LogRedactor.Mask, formatted);
    }

    [Theory]
    [InlineData("headers")]
    [InlineData("success-body")]
    [InlineData("error-body")]
    public async Task ConnectionTestDeadlineCoversHeadersAndBodies(string phase)
    {
        var hanging = new KeepOpenStream("");
        int calls = 0;
        using var handler = new Handler(async (_, ct) =>
        {
            calls++;
            if (phase == "headers")
                await Task.Delay(Timeout.InfiniteTimeSpan, ct);
            if (phase == "success-body" || phase == "error-body")
            {
                var response = new HttpResponseMessage(phase == "success-body" ? HttpStatusCode.OK : HttpStatusCode.BadRequest)
                    { Content = new StreamContent(hanging) };
                response.Content.Headers.ContentType = new("application/json");
                return response;
            }
            return Json("""{"choices":[{"message":{"role":"assistant","content":"OK"},"finish_reason":"stop"}]}""");
        });
        var client = new UnifiedLlmClient(handler, streamReadTimeout: TimeSpan.FromMilliseconds(200));

        var result = await client.ProbeSingleModelAsync(Config, default).WaitAsync(TestTimeout);

        Assert.False(result.Success);
        Assert.Contains("timed out", result.DiagnosticMessage);
        Assert.Equal(1, calls);
        if (phase.EndsWith("body", StringComparison.Ordinal)) Assert.True(hanging.WasDisposed);
    }

    [Fact]
    public async Task ConnectionTestReadsReplyWithACancelableDeadline()
    {
        var tokens = new List<CancellationToken>();
        using var handler = new Handler((_, _) =>
        {
            return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK)
            {
                Content = new RecordingJsonContent("""{"choices":[{"message":{"role":"assistant","content":"OK"},"finish_reason":"stop"}]}""", tokens),
            });
        });
        var client = new UnifiedLlmClient(handler);

        var result = await client.ProbeSingleModelAsync(Config, default);

        Assert.True(result.Success);
        Assert.False(result.SupportsReasoningEffort);
        Assert.True(Assert.Single(tokens).CanBeCanceled);
    }

    [Fact]
    public async Task ProbePreservesCallerCancellation()
    {
        using var cancellation = new CancellationTokenSource();
        cancellation.Cancel();
        using var handler = new Handler((_, _) => throw new InvalidOperationException("Must not send"));
        var client = new UnifiedLlmClient(handler, new LlmRateGate(maxRetries: 0));
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => client.ProbeSingleModelAsync(Config, cancellation.Token));
    }

    [Theory]
    [InlineData("gpt-5.1")]
    [InlineData("commandcode/deepseek/deepseek-v4.1-flash")]
    public async Task LowEffortResponsesRequestAndReplayEncryptedReasoning(string model)
    {
        var adapter = new OpenAiResponsesAdapter();
        var config = Config with { ModelId = model, EnableThinking = false, PreferredProtocol = LlmWireProtocol.OpenAiResponses };
        var request = Request with { EnableThinking = false };
        using var first = adapter.BuildRequest(config, request, MessageTranslator.Translate(request.AppendOnlyHistoryBlock2, adapter.WireProtocol), false);
        using var firstJson = JsonDocument.Parse(await first.Content!.ReadAsStringAsync());
        Assert.Equal("low", firstJson.RootElement.GetProperty("reasoning").GetProperty("effort").GetString());
        Assert.Equal("reasoning.encrypted_content", firstJson.RootElement.GetProperty("include")[0].GetString());

        using var response = Json("""{"status":"completed","output":[{"type":"reasoning","id":"rs_1","encrypted_content":"opaque-reasoning","summary":[]},{"type":"function_call","id":"fc_1","call_id":"call_1","name":"inspect","arguments":"{}"}]}""");
        var parsed = await adapter.ParseResponseAsync(response, config, default);
        var next = request with { AppendOnlyHistoryBlock2 = [request.AppendOnlyHistoryBlock2[0], parsed.AssistantMessage,
            new("tool", [new(UnifiedPartKind.ToolResult, ToolCallId: "call_1", ToolName: "inspect", Text: "done")])] };
        using var continuation = adapter.BuildRequest(config, next, MessageTranslator.Translate(next.AppendOnlyHistoryBlock2, adapter.WireProtocol), false);
        using var json = JsonDocument.Parse(await continuation.Content!.ReadAsStringAsync());
        Assert.False(json.RootElement.GetProperty("store").GetBoolean());
        var reasoning = Assert.Single(json.RootElement.GetProperty("input").EnumerateArray(),
            item => item.TryGetProperty("type", out var type) && type.GetString() == "reasoning");
        Assert.Equal("rs_1", reasoning.GetProperty("id").GetString());
        Assert.Equal("opaque-reasoning", reasoning.GetProperty("encrypted_content").GetString());
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void NormalizedAndAlreadyValidToolIdsNeverCollideAndResultsStayPaired(bool reverse)
    {
        string[] ids = reverse ? ["call_a", "call/a"] : ["call/a", "call_a"];
        var history = new UnifiedChatMessage[]
        {
            new("assistant", ids.Select((id, i) => new UnifiedContentPart(UnifiedPartKind.ToolCall, ToolCallId: id, ToolName: "tool" + i, ArgumentsJson: "{}")).ToArray()),
            new("tool", ids.Select((id, i) => new UnifiedContentPart(UnifiedPartKind.ToolResult, ToolCallId: id, ToolName: "tool" + i, Text: "done")).ToArray()),
        };
        var translated = MessageTranslator.Translate(history, LlmWireProtocol.OpenAiResponses);
        var calls = translated.Messages[0].Parts.Select(p => p.ToolCallId).ToArray();
        Assert.Equal(2, calls.Distinct().Count());
        Assert.Equal(calls, translated.Messages[1].Parts.Select(p => p.ToolCallId));
        var repeated = MessageTranslator.Translate(history.Concat(history).ToArray(), LlmWireProtocol.OpenAiResponses);
        Assert.Equal(calls, repeated.Messages[2].Parts.Select(p => p.ToolCallId));
    }

    [Theory]
    [InlineData("1e100", 60)]
    [InlineData("1.7976931348623157E+308", 60)]
    [InlineData("0", 0)]
    [InlineData("2.5", 2.5)]
    public void NumericRetryAfterIsClampedBeforeTimeSpanConversion(string value, double expectedSeconds)
    {
        using var response = new HttpResponseMessage(HttpStatusCode.TooManyRequests);
        response.Headers.TryAddWithoutValidation("Retry-After", value);
        Assert.Equal(TimeSpan.FromSeconds(expectedSeconds), new LlmRateGate().ResolveRetryDelay(response.Headers, 0));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task GeminiFinishesWithoutEofAfterTerminalCandidateAndUsage(bool separateUsage)
    {
        const string candidate = "\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"done\",\"thoughtSignature\":\"signed\"}]},\"finishReason\":\"STOP\"}]";
        const string usage = "\"usageMetadata\":{\"promptTokenCount\":7,\"candidatesTokenCount\":3}";
        string sse = separateUsage ? "data: {" + candidate + "}\n\ndata: {" + usage + "}\n\n"
            : "data: {" + candidate + "," + usage + "}\n\n";
        var stream = new KeepOpenStream(sse);
        using var response = new HttpResponseMessage(HttpStatusCode.OK) { Content = new StreamContent(stream) };
        response.Content.Headers.ContentType = new("text/event-stream");
        using var timeout = new CancellationTokenSource(TestTimeout);

        var parsed = await new GeminiGenerateContentAdapter().ParseResponseAsync(response, Config, timeout.Token);

        Assert.Equal("stop", parsed.StopReason);
        Assert.Equal(7, parsed.Usage.InputTokens);
        Assert.Equal(3, parsed.Usage.OutputTokens);
        Assert.Equal("signed", Assert.Single(parsed.AssistantMessage.Parts).Signature);
        Assert.True(stream.WasDisposed);
    }

    private static void AssertScrubbed(string value)
    {
        Assert.DoesNotContain(Key, value);
        Assert.DoesNotContain(LiteralKey, value);
        Assert.Contains(LogRedactor.Mask, value);
    }

    private static HttpResponseMessage Json(string body, HttpStatusCode status = HttpStatusCode.OK) => new(status)
        { Content = new StringContent(body, Encoding.UTF8, "application/json") };

    private static IUnifiedProtocolAdapter Adapter(LlmWireProtocol protocol) => protocol switch
    {
        LlmWireProtocol.OpenAiCompletions => new OpenAiCompletionsAdapter(),
        LlmWireProtocol.OpenAiResponses => new OpenAiResponsesAdapter(),
        LlmWireProtocol.AnthropicMessages => new AnthropicMessagesAdapter(),
        _ => new GeminiGenerateContentAdapter(),
    };

    private sealed class Handler(Func<HttpRequestMessage, CancellationToken, Task<HttpResponseMessage>> send) : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
            => send(request, cancellationToken);
    }

    private sealed class RecordingJsonContent : HttpContent
    {
        private readonly byte[] _bytes;
        private readonly List<CancellationToken> _tokens;
        public RecordingJsonContent(string json, List<CancellationToken> tokens)
        {
            _bytes = Encoding.UTF8.GetBytes(json);
            _tokens = tokens;
            Headers.ContentType = new("application/json");
        }
        protected override Task SerializeToStreamAsync(Stream stream, TransportContext? context)
            => SerializeToStreamAsync(stream, context, CancellationToken.None);
        protected override Task SerializeToStreamAsync(Stream stream, TransportContext? context, CancellationToken cancellationToken)
        {
            _tokens.Add(cancellationToken);
            return stream.WriteAsync(_bytes, cancellationToken).AsTask();
        }
        protected override bool TryComputeLength(out long length) { length = _bytes.Length; return true; }
    }

    private sealed class KeepOpenStream(string text) : Stream
    {
        private readonly byte[] _payload = Encoding.UTF8.GetBytes(text);
        private int _offset;
        public bool WasDisposed { get; private set; }
        public override bool CanRead => true;
        public override bool CanSeek => false;
        public override bool CanWrite => false;
        public override long Length => throw new NotSupportedException();
        public override long Position { get => _offset; set => throw new NotSupportedException(); }
        public override void Flush() { }
        public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
        public override void SetLength(long value) => throw new NotSupportedException();
        public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();
        public override int Read(byte[] buffer, int offset, int count) => throw new NotSupportedException();
        public override Task<int> ReadAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken)
            => ReadAsync(buffer.AsMemory(offset, count), cancellationToken).AsTask();
        public override async ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancellationToken = default)
        {
            if (_offset < _payload.Length)
            {
                int count = Math.Min(buffer.Length, _payload.Length - _offset);
                _payload.AsMemory(_offset, count).CopyTo(buffer);
                _offset += count;
                return count;
            }
            await Task.Delay(Timeout.InfiniteTimeSpan, cancellationToken);
            return 0;
        }
        protected override void Dispose(bool disposing) { WasDisposed = true; base.Dispose(disposing); }
    }
}
