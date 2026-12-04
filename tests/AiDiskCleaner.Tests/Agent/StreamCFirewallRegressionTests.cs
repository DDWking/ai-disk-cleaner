using System.IO;
using System.IO.Compression;
using System.Text;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Firewall;
using Xunit;

namespace AiDiskCleaner.Tests.Agent;

public sealed class StreamCFirewallRegressionTests : IDisposable
{
    private readonly DirectoryInfo _directory = Directory.CreateTempSubdirectory("FirewallStreamC_");
    private readonly OutboundContentFirewall _firewall = new();

    [Theory]
    [InlineData("\u2062")]
    [InlineData("\u00ad")]
    [InlineData("\u0600")]
    [InlineData("\u202e")]
    [InlineData("\u206f")]
    [InlineData("\U000e0001")]
    [InlineData("\U000e0020")]
    [InlineData("\u0085")]
    public void FormatAndControlCharactersCannotHideSecretKeys(string invisible)
    {
        string raw = "pass" + invisible + "word=private-value\npublic-label=visible";
        Assert.False(_firewall.AssertLooksClean(raw));
        string clean = _firewall.SanitizeOutbound(raw, "format");
        Assert.DoesNotContain(invisible, clean, StringComparison.Ordinal);
        Assert.DoesNotContain("private-value", clean);
        Assert.Contains("public-label=visible", clean);
        Assert.True(_firewall.AssertLooksClean(clean));
    }

    [Theory]
    [InlineData("\"password\":\n  \"private-value\"\npublic-label: visible")]
    [InlineData("\"password\":\r\n  \"private-value\"\r\npublic-label: visible")]
    [InlineData("api_key:\n  private-value\npublic-label: visible")]
    [InlineData("api_key:\n  'private-value'\npublic-label: visible")]
    [InlineData("api_key: |\n  private-value\n  private-continuation\npublic-label: visible")]
    [InlineData("password: \"private-value\nprivate-continuation\"\npublic-label: visible")]
    [InlineData("password=\"private-value\nprivate-continuation\"\npublic-label: visible")]
    [InlineData("password: \"private-value\\\"private-continuation\"\npublic-label: visible")]
    public void MultilineSecretsAreRedactedAndRemainCleanOnSecondPass(string raw)
    {
        Assert.False(_firewall.AssertLooksClean(raw));
        string inner = OutboundSanitizer.SanitizeInner(raw, out int redactions);
        Assert.True(redactions > 0);
        Assert.DoesNotContain("private-value", inner);
        Assert.DoesNotContain("private-continuation", inner);
        Assert.Contains("public-label: visible", inner);
        Assert.Contains("<REDACTED_SECRET>", inner);
        Assert.True(_firewall.AssertLooksClean(inner));
        Assert.Equal(inner, OutboundSanitizer.SanitizeInner(inner, out int repeated));
        Assert.Equal(0, repeated);
    }

    [Theory]
    [InlineData("worker.log", "utf-8", true)]
    [InlineData("worker.log", "utf-16", true)]
    [InlineData("worker.log", "utf-16BE", true)]
    [InlineData("worker.log", "GB18030", true)]
    [InlineData("worker.log", "utf-8", false)]
    [InlineData("SquirrelSetup.log", "utf-8", true)]
    [InlineData("SquirrelSetup.log", "utf-16", true)]
    [InlineData("SquirrelSetup.log", "utf-16BE", true)]
    [InlineData("SquirrelSetup.log", "utf-8", false)]
    public async Task SeekedTailDiscardsSecretFragmentBeforeTheFirstFullLine(string name, string encodingName, bool hasNewline)
    {
        Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
        var encoding = Encoding.GetEncoding(encodingName);
        string raw = "HEAD_SAFE 日志\n" + new string('a', 6000) + "\npassword=" +
            string.Concat(Enumerable.Repeat("private-fragment", 800)) + (hasNewline ? "\nTAIL_SAFE\n" : "");
        string path = Path.Combine(_directory.FullName, name);
        File.WriteAllBytes(path, encoding.GetPreamble().Concat(encoding.GetBytes(raw)).ToArray());

        var sample = await _firewall.SamplePathAsync(path, ContentInspectionTier.Tier3StratifiedSample, "tail", default);

        Assert.Null(sample.ErrorCode);
        Assert.Contains("HEAD_SAFE", sample.SanitizedEnvelopeText);
        Assert.DoesNotContain("private-fragment", sample.SanitizedEnvelopeText);
        if (hasNewline) Assert.Contains("TAIL_SAFE", sample.SanitizedEnvelopeText);
        Assert.True(_firewall.AssertLooksClean(sample.SanitizedEnvelopeText));
    }

    [Fact]
    public async Task ZipDirectoryOmitsProtectedMemberNamesAfterNormalization()
    {
        string[] protectedNames = [".ssh/identity-private", "backup/db_storage/messages.bin", "docs/personal-report.pdf",
            "folder\\.SSH\\other-private", "folder/./.ssh /trailing-space-private", "folder/.ss\u2062h/hidden-private",
            "Tencent Files/123456789/FileRecv/personal-transfer.bin", "xwechat_files/.ssh/account-private"];
        string path = Path.Combine(_directory.FullName, "bundle.zip");
        using (var archive = ZipFile.Open(path, ZipArchiveMode.Create))
        {
            foreach (string name in protectedNames.Append("folder//safe.txt"))
                archive.CreateEntry(name);
        }

        var sample = await _firewall.SamplePathAsync(path, ContentInspectionTier.Tier3StratifiedSample, "zip", default);

        Assert.Null(sample.ErrorCode);
        Assert.Contains("folder/safe.txt", sample.SanitizedEnvelopeText);
        foreach (string name in protectedNames)
            Assert.DoesNotContain(name.Replace('\\', '/').Split('/')[^1], sample.SanitizedEnvelopeText);
        Assert.DoesNotContain(".ssh", sample.SanitizedEnvelopeText, StringComparison.OrdinalIgnoreCase);
        Assert.DoesNotContain("db_storage", sample.SanitizedEnvelopeText);
    }

    [Fact]
    public async Task PeSamplingEmitsOnlyHandleBoundHeaderMetadata()
    {
        string path = Path.Combine(_directory.FullName, "fixture.dll");
        File.Copy(typeof(OutboundContentFirewall).Assembly.Location, path);

        var sample = await _firewall.SamplePathAsync(path, ContentInspectionTier.Tier1HeaderMagic, "pe", default);

        Assert.Null(sample.ErrorCode);
        Assert.Contains("magic=PE/MZ", sample.SanitizedEnvelopeText);
        foreach (string resource in new[] { " company=", " product=", " description=", " version=" })
            Assert.DoesNotContain(resource, sample.SanitizedEnvelopeText);
    }

    public void Dispose() => _directory.Delete(recursive: true);
}
