namespace AiDiskCleaner.Core.Contracts;

/// <summary>
/// Supported wire protocols under the zero-SDK UnifiedLlm IR.
/// </summary>
public enum LlmWireProtocol
{
    AutoDetect = 0,
    OpenAiCompletions = 1,
    OpenAiResponses = 2,
    AnthropicMessages = 3,
    GeminiGenerateContent = 4,
}

/// <summary>
/// Single global model configuration shared across Agent exploration, compaction, and red-team review.
/// </summary>
public sealed record SingleModelConfig(
    string BaseUrl,
    string ApiKey,
    string ModelId,
    LlmWireProtocol PreferredProtocol = LlmWireProtocol.AutoDetect,
    int ContextWindowTokens = 128_000,
    int MaxOutputTokens = 8_192,
    bool EnableThinking = true,
    string? ReasoningEffort = null);

/// <summary>
/// Result of the low-cost GatewayProtocolProbe (MaxOutputTokens=64 + __dsh_probe_invalid__ sentinel check).
/// </summary>
public sealed record GatewayProbeResult(
    bool Success,
    LlmWireProtocol ResolvedProtocol,
    bool SupportsTools,
    bool SupportsReasoningEffort,
    long LatencyMs,
    string DiagnosticMessage);

/// <summary>
/// Discriminator for UnifiedContentPart in protocol-agnostic conversation history.
/// </summary>
public enum UnifiedPartKind
{
    Text = 0,
    Thinking = 1,
    ToolCall = 2,
    ToolResult = 3,
}

/// <summary>
/// Protocol-agnostic content block preserving provider thinking signatures and encrypted reasoning tokens.
/// </summary>
public sealed record UnifiedContentPart(
    UnifiedPartKind Kind,
    string? Text = null,
    string? Signature = null,
    string? EncryptedContent = null,
    bool IsRedactedThinking = false,
    string? ToolCallId = null,
    string? ItemId = null,
    string? ToolName = null,
    string? ArgumentsJson = null,
    bool IsToolError = false);

/// <summary>
/// Immutable message node inside AppendOnlyHistoryBlock2.
/// </summary>
public sealed record UnifiedChatMessage(
    string Role,
    IReadOnlyList<UnifiedContentPart> Parts,
    bool IsCompactionCheckpoint = false);

/// <summary>
/// Deterministically serialized tool schema definition placed in Block 0.
/// </summary>
public sealed record UnifiedToolDefinition(
    string Name,
    string Description,
    string CanonicalParametersJson);

/// <summary>
/// 3-block append-only LLM request layout engineered to maximize provider KV-cache hit rates:
/// Block 0 (static byte-identical system + sorted tools) +
/// Block 1 (immutable scan reconciliation & entity subgraph snapshot) +
/// Block 2 (strictly append-only turn history; sawtooth compacted only at >=80% ContextWindow).
/// </summary>
public sealed record UnifiedLlmRequest(
    string SystemPromptBlock0,
    IReadOnlyList<UnifiedToolDefinition> CanonicalToolsBlock0,
    string ImmutableSnapshotBlock1,
    IReadOnlyList<UnifiedChatMessage> AppendOnlyHistoryBlock2,
    int MaxOutputTokens = 8_192,
    bool EnableThinking = true);

/// <summary>
/// Token accounting including cached prefix hits and reasoning tokens.
/// </summary>
public sealed record UnifiedTokenUsage(
    int InputTokens,
    int OutputTokens,
    int CachedInputTokens = 0,
    int ReasoningTokens = 0)
{
    public static UnifiedTokenUsage Zero { get; } = new(0, 0, 0, 0);

    public UnifiedTokenUsage Add(UnifiedTokenUsage other) => new(
        InputTokens + other.InputTokens,
        OutputTokens + other.OutputTokens,
        CachedInputTokens + other.CachedInputTokens,
        ReasoningTokens + other.ReasoningTokens);
}

/// <summary>
/// Normalized response returned by any of the 4 wire protocol adapters.
/// </summary>
public sealed record UnifiedLlmResponse(
    UnifiedChatMessage AssistantMessage,
    UnifiedTokenUsage Usage,
    string StopReason,
    LlmWireProtocol WireProtocol);

/// <summary>
/// DP3 + DP4 unified transport & protocol auto-probing client contract implemented by Track 3.
/// </summary>
public interface IUnifiedLlmClient : IModelTransport
{
    Task<GatewayProbeResult> ProbeSingleModelAsync(
        SingleModelConfig config,
        CancellationToken ct);

    Task<UnifiedLlmResponse> CompleteAsync(
        SingleModelConfig config,
        UnifiedLlmRequest request,
        CancellationToken ct);
}
