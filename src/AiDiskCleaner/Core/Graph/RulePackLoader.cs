using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Text.RegularExpressions;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.Core.Graph;

/// <summary>
/// Loads, schema-validates, and evaluates external JSON declarative rule packs (rules/*.json)
/// against canonical paths, sibling/child structural markers (nextTo/contains), and dynamic ENV/CLI roots.
/// </summary>
public sealed class RulePackLoader
{
    private static readonly Regex RuleIdPattern = new(
        "^[a-z0-9][a-z0-9._-]*$",
        RegexOptions.CultureInvariant | RegexOptions.Compiled);

    private static readonly HashSet<string> ValidCategories = new(StringComparer.Ordinal)
    {
        "system",
        "app",
        "im",
        "browser",
        "dev-build",
        "dev-cache",
        "ai-ml",
        "game",
        "updater",
    };

    private static readonly HashSet<string> ValidRiskTierNames = new(StringComparer.Ordinal)
    {
        nameof(RiskTier.T1SafeRegenerable),
        nameof(RiskTier.T2ReviewConfirm),
        nameof(RiskTier.T3ProtectedAsset),
        nameof(RiskTier.T4SystemHardStop),
    };

    private static readonly JsonSerializerOptions SerializerOptions = new()
    {
        PropertyNameCaseInsensitive = false,
        ReadCommentHandling = JsonCommentHandling.Skip,
        AllowTrailingCommas = false,
        Converters = { new JsonStringEnumConverter() },
    };

    public static string? ResolveDefaultRulesDirectory()
    {
        var candidates = new List<string>
        {
            Path.Combine(AppContext.BaseDirectory, "rules"),
        };

        var dir = new DirectoryInfo(AppContext.BaseDirectory);
        for (int i = 0; i < 8 && dir is not null; i++)
        {
            candidates.Add(Path.Combine(dir.FullName, "rules"));
            dir = dir.Parent;
        }

        foreach (var candidate in candidates)
        {
            if (Directory.Exists(candidate)
                && Directory.EnumerateFiles(candidate, "*.json", SearchOption.TopDirectoryOnly).Any())
            {
                return candidate;
            }
        }

        return null;
    }

    public RulePackLoadResult LoadFromDirectory(string rulesDirectory)
    {
        var errors = new List<RulePackValidationError>();
        if (string.IsNullOrWhiteSpace(rulesDirectory) || !Directory.Exists(rulesDirectory))
        {
            errors.Add(new RulePackValidationError(
                rulesDirectory ?? string.Empty,
                null,
                "Rules directory does not exist."));
            return new RulePackLoadResult(Array.Empty<RulePackDocument>(), Array.Empty<RuleDefinition>(), errors);
        }

        var files = Directory
            .EnumerateFiles(rulesDirectory, "*.json", SearchOption.TopDirectoryOnly)
            .OrderBy(static f => f, StringComparer.OrdinalIgnoreCase)
            .ToArray();

        return LoadFromFiles(files);
    }

    public RulePackLoadResult LoadFromFiles(IEnumerable<string> jsonFilePaths)
        => LoadFromSources(jsonFilePaths, File.ReadAllText);

    internal RulePackLoadResult LoadFromJson(string rawJson) => LoadFromSources(["<memory>"], _ => rawJson);

    private static RulePackLoadResult LoadFromSources(IEnumerable<string> jsonFilePaths, Func<string, string> read)
    {
        var packs = new List<RulePackDocument>();
        var allRules = new List<RuleDefinition>();
        var errors = new List<RulePackValidationError>();
        var seenRuleIds = new HashSet<string>(StringComparer.Ordinal);
        var seenPackIds = new HashSet<string>(StringComparer.Ordinal);

        foreach (var file in jsonFilePaths)
        {
            string rawJson;
            try
            {
                rawJson = read(file);
            }
            catch (Exception ex)
            {
                errors.Add(new RulePackValidationError(file, null, $"Failed reading rule pack: {ex.Message}"));
                continue;
            }

            int errorsBeforePack = errors.Count;

            ValidateRawSchema(file, rawJson, errors);
            if (errors.Count != errorsBeforePack) continue;

            RulePackDocument? pack;
            try
            {
                pack = JsonSerializer.Deserialize<RulePackDocument>(rawJson, SerializerOptions);
            }
            catch (Exception ex)
            {
                errors.Add(new RulePackValidationError(file, null, $"JSON deserialization error: {ex.Message}"));
                continue;
            }

            if (pack is null)
            {
                errors.Add(new RulePackValidationError(file, null, "Rule pack deserialized to null."));
                continue;
            }

            if (string.IsNullOrWhiteSpace(pack.PackId))
            {
                errors.Add(new RulePackValidationError(file, null, "Required property 'packId' must be non-empty."));
            }
            else if (!seenPackIds.Add(pack.PackId))
            {
                errors.Add(new RulePackValidationError(file, null, $"Duplicate packId '{pack.PackId}'."));
            }

            if (string.IsNullOrWhiteSpace(pack.Version))
            {
                errors.Add(new RulePackValidationError(file, null, "Required property 'version' must be non-empty."));
            }

            if (pack.Rules is null)
            {
                errors.Add(new RulePackValidationError(file, null, "Required property 'rules' is missing."));
                continue;
            }

            var packRuleIds = new HashSet<string>(seenRuleIds, StringComparer.Ordinal);
            foreach (var rule in pack.Rules)
            {
                ValidateRule(file, rule, packRuleIds, errors);
            }

            // Fail-closed: NEVER include an invalid rule pack in executable Packs / AllRules!
            if (errors.Count > errorsBeforePack)
            {
                continue;
            }

            foreach (var rule in pack.Rules)
            {
                seenRuleIds.Add(rule.Id);
            }

            packs.Add(pack);
            allRules.AddRange(pack.Rules);
        }

        return new RulePackLoadResult(packs, allRules, errors);
    }

    private static void ValidateRawSchema(string file, string rawJson, List<RulePackValidationError> errors)
    {
        JsonDocument doc;
        try
        {
            doc = JsonDocument.Parse(rawJson);
        }
        catch (JsonException ex)
        {
            errors.Add(new RulePackValidationError(file, null, $"Invalid JSON syntax: {ex.Message}"));
            return;
        }

        using (doc)
        {
            var root = doc.RootElement;
            if (root.ValueKind != JsonValueKind.Object)
            {
                errors.Add(new RulePackValidationError(file, null, "Top-level JSON value must be an object."));
                return;
            }
            ValidateOptionalProperties(root, null, [("description", JsonValueKind.String)]);

            if (!root.TryGetProperty("packId", out var packIdEl) || packIdEl.ValueKind != JsonValueKind.String || string.IsNullOrWhiteSpace(packIdEl.GetString()))
            {
                errors.Add(new RulePackValidationError(file, null, "Schema violation: missing or invalid 'packId'."));
            }

            if (!root.TryGetProperty("version", out var versionEl) || versionEl.ValueKind != JsonValueKind.String || string.IsNullOrWhiteSpace(versionEl.GetString()))
            {
                errors.Add(new RulePackValidationError(file, null, "Schema violation: missing or invalid 'version'."));
            }

            if (!root.TryGetProperty("rules", out var rulesEl) || rulesEl.ValueKind != JsonValueKind.Array)
            {
                errors.Add(new RulePackValidationError(file, null, "Schema violation: missing or non-array 'rules'."));
                return;
            }

            int idx = 0;
            foreach (var item in rulesEl.EnumerateArray())
            {
                string? ruleId = null;
                if (item.ValueKind != JsonValueKind.Object)
                {
                    errors.Add(new RulePackValidationError(file, $"#{idx}", "Rule item must be a JSON object."));
                    idx++;
                    continue;
                }

                if (!item.TryGetProperty("id", out var idEl) || idEl.ValueKind != JsonValueKind.String)
                {
                    errors.Add(new RulePackValidationError(file, $"#{idx}", "Schema violation: missing string 'id'."));
                }
                else
                {
                    ruleId = idEl.GetString();
                }

                if (!item.TryGetProperty("displayName", out var dnEl) || dnEl.ValueKind != JsonValueKind.String || string.IsNullOrWhiteSpace(dnEl.GetString()))
                {
                    errors.Add(new RulePackValidationError(file, ruleId ?? $"#{idx}", "Schema violation: missing string 'displayName'."));
                }

                if (!item.TryGetProperty("category", out var catEl) || catEl.ValueKind != JsonValueKind.String || !ValidCategories.Contains(catEl.GetString() ?? string.Empty))
                {
                    errors.Add(new RulePackValidationError(file, ruleId ?? $"#{idx}", $"Schema violation: invalid 'category' '{catEl}'."));
                }

                if (!item.TryGetProperty("riskTier", out var tierEl) || tierEl.ValueKind != JsonValueKind.String || !ValidRiskTierNames.Contains(tierEl.GetString() ?? string.Empty))
                {
                    errors.Add(new RulePackValidationError(file, ruleId ?? $"#{idx}", $"Schema violation: invalid 'riskTier' '{tierEl}'."));
                }

                if (!item.TryGetProperty("anchors", out var anchorsEl) || anchorsEl.ValueKind != JsonValueKind.Object)
                {
                    errors.Add(new RulePackValidationError(file, ruleId ?? $"#{idx}", "Schema violation: missing object 'anchors'."));
                }
                else
                {
                    ValidateOptionalProperties(anchorsEl, ruleId, [
                        ("pathSegments", JsonValueKind.Array), ("nextTo", JsonValueKind.Array), ("contains", JsonValueKind.Array),
                        ("envVars", JsonValueKind.Array), ("registryUninstallPatterns", JsonValueKind.Array),
                        ("ownerProbeCommand", JsonValueKind.String), ("requiresAppContext", JsonValueKind.True)]);
                }
                ValidateOptionalProperties(item, ruleId, [
                    ("safeSubs", JsonValueKind.Array), ("protectSubs", JsonValueKind.Array),
                    ("ownerCleanupCommand", JsonValueKind.String), ("sideEffects", JsonValueKind.String), ("notes", JsonValueKind.String),
                    ("directDeleteAllowed", JsonValueKind.True), ("neverBlanket", JsonValueKind.True)]);

                idx++;
            }
        }

        void ValidateOptionalProperties(JsonElement obj, string? ruleId, (string Name, JsonValueKind Kind)[] properties)
        {
            foreach (var (name, kind) in properties)
            {
                if (!obj.TryGetProperty(name, out var value)) continue;
                bool valid = kind == JsonValueKind.True ? value.ValueKind is JsonValueKind.True or JsonValueKind.False : value.ValueKind == kind;
                if (valid && kind == JsonValueKind.Array) valid = value.EnumerateArray().All(v => v.ValueKind == JsonValueKind.String);
                if (!valid) errors.Add(new RulePackValidationError(file, ruleId, $"Schema violation: malformed '{name}'."));
            }
        }
    }

    private static void ValidateRule(
        string file,
        RuleDefinition? rule,
        HashSet<string> seenRuleIds,
        List<RulePackValidationError> errors)
    {
        if (rule is null)
        {
            errors.Add(new RulePackValidationError(file, null, "Rule must not be null."));
            return;
        }
        if (string.IsNullOrWhiteSpace(rule.Id) || !RuleIdPattern.IsMatch(rule.Id))
        {
            errors.Add(new RulePackValidationError(file, rule.Id, $"Rule id '{rule.Id}' does not match pattern '^[a-z0-9][a-z0-9._-]*$'."));
        }
        else if (!seenRuleIds.Add(rule.Id))
        {
            errors.Add(new RulePackValidationError(file, rule.Id, $"Duplicate rule id '{rule.Id}'."));
        }

        if (string.IsNullOrWhiteSpace(rule.DisplayName))
        {
            errors.Add(new RulePackValidationError(file, rule.Id, "Rule 'displayName' must be non-empty."));
        }

        if (!ValidCategories.Contains(rule.Category))
        {
            errors.Add(new RulePackValidationError(file, rule.Id, $"Invalid category '{rule.Category}'."));
        }

        if (rule.Anchors is null)
        {
            errors.Add(new RulePackValidationError(file, rule.Id, "Rule 'anchors' is required."));
            return;
        }

        bool hasAnyAnchor =
            (rule.Anchors.PathSegments is { Count: > 0 })
            || (rule.Anchors.EnvVars is { Count: > 0 })
            || !string.IsNullOrWhiteSpace(rule.Anchors.OwnerProbeCommand)
            || (rule.Anchors.RegistryUninstallPatterns is { Count: > 0 });

        if (!hasAnyAnchor)
        {
            errors.Add(new RulePackValidationError(file, rule.Id, "Rule must define at least one anchor (pathSegments, envVars, ownerProbeCommand, or registryUninstallPatterns)."));
        }

        // Safety invariant: neverBlanket rules without safeSubs MUST NOT allow DirectDelete on the blanket root.
        if (rule.NeverBlanket && rule.DirectDeleteAllowed && rule.SafeSubs is not { Count: > 0 })
        {
            errors.Add(new RulePackValidationError(file, rule.Id, "Safety violation: neverBlanket rule without safeSubs cannot set directDeleteAllowed=true."));
        }

        // Safety invariant: T3/T4 rules without safeSubs cannot set directDeleteAllowed=true.
        if (rule.RiskTier is RiskTier.T3ProtectedAsset or RiskTier.T4SystemHardStop
            && rule.DirectDeleteAllowed
            && rule.SafeSubs is not { Count: > 0 })
        {
            errors.Add(new RulePackValidationError(file, rule.Id, $"Safety violation: {rule.RiskTier} rule without safeSubs cannot set directDeleteAllowed=true."));
        }

        // Privacy check: no hardcoded user-profile paths or WeChat account IDs leaked into public rule packs.
        var allStrings = EnumerateStrings(rule);
        foreach (var text in allStrings)
        {
            if (text is null)
            {
                errors.Add(new RulePackValidationError(file, rule.Id, "String array elements must not be null."));
                continue;
            }
            if (text.Contains("wxid_", StringComparison.OrdinalIgnoreCase)
                || Regex.IsMatch(text, @"[A-Za-z]:\\Users\\[^\\]+", RegexOptions.IgnoreCase | RegexOptions.CultureInvariant))
            {
                errors.Add(new RulePackValidationError(file, rule.Id, $"Privacy violation: machine/personal path token found in '{text}'."));
            }
        }
    }

    private static IEnumerable<string> EnumerateStrings(RuleDefinition rule)
    {
        if (!string.IsNullOrEmpty(rule.DisplayName)) yield return rule.DisplayName;
        if (!string.IsNullOrEmpty(rule.SideEffects)) yield return rule.SideEffects;
        if (!string.IsNullOrEmpty(rule.Notes)) yield return rule.Notes;
        if (!string.IsNullOrEmpty(rule.OwnerCleanupCommand)) yield return rule.OwnerCleanupCommand;
        if (rule.Anchors.PathSegments is not null)
        {
            foreach (var s in rule.Anchors.PathSegments) yield return s;
        }
        foreach (var values in new[] { rule.Anchors.NextTo, rule.Anchors.Contains, rule.Anchors.EnvVars, rule.Anchors.RegistryUninstallPatterns })
            if (values is not null)
                foreach (var s in values) yield return s;

        if (rule.SafeSubs is not null)
        {
            foreach (var s in rule.SafeSubs) yield return s;
        }

        if (rule.ProtectSubs is not null)
        {
            foreach (var s in rule.ProtectSubs) yield return s;
        }
    }
}

/// <summary>
/// Evaluates canonical paths against loaded declarative rule packs with strict segment-boundary matching,
/// protectSubs-before-safeSubs precedence, nextTo/contains structural marker verification, and dynamic ENV/CLI anchors.
/// </summary>
public sealed class RulePackEvaluator
{
    private static readonly Lazy<RulePackEvaluator> DefaultEvaluator = new(() =>
    {
        var directory = RulePackLoader.ResolveDefaultRulesDirectory() ?? throw new DirectoryNotFoundException("找不到清理规则目录。");
        var packs = new RulePackLoader().LoadFromDirectory(directory);
        if (!packs.IsValid) throw new InvalidDataException(string.Join("\n", packs.Errors.Select(e => e.Message)));
        return new RulePackEvaluator(packs.Packs);
    });
    public static RulePackEvaluator Default => DefaultEvaluator.Value;

    public static async Task<(RulePackEvaluator Evaluator, IReadOnlyList<ResolvedDynamicPath> DynamicPaths)> CreateWithDynamicPathsAsync(
        bool enableCliProbes = true, Func<string, string?>? envGetter = null, ICliProbeRunner? cliRunner = null,
        CancellationToken ct = default)
    {
        var directory = RulePackLoader.ResolveDefaultRulesDirectory() ?? throw new DirectoryNotFoundException("找不到清理规则目录。");
        var packs = new RulePackLoader().LoadFromDirectory(directory);
        if (!packs.IsValid) throw new InvalidDataException(string.Join("\n", packs.Errors.Select(e => e.Message)));
        var resolver = new EnvAndCliPathResolver(envGetter, cliRunner,
            additionalEnvVars: packs.AllRules.SelectMany(r => r.Anchors.EnvVars ?? []));
        var paths = await resolver.ResolveAllAsync(enableCliProbes, ct).ConfigureAwait(false);
        return (new RulePackEvaluator(packs.Packs, paths), paths);
    }

    public static async Task<RulePackEvaluator> CreateDynamicAsync(
        bool enableCliProbes = true, Func<string, string?>? envGetter = null, ICliProbeRunner? cliRunner = null,
        CancellationToken ct = default)
        => (await CreateWithDynamicPathsAsync(enableCliProbes, envGetter, cliRunner, ct).ConfigureAwait(false)).Evaluator;

    private readonly IReadOnlyList<(string PackId, RuleDefinition Rule)> _rules;
    private readonly IReadOnlyDictionary<string, IReadOnlyList<ResolvedDynamicPath>> _dynamicPathsByRuleOrEnv;
    private readonly Dictionary<string, string[]> _patternSegments = new(StringComparer.Ordinal);
    private readonly Dictionary<string, List<int>> _candidateRulesBySegment = new(StringComparer.OrdinalIgnoreCase);
    private readonly List<int> _wildcardOnlyRules = new();

    public RulePackEvaluator(
        IReadOnlyList<RulePackDocument> packs,
        IReadOnlyList<ResolvedDynamicPath>? resolvedDynamicPaths = null)
    {
        var list = new List<(string PackId, RuleDefinition Rule)>();
        foreach (var pack in packs)
        {
            foreach (var rule in pack.Rules)
            {
                list.Add((pack.PackId, rule));
            }
        }

        _rules = list;

        var dynamicMap = new Dictionary<string, List<ResolvedDynamicPath>>(StringComparer.OrdinalIgnoreCase);
        if (resolvedDynamicPaths is not null)
        {
            foreach (var item in resolvedDynamicPaths)
            {
                if (!dynamicMap.TryGetValue(item.Key, out var bucket))
                {
                    bucket = new List<ResolvedDynamicPath>();
                    dynamicMap[item.Key] = bucket;
                }

                bucket.Add(item);
            }
        }

        _dynamicPathsByRuleOrEnv = dynamicMap.ToDictionary(
            static kv => kv.Key,
            static kv => (IReadOnlyList<ResolvedDynamicPath>)kv.Value,
            StringComparer.OrdinalIgnoreCase);

        for (int i = 0; i < list.Count; i++)
        {
            var rule = list[i].Rule;
            foreach (var pattern in (rule.Anchors.PathSegments ?? []).Concat(rule.ProtectSubs ?? []).Concat(rule.SafeSubs ?? []))
            {
                if (!string.IsNullOrWhiteSpace(pattern)) _patternSegments.TryAdd(pattern, SplitPatternSegments(pattern));
            }

            // Every matching alternative must contain its indexed literal. Wildcard-only alternatives always run.
            foreach (var pattern in rule.Anchors.PathSegments ?? [])
            {
                if (string.IsNullOrWhiteSpace(pattern)) continue;
                var parts = _patternSegments[pattern];
                if (parts.Length == 0) continue;
                var literal = parts.LastOrDefault(static s => !s.Contains('*') && !s.Contains('?'));
                if (literal is null)
                {
                    if (_wildcardOnlyRules.Count == 0 || _wildcardOnlyRules[^1] != i) _wildcardOnlyRules.Add(i);
                }
                else IndexLiteral(literal, i);
            }

            foreach (var key in (rule.Anchors.EnvVars ?? []).Append(rule.Anchors.OwnerProbeCommand))
            {
                if (key is null || !dynamicMap.TryGetValue(key, out var resolved)) continue;
                foreach (var root in resolved)
                {
                    if (UnifiedPathGuard.TryNormalizeLocalWindowsPath(root.CanonicalPath, out _, out var parts, out _))
                        IndexLiteral(parts[^1], i);
                }
            }
        }
    }

    private void IndexLiteral(string segment, int ruleIndex)
    {
        if (!_candidateRulesBySegment.TryGetValue(segment, out var indices)) _candidateRulesBySegment[segment] = indices = new();
        if (indices.Count == 0 || indices[^1] != ruleIndex) indices.Add(ruleIndex);
    }

    /// <summary>
    /// Evaluates a canonical path against all loaded rules.
    /// <paramref name="siblingNames"/> lists filenames/dirnames in the parent directory (for nextTo verification);
    /// <paramref name="childNames"/> lists filenames/dirnames inside this directory (for contains verification).
    /// </summary>
    public RuleEvaluationMatch? Evaluate(
        string canonicalPath,
        IReadOnlyCollection<string>? siblingNames = null,
        IReadOnlyCollection<string>? childNames = null,
        bool allowDiskMarkerProbe = false,
        bool hasVerifiedAppContext = false)
    {
        if (!UnifiedPathGuard.TryNormalizeLocalWindowsPath(canonicalPath, out var normalized, out var segments, out _))
        {
            return null;
        }

        string selfName = segments.Length > 1 ? segments[^1] : string.Empty;
        bool repositoryPath = segments.Skip(1).Any(DependencyEdgeExtractor.IsRepositoryMarker);

        RuleEvaluationMatch? bestProtected = null;
        int bestProtectedScore = int.MinValue;
        RuleEvaluationMatch? bestGeneral = null;
        int bestGeneralScore = int.MinValue;

        Span<bool> candidates = _rules.Count <= 256 ? stackalloc bool[_rules.Count] : new bool[_rules.Count];
        candidates.Clear();
        foreach (int i in _wildcardOnlyRules) candidates[i] = true;
        foreach (var segment in segments)
        {
            if (_candidateRulesBySegment.TryGetValue(segment, out var indices))
                foreach (int i in indices) candidates[i] = true;
        }

        for (int i = 0; i < _rules.Count; i++)
        {
            if (!candidates[i]) continue;
            var (packId, rule) = _rules[i];
            if (!TryMatchAnchor(normalized, segments, rule, out var anchorText, out var anchorEndSegmentIndex, out var anchorSpecificity, out var envSource))
            {
                continue;
            }
            if (rule.Anchors.RequiresAppContext && envSource is null && !hasVerifiedAppContext
                && !HasApplicationPathContext(segments, anchorEndSegmentIndex)) continue;

            // Structural marker verification (nextTo / contains).
            // Required whenever a rule specifies nextTo or contains, preventing name-only false positives.
            bool requiresNextTo = rule.Anchors.NextTo is { Count: > 0 };
            bool requiresContains = rule.Anchors.Contains is { Count: > 0 };
            string? matchedMarker = null;

            if (requiresNextTo || requiresContains)
            {
                string nextToHit = string.Empty;
                string containsHit = string.Empty;

                bool nextToOk = requiresNextTo && TryMatchMarker(
                    normalized,
                    rule.Anchors.NextTo!,
                    siblingNames,
                    excludeSelfName: selfName,
                    checkParentDir: true,
                    allowDiskMarkerProbe,
                    out nextToHit);

                bool containsOk = requiresContains && TryMatchMarker(
                    normalized,
                    rule.Anchors.Contains!,
                    childNames,
                    excludeSelfName: null,
                    checkParentDir: false,
                    allowDiskMarkerProbe,
                    out containsHit);

                if (!nextToOk && !containsOk)
                {
                    continue;
                }

                matchedMarker = nextToOk ? $"nextTo:{nextToHit}" : $"contains:{containsHit}";
            }

            // Extract relative segments after the matched anchor root.
            var remainingSegments = anchorEndSegmentIndex + 1 < segments.Length
                ? segments[(anchorEndSegmentIndex + 1)..]
                : Array.Empty<string>();

            // Strict precedence: protectSubs ALWAYS evaluated BEFORE safeSubs.
            var matchedProtect = MatchSubPatterns(remainingSegments, rule.ProtectSubs);
            var matchedSafe = matchedProtect is null
                ? MatchSubPatterns(remainingSegments, rule.SafeSubs)
                : null;

            string? matchedProtectSub = matchedProtect?.Pattern;
            string? matchedSafeSub = matchedSafe?.Pattern;
            int effectiveMatchEndIndex = matchedProtect is not null
                ? anchorEndSegmentIndex + 1 + matchedProtect.Value.RelativeEndIndex
                : (matchedSafe is not null
                    ? anchorEndSegmentIndex + 1 + matchedSafe.Value.RelativeEndIndex
                    : anchorEndSegmentIndex);

            bool isProtectedSub = matchedProtectSub is not null;
            bool isSafeSub = !isProtectedSub && matchedSafeSub is not null;
            bool hasDeclaredSafeSubs = rule.SafeSubs is { Count: > 0 };

            RiskTier effectiveTier;
            bool directDeleteEligible;
            EntityComponentRole componentRole = InferComponentRole(rule, isSafeSub, isProtectedSub, matchedSafeSub, matchedProtectSub);

            if (isProtectedSub)
            {
                effectiveTier = IsHardDenySubPath(matchedProtectSub!)
                    ? RiskTier.T4SystemHardStop
                    : (rule.RiskTier == RiskTier.T4SystemHardStop ? RiskTier.T4SystemHardStop : RiskTier.T3ProtectedAsset);
                directDeleteEligible = false;
            }
            else if (isSafeSub)
            {
                effectiveTier = rule.DirectDeleteAllowed ? RiskTier.T1SafeRegenerable : RiskTier.T2ReviewConfirm;
                directDeleteEligible = rule.DirectDeleteAllowed;
            }
            else if (hasDeclaredSafeSubs)
            {
                // Matched the app root or an unlisted child (e.g., Chrome\User Data\Default\History or WeChat root).
                // NEVER blanket-delete when a rule splits safeSubs vs protectSubs!
                effectiveTier = rule.NeverBlanket
                    ? RiskTier.T3ProtectedAsset
                    : (rule.RiskTier < RiskTier.T2ReviewConfirm ? RiskTier.T2ReviewConfirm : rule.RiskTier);
                directDeleteEligible = false;
            }
            else if (rule.NeverBlanket)
            {
                effectiveTier = rule.RiskTier < RiskTier.T3ProtectedAsset ? RiskTier.T3ProtectedAsset : rule.RiskTier;
                directDeleteEligible = false;
            }
            else
            {
                effectiveTier = rule.RiskTier;
                directDeleteEligible = rule.DirectDeleteAllowed && effectiveTier == RiskTier.T1SafeRegenerable;
            }

            if (directDeleteEligible && (repositoryPath || (childNames is not null
                && childNames.Any(name => DependencyEdgeExtractor.IsRepositoryMarker(name)
                    || (DependencyEdgeExtractor.IsProjectMarker(name) && !IsVerifiedBuildOutput(rule, matchedMarker))))))
            {
                effectiveTier = RiskTier.T3ProtectedAsset;
                directDeleteEligible = false;
            }

            // Deeper path match dominates shallower ancestor matches for non-conflicting rules.
            int score = effectiveMatchEndIndex * 10_000 + anchorSpecificity * 10;
            if (isProtectedSub) score += 5000 + matchedProtectSub!.Length * 10;
            else if (isSafeSub) score += 4000 + matchedSafeSub!.Length * 10;
            if (matchedMarker is not null) score += 1500;
            if (envSource is not null) score += 500;

            var anchorRootPath = BuildPathPrefix(segments, anchorEndSegmentIndex);
            var effectiveMatchPath = BuildPathPrefix(segments, effectiveMatchEndIndex);
            var evidence = BuildEvidence(rule, anchorText, matchedSafeSub, matchedProtectSub, matchedMarker, envSource);
            var candidate = new RuleEvaluationMatch(
                Rule: rule,
                PackId: packId,
                MatchedAnchor: anchorText,
                MatchedSubPath: matchedProtectSub ?? matchedSafeSub,
                IsSafeSubMatch: isSafeSub,
                IsProtectedSubMatch: isProtectedSub,
                EffectiveRiskTier: effectiveTier,
                ComponentRole: componentRole,
                DirectDeleteEligible: directDeleteEligible,
                MatchedMarkerName: matchedMarker,
                ResolvedEnvOrCliSource: envSource,
                Evidence: evidence,
                MatchedAnchorRootPath: anchorRootPath,
                MatchedEffectivePath: effectiveMatchPath);

            // Explicit protectSubs or T4 hard-stop from ANY matching rule ALWAYS overrides a competing deletable rule
            // (e.g. Tencent Files\acc\FileRecv\Slack\Cache stays protected by QQ's FileRecv protectSubs!).
            if (isProtectedSub || effectiveTier == RiskTier.T4SystemHardStop)
            {
                int protScore = (effectiveTier == RiskTier.T4SystemHardStop ? 1_000_000 : 0) + score;
                if (protScore > bestProtectedScore)
                {
                    bestProtectedScore = protScore;
                    bestProtected = candidate;
                }
            }
            else if (score > bestGeneralScore)
            {
                bestGeneralScore = score;
                bestGeneral = candidate;
            }
        }

        return bestProtected ?? bestGeneral;
    }

    internal static bool IsVerifiedBuildOutput(RuleDefinition rule, string? marker) =>
        rule.Category == "dev-build" && rule.DirectDeleteAllowed && marker is not null;

    private static bool HasApplicationPathContext(string[] segments, int anchorEnd)
    {
        if (anchorEnd >= 2 && (segments[1].Equals("Program Files", StringComparison.OrdinalIgnoreCase)
            || segments[1].Equals("Program Files (x86)", StringComparison.OrdinalIgnoreCase)
            || segments[1].Equals("ProgramData", StringComparison.OrdinalIgnoreCase))) return true;
        return anchorEnd >= 5 && segments.Length > 5 && segments[1].Equals("Users", StringComparison.OrdinalIgnoreCase)
            && segments[3].Equals("AppData", StringComparison.OrdinalIgnoreCase)
            && (segments[4].Equals("Local", StringComparison.OrdinalIgnoreCase)
                || segments[4].Equals("LocalLow", StringComparison.OrdinalIgnoreCase)
                || segments[4].Equals("Roaming", StringComparison.OrdinalIgnoreCase));
    }

    private bool TryMatchAnchor(
        string normalizedPath,
        string[] segments,
        RuleDefinition rule,
        out string matchedAnchor,
        out int anchorEndSegmentIndex,
        out int specificity,
        out string? envSource)
    {
        matchedAnchor = string.Empty;
        anchorEndSegmentIndex = -1;
        specificity = 0;
        envSource = null;

        // 1. Check dynamic ENV / CLI resolved roots bound to this rule's envVars or ownerProbeCommand.
        if (rule.Anchors.EnvVars is { Count: > 0 })
        {
            foreach (var envVar in rule.Anchors.EnvVars)
            {
                if (_dynamicPathsByRuleOrEnv.TryGetValue(envVar, out var resolvedList))
                {
                    foreach (var resolved in resolvedList)
                    {
                        if (TryMatchExactOrDescendantRoot(normalizedPath, segments, resolved.CanonicalPath, out var endIdx))
                        {
                            matchedAnchor = resolved.CanonicalPath;
                            anchorEndSegmentIndex = endIdx;
                            specificity = resolved.CanonicalPath.Length + 20;
                            envSource = $"{resolved.SourceKind}:{resolved.Key}";
                            return true;
                        }
                    }
                }
            }
        }

        if (!string.IsNullOrWhiteSpace(rule.Anchors.OwnerProbeCommand)
            && _dynamicPathsByRuleOrEnv.TryGetValue(rule.Anchors.OwnerProbeCommand, out var cliResolved))
        {
            foreach (var resolved in cliResolved)
            {
                if (TryMatchExactOrDescendantRoot(normalizedPath, segments, resolved.CanonicalPath, out var endIdx))
                {
                    matchedAnchor = resolved.CanonicalPath;
                    anchorEndSegmentIndex = endIdx;
                    specificity = resolved.CanonicalPath.Length + 25;
                    envSource = $"{resolved.SourceKind}:{resolved.Key}";
                    return true;
                }
            }
        }

        // 2. Check declarative pathSegments (segment-boundary match with wildcard segment support like *-updater, dingtalk*).
        if (rule.Anchors.PathSegments is { Count: > 0 })
        {
            int bestSpec = -1;
            string bestAnchor = string.Empty;
            int bestEndIdx = -1;

            foreach (var pattern in rule.Anchors.PathSegments)
            {
                if (string.IsNullOrWhiteSpace(pattern))
                {
                    continue;
                }

                var patternSegs = _patternSegments[pattern];
                if (patternSegs.Length == 0)
                {
                    continue;
                }

                // For single-segment patterns with nextTo/contains (like "target", "node_modules", ".venv", "bin", "obj"),
                // require the matched segment to be the LEAF segment itself when no safeSubs/protectSubs are declared,
                // so a file inside node_modules doesn't falsely require sibling package.json at file level.
                bool leafOnly = patternSegs.Length == 1
                    && (rule.Anchors.NextTo is { Count: > 0 } || rule.Anchors.Contains is { Count: > 0 })
                    && rule.SafeSubs is not { Count: > 0 }
                    && rule.ProtectSubs is not { Count: > 0 };

                if (TryMatchSegmentSequence(segments, patternSegs, startIndex: 1, leafOnly, out var endIdx))
                {
                    int spec = patternSegs.Length * 15 + pattern.Length;
                    if (spec > bestSpec)
                    {
                        bestSpec = spec;
                        bestAnchor = pattern;
                        bestEndIdx = endIdx;
                    }
                }
            }

            if (bestEndIdx >= 0)
            {
                matchedAnchor = bestAnchor;
                anchorEndSegmentIndex = bestEndIdx;
                specificity = bestSpec;
                return true;
            }
        }

        return false;
    }

    private static bool TryMatchExactOrDescendantRoot(
        string normalizedPath,
        string[] segments,
        string rootCanonicalPath,
        out int rootEndSegmentIndex)
    {
        rootEndSegmentIndex = -1;
        if (!UnifiedPathGuard.TryNormalizeLocalWindowsPath(rootCanonicalPath, out var rootNorm, out var rootSegs, out _))
        {
            return false;
        }

        if (normalizedPath.Equals(rootNorm, StringComparison.OrdinalIgnoreCase))
        {
            rootEndSegmentIndex = rootSegs.Length - 1;
            return true;
        }

        var prefix = rootNorm.TrimEnd('\\') + "\\";
        if (normalizedPath.StartsWith(prefix, StringComparison.OrdinalIgnoreCase) && segments.Length >= rootSegs.Length)
        {
            rootEndSegmentIndex = rootSegs.Length - 1;
            return true;
        }

        return false;
    }

    private (string Pattern, int RelativeEndIndex)? MatchSubPatterns(
        string[] remainingSegments,
        IReadOnlyList<string>? subPatterns)
    {
        if (subPatterns is null || subPatterns.Count == 0 || remainingSegments.Length == 0)
        {
            return null;
        }

        (string Pattern, int RelativeEndIndex)? best = null;
        foreach (var rawSub in subPatterns)
        {
            if (string.IsNullOrWhiteSpace(rawSub))
            {
                continue;
            }

            var patSegs = _patternSegments[rawSub];
            if (patSegs.Length == 0)
            {
                continue;
            }

            if (TryMatchSegmentSequence(remainingSegments, patSegs, startIndex: 0, leafOnly: false, out var endIdx))
            {
                if (best is null
                    || endIdx > best.Value.RelativeEndIndex
                    || (endIdx == best.Value.RelativeEndIndex && rawSub.Length > best.Value.Pattern.Length))
                {
                    best = (rawSub, endIdx);
                }
            }
        }

        return best;
    }

    internal static bool TryMatchSegmentSequence(
        string[] segments,
        string[] patternSegments,
        int startIndex,
        bool leafOnly,
        out int matchEndIndex)
    {
        matchEndIndex = -1;
        if (patternSegments.Length == 0 || segments.Length < startIndex + patternSegments.Length)
        {
            return false;
        }

        int minStart = leafOnly ? segments.Length - patternSegments.Length : startIndex;
        int maxStart = segments.Length - patternSegments.Length;
        if (minStart < startIndex)
        {
            return false;
        }

        for (int i = minStart; i <= maxStart; i++)
        {
            bool allMatch = true;
            for (int j = 0; j < patternSegments.Length; j++)
            {
                if (!SegmentMatchesPattern(segments[i + j], patternSegments[j]))
                {
                    allMatch = false;
                    break;
                }
            }

            if (allMatch)
            {
                matchEndIndex = i + patternSegments.Length - 1;
                return true;
            }
        }

        return false;
    }

    internal static bool SegmentMatchesPattern(string segment, string pattern)
    {
        if (pattern == "*")
        {
            return true;
        }

        if (!pattern.Contains('*') && !pattern.Contains('?'))
        {
            return segment.Equals(pattern, StringComparison.OrdinalIgnoreCase);
        }

        return WildcardMatch(segment, pattern);
    }

    internal static bool WildcardMatch(string input, string pattern)
    {
        int i = 0, p = 0, starIdx = -1, matchIdx = 0;
        while (i < input.Length)
        {
            if (p < pattern.Length && (pattern[p] == '?' || char.ToUpperInvariant(pattern[p]) == char.ToUpperInvariant(input[i])))
            {
                i++;
                p++;
            }
            else if (p < pattern.Length && pattern[p] == '*')
            {
                starIdx = p++;
                matchIdx = i;
            }
            else if (starIdx != -1)
            {
                p = starIdx + 1;
                i = ++matchIdx;
            }
            else
            {
                return false;
            }
        }

        while (p < pattern.Length && pattern[p] == '*')
        {
            p++;
        }

        return p == pattern.Length;
    }

    private static string[] SplitPatternSegments(string pattern)
    {
        return pattern
            .Trim()
            .Replace('/', '\\')
            .Split('\\', StringSplitOptions.RemoveEmptyEntries);
    }

    private static bool TryMatchMarker(
        string normalizedPath,
        IReadOnlyList<string> markers,
        IReadOnlyCollection<string>? inMemoryNames,
        string? excludeSelfName,
        bool checkParentDir,
        bool allowDiskMarkerProbe,
        out string matchedMarker)
    {
        matchedMarker = string.Empty;

        if (inMemoryNames is { Count: > 0 })
        {
            if (inMemoryNames is IReadOnlySet<string> nameSet)
            {
                foreach (var marker in markers)
                {
                    if (!marker.Contains('*') && !marker.Contains('?'))
                    {
                        if (nameSet.Contains(marker)
                            && (excludeSelfName is null || !marker.Equals(excludeSelfName, StringComparison.OrdinalIgnoreCase)))
                        {
                            matchedMarker = marker;
                            return true;
                        }
                    }
                    else
                    {
                        foreach (var entryName in nameSet)
                        {
                            if (excludeSelfName is not null && entryName.Equals(excludeSelfName, StringComparison.OrdinalIgnoreCase))
                            {
                                continue;
                            }

                            if (SegmentMatchesPattern(entryName, marker))
                            {
                                matchedMarker = entryName;
                                return true;
                            }
                        }
                    }
                }
            }
            else
            {
                foreach (var marker in markers)
                {
                    foreach (var entryName in inMemoryNames)
                    {
                        if (excludeSelfName is not null && entryName.Equals(excludeSelfName, StringComparison.OrdinalIgnoreCase))
                        {
                            continue;
                        }

                        if (SegmentMatchesPattern(entryName, marker))
                        {
                            matchedMarker = entryName;
                            return true;
                        }
                    }
                }
            }
        }

        if (!allowDiskMarkerProbe)
        {
            return false;
        }

        var probeDir = checkParentDir ? Path.GetDirectoryName(normalizedPath) : normalizedPath;
        if (string.IsNullOrWhiteSpace(probeDir) || !Directory.Exists(probeDir))
        {
            return false;
        }

        try
        {
            foreach (var marker in markers)
            {
                if (!marker.Contains('*') && !marker.Contains('?'))
                {
                    var candidate = Path.Combine(probeDir, marker);
                    if (File.Exists(candidate) || Directory.Exists(candidate))
                    {
                        matchedMarker = marker;
                        return true;
                    }
                }
                else
                {
                    foreach (var entry in Directory.EnumerateFileSystemEntries(probeDir, marker, SearchOption.TopDirectoryOnly))
                    {
                        var entryName = Path.GetFileName(entry);
                        if (excludeSelfName is not null && entryName.Equals(excludeSelfName, StringComparison.OrdinalIgnoreCase))
                        {
                            continue;
                        }

                        matchedMarker = entryName;
                        return true;
                    }
                }
            }
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return false;
        }

        return false;
    }

    private static string BuildPathPrefix(string[] segments, int endIndexInclusive)
    {
        if (endIndexInclusive <= 0 || segments.Length == 0)
        {
            return segments.Length > 0 ? segments[0] + "\\" : string.Empty;
        }

        int clamped = Math.Min(endIndexInclusive, segments.Length - 1);
        var joined = string.Join("\\", segments[..(clamped + 1)]);
        return joined.Length == 2 && joined[1] == ':' ? joined + "\\" : joined;
    }

    private static bool IsHardDenySubPath(string subPath)
    {
        var normalized = subPath.Replace('/', '\\').Trim('\\').ToLowerInvariant();
        return normalized is "db_storage" or "msg" or "nt_db" or "nt_msg" or "login data" or "login data for account" or "cookies" or "network\\cookies" or "web data" or "logins.json" or "key4.db" or "cookies.sqlite" or "cert9.db"
            || normalized.StartsWith("db_storage\\", StringComparison.Ordinal)
            || normalized.StartsWith("nt_db\\", StringComparison.Ordinal)
            || normalized.StartsWith("nt_msg\\", StringComparison.Ordinal)
            || normalized.Contains("msg*.db", StringComparison.Ordinal);
    }

    private static EntityComponentRole InferComponentRole(
        RuleDefinition rule,
        bool isSafeSub,
        bool isProtectedSub,
        string? matchedSafeSub,
        string? matchedProtectSub)
    {
        if (rule.Id.Contains("model", StringComparison.OrdinalIgnoreCase)
            || rule.Id.Contains("ollama", StringComparison.OrdinalIgnoreCase)
            || rule.Id.Contains("huggingface", StringComparison.OrdinalIgnoreCase)
            || rule.Id.Contains("lm-studio", StringComparison.OrdinalIgnoreCase)
            || rule.Id.Contains("torch", StringComparison.OrdinalIgnoreCase)
            || rule.Id.Contains("comfyui", StringComparison.OrdinalIgnoreCase))
        {
            if (isSafeSub)
            {
                return EntityComponentRole.AppCache;
            }

            return EntityComponentRole.ModelWeights;
        }

        if (rule.Id.Contains("wsl", StringComparison.OrdinalIgnoreCase)
            || rule.Id.Contains("docker", StringComparison.OrdinalIgnoreCase)
            || rule.Id.Contains("avd", StringComparison.OrdinalIgnoreCase))
        {
            return EntityComponentRole.VirtualDiskOrContainer;
        }

        if (isProtectedSub)
        {
            var lower = matchedProtectSub?.ToLowerInvariant() ?? string.Empty;
            if (lower.Contains("config", StringComparison.Ordinal)
                || lower.Contains("service worker", StringComparison.Ordinal)
                || lower.Contains("extensions", StringComparison.Ordinal))
            {
                return EntityComponentRole.ConfigState;
            }

            return EntityComponentRole.UserDataOrChat;
        }

        if (isSafeSub)
        {
            var lower = matchedSafeSub?.ToLowerInvariant() ?? string.Empty;
            if (lower.Contains("log", StringComparison.Ordinal) || lower.Contains("crash", StringComparison.Ordinal))
            {
                return EntityComponentRole.LogsCrashDumps;
            }

            if (lower.Contains("temp", StringComparison.Ordinal) || lower.Contains("tmp", StringComparison.Ordinal))
            {
                return EntityComponentRole.TempStaging;
            }

            if (lower.Contains("update", StringComparison.Ordinal) || lower.Contains("pending", StringComparison.Ordinal))
            {
                return EntityComponentRole.UpdaterInstaller;
            }

            return EntityComponentRole.AppCache;
        }

        return rule.Category switch
        {
            "updater" => EntityComponentRole.UpdaterInstaller,
            "dev-build" => EntityComponentRole.BuildArtifact,
            "dev-cache" => EntityComponentRole.PackageStore,
            "im" => EntityComponentRole.UserDataOrChat,
            "browser" => EntityComponentRole.ConfigState,
            "ai-ml" => EntityComponentRole.AppCache,
            "system" when rule.Id.Contains("dump", StringComparison.OrdinalIgnoreCase) || rule.Id.Contains("wer", StringComparison.OrdinalIgnoreCase) => EntityComponentRole.LogsCrashDumps,
            "system" when rule.Id.Contains("temp", StringComparison.OrdinalIgnoreCase) => EntityComponentRole.TempStaging,
            _ => EntityComponentRole.AppCache,
        };
    }

    private static string BuildEvidence(
        RuleDefinition rule,
        string anchorText,
        string? matchedSafeSub,
        string? matchedProtectSub,
        string? matchedMarker,
        string? envSource)
    {
        var parts = new List<string> { $"rule:{rule.Id}", $"anchor:{anchorText}" };
        if (!string.IsNullOrEmpty(envSource))
        {
            parts.Add($"dynamic:{envSource}");
        }

        if (!string.IsNullOrEmpty(matchedMarker))
        {
            parts.Add($"marker:{matchedMarker}");
        }

        if (!string.IsNullOrEmpty(matchedProtectSub))
        {
            parts.Add($"protectSub:{matchedProtectSub}");
        }
        else if (!string.IsNullOrEmpty(matchedSafeSub))
        {
            parts.Add($"safeSub:{matchedSafeSub}");
        }

        return string.Join(" | ", parts);
    }
}
