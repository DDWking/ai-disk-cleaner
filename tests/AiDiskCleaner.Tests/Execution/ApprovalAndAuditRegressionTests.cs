using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Text;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using AiDiskCleaner.Native;
using AiDiskCleaner.Tests.ViewModels;
using Microsoft.Win32.SafeHandles;
using Xunit;

namespace AiDiskCleaner.Tests.Execution;

public sealed partial class CleanupExecutorSecurityTests
{
    [Theory]
    [InlineData("disabled")]
    [InlineData("quota")]
    [InlineData("disk")]
    [InlineData("unexpected")]
    [InlineData("access")]
    public async Task RecycleFailureNeverFallsBackToPermanentDelete(string failure)
    {
        var path = Path.Combine(_tempRoot, "recycle-retained.dat");
        File.WriteAllText(path, "retain");
        var order = RecycleOrder(path, path, ReviewTargetIdentity.CaptureOptions([path]));
        var recycle = new FailingRecycleBin(failure);
        var report = await new V4CleanupExecutor(_store, recycleBinService: recycle)
            .ExecuteOrdersAsync([order], false, null, default);
        var outcome = Assert.Single(report.ItemOutcomes);
        Assert.Equal(failure == "access" ? CleanupDisposition.SkippedProtected : CleanupDisposition.FailedIoError, outcome.Disposition);
        Assert.Equal(ExecutorAction.RecycleBin, outcome.Action);
        if (failure == "access") Assert.Equal("recycle access denied", outcome.DetailMessage);
        else Assert.Contains("未转为永久删除", outcome.DetailMessage);
        Assert.Equal(1, recycle.Calls);
        Assert.Equal("retain", File.ReadAllText(path));
        Assert.Equal(0, report.MovedToRecycleBinBytes);
    }

    [Theory]
    [InlineData("empty-scan")]
    [InlineData("empty-selection")]
    [InlineData("outside")]
    [InlineData("unnormalized")]
    public async Task InvalidSelectionCannotReachRecycleService(string invalid)
    {
        var path = Path.Combine(_tempRoot, "scope.dat");
        File.WriteAllText(path, "retain");
        var order = RecycleOrder(path, path, ReviewTargetIdentity.CaptureOptions([path]));
        order = invalid switch
        {
            "empty-scan" => order with { ScanId = " " },
            "empty-selection" => order with { SelectedSubsetPaths = [] },
            "outside" => order with { SelectedSubsetPaths = [Path.Combine(_tempRoot, "other.dat")] },
            _ => order with { SelectedSubsetPaths = [path.Replace('\\', '/')] },
        };
        var recycle = new FakeRecycleBinService();
        var report = await new V4CleanupExecutor(_store, recycleBinService: recycle)
            .ExecuteOrdersAsync([order], false, null, default);
        Assert.All(report.ItemOutcomes, outcome => Assert.Contains(outcome.Disposition,
            new[] { CleanupDisposition.RejectedInvalidApproval, CleanupDisposition.RejectedScopeExpansion }));
        Assert.Empty(recycle.RecycledPaths);
        Assert.Equal("retain", File.ReadAllText(path));
    }

    [Fact]
    public void OrdersCopyBothConstructorAndWithInitializerCollections()
    {
        var paths = new[] { Path.Combine(_tempRoot, "approved.dat") };
        var order = new SignedCleanupOrder("order", "scan", "card", ExecutorAction.RecycleBin, paths, paths, "{}", 1);
        string approved = paths[0];
        paths[0] = Path.Combine(_tempRoot, "outside.dat");
        Assert.Equal(approved, Assert.Single(order.ApprovedCanonicalPaths));
        Assert.Equal(approved, Assert.Single(order.SelectedSubsetPaths));
        var selected = new[] { approved };
        var narrowed = order with { SelectedSubsetPaths = selected };
        selected[0] = paths[0];
        Assert.Equal(approved, Assert.Single(narrowed.SelectedSubsetPaths));
    }

    [Fact]
    public void ExistingQuarantineLedgerIsPreservedWithoutRuntimeMigration()
    {
        using var conn = _store.OpenConnection();
        using var cmd = conn.CreateCommand();
        cmd.CommandText = "CREATE TABLE quarantine_ledger (original_path TEXT); INSERT INTO quarantine_ledger VALUES ('legacy');";
        cmd.ExecuteNonQuery();
        _store.InitializeSchema();
        _store.InitializeSchema();
        cmd.CommandText = "SELECT original_path FROM quarantine_ledger;";
        Assert.Equal("legacy", cmd.ExecuteScalar());
        cmd.CommandText = "SELECT COUNT(*) FROM pragma_table_info('quarantine_ledger');";
        Assert.Equal(1L, cmd.ExecuteScalar());
    }

    private sealed class FailingRecycleBin(string failure) : IRecycleBinService
    {
        public int Calls { get; private set; }
        public void SendToRecycleBin(string canonicalPath, Action<string>? preDeleteVerify = null)
        {
            preDeleteVerify?.Invoke(canonicalPath);
            Calls++;
            throw failure switch
            {
                "unexpected" => new InvalidOperationException("shell unavailable"),
                "access" => new UnauthorizedAccessException("recycle access denied"),
                _ => new IOException(failure),
            };
        }
    }

    [Theory]
    [InlineData("junction", CleanupDisposition.SkippedProtected)]
    [InlineData("file", CleanupDisposition.SkippedProtected)]
    [InlineData("missing", CleanupDisposition.FailedIoError)]
    public async Task AncestorChangedBeforePinDistinguishesSafetyRejectionFromIoFailure(string change, CleanupDisposition expected)
    {
        var parent = Directory.CreateDirectory(Path.Combine(_tempRoot, "ancestor-before-pin")).FullName;
        var path = Path.Combine(parent, "retain.dat");
        File.WriteAllText(path, "original");
        var outside = Directory.CreateDirectory(Path.Combine(_tempRoot, "outside-pin")).FullName;
        File.WriteAllText(Path.Combine(outside, "retain.dat"), "outside");
        var order = RecycleOrder(path, path, ReviewTargetIdentity.CaptureOptions([path]));
        var recycle = new FakeRecycleBinService();
        bool changed = false;
        var locks = new CallbackLockDetector(() =>
        {
            Directory.Move(parent, parent + ".original");
            if (change == "junction") RetainedHandleRegressionTests.CreateJunction(parent, outside);
            else if (change == "file") File.WriteAllText(parent, "replacement");
            changed = true;
        });
        try
        {
            var report = await new V4CleanupExecutor(_store, lockDetector: locks, recycleBinService: recycle)
                .ExecuteOrdersAsync([order], false, null, default);
            Assert.True(changed);
            var outcome = Assert.Single(report.ItemOutcomes);
            Assert.Equal(expected, outcome.Disposition);
            Assert.Equal(1, CountAuditRows(expected.ToString()));
            Assert.Equal(0, CountAuditRows("MutationIntent"));
            if (expected == CleanupDisposition.FailedIoError) Assert.Contains("未转为永久删除", outcome.DetailMessage);
            else Assert.StartsWith("路径或目标身份校验未通过：", outcome.DetailMessage);
            Assert.Empty(recycle.RecycledPaths);
            Assert.Equal("original", File.ReadAllText(Path.Combine(parent + ".original", "retain.dat")));
            Assert.Equal("outside", File.ReadAllText(Path.Combine(outside, "retain.dat")));
        }
        finally
        {
            if (changed && change == "junction") Directory.Delete(parent);
        }
    }

    [Theory]
    [InlineData(ExecutorAction.RecycleBin, true)]
    [InlineData(ExecutorAction.RecycleBin, false)]
    [InlineData(ExecutorAction.DirectDelete, true)]
    public async Task AclDeniedAfterPreflightRecordsSkippedProtected(ExecutorAction action, bool ancestor)
    {
        var parent = Directory.CreateDirectory(Path.Combine(_tempRoot, "acl-parent"));
        var target = parent.CreateSubdirectory("target");
        var file = Path.Combine(target.FullName, "retain.dat");
        File.WriteAllText(file, "retain");
        var path = target.FullName;
        var order = RecycleOrder(path, path, ReviewTargetIdentity.CaptureOptions([path])) with { Action = action };
        using var identity = WindowsIdentity.GetCurrent();
        // Isolate backup/restore privileges from scan tests sharing this elevated process.
        Assert.True(CreateRestrictedToken(identity.AccessToken, 1, 0, IntPtr.Zero, 0, IntPtr.Zero,
            0, IntPtr.Zero, out var token), new Win32Exception(Marshal.GetLastWin32Error()).Message);
        using var restrictedToken = token;
        var deniedDirectory = ancestor ? parent : target;
        var restricted = deniedDirectory.GetAccessControl(AccessControlSections.Access);
        var original = restricted.GetSecurityDescriptorSddlForm(AccessControlSections.Access);
        restricted.AddAccessRule(new FileSystemAccessRule(identity.User!,
            FileSystemRights.Traverse | FileSystemRights.ReadAttributes, AccessControlType.Deny));
        bool denied = false;
        int evaluations = 0;
        void DenyDirectory()
        {
            Assert.True(ReviewTargetIdentity.VerifyTarget(order.ActionOptionsJson, path));
            deniedDirectory.SetAccessControl(restricted);
            denied = true;
            var error = Assert.Throws<IOException>(() => RetainedPathHandle.Open(path,
                deleteAccess: action == ExecutorAction.DirectDelete));
            Assert.Equal(5, Assert.IsType<Win32Exception>(error.InnerException).NativeErrorCode);
        }
        var fence = new CallbackPathFence(() => { }, () =>
        {
            if (++evaluations == 2) DenyDirectory();
        });
        var locks = new CallbackLockDetector(() =>
        {
            if (action == ExecutorAction.RecycleBin && ancestor) DenyDirectory();
        });
        var recycle = new FakeRecycleBinService();
        try
        {
            var report = await WindowsIdentity.RunImpersonatedAsync(restrictedToken, () =>
                new V4CleanupExecutor(_store, pathFence: fence,
                        lockDetector: locks, recycleBinService: recycle)
                    .ExecuteOrdersAsync([order], false, null, default));
            Assert.True(denied);
            var outcome = Assert.Single(report.ItemOutcomes);
            Assert.Equal(CleanupDisposition.SkippedProtected, outcome.Disposition);
            Assert.DoesNotContain("无法移入 Windows 回收站", outcome.DetailMessage);
            Assert.Contains("Cannot open retained child", outcome.DetailMessage);
            Assert.Equal(1, CountAuditRows(nameof(CleanupDisposition.SkippedProtected)));
            Assert.Empty(recycle.RecycledPaths);
        }
        finally
        {
            restricted.SetSecurityDescriptorSddlForm(original, AccessControlSections.Access);
            deniedDirectory.SetAccessControl(restricted);
        }
        Assert.Equal(original, deniedDirectory.GetAccessControl(AccessControlSections.Access)
            .GetSecurityDescriptorSddlForm(AccessControlSections.Access));
        Assert.Equal("retain", File.ReadAllText(file));
    }

    [DllImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CreateRestrictedToken(SafeAccessTokenHandle existingToken, uint flags,
        uint disableSidCount, IntPtr sidsToDisable, uint deletePrivilegeCount, IntPtr privilegesToDelete,
        uint restrictedSidCount, IntPtr sidsToRestrict, out SafeAccessTokenHandle newToken);

    [Theory]
    [InlineData(ExecutorAction.RecycleBin)]
    [InlineData(ExecutorAction.DirectDelete)]
    public async Task WrappedRetainedErrorsPreserveProtectionAndIoClassifications(ExecutorAction action)
    {
        Assert.Equal(5u, ExecutionNative.RtlNtStatusToDosError(unchecked((int)0xC0000022)));
        var path = Path.Combine(_tempRoot, "wrapped-retain.dat");
        File.WriteAllText(path, "retain");
        var order = RecycleOrder(path, path, ReviewTargetIdentity.CaptureOptions([path])) with { Action = action };
        var recycle = new FakeRecycleBinService();
        Exception[] causes = [new RetainedPathSafetyException("unsafe retained path"),
            new Win32Exception(5), new Win32Exception(32), new Win32Exception(2), new Win32Exception(3),
            new Win32Exception(112), new Win32Exception(4350), new Win32Exception(1816)];
        foreach (var cause in causes)
        {
            var error = new IOException("retained open failed", cause);
            var detector = new CallbackLockDetector(() => throw error);
            var report = await new V4CleanupExecutor(_store, lockDetector: detector, recycleBinService: recycle)
                .ExecuteOrdersAsync([order], false, null, default);
            var outcome = Assert.Single(report.ItemOutcomes);
            var protectedFailure = cause is RetainedPathSafetyException or Win32Exception { NativeErrorCode: 5 };
            Assert.Equal(protectedFailure ? CleanupDisposition.SkippedProtected : CleanupDisposition.FailedIoError,
                outcome.Disposition);
            if (protectedFailure) Assert.Equal(error.Message, outcome.DetailMessage);
            else if (action == ExecutorAction.RecycleBin) Assert.Contains("未转为永久删除", outcome.DetailMessage);
            Assert.Equal("retain", File.ReadAllText(path));
            Assert.Empty(recycle.RecycledPaths);
        }
        Assert.Equal(2, CountAuditRows(nameof(CleanupDisposition.SkippedProtected)));
        Assert.Equal(6, CountAuditRows(nameof(CleanupDisposition.FailedIoError)));
        Assert.Equal(0, CountAuditRows("MutationIntent"));
    }

    [Theory]
    [InlineData(2)]
    [InlineData(3)]
    public async Task RecycleTargetOpenIoFailureRemainsFailedIoError(int lockOnEvaluation)
    {
        var path = Path.Combine(_tempRoot, "sharing-violation.dat");
        File.WriteAllText(path, "retain");
        var order = RecycleOrder(path, path, ReviewTargetIdentity.CaptureOptions([path]));
        FileStream? held = null;
        int evaluations = 0;
        var fence = new CallbackPathFence(() => { }, () =>
        {
            if (++evaluations == lockOnEvaluation) held = File.Open(path, FileMode.Open, FileAccess.Read, FileShare.None);
        });
        var recycle = new FakeRecycleBinService();
        try
        {
            var report = await new V4CleanupExecutor(_store, pathFence: fence,
                    lockDetector: new CallbackLockDetector(() => { }), recycleBinService: recycle)
                .ExecuteOrdersAsync([order], false, null, default);
            Assert.NotNull(held);
            var outcome = Assert.Single(report.ItemOutcomes);
            Assert.Equal(CleanupDisposition.FailedIoError, outcome.Disposition);
            Assert.Contains("未转为永久删除", outcome.DetailMessage);
            Assert.Equal(1, CountAuditRows(nameof(CleanupDisposition.FailedIoError)));
            Assert.Empty(recycle.RecycledPaths);
        }
        finally { held?.Dispose(); }
        Assert.Equal("retain", File.ReadAllText(path));
    }

    [Theory]
    [InlineData("file")]
    [InlineData("directory")]
    [InlineData("protected-descendant")]
    public async Task AncestorsStayPinnedAcrossIdentityAndMutationIntentAndChangedTargetIsProtected(string change)
    {
        var parent = Directory.CreateDirectory(Path.Combine(_tempRoot, "pinned-parent")).FullName;
        var path = Path.Combine(parent, "after-intent");
        if (change == "file") File.WriteAllText(path, "original");
        else Directory.CreateDirectory(path);
        var order = RecycleOrder(path, path, ReviewTargetIdentity.CaptureOptions([path]));
        bool changed = false;
        int evaluations = 0;
        int pinnedChecks = 0;
        var fence = new CallbackPathFence(() =>
        {
            if (++evaluations == 1) return; // Initial preflight precedes the retained ancestor scope.
            Assert.ThrowsAny<IOException>(() => Directory.Move(parent, parent + ".swapped"));
            pinnedChecks++;
            Assert.Equal(pinnedChecks == 1 ? 0 : 1, CountAuditRows("MutationIntent"));
            if (pinnedChecks == 1 || changed) return;
            changed = true;
            if (change == "file")
            {
                File.Move(path, path + ".original");
                File.WriteAllText(path, "replacement");
            }
            else if (change == "directory")
            {
                Directory.Move(path, path + ".original");
                Directory.CreateDirectory(path);
            }
            else Directory.CreateDirectory(Path.Combine(path, ".ssh"));
        });
        var recycle = new FakeRecycleBinService();
        var report = await new V4CleanupExecutor(_store, pathFence: fence,
                lockDetector: new CallbackLockDetector(() => { }), recycleBinService: recycle)
            .ExecuteOrdersAsync([order], false, null, default);
        Assert.True(changed);
        Assert.Equal(2, pinnedChecks);
        Assert.Equal(1, CountAuditRows("MutationIntent"));
        var outcome = Assert.Single(report.ItemOutcomes);
        Assert.Equal(CleanupDisposition.SkippedProtected, outcome.Disposition);
        Assert.DoesNotContain("无法移入 Windows 回收站", outcome.DetailMessage);
        Assert.Empty(recycle.RecycledPaths);
        Assert.True(Path.Exists(path));
        if (change == "protected-descendant")
        {
            Assert.Contains("子目录保护已阻止", outcome.DetailMessage);
            Assert.True(Directory.Exists(Path.Combine(path, ".ssh")));
        }
        else Assert.True(Path.Exists(path + ".original"));
        Directory.Move(parent, parent + ".released");
    }

    [Fact]
    public async Task ReparseInsertedAfterFenceCheckMapsRetainedOpenFailureToSkippedProtected()
    {
        var path = Directory.CreateDirectory(Path.Combine(_tempRoot, "reparse-leaf")).FullName;
        var outside = Directory.CreateDirectory(Path.Combine(_tempRoot, "outside")).FullName;
        File.WriteAllText(Path.Combine(outside, "retain.dat"), "retain");
        var order = RecycleOrder(path, path, ReviewTargetIdentity.CaptureOptions([path]));
        bool swapped = false;
        var fence = new CallbackPathFence(() => { }, () =>
        {
            if (CountAuditRows("MutationIntent") == 0 || swapped) return;
            Directory.Move(path, path + ".original");
            RetainedHandleRegressionTests.CreateJunction(path, outside);
            swapped = true;
            Assert.Throws<IOException>(() => RetainedPathHandle.Open(path));
        });
        var recycle = new FakeRecycleBinService();
        try
        {
            var report = await new V4CleanupExecutor(_store, pathFence: fence,
                    lockDetector: new CallbackLockDetector(() => { }), recycleBinService: recycle)
                .ExecuteOrdersAsync([order], false, null, default);
            Assert.True(swapped);
            Assert.Equal(1, CountAuditRows("MutationIntent"));
            var outcome = Assert.Single(report.ItemOutcomes);
            Assert.Equal(CleanupDisposition.SkippedProtected, outcome.Disposition);
            Assert.StartsWith("路径或目标身份校验未通过：", outcome.DetailMessage);
            Assert.DoesNotContain("无法移入 Windows 回收站", outcome.DetailMessage);
            Assert.Empty(recycle.RecycledPaths);
            Assert.Equal("retain", File.ReadAllText(Path.Combine(outside, "retain.dat")));
        }
        finally
        {
            if (swapped) Directory.Delete(path);
        }
    }

    [Theory]
    [InlineData("path")]
    [InlineData("identity")]
    [InlineData("protected-descendant")]
    public async Task PreDeleteCallbackRejectsChangesAfterServiceEntry(string change)
    {
        var path = Path.Combine(_tempRoot, "at-shell-boundary");
        Directory.CreateDirectory(path);
        var order = RecycleOrder(path, path, ReviewTargetIdentity.CaptureOptions([path]));
        var recycle = new CallbackRecycleBin(canonical =>
        {
            Assert.Equal(1, CountAuditRows("MutationIntent"));
            if (change == "path") return canonical + ".different";
            if (change == "identity")
            {
                Directory.Move(canonical, canonical + ".original");
                Directory.CreateDirectory(canonical);
            }
            else Directory.CreateDirectory(Path.Combine(canonical, ".ssh"));
            return canonical;
        });
        var report = await new V4CleanupExecutor(_store,
                lockDetector: new CallbackLockDetector(() => { }), recycleBinService: recycle)
            .ExecuteOrdersAsync([order], false, null, default);
        Assert.Equal(CleanupDisposition.SkippedProtected, Assert.Single(report.ItemOutcomes).Disposition);
        Assert.Equal(1, recycle.Calls);
        Assert.Empty(recycle.RecycledPaths);
        Assert.True(Directory.Exists(path));
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("different")]
    public void PreDeletePathMismatchCannotInvokeValidator(string? shellPath)
    {
        bool called = false;
        Assert.Throws<UnauthorizedAccessException>(() => FolderRecycleNative.VerifyPreDeletePath(
            Path.Combine(_tempRoot, "approved"), shellPath, _ => called = true));
        Assert.False(called);
    }

    [Fact]
    public void ActualShellPreDeleteCallbackPreservesProtectionExceptionAndDoesNotDelete()
    {
        var path = Path.Combine(_tempRoot, "shell-must-retain.dat");
        File.WriteAllText(path, "retain");
        var rejection = new UnauthorizedAccessException("injected pre-delete protection");
        int calls = 0;
        MainWindowVisualSmokeTests.StaWpfHost.Invoke(_ =>
        {
            using var ancestors = RetainedPathHandle.OpenAncestors(path);
            var actual = Assert.Throws<UnauthorizedAccessException>(() => new Win32RecycleBinService()
                .SendToRecycleBin(path, shellPath =>
                {
                    Assert.Equal(path, shellPath, ignoreCase: true);
                    calls++;
                    throw rejection;
                }));
            Assert.Same(rejection, actual);
        });
        Assert.Equal(1, calls);
        Assert.Equal("retain", File.ReadAllText(path));
    }

    [Fact]
    public async Task ActualShellFromMtaRunsPreDeleteOnStaAndPreservesProtectionException()
    {
        var path = Path.Combine(_tempRoot, "mta-shell-must-retain.dat");
        File.WriteAllText(path, "retain");
        var rejection = new UnauthorizedAccessException("MTA pre-delete protection");
        int calls = 0;
        await Task.Run(() =>
        {
            Assert.Equal(ApartmentState.MTA, Thread.CurrentThread.GetApartmentState());
            using var ancestors = RetainedPathHandle.OpenAncestors(path);
            var actual = Assert.Throws<UnauthorizedAccessException>(() => FolderRecycleNative.RecycleRequired(path, shellPath =>
            {
                Assert.Equal(ApartmentState.STA, Thread.CurrentThread.GetApartmentState());
                Assert.True(Thread.CurrentThread.IsBackground);
                Assert.Equal(path, shellPath, ignoreCase: true);
                calls++;
                throw rejection;
            }));
            Assert.Same(rejection, actual);
        });
        Assert.Equal(1, calls);
        Assert.Equal("retain", File.ReadAllText(path));
    }

    [Theory]
    [InlineData(unchecked((int)0x800704C7))]
    [InlineData(unchecked((int)0x80004004))]
    [InlineData(unchecked((int)0x80270000))]
    public void ShellCancellationHResultsPreserveCancellationAndOriginalCode(int hr)
    {
        var error = Assert.Throws<OperationCanceledException>(() => FolderRecycleNative.ThrowIfOperationFailed(hr, "IFileOperation"));
        Assert.Equal(hr, error.HResult);
        Assert.Contains($"0x{hr:X8}", error.Message);
        Assert.Contains(System.Runtime.InteropServices.Marshal.GetExceptionForHR(hr)!.Message, error.Message);
    }

    [Theory]
    [InlineData("SetOperationFlags")]
    [InlineData("DeleteItem")]
    [InlineData("IFileOperation")]
    [InlineData("GetAnyOperationsAborted")]
    [InlineData("SHCreateItemFromParsingName")]
    public void ShellAccessDeniedPreservesProtectionAndOriginalCode(string operation)
    {
        const int hr = unchecked((int)0x80070005);
        var error = Assert.Throws<UnauthorizedAccessException>(() => FolderRecycleNative.ThrowIfOperationFailed(hr, operation));
        Assert.Equal(hr, error.HResult);
        Assert.Contains(operation, error.Message);
        Assert.Contains("0x80070005", error.Message);
    }

    [Fact]
    public async Task ActualShellAccessDeniedRecordsSkippedProtected()
    {
        var path = Path.Combine(_tempRoot, "shell-access-denied.dat");
        File.WriteAllText(path, "retain");
        var order = RecycleOrder(path, path, ReviewTargetIdentity.CaptureOptions([path]));
        var recycle = new AccessDeniedShellRecycleBin();
        var report = await new V4CleanupExecutor(_store,
                lockDetector: new CallbackLockDetector(() => { }), recycleBinService: recycle)
            .ExecuteOrdersAsync([order], false, null, default);
        var outcome = Assert.Single(report.ItemOutcomes);
        Assert.Equal(CleanupDisposition.SkippedProtected, outcome.Disposition);
        Assert.Contains("0x80070005", outcome.DetailMessage);
        Assert.DoesNotContain("未转为永久删除", outcome.DetailMessage);
        Assert.Equal(1, CountAuditRows(nameof(CleanupDisposition.SkippedProtected)));
        Assert.Equal(1, CountAuditRows("MutationIntent"));
        Assert.Equal(1, recycle.Calls);
        Assert.Equal("retain", File.ReadAllText(path));
    }

    private sealed class AccessDeniedShellRecycleBin : IRecycleBinService
    {
        public int Calls { get; private set; }
        public void SendToRecycleBin(string canonicalPath, Action<string>? preDeleteVerify = null)
        {
            var error = Assert.Throws<UnauthorizedAccessException>(() => new Win32RecycleBinService()
                .SendToRecycleBin(canonicalPath, shellPath =>
                {
                    Calls++;
                    preDeleteVerify?.Invoke(shellPath);
                    FolderRecycleNative.ThrowIfOperationFailed(unchecked((int)0x80070005), "IFileOperation");
                }));
            Assert.Equal(unchecked((int)0x80070005), error.HResult);
            throw error;
        }
    }

    [Theory]
    [InlineData(unchecked((int)0x80070070))] // ERROR_DISK_FULL
    [InlineData(unchecked((int)0x80070718))] // ERROR_NOT_ENOUGH_QUOTA
    [InlineData(unchecked((int)0x80004005))] // E_FAIL
    public void ShellIoHResultIsNotCancellationAndPreservesOriginalCode(int hr)
    {
        var error = Assert.Throws<IOException>(() => FolderRecycleNative.ThrowIfOperationFailed(hr, "IFileOperation"));
        Assert.Equal(hr, error.HResult);
        Assert.Contains(System.Runtime.InteropServices.Marshal.GetExceptionForHR(hr)!.Message, error.Message);
        FolderRecycleNative.ThrowIfOperationFailed(0, "IFileOperation");
    }

    private sealed class CallbackPathFence(Action beforeEvaluate, Action? afterEvaluate = null) : IExecutionPathFence
    {
        private readonly ExecutionPathFence _inner = new();
        public PathFenceResult Evaluate(string rawPath, ExecutorAction action)
        {
            beforeEvaluate();
            var result = _inner.Evaluate(rawPath, action);
            afterEvaluate?.Invoke();
            return result;
        }
        public PathFenceResult CheckAncestorsOnly(string rawPath) => _inner.CheckAncestorsOnly(rawPath);
        public PathFenceResult CheckProtectedDescendants(string path, ExecutorAction action, CancellationToken ct = default)
            => _inner.CheckProtectedDescendants(path, action, ct);
        public string? GetProtectedDescendantReason(string path, uint attributes, uint reparseTag)
            => _inner.GetProtectedDescendantReason(path, attributes, reparseTag);
    }

    private sealed class CallbackRecycleBin(Func<string, string> beforeDelete) : IRecycleBinService
    {
        public int Calls { get; private set; }
        public List<string> RecycledPaths { get; } = [];
        public void SendToRecycleBin(string canonicalPath, Action<string>? preDeleteVerify = null)
        {
            Calls++;
            Assert.NotNull(preDeleteVerify);
            FolderRecycleNative.VerifyPreDeletePath(canonicalPath, beforeDelete(canonicalPath), preDeleteVerify);
            RecycledPaths.Add(canonicalPath);
        }
    }

    [Theory]
    [InlineData(false, ExecutorAction.DirectDelete)]
    [InlineData(true, ExecutorAction.DirectDelete)]
    [InlineData(false, ExecutorAction.RecycleBin)]
    [InlineData(true, ExecutorAction.RecycleBin)]
    public async Task ReplacementAfterPreflightCannotBeMutated(bool directory, ExecutorAction action)
    {
        var path = Path.Combine(_tempRoot, "reviewed-target");
        var saved = path + ".original";
        if (directory) Directory.CreateDirectory(path); else File.WriteAllText(path, "original");
        var options = ReviewTargetIdentity.CaptureOptions([path]);
        var order = new SignedCleanupOrder("race", "scan_race", "card", action, [path], [path], options, 1);
        var detector = new CallbackLockDetector(() =>
        {
            if (directory) { Directory.Move(path, saved); Directory.CreateDirectory(path); }
            else { File.Move(path, saved); File.WriteAllText(path, "replacement"); }
        });
        var report = await new V4CleanupExecutor(_store, lockDetector: detector, recycleBinService: new FakeRecycleBinService())
            .ExecuteOrdersAsync([order], false, null, default);
        Assert.Equal(CleanupDisposition.SkippedProtected, Assert.Single(report.ItemOutcomes).Disposition);
        Assert.True(Path.Exists(path));
        Assert.True(Path.Exists(saved));
    }

    [Fact]
    public async Task PostDeleteAuditFailurePreservesAllCompletedOutcomes()
    {
        var paths = new[] { Path.Combine(_tempRoot, "audit1.dat"), Path.Combine(_tempRoot, "audit2.dat") };
        foreach (var path in paths) File.WriteAllText(path, "cache");
        var options = ReviewTargetIdentity.CaptureOptions(paths);
        var order = new SignedCleanupOrder("audit", "scan_audit", "card", ExecutorAction.DirectDelete, paths, paths,
            options, 2);
        var executor = new V4CleanupExecutor(_store, lockDetector: new CallbackLockDetector(() => { }));
        using (var connection = _store.OpenConnection())
        using (var command = connection.CreateCommand())
        {
            command.CommandText = "CREATE TRIGGER fail_outcome BEFORE INSERT ON audit_log WHEN NEW.disposition = 'Executed' BEGIN SELECT RAISE(FAIL, 'injected audit storage failure'); END;";
            command.ExecuteNonQuery();
        }
        var report = await executor.ExecuteOrdersAsync([order], false, null, default);
        Assert.Equal(2, report.ItemOutcomes.Count);
        Assert.All(report.ItemOutcomes, outcome =>
        {
            Assert.Equal(CleanupDisposition.Executed, outcome.Disposition);
            Assert.Contains("injected audit storage failure", outcome.AuditError);
            Assert.False(File.Exists(outcome.CanonicalPath));
        });
        Assert.Equal(2, CountAuditRows("MutationIntent"));
    }

    [Fact]
    public async Task IntentStorageFailurePreventsDeletion()
    {
        var path = Path.Combine(_tempRoot, "no-intent.dat");
        File.WriteAllText(path, "retain");
        var options = ReviewTargetIdentity.CaptureOptions([path]);
        var order = new SignedCleanupOrder("intent", "scan", "card", ExecutorAction.DirectDelete, [path], [path],
            options, 1);
        var executor = new V4CleanupExecutor(_store, lockDetector: new CallbackLockDetector(() => { }));
        using (var connection = _store.OpenConnection())
        using (var command = connection.CreateCommand())
        {
            command.CommandText = "CREATE TRIGGER fail_intent BEFORE INSERT ON audit_log BEGIN SELECT RAISE(FAIL, 'intent unavailable'); END;";
            command.ExecuteNonQuery();
        }
        var report = await executor.ExecuteOrdersAsync([order], false, null, default);
        var outcome = Assert.Single(report.ItemOutcomes);
        Assert.Equal(CleanupDisposition.FailedIoError, outcome.Disposition);
        Assert.NotNull(outcome.AuditError);
        Assert.Equal("retain", File.ReadAllText(path));
    }

    [Fact]
    public async Task LaterCatalogFailureDoesNotRelabelAnAlreadyCompletedTarget()
    {
        var paths = new[] { Path.Combine(_tempRoot, "first-keep"), Path.Combine(_tempRoot, "second-keep") };
        var order = new SignedCleanupOrder("keep-fault", "keep-fault", "card", ExecutorAction.SkipAndRememberKeep,
            paths, paths, "{}", 0);
        var executor = new V4CleanupExecutor(_store);
        using (var connection = _store.OpenConnection())
        using (var command = connection.CreateCommand())
        {
            command.CommandText = "CREATE TRIGGER fail_second_keep BEFORE INSERT ON user_decisions WHEN NEW.canonical_path LIKE '%second-keep' BEGIN SELECT RAISE(FAIL, 'later DB fault'); END;";
            command.ExecuteNonQuery();
        }
        var report = await executor.ExecuteOrdersAsync([order], false, null, default);
        Assert.Equal(2, report.ItemOutcomes.Count);
        Assert.Equal(CleanupDisposition.Executed, report.ItemOutcomes[0].Disposition);
        Assert.Equal(CleanupDisposition.FailedIoError, report.ItemOutcomes[1].Disposition);
        Assert.Equal(paths[1], report.ItemOutcomes[1].CanonicalPath);
        Assert.Equal(1, CountUserKeepDecisions());
    }

    private sealed class CallbackLockDetector(Action callback) : ILockDetector
    {
        public LockCheckResult CheckLocks(string canonicalPath, CancellationToken ct = default)
        {
            callback();
            return LockCheckResult.Unlocked;
        }
    }
}
