namespace AiDiskCleaner.Core.Contracts;

/// <summary>
/// Sanitized, nonce-wrapped content sample returned by DP2 OutboundContentFirewall.
/// </summary>
public sealed record ContentSampleResult(
    string CanonicalPath,
    ContentInspectionTier EffectiveTier,
    bool WasBlockedByTier4,
    string? ErrorCode,
    string DetectedEncoding,
    string SanitizedEnvelopeText,
    int RedactedTokenCount,
    IReadOnlyList<string> SampledFiles);

/// <summary>
/// DP2 5-tier content sampler + GB18030/UTF-8 decoder + PII/secret scrubber + prompt-injection firewall.
/// </summary>
public interface IV4ContentSampler : IContentFirewall
{
    Task<ContentSampleResult> SamplePathAsync(
        string canonicalPath,
        ContentInspectionTier requestedMaxTier,
        string sessionNonce,
        CancellationToken ct);

    bool AssertLooksClean(string text);
}
