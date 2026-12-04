using System.IO;
using System.Security.AccessControl;
using System.Security.Principal;
using AiDiskCleaner.Core.Execution;
using Xunit;

namespace AiDiskCleaner.Tests.Execution;

public sealed class NativeCommandRegressionTests
{
    private const string NamedUser = "S-1-5-21-101-202-303-1001";

    [Theory]
    [InlineData(FileSystemRights.WriteData)]
    [InlineData(FileSystemRights.Modify)]
    [InlineData(FileSystemRights.ChangePermissions)]
    [InlineData(FileSystemRights.TakeOwnership)]
    [InlineData(FileSystemRights.DeleteSubdirectoriesAndFiles)]
    public void NamedNonAdminWriteGrantIsRejected(FileSystemRights rights)
    {
        var security = ProtectedDescriptor();
        security.AddAccessRule(new FileSystemAccessRule(new SecurityIdentifier(NamedUser), rights, AccessControlType.Allow));
        Assert.False(NativeCommandValidator.IsSecurityDescriptorSafe(security));
    }

    [Fact]
    public void NonAdminOwnerAndNullDaclAreRejected()
    {
        var security = ProtectedDescriptor();
        security.SetOwner(new SecurityIdentifier(NamedUser));
        Assert.False(NativeCommandValidator.IsSecurityDescriptorSafe(security));
        security.SetSecurityDescriptorSddlForm("O:BAG:BAD:NO_ACCESS_CONTROL");
        Assert.False(NativeCommandValidator.IsSecurityDescriptorSafe(security));
    }

    [Fact]
    public void ReadExecuteGrantDoesNotCountAsWriteAndInheritOnlyGrantDoesNotApplyToAncestor()
    {
        var security = ProtectedDirectoryDescriptor();
        security.AddAccessRule(new FileSystemAccessRule(new SecurityIdentifier(NamedUser), FileSystemRights.ReadAndExecute, AccessControlType.Allow));
        security.AddAccessRule(new FileSystemAccessRule(new SecurityIdentifier(NamedUser), FileSystemRights.Modify,
            InheritanceFlags.ContainerInherit | InheritanceFlags.ObjectInherit, PropagationFlags.InheritOnly, AccessControlType.Allow));
        Assert.True(NativeCommandValidator.IsSecurityDescriptorSafe(security));
    }

    [Fact]
    public void ExecutableBelowAncestorJunctionIsRejectedAtEveryPrivilege()
    {
        var root = Directory.CreateTempSubdirectory("native-path-").FullName;
        try
        {
            var target = Directory.CreateDirectory(Path.Combine(root, "physical")).FullName;
            File.WriteAllText(Path.Combine(target, "node.exe"), "fixture");
            var link = Path.Combine(root, "Program Files");
            QuarantineVaultTests.CreateJunction(link, target);
            Assert.False(NativeCommandValidator.IsExecutableSafe(Path.Combine(link, "node.exe"), elevated: true));
            Assert.False(NativeCommandValidator.IsExecutableSafe(Path.Combine(link, "node.exe"), elevated: false));
        }
        finally { SafeFileOperations.SafeDeleteNoReparse(root); }
    }

    [Theory]
    [InlineData("npm", "npm/bin/npm-cli.js")]
    [InlineData("pnpm", "pnpm/bin/pnpm.cjs")]
    [InlineData("pnpm", "corepack/dist/pnpm.js")]
    public void BatchWrapperResolvesToNodeAndValidatedScript(string command, string relativeScript)
    {
        var root = Directory.CreateTempSubdirectory("node-wrapper-").FullName;
        try
        {
            var wrapper = Path.Combine(root, command + ".cmd");
            var node = Path.Combine(root, "node.exe");
            var script = Path.Combine(root, "node_modules", relativeScript.Replace('/', Path.DirectorySeparatorChar));
            Directory.CreateDirectory(Path.GetDirectoryName(script)!);
            File.WriteAllText(wrapper, "@echo off");
            File.WriteAllText(node, "fixture");
            File.WriteAllText(script, "fixture");
            var checkedPaths = new HashSet<string>();
            var args = command == "npm" ? new[] { "cache", "clean", "--force" } : new[] { "store", "prune" };
            var input = new ValidatedCommandSpec(wrapper, args, command);
            Assert.True(NativeCommandValidator.TryResolveNodeWrapper(input, out var resolved, path => { checkedPaths.Add(path); return true; }));
            Assert.NotNull(resolved);
            Assert.Equal(node, resolved.ExecutablePath);
            Assert.Equal(script, resolved.ScriptPath);
            Assert.Equal(new[] { script }.Concat(args), resolved.Arguments);
            Assert.Contains(wrapper, checkedPaths);
            Assert.Contains(node, checkedPaths);
            Assert.Contains(script, checkedPaths);
            Assert.False(NativeCommandValidator.TryResolveNodeWrapper(input, out _, path => path != script));
            File.Delete(script);
            Assert.False(NativeCommandValidator.TryResolveNodeWrapper(input, out _, _ => true));
        }
        finally { Directory.Delete(root, recursive: true); }
    }

    private static FileSecurity ProtectedDescriptor()
    {
        var security = new FileSecurity();
        security.SetSecurityDescriptorSddlForm("O:BAG:BAD:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;FR;;;BU)");
        return security;
    }

    private static DirectorySecurity ProtectedDirectoryDescriptor()
    {
        var security = new DirectorySecurity();
        security.SetSecurityDescriptorSddlForm("O:BAG:BAD:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;FR;;;BU)");
        return security;
    }
}
