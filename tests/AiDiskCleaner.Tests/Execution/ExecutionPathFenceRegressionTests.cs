using System.IO;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using AiDiskCleaner.Core.Graph;
using Xunit;

namespace AiDiskCleaner.Tests.Execution;

public sealed class ExecutionPathFenceRegressionTests
{
    [Fact]
    public void PreflightRequiresAnInspectableTarget()
    {
        var path = Path.Combine(Path.GetTempPath(), Guid.NewGuid().ToString("N"));
        Assert.False(new ExecutionPathFence().CheckProtectedDescendants(path, ExecutorAction.DirectDelete).IsAllowed);
    }

    [Fact]
    public void LockProbeDeclinesAParentContainingAnUnreadableDirectory()
    {
        var root = Directory.CreateTempSubdirectory("dsh-lock-");
        var child = root.CreateSubdirectory("private");
        using var identity = WindowsIdentity.GetCurrent();
        using var restrictedToken = WindowsAclTestToken.Create(identity);
        var denyList = new FileSystemAccessRule(identity.User!, FileSystemRights.ListDirectory, AccessControlType.Deny);
        var restricted = child.GetAccessControl();
        try
        {
            restricted.AddAccessRule(denyList);
            child.SetAccessControl(restricted);
            var detection = WindowsIdentity.RunImpersonated(restrictedToken, () => new RestartManagerLockDetector().CheckLocks(root.FullName));
            Assert.True(detection.IsLocked);
            Assert.Contains("enumeration", detection.DiagnosticNote, StringComparison.OrdinalIgnoreCase);
        }
        finally
        {
            restricted.RemoveAccessRuleSpecific(denyList);
            child.SetAccessControl(restricted);
            root.Delete(recursive: true);
        }
    }

    [Fact]
    public void DirectDeletePreservesProtectedFileAddedAfterPreflight()
    {
        var root = Directory.CreateTempSubdirectory("dsh-fence-").FullName;
        try
        {
            var fence = new ExecutionPathFence(UnifiedPathGuard.Default);
            Assert.True(fence.CheckProtectedDescendants(root, ExecutorAction.DirectDelete).IsAllowed);
            var protectedFile = Path.Combine(root, ".env");
            File.WriteAllText(protectedFile, "fixture");
            Assert.Throws<UnauthorizedAccessException>(() => SafeFileOperations.SafeDeleteNoReparse(root, pathFence: fence));
            Assert.Equal("fixture", File.ReadAllText(protectedFile));
        }
        finally { Directory.Delete(root, recursive: true); }
    }

    [Fact]
    public void DeletingReadOnlyHardLinkPreservesRemainingLinksAttributes()
    {
        var root = Directory.CreateTempSubdirectory("dsh-fence-").FullName;
        var original = Path.Combine(root, "original.txt");
        var disposableLink = Path.Combine(root, "cache.txt");
        try
        {
            File.WriteAllText(original, "fixture");
            Assert.True(CreateHardLinkW(disposableLink, original, IntPtr.Zero));
            File.SetAttributes(original, FileAttributes.ReadOnly);
            SafeFileOperations.SafeDeleteNoReparse(disposableLink);
            Assert.False(File.Exists(disposableLink));
            Assert.True(File.GetAttributes(original).HasFlag(FileAttributes.ReadOnly));
            Assert.Equal("fixture", File.ReadAllText(original));
        }
        finally
        {
            if (File.Exists(original)) File.SetAttributes(original, FileAttributes.Normal);
            Directory.Delete(root, recursive: true);
        }
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CreateHardLinkW(string link, string existing, IntPtr securityAttributes);
}
