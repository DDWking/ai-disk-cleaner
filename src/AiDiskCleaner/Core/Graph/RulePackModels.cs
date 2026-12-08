using System.Text.Json.Serialization;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.Core.Graph;

/// <summary>
/// External declarative rule pack conforming to rules/schema/rule-pack.schema.json.
/// </summary>
public sealed record RulePackDocument(
    [property: JsonPropertyName("packId")] string PackId,
    [property: JsonPropertyName("version")] string Version,
    [property: JsonPropertyName("description")] string? Description,
    [property: JsonPropertyName("rules")] IReadOnlyList<RuleDefinition> Rules);

/// <summary>
/// Declarative anchor predicates that prevent naive name-only directory matching.
/// </summary>
public sealed record RuleAnchors(
    [property: JsonPropertyName("pathSegments")] IReadOnlyList<string>? PathSegments = null,
    [property: JsonPropertyName("nextTo")] IReadOnlyList<string>? NextTo = null,
    [property: JsonPropertyName("contains")] IReadOnlyList<string>? Contains = null,
    [property: JsonPropertyName("envVars")] IReadOnlyList<string>? EnvVars = null,
    [property: JsonPropertyName("ownerProbeCommand")] string? OwnerProbeCommand = null,
    [property: JsonPropertyName("registryUninstallPatterns")] IReadOnlyList<string>? RegistryUninstallPatterns = null,
    [property: JsonPropertyName("requiresAppContext")] bool RequiresAppContext = false);

/// <summary>
/// Single declarative cleanup/protection rule within a rule pack.
/// </summary>
public sealed record RuleDefinition(
    [property: JsonPropertyName("id")] string Id,
    [property: JsonPropertyName("displayName")] string DisplayName,
    [property: JsonPropertyName("category")] string Category,
    [property: JsonPropertyName("riskTier")] RiskTier RiskTier,
    [property: JsonPropertyName("anchors")] RuleAnchors Anchors,
    [property: JsonPropertyName("safeSubs")] IReadOnlyList<string>? SafeSubs = null,
    [property: JsonPropertyName("protectSubs")] IReadOnlyList<string>? ProtectSubs = null,
    [property: JsonPropertyName("ownerCleanupCommand")] string? OwnerCleanupCommand = null,
    [property: JsonPropertyName("directDeleteAllowed")] bool DirectDeleteAllowed = false,
    [property: JsonPropertyName("neverBlanket")] bool NeverBlanket = false,
    [property: JsonPropertyName("sideEffects")] string? SideEffects = null,
    [property: JsonPropertyName("notes")] string? Notes = null);

/// <summary>
/// Validation diagnostic raised when a rule pack violates rule-pack.schema.json or safety invariants.
/// </summary>
public sealed record RulePackValidationError(
    string SourceFile,
    string? RuleId,
    string Message);

/// <summary>
/// Result of loading and validating all declarative rule packs from disk.
/// </summary>
public sealed record RulePackLoadResult(
    IReadOnlyList<RulePackDocument> Packs,
    IReadOnlyList<RuleDefinition> AllRules,
    IReadOnlyList<RulePackValidationError> Errors)
{
    public bool IsValid => Errors.Count == 0;
}

/// <summary>
/// Detailed deterministic rule evaluation result for a specific canonical path.
/// </summary>
public sealed record RuleEvaluationMatch(
    RuleDefinition Rule,
    string PackId,
    string MatchedAnchor,
    string? MatchedSubPath,
    bool IsSafeSubMatch,
    bool IsProtectedSubMatch,
    RiskTier EffectiveRiskTier,
    EntityComponentRole ComponentRole,
    bool DirectDeleteEligible,
    string? MatchedMarkerName,
    string? ResolvedEnvOrCliSource,
    string Evidence,
    string? MatchedAnchorRootPath = null,
    string? MatchedEffectivePath = null);
