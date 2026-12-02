using System.Threading.Channels;

namespace AiDiskCleaner.Core.Contracts;

/// <summary>
/// Throttled one-way UI event kind emitted from Agent background sessions to WPF ViewModels.
/// </summary>
public enum AgentUiEventKind
{
    SessionStarted = 0,
    TurnCompleted = 1,
    ToolExecuted = 2,
    SawtoothCompacted = 3,
    CardProposed = 4,
    CardApprovedByReviewer = 5,
    CardMovedToKeepList = 6,
    SessionWarning = 7,
    RunCompleted = 8,
    PartitionProgress = 9,
    ModelThinking = 10,
    ToolStarted = 11,
    ReviewStarted = 12,
    SessionCompleted = 13,
    CardRevoked = 14,
}

public sealed record AgentPartitionProgress(
    int CompletedEntities,
    int TotalEntities,
    int CompletedPartitions,
    int TotalPartitions,
    int ConcurrencyLimit);

/// <summary>
/// Immutable event payload streamed over Channel&lt;AgentUiEvent&gt; without background Dispatcher.Invoke.
/// </summary>
public sealed record AgentUiEvent(
    AgentUiEventKind Kind,
    string SessionId,
    string Message,
    DecisionCardV2? Card = null,
    KeptTrustItem? KeptItem = null,
    UnifiedTokenUsage? CumulativeUsage = null,
    AgentPartitionProgress? PartitionProgress = null,
    string? ActivityToolName = null);

/// <summary>
/// Output of DP6 IsolatedLlmPlanReviewer (zero-history 4D Delete Regret Simulator + SHA-256 signature).
/// </summary>
public sealed record PlanReviewVerdict(
    bool Approved,
    string? ReviewSignature,
    string VerdictReason,
    ExecutorAction VerifiedAction,
    IReadOnlyList<string> VerifiedCanonicalPaths,
    RiskTier FinalTier);

/// <summary>
/// DP6 red-team plan reviewer and deterministic SHA-256 signature verifier.
/// </summary>
public interface IV4PlanReviewer : IPlanReviewer
{
    Task<PlanReviewVerdict> ReviewCandidateCardAsync(
        SingleModelConfig? modelConfig,
        DecisionCardV2 candidateCard,
        LogicalEntityRecord? entityContext,
        CancellationToken ct);

    bool VerifyReviewSignature(
        string expectedSignature,
        string scanId,
        ExecutorAction action,
        IReadOnlyList<string> canonicalPaths,
        string? canonicalCommand,
        string actionOptionsJson);
}

/// <summary>
/// Aggregated multi-session analysis result returned by DP5 V4AgentOrchestrator.
/// </summary>
public sealed record AgentAnalysisResult(
    string ScanId,
    IReadOnlyList<DecisionCardV2> ApprovedCards,
    IReadOnlyList<KeptTrustItem> RejectedToKeepItems,
    UnifiedTokenUsage TotalUsage,
    int SawtoothCompactionCount);

/// <summary>
/// DP5 Pi-adapted machine-in/machine-out multi-session orchestrator contract implemented by Track 3.
/// </summary>
public interface IV4AgentOrchestrator : INamed
{
    Task<AgentAnalysisResult> AnalyzeGraphAsync(
        SingleModelConfig modelConfig,
        EntityGraphSnapshot graphSnapshot,
        string layerAContext,
        ChannelWriter<AgentUiEvent>? uiEvents,
        CancellationToken ct);
}
