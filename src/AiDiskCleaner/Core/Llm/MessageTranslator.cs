using System.Security.Cryptography;
using System.Text;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.Core.Llm;

/// <summary>
/// Normalized append-only Block 2 conversation history plus active tool-turn boundary
/// used for KV-cache-preserving message replay across all 4 protocols.
/// </summary>
public sealed record TranslatedHistory(
    IReadOnlyList<UnifiedChatMessage> Messages,
    int ActiveToolTurnStartIndex);

/// <summary>
/// Pure deterministic message translator over Block 2 history:
/// 1. Repairs orphan ToolCalls lacking matching ToolResults before next non-tool turn or EOF.
/// 2. Merges consecutive ToolResult-only turns into one logical tool group message.
/// 3. Normalizes/remaps ToolCall IDs safely per target wire protocol without breaking ToolCall-ToolResult pairing.
/// 4. Computes ActiveToolTurnStartIndex (index after the last non-tool-result user message).
/// 5. Preserves well-formed earlier messages unmodified to maintain 100% prefix KV-cache hit rates.
/// </summary>
public static class MessageTranslator
{
    public const string OrphanToolResultMessage = "No result provided";

    public static TranslatedHistory Translate(
        IReadOnlyList<UnifiedChatMessage> history,
        LlmWireProtocol targetProtocol = LlmWireProtocol.OpenAiCompletions,
        string? targetModelId = null)
    {
        ArgumentNullException.ThrowIfNull(history);

        if (history.Count == 0)
        {
            return new TranslatedHistory(Array.Empty<UnifiedChatMessage>(), 0);
        }

        // Step 1: Normalize ToolCall IDs consistently across ToolCall -> ToolResult,
        // preserving already-valid IDs untouched for KV-cache stability.
        var idRemap = new Dictionary<string, string>(StringComparer.Ordinal);
        var usedIds = new HashSet<string>(StringComparer.Ordinal);
        var normalizedStep = new List<UnifiedChatMessage>(history.Count);
        var pendingCalls = new List<(string? RawId, string? NormalizedId, string? ToolName)>();
        var matchedPendingIndices = new HashSet<int>();

        for (int msgIndex = 0; msgIndex < history.Count; msgIndex++)
        {
            var msg = history[msgIndex];
            if (IsAssistantMessage(msg))
            {
                pendingCalls.Clear();
                matchedPendingIndices.Clear();
                List<UnifiedContentPart>? modifiedParts = null;

                for (int partIndex = 0; partIndex < msg.Parts.Count; partIndex++)
                {
                    var part = msg.Parts[partIndex];
                    if (part.Kind != UnifiedPartKind.ToolCall)
                    {
                        modifiedParts?.Add(part);
                        continue;
                    }

                    var (normId, normItemId) = NormalizeToolCallIds(
                        part.ToolCallId,
                        part.ItemId,
                        msgIndex,
                        partIndex,
                        targetProtocol,
                        usedIds, idRemap);

                    if (!string.IsNullOrEmpty(part.ToolCallId))
                    {
                        idRemap[part.ToolCallId] = normId;
                    }

                    pendingCalls.Add((part.ToolCallId, normId, part.ToolName));

                    if (!string.Equals(part.ToolCallId, normId, StringComparison.Ordinal) ||
                        !string.Equals(part.ItemId, normItemId, StringComparison.Ordinal))
                    {
                        modifiedParts ??= ClonePrefix(msg.Parts, partIndex);
                        modifiedParts.Add(part with { ToolCallId = normId, ItemId = normItemId });
                    }
                    else
                    {
                        modifiedParts?.Add(part);
                    }
                }

                normalizedStep.Add(modifiedParts is null ? msg : msg with { Parts = modifiedParts });
            }
            else if (IsToolResultTurn(msg))
            {
                List<UnifiedContentPart>? modifiedParts = null;

                for (int partIndex = 0; partIndex < msg.Parts.Count; partIndex++)
                {
                    var part = msg.Parts[partIndex];
                    if (part.Kind != UnifiedPartKind.ToolResult)
                    {
                        modifiedParts?.Add(part);
                        continue;
                    }

                    string? resolvedId = ResolveToolResultId(
                        part,
                        pendingCalls,
                        matchedPendingIndices,
                        idRemap,
                        targetProtocol,
                        usedIds);

                    if (!string.Equals(part.ToolCallId, resolvedId, StringComparison.Ordinal))
                    {
                        modifiedParts ??= ClonePrefix(msg.Parts, partIndex);
                        modifiedParts.Add(part with { ToolCallId = resolvedId });
                    }
                    else
                    {
                        modifiedParts?.Add(part);
                    }
                }

                normalizedStep.Add(modifiedParts is null ? msg : msg with { Parts = modifiedParts });
            }
            else
            {
                pendingCalls.Clear();
                matchedPendingIndices.Clear();
                normalizedStep.Add(msg);
            }
        }

        // Step 2: Merge consecutive ToolResult-only turns AND repair orphan ToolCalls
        // without mutating already well-formed messages.
        var result = new List<UnifiedChatMessage>(normalizedStep.Count);
        int i = 0;
        while (i < normalizedStep.Count)
        {
            var current = normalizedStep[i];
            if (IsToolResultTurn(current))
            {
                // Merge consecutive ToolResult-only turns into one logical group.
                var merged = ConsumeAndMergeToolResultRun(normalizedStep, ref i);
                result.Add(merged);
                continue;
            }

            result.Add(current);
            i++;

            if (!IsAssistantMessage(current))
            {
                continue;
            }

            var toolCalls = GetToolCalls(current);
            if (toolCalls.Count == 0)
            {
                continue;
            }

            // Collect immediately following consecutive ToolResult-only turns (if any).
            UnifiedChatMessage? existingToolGroup = null;
            if (i < normalizedStep.Count && IsToolResultTurn(normalizedStep[i]))
            {
                existingToolGroup = ConsumeAndMergeToolResultRun(normalizedStep, ref i);
            }

            var answeredIds = new HashSet<string>(StringComparer.Ordinal);
            if (existingToolGroup is not null)
            {
                foreach (var p in existingToolGroup.Parts)
                {
                    if (p.Kind == UnifiedPartKind.ToolResult && !string.IsNullOrEmpty(p.ToolCallId))
                    {
                        answeredIds.Add(p.ToolCallId);
                    }
                }
            }

            List<UnifiedContentPart>? missingResults = null;
            foreach (var tc in toolCalls)
            {
                string tcId = tc.ToolCallId ?? string.Empty;
                if (tcId.Length == 0 || !answeredIds.Contains(tcId))
                {
                    missingResults ??= new List<UnifiedContentPart>();
                    missingResults.Add(new UnifiedContentPart(
                        UnifiedPartKind.ToolResult,
                        Text: OrphanToolResultMessage,
                        ToolCallId: tc.ToolCallId,
                        ToolName: tc.ToolName,
                        IsToolError: true));
                    if (tcId.Length > 0)
                    {
                        answeredIds.Add(tcId);
                    }
                }
            }

            if (existingToolGroup is null)
            {
                if (missingResults is not null)
                {
                    result.Add(new UnifiedChatMessage("tool", missingResults));
                }
            }
            else if (missingResults is null)
            {
                // Well-formed: preserve existing group object untouched!
                result.Add(existingToolGroup);
            }
            else
            {
                var combinedParts = new List<UnifiedContentPart>(existingToolGroup.Parts.Count + missingResults.Count);
                combinedParts.AddRange(existingToolGroup.Parts);
                combinedParts.AddRange(missingResults);
                result.Add(existingToolGroup with { Role = "tool", Parts = combinedParts });
            }
        }

        // Step 3: Compute ActiveToolTurnStartIndex = index after the last non-tool-result "user" message.
        int lastUserIndex = -1;
        for (int idx = 0; idx < result.Count; idx++)
        {
            if (IsNonToolResultUserMessage(result[idx]))
            {
                lastUserIndex = idx;
            }
        }

        int activeToolTurnStartIndex = lastUserIndex + 1;
        return new TranslatedHistory(result, activeToolTurnStartIndex);
    }

    public static bool IsToolResultTurn(UnifiedChatMessage message)
    {
        if (string.Equals(message.Role, "tool", StringComparison.OrdinalIgnoreCase) ||
            string.Equals(message.Role, "tool_result", StringComparison.OrdinalIgnoreCase))
        {
            return true;
        }

        return string.Equals(message.Role, "user", StringComparison.OrdinalIgnoreCase)
            && message.Parts.Count > 0
            && message.Parts.All(static p => p.Kind == UnifiedPartKind.ToolResult);
    }

    public static bool IsNonToolResultUserMessage(UnifiedChatMessage message)
    {
        return string.Equals(message.Role, "user", StringComparison.OrdinalIgnoreCase)
            && !IsToolResultTurn(message);
    }

    public static bool IsAssistantMessage(UnifiedChatMessage message)
    {
        return string.Equals(message.Role, "assistant", StringComparison.OrdinalIgnoreCase)
            || string.Equals(message.Role, "model", StringComparison.OrdinalIgnoreCase);
    }

    private static UnifiedChatMessage ConsumeAndMergeToolResultRun(
        List<UnifiedChatMessage> messages,
        ref int index)
    {
        var first = messages[index];
        index++;

        if (index >= messages.Count || !IsToolResultTurn(messages[index]))
        {
            return first;
        }

        var mergedParts = new List<UnifiedContentPart>(first.Parts);
        bool checkpoint = first.IsCompactionCheckpoint;

        while (index < messages.Count && IsToolResultTurn(messages[index]))
        {
            var next = messages[index];
            mergedParts.AddRange(next.Parts);
            checkpoint |= next.IsCompactionCheckpoint;
            index++;
        }

        return new UnifiedChatMessage("tool", mergedParts, IsCompactionCheckpoint: checkpoint);
    }

    private static List<UnifiedContentPart> GetToolCalls(UnifiedChatMessage message)
    {
        var calls = new List<UnifiedContentPart>();
        foreach (var part in message.Parts)
        {
            if (part.Kind == UnifiedPartKind.ToolCall)
            {
                calls.Add(part);
            }
        }

        return calls;
    }

    private static List<UnifiedContentPart> ClonePrefix(IReadOnlyList<UnifiedContentPart> parts, int count)
    {
        var list = new List<UnifiedContentPart>(parts.Count);
        for (int i = 0; i < count; i++)
        {
            list.Add(parts[i]);
        }

        return list;
    }

    private static string? ResolveToolResultId(
        UnifiedContentPart part,
        List<(string? RawId, string? NormalizedId, string? ToolName)> pendingCalls,
        HashSet<int> matchedPendingIndices,
        Dictionary<string, string> idRemap,
        LlmWireProtocol targetProtocol,
        HashSet<string> usedIds)
    {
        if (!string.IsNullOrEmpty(part.ToolCallId))
        {
            if (idRemap.TryGetValue(part.ToolCallId, out string? mapped))
            {
                for (int k = 0; k < pendingCalls.Count; k++)
                {
                    if (!matchedPendingIndices.Contains(k) &&
                        string.Equals(pendingCalls[k].NormalizedId, mapped, StringComparison.Ordinal))
                    {
                        matchedPendingIndices.Add(k);
                        break;
                    }
                }

                return mapped;
            }

            // Fallback: sanitize orphan/unseen ToolResult ID safely for the target protocol.
            var (sanitized, _) = NormalizeToolCallIds(part.ToolCallId, null, 0, 0, targetProtocol, usedIds, idRemap);
            idRemap[part.ToolCallId] = sanitized;
            return sanitized;
        }

        // Pair by ToolName order when Gemini or legacy caller omitted ToolCallId on ToolResult.
        if (!string.IsNullOrEmpty(part.ToolName))
        {
            for (int k = 0; k < pendingCalls.Count; k++)
            {
                if (!matchedPendingIndices.Contains(k) &&
                    string.Equals(pendingCalls[k].ToolName, part.ToolName, StringComparison.Ordinal))
                {
                    matchedPendingIndices.Add(k);
                    return pendingCalls[k].NormalizedId;
                }
            }
        }

        return part.ToolCallId;
    }

    private static (string CallId, string? ItemId) NormalizeToolCallIds(
        string? rawCallId,
        string? rawItemId,
        int msgIndex,
        int partIndex,
        LlmWireProtocol targetProtocol,
        HashSet<string> usedIds,
        Dictionary<string, string> idRemap)
    {
        string? callId = rawCallId;
        string? itemId = rawItemId;

        // Handle composite "call_id|item_id" representation if provided.
        if (!string.IsNullOrEmpty(callId))
        {
            int pipeIdx = callId.IndexOf('|');
            if (pipeIdx >= 0)
            {
                string left = callId[..pipeIdx];
                string right = callId[(pipeIdx + 1)..];
                if (targetProtocol == LlmWireProtocol.OpenAiResponses &&
                    string.IsNullOrEmpty(itemId) &&
                    !string.IsNullOrEmpty(right))
                {
                    itemId = right;
                }

                callId = left.Length > 0 ? left : callId.Replace('|', '_');
            }
        }

        if (string.IsNullOrWhiteSpace(callId))
        {
            string prefix = targetProtocol == LlmWireProtocol.GeminiGenerateContent ? "gem" : "call";
            callId = $"{prefix}_{msgIndex}_{partIndex}";
        }

        string normalizedCallId = !string.IsNullOrEmpty(rawCallId) && idRemap.TryGetValue(rawCallId, out var mappedId)
            ? mappedId : targetProtocol switch
        {
            LlmWireProtocol.AnthropicMessages => SanitizeId(callId, allowOnlySafeChars: true, maxLength: 64, usedIds),
            LlmWireProtocol.OpenAiCompletions => SanitizeId(callId, allowOnlySafeChars: false, maxLength: 64, usedIds),
            LlmWireProtocol.OpenAiResponses => SanitizeId(callId, allowOnlySafeChars: true, maxLength: 64, usedIds),
            LlmWireProtocol.GeminiGenerateContent => SanitizeId(callId, allowOnlySafeChars: true, maxLength: 64, usedIds),
            _ => SanitizeId(callId, allowOnlySafeChars: false, maxLength: 64, usedIds),
        };

        string? normalizedItemId = itemId;
        if (targetProtocol == LlmWireProtocol.OpenAiResponses && !string.IsNullOrWhiteSpace(itemId))
        {
            normalizedItemId = SanitizeSafeCharsOnly(itemId, maxLength: 64);
        }

        return (normalizedCallId, normalizedItemId);
    }

    private static string SanitizeId(
        string candidate,
        bool allowOnlySafeChars,
        int maxLength,
        HashSet<string> usedIds)
    {
        bool needsChange = candidate.Length == 0 || candidate.Length > maxLength || candidate.Contains('|');
        if (!needsChange && allowOnlySafeChars)
        {
            for (int i = 0; i < candidate.Length; i++)
            {
                if (!IsSafeIdChar(candidate[i]))
                {
                    needsChange = true;
                    break;
                }
            }
        }

        string cleaned = needsChange
            ? SanitizeWithHashSuffix(candidate, allowOnlySafeChars, maxLength)
            : candidate;

        // Only disambiguate if another distinct original string collided onto the same normalized ID
        // after truncation/sanitization; valid unique IDs are kept byte-identical.
        int collision = 0;
        while (!usedIds.Add(cleaned))
        {
            cleaned = AppendHashSuffix(cleaned, candidate + "#" + collision++, maxLength);
        }

        return cleaned;
    }

    private static string SanitizeSafeCharsOnly(string input, int maxLength)
    {
        bool valid = input.Length > 0 && input.Length <= maxLength;
        if (valid)
        {
            for (int i = 0; i < input.Length; i++)
            {
                if (!IsSafeIdChar(input[i]))
                {
                    valid = false;
                    break;
                }
            }
        }

        return valid ? input : SanitizeWithHashSuffix(input, allowOnlySafeChars: true, maxLength);
    }

    private static string SanitizeWithHashSuffix(string original, bool allowOnlySafeChars, int maxLength)
    {
        var sb = new StringBuilder(original.Length);
        foreach (char c in original)
        {
            if (c == '|' || (allowOnlySafeChars && !IsSafeIdChar(c)))
            {
                sb.Append('_');
            }
            else
            {
                sb.Append(c);
            }
        }

        string replaced = sb.ToString();
        if (replaced.Length == 0)
        {
            replaced = "call";
        }

        return replaced.Length <= maxLength
            ? replaced
            : AppendHashSuffix(replaced, original, maxLength);
    }

    private static string AppendHashSuffix(string value, string original, int maxLength)
    {
        var hash = SHA256.HashData(Encoding.UTF8.GetBytes(original));
        string hex = Convert.ToHexString(hash).ToLowerInvariant()[..8];
        int prefixLen = Math.Max(1, maxLength - 9);
        string prefix = value.Length > prefixLen ? value[..prefixLen] : value;
        return $"{prefix}_{hex}";
    }

    private static bool IsSafeIdChar(char c)
        => (c >= 'a' && c <= 'z')
           || (c >= 'A' && c <= 'Z')
           || (c >= '0' && c <= '9')
           || c == '_'
           || c == '-';
}
