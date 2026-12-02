using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Graph;
using Xunit;

namespace AiDiskCleaner.Tests.Graph;

public sealed class UnifiedPathGuardTests
{
    private readonly UnifiedPathGuard _guard = UnifiedPathGuard.Default;

    [Theory]
    [InlineData(@"C:\")]
    [InlineData(@"D:\")]
    [InlineData(@"C:\Users")]
    [InlineData(@"D:\Users")]
    [InlineData(@"C:\Users\DemoUser")]
    [InlineData(@"C:\Users\DemoUser\AppData")]
    [InlineData(@"C:\Users\DemoUser\AppData\Local")]
    [InlineData(@"C:\Users\DemoUser\AppData\Roaming")]
    [InlineData(@"C:\Users\DemoUser\AppData\LocalLow")]
    [InlineData(@"C:\Program Files")]
    [InlineData(@"C:\Program Files (x86)")]
    [InlineData(@"C:\ProgramData")]
    [InlineData(@"C:\Windows")]
    [InlineData(@"D:\Users\DemoUser\Desktop")]
    [InlineData(@"D:\Users\DemoUser\Documents")]
    public void BlockDeleteOnlyContainers_CannotDeleteOrQuarantine_ButMustPenetrateChildren(string path)
    {
        var verdict = _guard.Evaluate(path);

        Assert.Equal(PathGuardPolicy.BlockDeleteOnly, verdict.Policy);
        Assert.True(verdict.CanPenetrateChildren);
        Assert.False(verdict.CanDirectDelete);
        Assert.False(verdict.CanQuarantine);
    }

    [Theory]
    [InlineData(@"D:\Users\DemoUser\Desktop\QuantProject")]
    [InlineData(@"C:\Users\DemoUser\AppData\Local\Temp")]
    [InlineData(@"C:\Windows\Temp")]
    [InlineData(@"C:\Windows\SoftwareDistribution\Download")]
    [InlineData(@"D:\Users\DemoUser\xwechat_files\acc_demo\cache")]
    [InlineData(@"D:\Users\DemoUser\Documents\WeChat Files\acc_demo\FileStorage\Cache")]
    [InlineData(@"D:\Users\DemoUser\Documents\Tencent Files\100001\nt_qq\nt_temp")]
    public void AllowedLeafAndCachePaths_UnderPenetrableContainers_AreAllowed(string path)
    {
        var verdict = _guard.Evaluate(path);

        Assert.Equal(PathGuardPolicy.Allowed, verdict.Policy);
        Assert.True(verdict.CanPenetrateChildren);
        Assert.True(verdict.CanDirectDelete);
        Assert.True(verdict.CanQuarantine);
    }

    [Theory]
    [InlineData(@"C:\Windows\WinSxS")]
    [InlineData(@"C:\Windows\WinSxS\amd64_component")]
    [InlineData(@"C:\Windows\System32")]
    [InlineData(@"C:\Windows\System32\drivers\etc\hosts")]
    [InlineData(@"C:\Windows\SysWOW64\kernel32.dll")]
    [InlineData(@"C:\Windows\Installer\12345.msi")]
    [InlineData(@"C:\ProgramData\Package Cache\{ABCD-1234}")]
    [InlineData(@"C:\Program Files\WindowsApps\ExampleApp")]
    [InlineData(@"C:\pagefile.sys")]
    [InlineData(@"C:\hiberfil.sys")]
    [InlineData(@"C:\$MFT")]
    public void SystemCriticalSubtrees_AreBlockSubtreeWithT4HardStop(string path)
    {
        var verdict = _guard.Evaluate(path);

        Assert.Equal(PathGuardPolicy.BlockSubtree, verdict.Policy);
        Assert.Equal(RiskTier.T4SystemHardStop, verdict.MinimumRiskTier);
        Assert.False(verdict.CanPenetrateChildren);
        Assert.False(verdict.CanDirectDelete);
        Assert.False(verdict.CanQuarantine);
    }

    [Theory]
    [InlineData(@"C:\Users\DemoUser\.ssh")]
    [InlineData(@"C:\Users\DemoUser\.ssh\id_ed25519")]
    [InlineData(@"C:\Users\DemoUser\.gnupg\private-keys-v1.d")]
    [InlineData(@"C:\Users\DemoUser\.aws\credentials")]
    [InlineData(@"C:\Users\DemoUser\.kube\config")]
    [InlineData(@"C:\Users\DemoUser\.config\gh\hosts.yml")]
    [InlineData(@"C:\Users\DemoUser\AppData\Roaming\Microsoft\Protect\S-1-5-21")]
    [InlineData(@"C:\Users\DemoUser\AppData\Local\Microsoft\Credentials\cred.bin")]
    [InlineData(@"C:\Users\DemoUser\AppData\Local\Google\Chrome\User Data\Default\Login Data")]
    [InlineData(@"C:\Users\DemoUser\AppData\Local\Google\Chrome\User Data\Default\Network\Cookies")]
    [InlineData(@"C:\Users\DemoUser\AppData\Local\Google\Chrome\User Data\Default\Web Data")]
    [InlineData(@"D:\Users\DemoUser\xwechat_files\acc_demo\db_storage\message.db")]
    [InlineData(@"D:\Users\DemoUser\xwechat_files\acc_demo\msg\video\clip.mp4")]
    [InlineData(@"D:\Users\DemoUser\xwechat_files\acc_demo\msg\attach\doc.pdf")]
    [InlineData(@"D:\Users\DemoUser\Documents\WeChat Files\acc_demo\Msg\Multi\MSG0.db")]
    [InlineData(@"D:\Users\DemoUser\Documents\Tencent Files\100001\nt_qq\nt_msg\data")]
    [InlineData(@"D:\Users\DemoUser\Documents\Tencent Files\100001\nt_qq\nt_db\nt_msg.db")]
    [InlineData(@"D:\Users\DemoUser\Documents\Tencent Files\100001\Msg3.0.db")]
    [InlineData(@"D:\Projects\app\.env")]
    public void SecretsDpapiBrowserAuthAndImDatabases_AreBlockSubtreeWithTier4HardDeny(string path)
    {
        var verdict = _guard.Evaluate(path);

        Assert.Equal(PathGuardPolicy.BlockSubtree, verdict.Policy);
        Assert.Equal(RiskTier.T4SystemHardStop, verdict.MinimumRiskTier);
        Assert.Equal(ContentInspectionTier.Tier4HardDeny, verdict.MinimumContentTier);
        Assert.False(verdict.CanPenetrateChildren);
        Assert.False(verdict.CanDirectDelete);
        Assert.False(verdict.CanQuarantine);
    }

    [Theory]
    [InlineData(@"C:\$Recycle.Bin")]
    [InlineData(@"D:\$Recycle.Bin\S-1-5-21-1000")]
    [InlineData(@"C:\System Volume Information")]
    [InlineData(@"C:\Windows.old")]
    [InlineData(@"D:\.AiDiskCleaner.Quarantine\txn_001")]
    public void SpecialManagedBuckets_AreSeparatedFromGenericBlockSubtree(string path)
    {
        var verdict = _guard.Evaluate(path);

        Assert.Equal(PathGuardPolicy.SpecialManagedBucket, verdict.Policy);
        Assert.False(verdict.CanPenetrateChildren);
        Assert.False(verdict.CanDirectDelete);
        Assert.False(verdict.CanQuarantine);
    }

    [Fact]
    public void ReparsePoints_AreBlocked_ExceptNonCloudWofCompressedRegularFiles()
    {
        var path = @"D:\Cache\sample.dat";

        // Junction / symlink directory (0x410 + mount point tag)
        var junction = _guard.Evaluate(@"D:\Cache\junction_dir", fileAttributes: 0x00000410, reparseTag: 0xA0000003);
        Assert.Equal(PathGuardPolicy.BlockedReparsePoint, junction.Policy);
        Assert.False(junction.CanDirectDelete);
        Assert.False(junction.CanQuarantine);
        Assert.False(junction.CanPenetrateChildren);

        // Descendant under a reparse ancestor is ALWAYS blocked, even with WOF tag
        var underReparse = _guard.Evaluate(
            path,
            fileAttributes: UnifiedPathGuard.FileAttributeReparsePoint,
            reparseTag: UnifiedPathGuard.IoReparseTagWof,
            hasReparseAncestor: true);
        Assert.Equal(PathGuardPolicy.BlockedReparsePoint, underReparse.Policy);

        // WOF (0x80000017) compressed regular non-cloud file IS allowed
        var wofFile = _guard.Evaluate(
            path,
            fileAttributes: UnifiedPathGuard.FileAttributeReparsePoint,
            reparseTag: UnifiedPathGuard.IoReparseTagWof,
            hasReparseAncestor: false);
        Assert.Equal(PathGuardPolicy.Allowed, wofFile.Policy);
        Assert.True(wofFile.CanDirectDelete);

        // Directory carrying WOF tag is still blocked (WOF is file-only)
        var forgedWofDir = _guard.Evaluate(
            @"D:\Cache\dir",
            fileAttributes: UnifiedPathGuard.FileAttributeDirectory | UnifiedPathGuard.FileAttributeReparsePoint,
            reparseTag: UnifiedPathGuard.IoReparseTagWof);
        Assert.Equal(PathGuardPolicy.BlockedReparsePoint, forgedWofDir.Policy);
    }

    [Theory]
    [InlineData(0x00400000u, 0u)] // FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
    [InlineData(0x00040000u, 0u)] // FILE_ATTRIBUTE_RECALL_ON_OPEN
    [InlineData(0x00400420u, 0x9000101Au)] // Cloud placeholder + reparse point bit -> CloudPlaceholder wins over ReparsePoint!
    [InlineData(0x00000420u, 0x9000001Au)] // IO_REPARSE_TAG_CLOUD
    [InlineData(0x00400420u, 0x80000017u)] // Cloud attr overrides WOF exemption
    public void CloudPlaceholders_AreBlockedWithTier4HardDeny_AndTakePrecedenceOverReparse(uint attrs, uint tag)
    {
        var verdict = _guard.Evaluate(@"C:\Users\DemoUser\OneDrive\Docs\report.docx", attrs, tag);

        Assert.Equal(PathGuardPolicy.BlockedCloudPlaceholder, verdict.Policy);
        Assert.Equal(ContentInspectionTier.Tier4HardDeny, verdict.MinimumContentTier);
        Assert.False(verdict.CanDirectDelete);
        Assert.False(verdict.CanQuarantine);
        Assert.False(verdict.CanPenetrateChildren);
    }

    [Theory]
    [InlineData("")]
    [InlineData("relative\\path\\cache")]
    [InlineData(@"\\fileserver\share\cache")]
    [InlineData(@"C:\Users\DemoUser\AppData\Local\Temp\..\..\Windows\System32")]
    [InlineData(@"\\.\PhysicalDrive0")]
    public void MalformedRelativeUncAndTraversalPaths_FailClosedAsBlockSubtree(string rawPath)
    {
        var verdict = _guard.Evaluate(rawPath);

        Assert.Equal(PathGuardPolicy.BlockSubtree, verdict.Policy);
        Assert.False(verdict.CanDirectDelete);
        Assert.False(verdict.CanQuarantine);
        Assert.False(verdict.CanPenetrateChildren);
    }
}
