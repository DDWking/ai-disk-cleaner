using System.IO;
using System.Net;
using System.Net.Http;
using System.Security.Authentication;
using System.Text;
using System.Text.Json;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Llm;
using Xunit;

namespace AiDiskCleaner.Tests.Agent;

public sealed class UnifiedLlmClientTests
{
    private const string SyntheticApiKey = "test-api-key";

    private sealed class CapturedHttpCall
    {
        public required HttpMethod Method { get; init; }
        public required Uri RequestUri { get; init; }
        public required Dictionary<string, string> Headers { get; init; }
        public required string Body { get; init; }
    }

    private sealed class ScriptedHttpMessageHandler : HttpMessageHandler
    {
        private readonly Func<CapturedHttpCall, int, HttpResponseMessage> _responder;
        private int _callIndex;

        public ScriptedHttpMessageHandler(Func<CapturedHttpCall, int, HttpResponseMessage> responder)
        {
            _responder = responder;
        }

        public List<CapturedHttpCall> Calls { get; } = new();

        protected override async Task<HttpResponseMessage> SendAsync(
            HttpRequestMessage request,
            CancellationToken cancellationToken)
        {
            string body = request.Content is null
                ? string.Empty
                : await request.Content.ReadAsStringAsync(cancellationToken);

            var headers = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (var h in request.Headers)
            {
                headers[h.Key] = string.Join(",", h.Value);
            }

            if (request.Content is not null)
            {
                foreach (var h in request.Content.Headers)
                {
                    headers[h.Key] = string.Join(",", h.Value);
                }
            }

            var captured = new CapturedHttpCall
            {
                Method = request.Method,
                RequestUri = request.RequestUri!,
                Headers = headers,
                Body = body,
            };

            int idx = Interlocked.Increment(ref _callIndex) - 1;
            lock (Calls)
            {
                Calls.Add(captured);
            }

            return _responder(captured, idx);
        }
    }

    private static HttpResponseMessage SseResponse(string ssePayload, HttpStatusCode status = HttpStatusCode.OK)
    {
        return new HttpResponseMessage(status)
        {
            Content = new StringContent(ssePayload, Encoding.UTF8, "text/event-stream"),
        };
    }

    private static HttpResponseMessage JsonResponse(string jsonPayload, HttpStatusCode status = HttpStatusCode.OK)
    {
        return new HttpResponseMessage(status)
        {
            Content = new StringContent(jsonPayload, Encoding.UTF8, "application/json"),
        };
    }

    private static LlmRateGate InstantRateGate(List<TimeSpan>? recordedDelays = null, double jitter = 0.5)
    {
        var now = DateTimeOffset.UnixEpoch;
        return new LlmRateGate(
            maxConcurrency: 4,
            maxRetries: 3,
            baseDelay: TimeSpan.FromMilliseconds(100),
            maxDelay: TimeSpan.FromSeconds(2),
            delayAsync: (delay, _) =>
            {
                recordedDelays?.Add(delay);
                now += delay;
                return Task.CompletedTask;
            },
            jitterProvider: () => jitter,
            utcNowProvider: () => now);
    }

    [Fact]
    public async Task SseFrameReader_ParsesCrLfMultiLineDataHeartbeatsAndEofFlush()
    {
        string raw =
            ": heartbeat keep-alive\r\n" +
            "\r\n" +
            "event: content_block_delta\r\n" +
            "data: {\"line\":1}\r\n" +
            "data: {\"line\":2}\r\n" +
            "\r\n" +
            "data: trailing-without-blank-line";

        await using var stream = new MemoryStream(Encoding.UTF8.GetBytes(raw));
        var frames = new List<SseFrame>();
        await foreach (var frame in SseFrameReader.ReadFramesAsync(stream, CancellationToken.None))
        {
            frames.Add(frame);
        }

        Assert.Equal(2, frames.Count);
        Assert.Equal("content_block_delta", frames[0].EventType);
        Assert.Equal("{\"line\":1}\n{\"line\":2}", frames[0].Data);
        Assert.Null(frames[1].EventType);
        Assert.Equal("trailing-without-blank-line", frames[1].Data);
    }

    [Fact]
    public async Task OpenAiCompletions_AssemblesToolCallDeltas_AndScopesDeepSeekReasoningToActiveTurn()
    {
        string sse = string.Join("\n",
            "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"Step 1: \"},\"finish_reason\":null}]}",
            "",
            "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"inspect folder.\",\"tool_calls\":[{\"index\":0,\"id\":\"call_abc\",\"type\":\"function\",\"function\":{\"name\":\"get_card\",\"arguments\":\"{\\\"id\\\":\"}}]},\"finish_reason\":null}]}",
            "",
            "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"f_1\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}",
            "",
            "data: {\"id\":\"c1\",\"choices\":[],\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":30,\"prompt_tokens_details\":{\"cached_tokens\":80},\"completion_tokens_details\":{\"reasoning_tokens\":12}}}",
            "",
            "data: [DONE]",
            "");

        var handler = new ScriptedHttpMessageHandler((_, _) => SseResponse(sse));
        var client = new UnifiedLlmClient(handler, InstantRateGate());
        var config = new SingleModelConfig(
            "https://api.example.test/v1",
            SyntheticApiKey,
            "deepseek-reasoner",
            LlmWireProtocol.OpenAiCompletions);

        var tools = new[]
        {
            new UnifiedToolDefinition("get_card", "Read folder card", "{\"type\":\"object\",\"properties\":{\"id\":{\"type\":\"string\"}}}"),
        };

        // History contains:
        // [0] Prior user turn + [1] prior assistant (thinking MUST BE STRIPPED) + [2] prior tool + [3] prior assistant final (STRIPPED)
        // [4] Current user turn + [5] active assistant tool step 1 (REPLAYED) + [6] tool result 1
        var history = new[]
        {
            new UnifiedChatMessage("user", [new UnifiedContentPart(UnifiedPartKind.Text, Text: "Analyze C:")]),
            new UnifiedChatMessage("assistant",
            [
                new UnifiedContentPart(UnifiedPartKind.Thinking, Text: "old-turn-thought-1"),
                new UnifiedContentPart(UnifiedPartKind.ToolCall, ToolCallId: "call_old", ToolName: "get_card", ArgumentsJson: "{\"id\":\"f_0\"}"),
            ]),
            new UnifiedChatMessage("tool", [new UnifiedContentPart(UnifiedPartKind.ToolResult, Text: "{\"ok\":true}", ToolCallId: "call_old", ToolName: "get_card")]),
            new UnifiedChatMessage("assistant",
            [
                new UnifiedContentPart(UnifiedPartKind.Thinking, Text: "old-turn-thought-2"),
                new UnifiedContentPart(UnifiedPartKind.Text, Text: "C: is clean."),
            ]),
            new UnifiedChatMessage("user", [new UnifiedContentPart(UnifiedPartKind.Text, Text: "Now analyze D:")]),
            new UnifiedChatMessage("assistant",
            [
                new UnifiedContentPart(UnifiedPartKind.Thinking, Text: "active-turn-thought"),
                new UnifiedContentPart(UnifiedPartKind.ToolCall, ToolCallId: "call_cur", ToolName: "get_card", ArgumentsJson: "{\"id\":\"f_1\"}"),
            ]),
            new UnifiedChatMessage("tool", [new UnifiedContentPart(UnifiedPartKind.ToolResult, Text: "{\"size\":4096}", ToolCallId: "call_cur", ToolName: "get_card")]),
        };

        var request = new UnifiedLlmRequest(
            "System Block 0",
            tools,
            "Snapshot Block 1",
            history);

        var response = await client.CompleteAsync(config, request, CancellationToken.None);

        Assert.Equal(LlmWireProtocol.OpenAiCompletions, response.WireProtocol);
        Assert.Equal("tool_use", response.StopReason);
        Assert.Equal(120, response.Usage.InputTokens);
        Assert.Equal(30, response.Usage.OutputTokens);
        Assert.Equal(80, response.Usage.CachedInputTokens);
        Assert.Equal(12, response.Usage.ReasoningTokens);

        var thinkingPart = Assert.Single(response.AssistantMessage.Parts, p => p.Kind == UnifiedPartKind.Thinking);
        Assert.Equal("Step 1: inspect folder.", thinkingPart.Text);

        var toolCall = Assert.Single(response.AssistantMessage.Parts, p => p.Kind == UnifiedPartKind.ToolCall);
        Assert.Equal("call_abc", toolCall.ToolCallId);
        Assert.Equal("get_card", toolCall.ToolName);
        Assert.Equal("{\"id\":\"f_1\"}", toolCall.ArgumentsJson);

        // Verify wire request format and DeepSeek reasoning_content scoping
        var sent = Assert.Single(handler.Calls);
        Assert.Equal("https://api.example.test/v1/chat/completions", sent.RequestUri.ToString());
        Assert.Equal("Bearer " + SyntheticApiKey, sent.Headers["Authorization"]);

        using var doc = JsonDocument.Parse(sent.Body);
        var messages = doc.RootElement.GetProperty("messages");
        Assert.Equal("system", messages[0].GetProperty("role").GetString());
        Assert.Equal("System Block 0", messages[0].GetProperty("content").GetString());
        Assert.Equal("user", messages[1].GetProperty("role").GetString());
        Assert.Equal("Snapshot Block 1", messages[1].GetProperty("content").GetString());

        // Prior completed turn assistant messages (indices 3 and 5 in wire messages) must NOT carry reasoning_content
        Assert.False(messages[3].TryGetProperty("reasoning_content", out _));
        Assert.False(messages[5].TryGetProperty("reasoning_content", out _));

        // Active multi-step tool-call turn assistant message (index 7) MUST replay reasoning_content
        Assert.Equal("active-turn-thought", messages[7].GetProperty("reasoning_content").GetString());
    }

    [Fact]
    public async Task OpenAiCompletions_DowngradesUnsupportedParametersOn400AndMaintainsKvCachePrefix()
    {
        var handler = new ScriptedHttpMessageHandler((call, index) =>
        {
            return index switch
            {
                0 => JsonResponse("{\"error\":{\"message\":\"Unsupported parameter: 'stream_options'\"}}", HttpStatusCode.BadRequest),
                1 => JsonResponse("{\"error\":{\"message\":\"Unrecognized request argument supplied: reasoning_effort\"}}", HttpStatusCode.BadRequest),
                2 => JsonResponse("{\"error\":{\"message\":\"Unsupported parameter: 'max_completion_tokens'\"}}", HttpStatusCode.BadRequest),
                _ => SseResponse("data: {\"choices\":[{\"delta\":{\"content\":\"OK\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"),
            };
        });

        var client = new UnifiedLlmClient(handler, InstantRateGate());
        var config = new SingleModelConfig("https://api.example.test/v1", SyntheticApiKey, "o3-mini", LlmWireProtocol.OpenAiCompletions);
        var request = new UnifiedLlmRequest(
            "Static Sys",
            Array.Empty<UnifiedToolDefinition>(),
            "Static Snap",
            [new UnifiedChatMessage("user", [new UnifiedContentPart(UnifiedPartKind.Text, Text: "ping")])]);

        var res = await client.CompleteAsync(config, request, CancellationToken.None);
        Assert.Equal("OK", res.AssistantMessage.Parts[0].Text);
        Assert.Equal(4, handler.Calls.Count);

        using var firstDoc = JsonDocument.Parse(handler.Calls[0].Body);
        Assert.True(firstDoc.RootElement.TryGetProperty("stream_options", out _));
        Assert.True(firstDoc.RootElement.TryGetProperty("reasoning_effort", out _));
        Assert.True(firstDoc.RootElement.TryGetProperty("max_completion_tokens", out _));

        using var finalDoc = JsonDocument.Parse(handler.Calls[3].Body);
        Assert.False(finalDoc.RootElement.TryGetProperty("stream_options", out _));
        Assert.False(finalDoc.RootElement.TryGetProperty("reasoning_effort", out _));
        Assert.False(finalDoc.RootElement.TryGetProperty("max_completion_tokens", out _));
        Assert.True(finalDoc.RootElement.TryGetProperty("max_tokens", out _));

        // Verify KV-cache byte-for-byte prefix identity on consecutive turns
        var adapter = new OpenAiCompletionsAdapter();
        var turn1History = new[]
        {
            new UnifiedChatMessage("user", [new UnifiedContentPart(UnifiedPartKind.Text, Text: "Hello")]),
        };
        var turn2History = new[]
        {
            turn1History[0],
            new UnifiedChatMessage("assistant", [new UnifiedContentPart(UnifiedPartKind.ToolCall, ToolCallId: "call_1", ToolName: "t", ArgumentsJson: "{}")]),
            new UnifiedChatMessage("tool", [new UnifiedContentPart(UnifiedPartKind.ToolResult, Text: "ok", ToolCallId: "call_1", ToolName: "t")]),
        };

        using var req1 = adapter.BuildRequest(config, request with { AppendOnlyHistoryBlock2 = turn1History }, MessageTranslator.Translate(turn1History, LlmWireProtocol.OpenAiCompletions), true);
        using var req2 = adapter.BuildRequest(config, request with { AppendOnlyHistoryBlock2 = turn2History }, MessageTranslator.Translate(turn2History, LlmWireProtocol.OpenAiCompletions), true);
        var req1Json = await req1.Content!.ReadAsStringAsync();
        var req2Json = await req2.Content!.ReadAsStringAsync();

        using var d1 = JsonDocument.Parse(req1Json);
        using var d2 = JsonDocument.Parse(req2Json);
        var m1 = d1.RootElement.GetProperty("messages");
        var m2 = d2.RootElement.GetProperty("messages");
        for (int i = 0; i < m1.GetArrayLength(); i++)
        {
            Assert.Equal(m1[i].GetRawText(), m2[i].GetRawText());
        }
    }

    [Fact]
    public async Task OpenAiResponses_ParsesSseAndRoundTripsEncryptedContentCallIdAndItemIdWithStoreFalse()
    {
        string sse = string.Join("\n",
            "event: response.output_item.added",
            "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"reasoning\",\"id\":\"rs_item_01\",\"summary\":[]}}",
            "",
            "event: response.reasoning_summary_text.delta",
            "data: {\"type\":\"response.reasoning_summary_text.delta\",\"output_index\":0,\"delta\":\"Checking caches.\"}",
            "",
            "event: response.output_item.done",
            "data: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"reasoning\",\"id\":\"rs_item_01\",\"encrypted_content\":\"enc_blob_xyz==\",\"summary\":[{\"type\":\"summary_text\",\"text\":\"Checking caches.\"}]}}",
            "",
            "event: response.output_item.added",
            "data: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"type\":\"function_call\",\"id\":\"fc_item_02\",\"call_id\":\"call_fn_02\",\"name\":\"query_entries\",\"arguments\":\"\"}}",
            "",
            "event: response.function_call_arguments.delta",
            "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":1,\"delta\":\"{\\\"limit\\\":5}\"}",
            "",
            "event: response.output_item.done",
            "data: {\"type\":\"response.output_item.done\",\"output_index\":1,\"item\":{\"type\":\"function_call\",\"id\":\"fc_item_02\",\"call_id\":\"call_fn_02\",\"name\":\"query_entries\",\"arguments\":\"{\\\"limit\\\":5}\"}}",
            "",
            "event: response.completed",
            "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":200,\"output_tokens\":45,\"input_tokens_details\":{\"cached_tokens\":150},\"output_tokens_details\":{\"reasoning_tokens\":20}}}}",
            "");

        var handler = new ScriptedHttpMessageHandler((_, idx) =>
            idx == 0
                ? SseResponse(sse)
                : SseResponse("event: response.output_text.delta\ndata: {\"output_index\":0,\"delta\":\"All done.\"}\n\nevent: response.completed\ndata: {\"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":260,\"output_tokens\":10}}}\n\n"));

        var client = new UnifiedLlmClient(handler, InstantRateGate());
        var config = new SingleModelConfig("https://api.example.test/v1", SyntheticApiKey, "gpt-5.2", LlmWireProtocol.OpenAiResponses);

        var turn1Req = new UnifiedLlmRequest(
            "Responses System",
            [new UnifiedToolDefinition("query_entries", "Query", "{\"type\":\"object\"}")],
            "Snapshot",
            [new UnifiedChatMessage("user", [new UnifiedContentPart(UnifiedPartKind.Text, Text: "Go")])]);

        var turn1Res = await client.CompleteAsync(config, turn1Req, CancellationToken.None);

        Assert.Equal("tool_use", turn1Res.StopReason);
        Assert.Equal(150, turn1Res.Usage.CachedInputTokens);
        Assert.Equal(20, turn1Res.Usage.ReasoningTokens);

        var think = Assert.Single(turn1Res.AssistantMessage.Parts, p => p.Kind == UnifiedPartKind.Thinking);
        Assert.Equal("rs_item_01", think.ItemId);
        Assert.Equal("enc_blob_xyz==", think.EncryptedContent);
        Assert.Equal("Checking caches.", think.Text);

        var call = Assert.Single(turn1Res.AssistantMessage.Parts, p => p.Kind == UnifiedPartKind.ToolCall);
        Assert.Equal("call_fn_02", call.ToolCallId);
        Assert.Equal("fc_item_02", call.ItemId);

        // Turn 2: replay assistant response + tool result
        var turn2History = new[]
        {
            turn1Req.AppendOnlyHistoryBlock2[0],
            turn1Res.AssistantMessage,
            new UnifiedChatMessage("tool", [new UnifiedContentPart(UnifiedPartKind.ToolResult, Text: "{\"count\":3}", ToolCallId: call.ToolCallId, ToolName: call.ToolName)]),
        };

        var turn2Res = await client.CompleteAsync(config, turn1Req with { AppendOnlyHistoryBlock2 = turn2History }, CancellationToken.None);
        Assert.Equal("All done.", turn2Res.AssistantMessage.Parts[0].Text);

        // Verify payload invariants on Turn 2
        using var doc = JsonDocument.Parse(handler.Calls[1].Body);
        var root = doc.RootElement;
        Assert.False(root.GetProperty("store").GetBoolean());
        Assert.Equal("reasoning.encrypted_content", root.GetProperty("include")[0].GetString());
        Assert.Equal("medium", root.GetProperty("reasoning").GetProperty("effort").GetString());

        var input = root.GetProperty("input");
        // [0] snapshot user, [1] user Go, [2] reasoning item, [3] function_call item, [4] function_call_output item
        Assert.Equal("reasoning", input[2].GetProperty("type").GetString());
        Assert.Equal("rs_item_01", input[2].GetProperty("id").GetString());
        Assert.Equal("enc_blob_xyz==", input[2].GetProperty("encrypted_content").GetString());

        Assert.Equal("function_call", input[3].GetProperty("type").GetString());
        Assert.Equal("fc_item_02", input[3].GetProperty("id").GetString());
        Assert.Equal("call_fn_02", input[3].GetProperty("call_id").GetString());

        Assert.Equal("function_call_output", input[4].GetProperty("type").GetString());
        Assert.Equal("call_fn_02", input[4].GetProperty("call_id").GetString());
    }

    [Theory]
    [InlineData("{\"choices\":[]}")]
    [InlineData("{\"choices\":[{\"message\":{\"content\":\"   \"}}]}")]
    public async Task ConnectionTestRejectsEmptyHttp200WithOneRequest(string body)
    {
        var handler = new ScriptedHttpMessageHandler((_, _) => JsonResponse(body));
        var client = new UnifiedLlmClient(handler, InstantRateGate());
        var result = await client.ProbeSingleModelAsync(new SingleModelConfig("https://offline.example/v1", "", "model"), default);
        Assert.False(result.Success);
        Assert.Equal("模型返回空响应，请检查模型名称与协议。", result.DiagnosticMessage);
        Assert.Single(handler.Calls);
    }

    [Fact]
    public async Task Responses_ExplicitEffortIsSentAndCannotBeDowngraded()
    {
        var handler = new ScriptedHttpMessageHandler((_, _) => JsonResponse(
            """{"error":{"message":"Unsupported reasoning effort"}}""", HttpStatusCode.BadRequest));
        var client = new UnifiedLlmClient(handler, InstantRateGate());
        var config = new SingleModelConfig("https://example.test/v1", SyntheticApiKey, "model",
            LlmWireProtocol.OpenAiResponses, ReasoningEffort: "max");
        await Assert.ThrowsAsync<LlmTransportException>(() => client.CompleteAsync(config,
            new UnifiedLlmRequest("sys", [], "", []), CancellationToken.None));
        Assert.False((await client.ProbeSingleModelAsync(config, CancellationToken.None)).Success);

        Assert.Equal(2, handler.Calls.Count);
        foreach (var call in handler.Calls)
        {
            using var body = JsonDocument.Parse(call.Body);
            Assert.Equal("max", body.RootElement.GetProperty("reasoning").GetProperty("effort").GetString());
        }
    }

    [Fact]
    public async Task Responses_ReplaysCompleteToolArgumentsAndItemsFromTheFinalSnapshot()
    {
        const string sse = """
            data: {"type":"response.function_call_arguments.delta","output_index":0,"delta":"{"}

            data: {"type":"response.completed","response":{"status":"completed","output":[{"type":"function_call","id":"fc_1","call_id":"c1","name":"inspect_path","arguments":"{\"n\":1}"},{"type":"function_call","id":"fc_2","call_id":"c2","name":"read_size","arguments":"{}"}]}}

            """;
        var handler = new ScriptedHttpMessageHandler((_, _) => SseResponse(sse));
        var client = new UnifiedLlmClient(handler, InstantRateGate());
        var config = new SingleModelConfig("https://example.test/v1", SyntheticApiKey, "gpt", LlmWireProtocol.OpenAiResponses);
        var request = new UnifiedLlmRequest("sys", [], "", []);
        var result = await client.CompleteAsync(config, request, CancellationToken.None);
        var parts = result.AssistantMessage.Parts;
        Assert.Equal(2, parts.Count);
        Assert.Equal("c1", parts[0].ToolCallId);
        Assert.Equal("{\"n\":1}", parts[0].ArgumentsJson);
        Assert.Equal("c2", parts[1].ToolCallId);
    }

    [Fact]
    public async Task AnthropicMessages_AccumulatesSignatureDelta_RedactedThinking_OmitsTemperature_AndPlacesCacheBreakpoints()
    {
        string sse = string.Join("\n",
            "event: message_start",
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":50,\"cache_read_input_tokens\":400,\"output_tokens\":0}}}",
            "",
            "event: content_block_start",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}",
            "",
            "event: content_block_delta",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"Deep analysis.\"}}",
            "",
            "event: content_block_delta",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig_chunk_1_\"}}",
            "",
            "event: content_block_delta",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig_chunk_2\"}}",
            "",
            "event: content_block_stop",
            "data: {\"type\":\"content_block_stop\",\"index\":0}",
            "",
            "event: content_block_start",
            "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"redacted_thinking\",\"data\":\"redacted_cipher_blob\"}}",
            "",
            "event: content_block_stop",
            "data: {\"type\":\"content_block_stop\",\"index\":1}",
            "",
            "event: content_block_start",
            "data: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_01\",\"name\":\"list_folders\",\"input\":{}}}",
            "",
            "event: content_block_delta",
            "data: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"drive\\\":\\\"C:\\\\\\\\Temp\\\"}\"}}",
            "",
            "event: content_block_stop",
            "data: {\"type\":\"content_block_stop\",\"index\":2}",
            "",
            "event: message_delta",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":65}}",
            "",
            "event: message_stop",
            "data: {\"type\":\"message_stop\"}",
            "");

        var handler = new ScriptedHttpMessageHandler((_, idx) =>
            idx == 0
                ? SseResponse(sse)
                : JsonResponse("{\"type\":\"message\",\"content\":[{\"type\":\"text\",\"text\":\"Complete\"}],\"stop_reason\":\"end_turn\",\"usage\":{\"input_tokens\":10,\"cache_read_input_tokens\":500,\"output_tokens\":5}}"));

        var client = new UnifiedLlmClient(handler, InstantRateGate());
        // BaseUrl already ends with /v1 to test /v1 deduplication
        var config = new SingleModelConfig("https://api.anthropic.example.test/v1", SyntheticApiKey, "claude-sonnet-4-5", LlmWireProtocol.AnthropicMessages);

        var req1 = new UnifiedLlmRequest(
            "Anthropic Sys",
            [new UnifiedToolDefinition("list_folders", "List", "{\"type\":\"object\"}")],
            "Immutable Block 1",
            [new UnifiedChatMessage("user", [new UnifiedContentPart(UnifiedPartKind.Text, Text: "Scan C:")], IsCompactionCheckpoint: true)]);

        var res1 = await client.CompleteAsync(config, req1, CancellationToken.None);

        Assert.Equal("tool_use", res1.StopReason);
        Assert.Equal(450, res1.Usage.InputTokens); // 50 fresh + 400 cache_read
        Assert.Equal(400, res1.Usage.CachedInputTokens);
        Assert.Equal(65, res1.Usage.OutputTokens);

        var thinkingParts = res1.AssistantMessage.Parts.Where(p => p.Kind == UnifiedPartKind.Thinking).ToList();
        Assert.Equal(2, thinkingParts.Count);
        Assert.False(thinkingParts[0].IsRedactedThinking);
        Assert.Equal("Deep analysis.", thinkingParts[0].Text);
        Assert.Equal("sig_chunk_1_sig_chunk_2", thinkingParts[0].Signature);
        Assert.True(thinkingParts[1].IsRedactedThinking);
        Assert.Equal("redacted_cipher_blob", thinkingParts[1].Signature);

        var toolCall = Assert.Single(res1.AssistantMessage.Parts, p => p.Kind == UnifiedPartKind.ToolCall);
        Assert.Equal("toolu_01", toolCall.ToolCallId);

        // Turn 2: replay accumulated signature + redacted_thinking + tool_result
        var history2 = new[]
        {
            req1.AppendOnlyHistoryBlock2[0],
            res1.AssistantMessage,
            new UnifiedChatMessage("tool", [new UnifiedContentPart(UnifiedPartKind.ToolResult, Text: "[]", ToolCallId: "toolu_01", ToolName: "list_folders")]),
        };

        var res2 = await client.CompleteAsync(config, req1 with { AppendOnlyHistoryBlock2 = history2 }, CancellationToken.None);
        Assert.Equal("Complete", res2.AssistantMessage.Parts[0].Text);

        var sent2 = handler.Calls[1];
        Assert.Equal("https://api.anthropic.example.test/v1/messages", sent2.RequestUri.ToString());
        Assert.Equal(SyntheticApiKey, sent2.Headers["x-api-key"]);
        Assert.Equal("2023-06-01", sent2.Headers["anthropic-version"]);

        using var doc = JsonDocument.Parse(sent2.Body);
        var root = doc.RootElement;
        Assert.False(root.TryGetProperty("temperature", out _));
        Assert.True(root.GetProperty("max_tokens").GetInt32() > root.GetProperty("thinking").GetProperty("budget_tokens").GetInt32());

        // Breakpoint 1: Block 0 (system[0])
        Assert.Equal("ephemeral", root.GetProperty("system")[0].GetProperty("cache_control").GetProperty("type").GetString());

        var msgs = root.GetProperty("messages");
        // Strict alternating roles: messages[0] = user (Block 1 + Block 2[0] checkpoint), messages[1] = assistant, messages[2] = user (tool_result)
        Assert.Equal("user", msgs[0].GetProperty("role").GetString());
        Assert.Equal("Immutable Block 1", msgs[0].GetProperty("content")[0].GetProperty("text").GetString());
        // Breakpoint 2: Block 1 has cache_control untouched
        Assert.Equal("ephemeral", msgs[0].GetProperty("content")[0].GetProperty("cache_control").GetProperty("type").GetString());
        // Breakpoint 3: Checkpoint block in Block 2[0]
        Assert.Equal("ephemeral", msgs[0].GetProperty("content")[1].GetProperty("cache_control").GetProperty("type").GetString());

        // Assistant replay preserves thinking + signature + redacted_thinking
        Assert.Equal("assistant", msgs[1].GetProperty("role").GetString());
        Assert.Equal("thinking", msgs[1].GetProperty("content")[0].GetProperty("type").GetString());
        Assert.Equal("sig_chunk_1_sig_chunk_2", msgs[1].GetProperty("content")[0].GetProperty("signature").GetString());
        Assert.Equal("redacted_thinking", msgs[1].GetProperty("content")[1].GetProperty("type").GetString());
        Assert.Equal("redacted_cipher_blob", msgs[1].GetProperty("content")[1].GetProperty("data").GetString());

        // Breakpoint 4: Tail message (tool_result)
        Assert.Equal("user", msgs[2].GetProperty("role").GetString());
        Assert.Equal("tool_result", msgs[2].GetProperty("content")[0].GetProperty("type").GetString());
        Assert.Equal("ephemeral", msgs[2].GetProperty("content")[0].GetProperty("cache_control").GetProperty("type").GetString());
    }

    [Fact]
    public async Task GeminiGenerateContent_UsesHeaderKey_StreamsSse_AndPreservesThoughtAndThoughtSignatures()
    {
        string sse = string.Join("\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"thought\":true,\"text\":\"Thinking...\"}]}}]}",
            "",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"thought\":true,\"text\":\" done.\",\"thoughtSignature\":\"dGhvdWdodFNpZw==\"},{\"text\":\"Calling tool.\",\"thoughtSignature\":\"dGV4dFNpZw==\"},{\"functionCall\":{\"name\":\"inspect_path\",\"args\":{\"path\":\"C:\\\\Temp\"}},\"thoughtSignature\":\"Y2FsbFNpZw==\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":90,\"candidatesTokenCount\":25,\"cachedContentTokenCount\":30,\"thoughtsTokenCount\":14}}",
            "");

        var handler = new ScriptedHttpMessageHandler((_, idx) =>
            idx == 0
                ? SseResponse(sse)
                : SseResponse("data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Verified.\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":120,\"candidatesTokenCount\":10}}\n\n"));

        var client = new UnifiedLlmClient(handler, InstantRateGate());
        var config = new SingleModelConfig("https://generativelanguage.googleapis.com/v1beta", SyntheticApiKey, "gemini-3-pro-preview", LlmWireProtocol.GeminiGenerateContent);

        var req1 = new UnifiedLlmRequest(
            "Gemini Sys",
            [new UnifiedToolDefinition("inspect_path", "Inspect", "{\"type\":\"object\"}")],
            "Gemini Snapshot",
            [new UnifiedChatMessage("user", [new UnifiedContentPart(UnifiedPartKind.Text, Text: "Check")])]);

        var res1 = await client.CompleteAsync(config, req1, CancellationToken.None);

        Assert.Equal("tool_use", res1.StopReason);
        Assert.Equal(30, res1.Usage.CachedInputTokens);
        Assert.Equal(14, res1.Usage.ReasoningTokens);

        var think = res1.AssistantMessage.Parts[0];
        Assert.Equal(UnifiedPartKind.Thinking, think.Kind);
        Assert.Equal("Thinking... done.", think.Text);
        Assert.Equal("dGhvdWdodFNpZw==", think.Signature);

        var text = res1.AssistantMessage.Parts[1];
        Assert.Equal(UnifiedPartKind.Text, text.Kind);
        Assert.Equal("Calling tool.", text.Text);
        Assert.Equal("dGV4dFNpZw==", text.Signature);

        var call = res1.AssistantMessage.Parts[2];
        Assert.Equal(UnifiedPartKind.ToolCall, call.Kind);
        Assert.Equal("Y2FsbFNpZw==", call.Signature);
        Assert.Equal("inspect_path", call.ToolName);

        // Turn 2 replay
        var history2 = new[]
        {
            req1.AppendOnlyHistoryBlock2[0],
            res1.AssistantMessage,
            new UnifiedChatMessage("tool", [new UnifiedContentPart(UnifiedPartKind.ToolResult, Text: "{\"safe\":true}", ToolCallId: call.ToolCallId, ToolName: call.ToolName)]),
        };

        await client.CompleteAsync(config, req1 with { AppendOnlyHistoryBlock2 = history2 }, CancellationToken.None);

        var sent2 = handler.Calls[1];
        Assert.Equal("https://generativelanguage.googleapis.com/v1beta/models/gemini-3-pro-preview:streamGenerateContent?alt=sse", sent2.RequestUri.ToString());
        Assert.DoesNotContain(SyntheticApiKey, sent2.RequestUri.ToString(), StringComparison.Ordinal);
        Assert.Equal(SyntheticApiKey, sent2.Headers["x-goog-api-key"]);

        using var doc = JsonDocument.Parse(sent2.Body);
        var contents = doc.RootElement.GetProperty("contents");
        // contents[0] = user (snapshot + Check), contents[1] = model (thought + text + functionCall), contents[2] = user (functionResponse)
        var modelParts = contents[1].GetProperty("parts");
        Assert.True(modelParts[0].GetProperty("thought").GetBoolean());
        Assert.Equal("dGhvdWdodFNpZw==", modelParts[0].GetProperty("thoughtSignature").GetString());
        Assert.Equal("dGV4dFNpZw==", modelParts[1].GetProperty("thoughtSignature").GetString());
        Assert.Equal("Y2FsbFNpZw==", modelParts[2].GetProperty("thoughtSignature").GetString());
        Assert.Equal("inspect_path", modelParts[2].GetProperty("functionCall").GetProperty("name").GetString());
    }

    [Fact]
    public void MessageTranslator_RepairsOrphanToolCalls_MergesConsecutiveToolResults_AndRemapsIdsSafely()
    {
        var veryLongIdWithPipe = "call_" + new string('a', 70) + "|fc_item_99";
        var history = new[]
        {
            new UnifiedChatMessage("user", [new UnifiedContentPart(UnifiedPartKind.Text, Text: "Start")]),
            // Orphan tool call followed immediately by another user message
            new UnifiedChatMessage("assistant",
            [
                new UnifiedContentPart(UnifiedPartKind.ToolCall, ToolCallId: "orphan_1", ToolName: "scan_tree", ArgumentsJson: "{}"),
            ]),
            new UnifiedChatMessage("user", [new UnifiedContentPart(UnifiedPartKind.Text, Text: "Retry with two tools")]),
            new UnifiedChatMessage("assistant",
            [
                new UnifiedContentPart(UnifiedPartKind.ToolCall, ToolCallId: veryLongIdWithPipe, ToolName: "tool_a", ArgumentsJson: "{}"),
                new UnifiedContentPart(UnifiedPartKind.ToolCall, ToolCallId: "call_second", ToolName: "tool_b", ArgumentsJson: "{}"),
            ]),
            // Two consecutive single-result tool turns
            new UnifiedChatMessage("tool", [new UnifiedContentPart(UnifiedPartKind.ToolResult, Text: "res_a", ToolCallId: veryLongIdWithPipe, ToolName: "tool_a")]),
            new UnifiedChatMessage("tool", [new UnifiedContentPart(UnifiedPartKind.ToolResult, Text: "res_b", ToolCallId: "call_second", ToolName: "tool_b")]),
        };

        var anthropicTranslated = MessageTranslator.Translate(history, LlmWireProtocol.AnthropicMessages);

        // Expect: user, assistant(orphan_1), synthetic tool(orphan_1), user, assistant(2 calls), merged tool(2 results)
        Assert.Equal(6, anthropicTranslated.Messages.Count);
        Assert.Equal(4, anthropicTranslated.ActiveToolTurnStartIndex);

        var syntheticTurn = anthropicTranslated.Messages[2];
        Assert.Equal("tool", syntheticTurn.Role);
        var syntheticResult = Assert.Single(syntheticTurn.Parts);
        Assert.Equal(UnifiedPartKind.ToolResult, syntheticResult.Kind);
        Assert.Equal(MessageTranslator.OrphanToolResultMessage, syntheticResult.Text);
        Assert.Equal("orphan_1", syntheticResult.ToolCallId);
        Assert.Equal("scan_tree", syntheticResult.ToolName);
        Assert.True(syntheticResult.IsToolError);

        var mergedTurn = anthropicTranslated.Messages[5];
        Assert.Equal("tool", mergedTurn.Role);
        Assert.Equal(2, mergedTurn.Parts.Count);

        string remappedId = anthropicTranslated.Messages[4].Parts[0].ToolCallId!;
        Assert.True(remappedId.Length <= 64);
        Assert.DoesNotContain("|", remappedId, StringComparison.Ordinal);
        Assert.Equal(remappedId, mergedTurn.Parts[0].ToolCallId);
        Assert.Equal("call_second", mergedTurn.Parts[1].ToolCallId);

        // Also verify EOF orphan ToolCall repair + Gemini ID synthesis
        var eofOrphan = new[]
        {
            new UnifiedChatMessage("assistant",
            [
                new UnifiedContentPart(UnifiedPartKind.ToolCall, ToolCallId: null, ToolName: "gem_tool", ArgumentsJson: "{}"),
            ]),
        };
        var geminiTranslated = MessageTranslator.Translate(eofOrphan, LlmWireProtocol.GeminiGenerateContent);
        Assert.Equal(2, geminiTranslated.Messages.Count);
        string synthGemId = geminiTranslated.Messages[0].Parts[0].ToolCallId!;
        Assert.StartsWith("gem_", synthGemId, StringComparison.Ordinal);
        Assert.Equal(synthGemId, geminiTranslated.Messages[1].Parts[0].ToolCallId);
        Assert.Equal(MessageTranslator.OrphanToolResultMessage, geminiTranslated.Messages[1].Parts[0].Text);
    }

    [Fact]
    public async Task LlmRateGate_HonorsRetryHeaders_XShouldRetry_AndFailFastRules()
    {
        // 1. retry-after-ms + Retry-After seconds + x-should-retry: true
        var delays = new List<TimeSpan>();
        var gate = InstantRateGate(delays);
        int attempt = 0;

        using var okRes = await gate.SendWithRetryAsync(
            _ => Task.FromResult(new HttpRequestMessage(HttpMethod.Post, "https://example.test/v1")),
            (_, _) =>
            {
                attempt++;
                if (attempt == 1)
                {
                    var r = new HttpResponseMessage((HttpStatusCode)429);
                    r.Headers.TryAddWithoutValidation("retry-after-ms", "123");
                    return Task.FromResult(r);
                }

                if (attempt == 2)
                {
                    var r = new HttpResponseMessage(HttpStatusCode.ServiceUnavailable);
                    r.Headers.TryAddWithoutValidation("Retry-After", "2");
                    return Task.FromResult(r);
                }

                if (attempt == 3)
                {
                    var r = new HttpResponseMessage(HttpStatusCode.BadRequest);
                    r.Headers.TryAddWithoutValidation("x-should-retry", "true");
                    return Task.FromResult(r);
                }

                return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK));
            });

        Assert.Equal(HttpStatusCode.OK, okRes.StatusCode);
        Assert.Equal(3, delays.Count);
        Assert.Equal(TimeSpan.FromMilliseconds(123), delays[0]);
        Assert.Equal(TimeSpan.FromSeconds(2), delays[1]);
        Assert.True(delays[2] > TimeSpan.Zero);

        // 2. x-should-retry: false -> fail-fast even on 429
        var noRetryDelays = new List<TimeSpan>();
        var strictGate = InstantRateGate(noRetryDelays);
        int strictCalls = 0;
        using var failFast429 = await strictGate.SendWithRetryAsync(
            _ => Task.FromResult(new HttpRequestMessage(HttpMethod.Post, "https://example.test/v1")),
            (_, _) =>
            {
                strictCalls++;
                var r = new HttpResponseMessage((HttpStatusCode)429);
                r.Headers.TryAddWithoutValidation("x-should-retry", "false");
                return Task.FromResult(r);
            });

        Assert.Equal((HttpStatusCode)429, failFast429.StatusCode);
        Assert.Equal(1, strictCalls);
        Assert.Empty(noRetryDelays);

        // 3. Fail-fast on 401, 402, 403, 404 and TLS AuthenticationException
        foreach (int code in new[] { 401, 402, 403, 404 })
        {
            Assert.False(LlmRateGate.ShouldRetryStatusOrHeaders((HttpStatusCode)code, headers: null));
        }

        foreach (int code in new[] { 408, 409, 429, 500, 502, 503, 504, 520, 529 })
        {
            Assert.True(LlmRateGate.ShouldRetryStatusOrHeaders((HttpStatusCode)code, headers: null));
        }

        var tlsEx = await Assert.ThrowsAsync<LlmTransportException>(() => strictGate.SendWithRetryAsync(
            _ => Task.FromResult(new HttpRequestMessage(HttpMethod.Post, "https://example.test/v1")),
            (_, _) => Task.FromException<HttpResponseMessage>(
                new HttpRequestException("TLS failed", new AuthenticationException("Untrusted root")))));
        Assert.Equal(LlmErrorKind.TlsInterception, tlsEx.Kind);

        // 4. Retry-After HTTP-date parsing using deterministic utcNowProvider
        var fixedNow = new DateTimeOffset(2026, 11, 27, 1, 0, 0, TimeSpan.Zero);
        var dateGate = new LlmRateGate(utcNowProvider: () => fixedNow);
        using var dateRes = new HttpResponseMessage((HttpStatusCode)429);
        dateRes.Headers.TryAddWithoutValidation("Retry-After", fixedNow.AddSeconds(7).ToString("R"));
        Assert.True(dateGate.ShouldRetry(dateRes.StatusCode, dateRes.Headers, attempt: 0, out var httpDateDelay));
        Assert.Equal(TimeSpan.FromSeconds(7), httpDateDelay);
    }

    [Theory]
    [InlineData(LlmWireProtocol.OpenAiCompletions, "/v1/chat/completions", "{\"choices\":[{\"message\":{\"content\":\"OK\"},\"finish_reason\":\"stop\"}]}")]
    [InlineData(LlmWireProtocol.OpenAiResponses, "/v1/responses", "{\"status\":\"completed\",\"output\":[{\"type\":\"reasoning\",\"summary\":[{\"type\":\"summary_text\",\"text\":\"thinking ok\"}]}]}")]
    [InlineData(LlmWireProtocol.AnthropicMessages, "/v1/messages", "{\"content\":[{\"type\":\"text\",\"text\":\"OK\"}],\"stop_reason\":\"end_turn\"}")]
    [InlineData(LlmWireProtocol.GeminiGenerateContent, "/v1beta/models/test-model:generateContent", "{\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"OK\"}]},\"finishReason\":\"STOP\"}]}")]
    public async Task ConnectionTestSendsExactlyOnceToSelectedProtocol(LlmWireProtocol protocol, string path, string reply)
    {
        var handler = new ScriptedHttpMessageHandler((call, _) =>
        {
            Assert.Equal(path, call.RequestUri.AbsolutePath);
            Assert.DoesNotContain("__dsh_probe_invalid__", call.Body);
            return JsonResponse(reply);
        });
        var client = new UnifiedLlmClient(handler, InstantRateGate());
        string baseUrl = protocol == LlmWireProtocol.GeminiGenerateContent ? "https://gateway.example.test/v1beta" : "https://gateway.example.test/v1";
        var config = new SingleModelConfig(baseUrl, SyntheticApiKey, "test-model", protocol);
        var probe = await client.ProbeSingleModelAsync(config, CancellationToken.None);
        Assert.True(probe.Success, probe.DiagnosticMessage);
        Assert.Equal(protocol, probe.ResolvedProtocol);
        Assert.Single(handler.Calls);
        Assert.False(probe.SupportsReasoningEffort);
        Assert.Equal(4, client.Adapters.Count);
        var defaultClient = new UnifiedLlmClient();
        Assert.False(await defaultClient.ProbeConnectivityAsync(CancellationToken.None));
    }

    [Theory]
    [InlineData(400)]
    [InlineData(404)]
    [InlineData(429)]
    [InlineData(503)]
    public async Task FailedConnectionTestNeverRetriesOrFallsBack(int status)
    {
        var handler = new ScriptedHttpMessageHandler((_, _) =>
            JsonResponse("{\"error\":{\"message\":\"unsupported reasoning parameter\"}}", (HttpStatusCode)status));
        var client = new UnifiedLlmClient(handler, InstantRateGate());
        var config = new SingleModelConfig("https://offline.example/v1", "", "model", LlmWireProtocol.OpenAiResponses);
        Assert.False((await client.ProbeSingleModelAsync(config, default)).Success);
        var call = Assert.Single(handler.Calls);
        Assert.EndsWith("/responses", call.RequestUri.AbsolutePath);
    }

    [Fact]
    public async Task ProtocolHardening_MaxTokensUpgrade_TruncatedSseRejected_GeminiSignedPartsPreserved_AndAnthropicBudgetSafe()
    {
        // 1. OpenAI Completions upgrades max_tokens -> max_completion_tokens when server requests it
        var upgradeHandler = new ScriptedHttpMessageHandler((_, idx) => idx == 0
            ? JsonResponse("{\"error\":{\"message\":\"Unsupported parameter: 'max_tokens' is not supported with this model. Use 'max_completion_tokens' instead.\"}}", HttpStatusCode.BadRequest)
            : SseResponse("data: {\"choices\":[{\"delta\":{\"content\":\"Upgraded\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"));
        var upgradeClient = new UnifiedLlmClient(upgradeHandler, InstantRateGate());
        var aliasCfg = new SingleModelConfig("https://api.example.test/v1", SyntheticApiKey, "custom-alias-model", LlmWireProtocol.OpenAiCompletions);
        var simpleReq = new UnifiedLlmRequest("Sys", Array.Empty<UnifiedToolDefinition>(), "", [new UnifiedChatMessage("user", [new UnifiedContentPart(UnifiedPartKind.Text, Text: "hi")])]);
        var upRes = await upgradeClient.CompleteAsync(aliasCfg, simpleReq, CancellationToken.None);
        Assert.Equal("Upgraded", upRes.AssistantMessage.Parts[0].Text);
        using (var d = JsonDocument.Parse(upgradeHandler.Calls[1].Body))
        {
            Assert.True(d.RootElement.TryGetProperty("max_completion_tokens", out _));
            Assert.False(d.RootElement.TryGetProperty("max_tokens", out _));
        }

        // 2. Truncated SSE stream without finish_reason/[DONE] throws LlmErrorKind.Protocol
        var truncHandler = new ScriptedHttpMessageHandler((_, _) =>
            SseResponse("data: {\"choices\":[{\"delta\":{\"content\":\"partial\"},\"finish_reason\":null}]}\n\n"));
        var truncClient = new UnifiedLlmClient(truncHandler, InstantRateGate());
        var truncEx = await Assert.ThrowsAsync<LlmTransportException>(() =>
            truncClient.CompleteAsync(aliasCfg, simpleReq, CancellationToken.None));
        Assert.Equal(LlmErrorKind.Protocol, truncEx.Kind);

        // 3. Gemini preserves distinct adjacent signed text parts and normalizes full :generateContent URLs
        string gemJson = "{\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Unsigned\"},{\"text\":\"PartA\",\"thoughtSignature\":\"c2lnQQ==\"},{\"text\":\"PartB\",\"thoughtSignature\":\"c2lnQg==\"}]},\"finishReason\":\"STOP\"}]}";
        var gemHandler = new ScriptedHttpMessageHandler((_, _) => JsonResponse(gemJson));
        var gemClient = new UnifiedLlmClient(gemHandler, InstantRateGate(), useStreaming: true);
        var gemCfg = new SingleModelConfig("https://generativelanguage.googleapis.com/v1beta/models/gemini-3-pro:generateContent", SyntheticApiKey, "gemini-3-pro", LlmWireProtocol.GeminiGenerateContent);
        var gemRes = await gemClient.CompleteAsync(gemCfg, simpleReq, CancellationToken.None);
        Assert.Equal(3, gemRes.AssistantMessage.Parts.Count);
        Assert.Null(gemRes.AssistantMessage.Parts[0].Signature);
        Assert.Equal("PartA", gemRes.AssistantMessage.Parts[1].Text);
        Assert.Equal("c2lnQQ==", gemRes.AssistantMessage.Parts[1].Signature);
        Assert.Equal("c2lnQg==", gemRes.AssistantMessage.Parts[2].Signature);
        Assert.Equal("https://generativelanguage.googleapis.com/v1beta/models/gemini-3-pro:streamGenerateContent?alt=sse", gemHandler.Calls[0].RequestUri.ToString());

        // 4. Anthropic skips thinking when maxTokens <= 1024 instead of sending invalid budget_tokens < 1024
        var anthAdapter = new AnthropicMessagesAdapter();
        var smallCfg = new SingleModelConfig("https://api.anthropic.example.test/v1", SyntheticApiKey, "claude-sonnet-4-5", LlmWireProtocol.AnthropicMessages, MaxOutputTokens: 512, EnableThinking: true);
        using var anthReq = anthAdapter.BuildRequest(smallCfg, simpleReq with { MaxOutputTokens = 512, EnableThinking = true }, MessageTranslator.Translate(simpleReq.AppendOnlyHistoryBlock2, LlmWireProtocol.AnthropicMessages), stream: false);
        var anthBody = await anthReq.Content!.ReadAsStringAsync();
        using var anthDoc = JsonDocument.Parse(anthBody);
        Assert.False(anthDoc.RootElement.TryGetProperty("thinking", out _));
        Assert.Equal(512, anthDoc.RootElement.GetProperty("max_tokens").GetInt32());
    }

    [Fact]
    public async Task OpenAiResponses_ThinkingDisabledSendsLowEffortForToggleModelsAndDowngradesOn400()
    {
        var handler = new ScriptedHttpMessageHandler((_, idx) => idx == 0
            ? JsonResponse("{\"error\":{\"message\":\"Unsupported parameter: 'reasoning'\"}}", HttpStatusCode.BadRequest)
            : SseResponse("event: response.output_text.delta\ndata: {\"output_index\":0,\"delta\":\"ok\"}\n\nevent: response.completed\ndata: {\"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":4,\"output_tokens\":2}}}\n\n"));

        var client = new UnifiedLlmClient(handler, InstantRateGate());
        var config = new SingleModelConfig(
            "https://api.example.test/v1",
            SyntheticApiKey,
            "commandcode/deepseek/deepseek-v4.1-flash",
            LlmWireProtocol.OpenAiResponses,
            EnableThinking: false,
            ReasoningEffort: null);
        var req = new UnifiedLlmRequest(
            "sys",
            Array.Empty<UnifiedToolDefinition>(),
            string.Empty,
            [new UnifiedChatMessage("user", [new UnifiedContentPart(UnifiedPartKind.Text, Text: "ping")])],
            EnableThinking: false);

        var res = await client.CompleteAsync(config, req, CancellationToken.None);
        Assert.Equal("ok", res.AssistantMessage.Parts[0].Text);
        Assert.Equal(2, handler.Calls.Count);

        using var firstDoc = JsonDocument.Parse(handler.Calls[0].Body);
        Assert.Equal("low", firstDoc.RootElement.GetProperty("reasoning").GetProperty("effort").GetString());
        Assert.Equal("reasoning.encrypted_content", firstDoc.RootElement.GetProperty("include")[0].GetString());

        using var secondDoc = JsonDocument.Parse(handler.Calls[1].Body);
        Assert.False(secondDoc.RootElement.TryGetProperty("reasoning", out _));
    }

    [Fact]
    public async Task SseAdapters_ExitImmediatelyOnTerminalEvent_WhenKeepAliveStreamNeverCloses()
    {
        using var timeoutCts = new CancellationTokenSource(TimeSpan.FromSeconds(2));

        // 1. OpenAI Responses: returns immediately on response.completed without [DONE] or EOF
        const string responsesSse =
            "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"ok\"}\n\n" +
            "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":4,\"output_tokens\":2}}}\n\n";
        using var responsesHttp = new HttpResponseMessage(HttpStatusCode.OK)
        {
            Content = new HangingTailSseContent(responsesSse),
        };
        var responsesAdapter = new OpenAiResponsesAdapter();
        var respCfg = new SingleModelConfig("https://api.example.test/v1", SyntheticApiKey, "gpt-5.1", LlmWireProtocol.OpenAiResponses);
        var respParsed = await responsesAdapter.ParseResponseAsync(responsesHttp, respCfg, timeoutCts.Token);
        Assert.Equal("ok", respParsed.AssistantMessage.Parts[0].Text);

        // 2. Anthropic Messages: returns immediately on message_stop without EOF
        const string anthropicSse =
            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n" +
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"done\"}}\n\n" +
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
        using var anthropicHttp = new HttpResponseMessage(HttpStatusCode.OK)
        {
            Content = new HangingTailSseContent(anthropicSse),
        };
        var anthropicAdapter = new AnthropicMessagesAdapter();
        var anthCfg = new SingleModelConfig("https://api.anthropic.example.test/v1", SyntheticApiKey, "claude-sonnet-4-5", LlmWireProtocol.AnthropicMessages);
        var anthParsed = await anthropicAdapter.ParseResponseAsync(anthropicHttp, anthCfg, timeoutCts.Token);
        Assert.Equal("done", anthParsed.AssistantMessage.Parts[0].Text);
    }

    private sealed class HangingTailSseContent(string ssePayload) : HttpContent
    {
        private readonly byte[] _bytes = Encoding.UTF8.GetBytes(ssePayload);

        protected override Task SerializeToStreamAsync(Stream stream, TransportContext? context)
            => stream.WriteAsync(_bytes).AsTask();

        protected override Task<Stream> CreateContentReadStreamAsync()
            => Task.FromResult<Stream>(new HangingTailStream(_bytes));

        protected override bool TryComputeLength(out long length)
        {
            length = -1;
            return false;
        }
    }

    private sealed class HangingTailStream(byte[] payload) : Stream
    {
        private int _offset;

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

        public override async ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancellationToken = default)
        {
            if (_offset < payload.Length)
            {
                int n = Math.Min(buffer.Length, payload.Length - _offset);
                payload.AsSpan(_offset, n).CopyTo(buffer.Span);
                _offset += n;
                return n;
            }

            await Task.Delay(Timeout.Infinite, cancellationToken).ConfigureAwait(false);
            return 0;
        }
    }
}
