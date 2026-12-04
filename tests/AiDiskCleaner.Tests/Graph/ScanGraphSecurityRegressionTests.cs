using System.Security.AccessControl;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Graph;
using Xunit;

namespace AiDiskCleaner.Tests.Graph;

public sealed class ScanGraphSecurityRegressionTests
{
    [Theory]
    [InlineData(@"Z:\Windows\Temp\node.exe", false)]
    [InlineData(@"Z:\Windows\Tasks\node.exe", false)]
    [InlineData(@"Z:\Windows\System32evil\node.exe", false)]
    [InlineData(@"Z:\Windows\System32\node.exe", true)]
    [InlineData(@"Z:\Windows\SysWOW64\node.exe", true)]
    [InlineData(@"Z:\Program Files\nodejs\node.exe", true)]
    [InlineData(@"Z:\Projects\node.exe", false)]
    public void ElevatedCliRequiresSystemBinaryOrProgramInstallContext(string path, bool expected)
    {
        Assert.Equal(expected, ProcessCliProbeRunner.IsWithinTrustedInstallRoot(path, @"Z:\Windows", @"Z:\Program Files"));
    }

    [Theory]
    [InlineData("BU", "FW")]
    [InlineData("AU", "WD")]
    [InlineData("WD", "DC")]
    [InlineData("S-1-5-21-101-202-303-1001", "WO")]
    [InlineData("S-1-5-21-101-202-303-1001", "0x00040000")]
    public void ElevatedCliRejectsEveryNonAdminMutationGrant(string sid, string rights)
    {
        var acl = new RawSecurityDescriptor($"O:SYG:SYD:(A;;FA;;;SY)(A;;FA;;;BA)(A;;{rights};;;{sid})");
        Assert.False(ProcessCliProbeRunner.HasAdminOnlyWriteAccess(acl));
    }

    [Fact]
    public void ElevatedCliRequiresTrustedOwnerAndNonNullDaclButAllowsReadOnlyUsers()
    {
        Assert.True(ProcessCliProbeRunner.HasAdminOnlyWriteAccess(new RawSecurityDescriptor("O:SYG:SYD:(A;;FA;;;SY)(A;;FA;;;BA)(A;;FRFX;;;BU)")));
        Assert.False(ProcessCliProbeRunner.HasAdminOnlyWriteAccess(new RawSecurityDescriptor("O:BUG:SYD:(A;;FA;;;SY)(A;;FA;;;BA)")));
        Assert.False(ProcessCliProbeRunner.HasAdminOnlyWriteAccess(new RawSecurityDescriptor("O:SYG:SY")));
        Assert.False(ProcessCliProbeRunner.HasAdminOnlyWriteAccess(new RawSecurityDescriptor("O:SYG:SYD:(A;OICI;FW;;;AU)")));
    }

    [Theory]
    [InlineData("null")]
    [InlineData("5")]
    [InlineData("[]")]
    [InlineData("{\"id\":null}")]
    public void InvalidRuleObjectStopsPackWithoutThrowing(string rule)
    {
        var result = new RulePackLoader().LoadFromJson("{\"packId\":\"bad\",\"version\":\"1\",\"rules\":[" + rule + "]}");
        Assert.False(result.IsValid);
        Assert.Empty(result.Packs);
        Assert.Empty(result.AllRules);
        Assert.DoesNotContain(result.Errors, e => e.Message.Contains("deserialization", StringComparison.OrdinalIgnoreCase));
    }

    [Theory]
    [InlineData("pathSegments", "[null]")]
    [InlineData("nextTo", "[null]")]
    [InlineData("contains", "[null]")]
    [InlineData("envVars", "[null]")]
    [InlineData("registryUninstallPatterns", "[null]")]
    [InlineData("pathSegments", "42")]
    [InlineData("pathSegments", "null")]
    [InlineData("requiresAppContext", "\"true\"")]
    public void MalformedAnchorFieldsAreRejectedBeforeDeserialization(string field, string value)
    {
        string json = "{\"packId\":\"bad\",\"version\":\"1\",\"rules\":[{\"id\":\"cache\",\"displayName\":\"Cache\","
            + "\"category\":\"im\",\"riskTier\":\"T1SafeRegenerable\",\"anchors\":{\"" + field + "\":" + value + "}}]}";
        var result = new RulePackLoader().LoadFromJson(json);
        Assert.False(result.IsValid);
        Assert.Empty(result.AllRules);
        Assert.Contains(result.Errors, e => e.Message.Contains(field, StringComparison.Ordinal));
        Assert.DoesNotContain(result.Errors, e => e.Message.Contains("deserialization", StringComparison.OrdinalIgnoreCase));
    }

    [Theory]
    [InlineData("safeSubs")]
    [InlineData("protectSubs")]
    public void NullSubpathElementsRejectTheWholePack(string field)
    {
        var result = new RulePackLoader().LoadFromJson("{\"packId\":\"bad\",\"version\":\"1\",\"rules\":[{\"id\":\"cache\","
            + "\"displayName\":\"Cache\",\"category\":\"im\",\"riskTier\":\"T1SafeRegenerable\","
            + "\"anchors\":{\"pathSegments\":[\"App\"]},\"" + field + "\":[null]}]}");
        Assert.False(result.IsValid);
        Assert.Empty(result.AllRules);
    }

    [Theory]
    [InlineData("Slack", "Cache")]
    [InlineData("Discord", "Cache")]
    [InlineData("DingTalk_133", "cache")]
    [InlineData("ComfyUI", "temp")]
    [InlineData("stable-diffusion-webui", "temp")]
    public void AppNamesNeedRealContextAndRepositoryMarkersVetoSafeSubpaths(string app, string cache)
    {
        string rules = RulePackLoader.ResolveDefaultRulesDirectory()!;
        var evaluator = new RulePackEvaluator(new RulePackLoader().LoadFromDirectory(rules).Packs);
        Assert.Null(evaluator.Evaluate($@"Z:\Projects\{app}\{cache}"));
        Assert.Null(evaluator.Evaluate($@"Z:\Projects\AppData\Local\{app}\{cache}"));
        Assert.True(evaluator.Evaluate($@"Z:\Users\Fixture\AppData\Local\{app}\{cache}")?.DirectDeleteEligible);
        Assert.True(evaluator.Evaluate($@"Z:\Portable\{app}\{cache}", hasVerifiedAppContext: true)?.DirectDeleteEligible);
        var repository = evaluator.Evaluate($@"Z:\Users\Fixture\AppData\Local\{app}\{cache}", childNames: [".git"]);
        Assert.NotNull(repository);
        Assert.False(repository.DirectDeleteEligible);
        Assert.Equal(RiskTier.T3ProtectedAsset, repository.EffectiveRiskTier);
        Assert.False(evaluator.Evaluate($@"Z:\Users\Fixture\AppData\Local\{app}\{cache}\.git\config")?.DirectDeleteEligible);
    }
}
