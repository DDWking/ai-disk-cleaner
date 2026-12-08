using System.Buffers.Binary;
using System.IO;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Scan;
using AiDiskCleaner.Native;
using Xunit;

namespace AiDiskCleaner.Tests.Scan;

public sealed class ScanSafetyRegressionTests
{
    [Theory]
    [InlineData(FileSystemRights.ReadData)]
    [InlineData(FileSystemRights.ReadData | FileSystemRights.ReadAttributes)]
    public void TaskXmlFileReadDeniedPropagatesOnlyInStrictMode(FileSystemRights deniedRights)
    {
        string root = Directory.CreateTempSubdirectory("dsh-task-file-acl-").FullName;
        string denied = Path.Combine(root, "denied-task");
        string readable = Path.Combine(root, "readable-task");
        File.WriteAllText(denied, TaskXml());
        File.WriteAllText(readable, TaskXml());
        using var identity = WindowsIdentity.GetCurrent();
        using var token = WindowsAclTestToken.Create(identity);
        var deny = new FileSystemAccessRule(identity.User!, deniedRights, AccessControlType.Deny);
        var security = new FileInfo(denied).GetAccessControl();
        security.AddAccessRule(deny);
        try
        {
            new FileInfo(denied).SetAccessControl(security);
            Assert.Throws<UnauthorizedAccessException>(() => WindowsIdentity.RunImpersonated(token,
                () => LiveAnchorCollector.TryExtractTaskXmlCommand(denied, strict: true)));
            Assert.Throws<UnauthorizedAccessException>(() => WindowsIdentity.RunImpersonated(token,
                () => LiveAnchorCollector.CollectScheduledTaskXmlsCore([], default, strict: true, root)));
            Assert.Null(WindowsIdentity.RunImpersonated(token,
                () => LiveAnchorCollector.TryExtractTaskXmlCommand(denied, strict: false)));
            Assert.Equal(@"D:\Fixture\app.exe", WindowsIdentity.RunImpersonated(token,
                () => LiveAnchorCollector.TryExtractTaskXmlCommand(readable, strict: false)));
            var anchors = new List<LiveAnchorRecord>();
            WindowsIdentity.RunImpersonated(token, () => LiveAnchorCollector.CollectScheduledTaskXmlsCore(anchors, default, strict: false, root));
            Assert.Equal(readable, Assert.Single(anchors).SourceKeyOrPath);
        }
        finally
        {
            security.RemoveAccessRuleSpecific(deny);
            new FileInfo(denied).SetAccessControl(security);
            Directory.Delete(root, true);
        }
    }

    [Fact]
    public void TaskXmlSharingLockPropagatesOnlyInStrictMode()
    {
        string root = Directory.CreateTempSubdirectory("dsh-task-file-lock-").FullName;
        string locked = Path.Combine(root, "locked-task");
        string readable = Path.Combine(root, "readable-task");
        File.WriteAllText(locked, TaskXml());
        File.WriteAllText(readable, TaskXml());
        try
        {
            using var stream = new FileStream(locked, FileMode.Open, FileAccess.ReadWrite, FileShare.None);
            Assert.Throws<IOException>(() => LiveAnchorCollector.TryExtractTaskXmlCommand(locked, strict: true));
            Assert.Throws<IOException>(() => LiveAnchorCollector.CollectScheduledTaskXmlsCore([], default, strict: true, root));
            Assert.Null(LiveAnchorCollector.TryExtractTaskXmlCommand(locked, strict: false));
            Assert.Equal(@"D:\Fixture\app.exe", LiveAnchorCollector.TryExtractTaskXmlCommand(readable, strict: false));
            var anchors = new List<LiveAnchorRecord>();
            LiveAnchorCollector.CollectScheduledTaskXmlsCore(anchors, default, strict: false, root);
            Assert.Equal(readable, Assert.Single(anchors).SourceKeyOrPath);
        }
        finally { Directory.Delete(root, true); }
    }

    [Theory]
    [InlineData(FileSystemRights.ReadData)]
    [InlineData(FileSystemRights.ReadData | FileSystemRights.ReadAttributes)]
    public void ShellLinkFileReadDeniedPropagatesOnlyInStrictMode(FileSystemRights deniedRights)
    {
        string root = Directory.CreateTempSubdirectory("dsh-lnk-file-acl-").FullName;
        string denied = Path.Combine(root, "denied.lnk");
        string readable = Path.Combine(root, "readable.lnk");
        File.WriteAllBytes(denied, BuildTestLnk());
        File.WriteAllBytes(readable, BuildTestLnk());
        using var identity = WindowsIdentity.GetCurrent();
        using var token = WindowsAclTestToken.Create(identity);
        var deny = new FileSystemAccessRule(identity.User!, deniedRights, AccessControlType.Deny);
        var security = new FileInfo(denied).GetAccessControl();
        security.AddAccessRule(deny);
        try
        {
            new FileInfo(denied).SetAccessControl(security);
            Assert.Throws<UnauthorizedAccessException>(() => WindowsIdentity.RunImpersonated(token,
                () => BinaryShellLinkParser.TryParseFile(denied, out _, strict: true)));
            Assert.Throws<UnauthorizedAccessException>(() => WindowsIdentity.RunImpersonated(token,
                () => LiveAnchorCollector.CollectShellShortcutsFromRoots([(root, 0)], default, strict: true)));
            Assert.False(WindowsIdentity.RunImpersonated(token,
                () => BinaryShellLinkParser.TryParseFile(denied, out _, strict: false)));
            Assert.True(WindowsIdentity.RunImpersonated(token,
                () => BinaryShellLinkParser.TryParseFile(readable, out ParsedShellLink? parsed, strict: false)));
            var anchors = WindowsIdentity.RunImpersonated(token,
                () => LiveAnchorCollector.CollectShellShortcutsFromRoots([(root, 0)], default, strict: false));
            Assert.Equal(readable, Assert.Single(anchors).SourceKeyOrPath);
        }
        finally
        {
            security.RemoveAccessRuleSpecific(deny);
            new FileInfo(denied).SetAccessControl(security);
            Directory.Delete(root, true);
        }
    }

    [Fact]
    public void ShellLinkSharingLockPropagatesOnlyInStrictMode()
    {
        string root = Directory.CreateTempSubdirectory("dsh-lnk-file-lock-").FullName;
        string locked = Path.Combine(root, "locked.lnk");
        string readable = Path.Combine(root, "readable.lnk");
        File.WriteAllBytes(locked, BuildTestLnk());
        File.WriteAllBytes(readable, BuildTestLnk());
        try
        {
            using var stream = new FileStream(locked, FileMode.Open, FileAccess.ReadWrite, FileShare.None);
            Assert.Throws<IOException>(() => BinaryShellLinkParser.TryParseFile(locked, out _, strict: true));
            Assert.Throws<IOException>(() => LiveAnchorCollector.CollectShellShortcutsFromRoots([(root, 0)], default, strict: true));
            Assert.False(BinaryShellLinkParser.TryParseFile(locked, out _, strict: false));
            Assert.True(BinaryShellLinkParser.TryParseFile(readable, out _, strict: false));
            var anchors = LiveAnchorCollector.CollectShellShortcutsFromRoots([(root, 0)], default, strict: false);
            Assert.Equal(readable, Assert.Single(anchors).SourceKeyOrPath);
        }
        finally { Directory.Delete(root, true); }
    }

    [Theory]
    [InlineData("short")]
    [InlineData("header")]
    [InlineData("clsid")]
    [InlineData("payload")]
    public void StrictShellLinkReaderStillSkipsMalformedFiles(string corruption)
    {
        string root = Directory.CreateTempSubdirectory("dsh-lnk-malformed-").FullName;
        try
        {
            byte[] bytes = BuildTestLnk();
            if (corruption == "short") bytes = bytes[..32];
            else if (corruption == "header") bytes[0] = 0;
            else if (corruption == "clsid") bytes[4] ^= 0xFF;
            else BinaryPrimitives.WriteUInt32LittleEndian(bytes.AsSpan(0x4C, 4), uint.MaxValue);
            string path = Path.Combine(root, "malformed.lnk");
            File.WriteAllBytes(path, bytes);
            Assert.False(BinaryShellLinkParser.TryParseFile(path, out var parsed, strict: true));
            Assert.Null(parsed);
            Assert.Empty(LiveAnchorCollector.CollectShellShortcutsFromRoots([(root, 0)], default, strict: true));
        }
        finally { Directory.Delete(root, true); }
    }

    [Fact]
    public void StrictTaskReaderStillSkipsMalformedXml()
    {
        string root = Directory.CreateTempSubdirectory("dsh-task-malformed-").FullName;
        try
        {
            string path = Path.Combine(root, "malformed-task");
            File.WriteAllText(path, "<Task><Actions></Task>");
            Assert.Null(LiveAnchorCollector.TryExtractTaskXmlCommand(path, strict: true));
            var anchors = new List<LiveAnchorRecord>();
            LiveAnchorCollector.CollectScheduledTaskXmlsCore(anchors, default, strict: true, root);
            Assert.Empty(anchors);
        }
        finally { Directory.Delete(root, true); }
    }

    private static string TaskXml() => @"<Task><Actions><Exec><Command>D:\Fixture\app.exe</Command></Exec></Actions></Task>";

    private static byte[] BuildTestLnk()
    {
        const int headerSize = 0x4C;
        byte[] local = Encoding.ASCII.GetBytes(@"D:\Fixture\app.exe" + '\0');
        int linkInfoSize = 0x1C + local.Length;
        byte[] bytes = new byte[headerSize + linkInfoSize + 4];
        BinaryPrimitives.WriteUInt32LittleEndian(bytes.AsSpan(0, 4), 0x4C);
        new Guid(0x00021401u, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46).TryWriteBytes(bytes.AsSpan(4, 16));
        BinaryPrimitives.WriteUInt32LittleEndian(bytes.AsSpan(0x14, 4), 0x02);
        int o = headerSize;
        BinaryPrimitives.WriteUInt32LittleEndian(bytes.AsSpan(o, 4), (uint)linkInfoSize);
        BinaryPrimitives.WriteUInt32LittleEndian(bytes.AsSpan(o + 4, 4), 0x1C);
        BinaryPrimitives.WriteUInt32LittleEndian(bytes.AsSpan(o + 8, 4), 1);
        BinaryPrimitives.WriteUInt32LittleEndian(bytes.AsSpan(o + 0x10, 4), 0x1C);
        local.CopyTo(bytes, o + 0x1C);
        return bytes;
    }

    [Theory]
    [InlineData(true, 0, 1)]
    [InlineData(false, 0, 1)]
    [InlineData(true, 1, 2)]
    [InlineData(false, 1, 2)]
    [InlineData(true, int.MaxValue, 3)]
    [InlineData(false, int.MaxValue, 3)]
    public void DirectoryWalkHonorsDepthLimitWhilePinningVisitedDirectories(bool strict, int maxDepth, int expectedCount)
    {
        string root = Directory.CreateTempSubdirectory("dsh-walk-depth-").FullName;
        string moved = root + "-moved";
        try
        {
            string child = Directory.CreateDirectory(Path.Combine(root, "child")).FullName;
            string deep = Directory.CreateDirectory(Path.Combine(child, "deep")).FullName;
            string[] directories = [root, child, deep];
            foreach (string path in directories) File.WriteAllText(Path.Combine(path, "fixture.lnk"), "fixture");
            var visited = new List<string>();
            var shortcuts = new List<string>();

            ScanPathSafety.WalkDirectories(root, strict, CancellationToken.None, path =>
            {
                visited.Add(path);
                Assert.Throws<IOException>(() => Directory.Move(root, moved));
                Assert.Throws<IOException>(() => Directory.Move(path, path + "-moved"));
                shortcuts.AddRange(Directory.EnumerateFiles(path, "*.lnk"));
                return true;
            }, maxDepth);

            Assert.Equal(directories.Take(expectedCount), visited);
            Assert.Equal(directories.Take(expectedCount).Select(path => Path.Combine(path, "fixture.lnk")), shortcuts);
            Directory.Move(root, moved);
        }
        finally
        {
            if (Directory.Exists(root)) Directory.Delete(root, true);
            if (Directory.Exists(moved)) Directory.Delete(moved, true);
        }
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void DirectoryWalkAtDepthLimitStillPropagatesCancellationAndReleasesHandles(bool strict)
    {
        string root = Directory.CreateTempSubdirectory("dsh-walk-cancel-").FullName;
        try
        {
            using var cts = new CancellationTokenSource();
            Assert.Throws<OperationCanceledException>(() => ScanPathSafety.WalkDirectories(root, strict, cts.Token, _ =>
            {
                cts.Cancel();
                return true;
            }, maxDepth: 0));
        }
        finally { Directory.Delete(root); }
    }

    [Theory]
    [InlineData("complete")]
    [InlineData("root-io")]
    [InlineData("root-acl")]
    [InlineData("child-io")]
    [InlineData("child-acl")]
    [InlineData("cancel")]
    [InlineData("stop")]
    public void StrictDirectoryWalkPinsAncestorsFailsClosedAndAlwaysReleasesHandles(string scenario)
    {
        string root = Directory.CreateTempSubdirectory("dsh-walk-").FullName;
        string moved = root + "-moved";
        try
        {
            string child = Directory.CreateDirectory(Path.Combine(root, "child")).FullName;
            Directory.CreateDirectory(Path.Combine(child, "deep"));
            string sibling = Directory.CreateDirectory(Path.Combine(root, "sibling")).FullName;
            using var cts = new CancellationTokenSource();
            var visited = new List<string>();
            void Walk() => ScanPathSafety.WalkDirectories(root, true, cts.Token, path =>
            {
                visited.Add(path);
                Assert.Throws<IOException>(() => Directory.Move(root, moved));
                if (path == root && scenario == "root-io" || path == child && scenario == "child-io")
                    throw new IOException("enumeration failed");
                if (path == root && scenario == "root-acl" || path == child && scenario == "child-acl")
                    throw new UnauthorizedAccessException("entry inaccessible");
                if (scenario == "cancel") cts.Cancel();
                return scenario != "stop";
            });
            if (scenario.EndsWith("-io", StringComparison.Ordinal)) Assert.Throws<IOException>(Walk);
            else if (scenario.EndsWith("-acl", StringComparison.Ordinal)) Assert.Throws<UnauthorizedAccessException>(Walk);
            else if (scenario == "cancel") Assert.Throws<OperationCanceledException>(Walk);
            else
            {
                Walk();
                if (scenario == "stop") Assert.Single(visited);
                else
                {
                    Assert.Contains(sibling, visited);
                    Assert.Equal(4, visited.Count);
                }
            }
            Directory.Move(root, moved);
        }
        finally
        {
            if (Directory.Exists(root)) Directory.Delete(root, true);
            if (Directory.Exists(moved)) Directory.Delete(moved, true);
        }
    }

    [Theory]
    [InlineData(true, false)]
    [InlineData(false, false)]
    [InlineData(true, true)]
    [InlineData(false, true)]
    public void DeniedChildListingFailsClosedOnlyInStrictWalkAndTaskCollection(bool strict, bool revokeAfterOpen)
    {
        var root = Directory.CreateTempSubdirectory("dsh-child-acl-");
        var child = root.CreateSubdirectory("denied");
        var sibling = root.CreateSubdirectory("readable");
        using var identity = WindowsIdentity.GetCurrent();
        using var restrictedToken = WindowsAclTestToken.Create(identity);
        var denyList = new FileSystemAccessRule(identity.User!, FileSystemRights.ListDirectory, AccessControlType.Deny);
        var restricted = child.GetAccessControl();
        try
        {
            string taskXml = "<Task><Actions><Exec><Command>D:\\Fixture\\app.exe</Command></Exec></Actions></Task>";
            File.WriteAllText(Path.Combine(root.FullName, "root-task"), taskXml);
            File.WriteAllText(Path.Combine(child.FullName, "hidden-task"), taskXml);
            File.WriteAllText(Path.Combine(sibling.FullName, "readable-task"), taskXml);
            restricted.AddAccessRule(denyList);
            if (!revokeAfterOpen) child.SetAccessControl(restricted);

            var visited = new List<string>();
            void Walk() => WindowsIdentity.RunImpersonated(restrictedToken, () => ScanPathSafety.WalkDirectories(root.FullName, strict, default, path =>
            {
                visited.Add(path);
                if (revokeAfterOpen && path == child.FullName) child.SetAccessControl(restricted);
                return true;
            }));
            var anchors = new List<LiveAnchorRecord>();
            void Collect() => WindowsIdentity.RunImpersonated(restrictedToken,
                () => LiveAnchorCollector.CollectScheduledTaskXmlsCore(anchors, default, strict, root.FullName));
            if (strict)
            {
                Assert.Throws<UnauthorizedAccessException>(Walk);
                Assert.Throws<UnauthorizedAccessException>(Collect);
            }
            else
            {
                Walk();
                Collect();
                Assert.Contains(sibling.FullName, visited);
                Assert.Equal(2, anchors.Count);
                Assert.Contains(anchors, a => a.DisplayName == Path.Combine("readable", "readable-task"));
            }
            WindowsIdentity.RunImpersonated(restrictedToken,
                () => Assert.Throws<UnauthorizedAccessException>(() => Directory.GetFileSystemEntries(child.FullName)));
            Assert.Equal(revokeAfterOpen, visited.Contains(child.FullName));
            Assert.DoesNotContain(anchors, a => a.DisplayName.Contains("hidden-task", StringComparison.Ordinal));
        }
        finally
        {
            restricted.RemoveAccessRuleSpecific(denyList);
            child.SetAccessControl(restricted);
            root.Delete(recursive: true);
        }
    }

    [Theory]
    [InlineData(V4ScanNative.FILE_ATTRIBUTE_REPARSE_POINT, V4ScanNative.IO_REPARSE_TAG_MOUNT_POINT)]
    [InlineData(V4ScanNative.FILE_ATTRIBUTE_REPARSE_POINT, V4ScanNative.IO_REPARSE_TAG_SYMLINK)]
    [InlineData(V4ScanNative.FILE_ATTRIBUTE_RECALL_ON_OPEN, 0u)]
    [InlineData(V4ScanNative.FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, 0u)]
    [InlineData(V4ScanNative.FILE_ATTRIBUTE_OFFLINE, 0u)]
    [InlineData(V4ScanNative.FILE_ATTRIBUTE_UNPINNED, V4ScanNative.IO_REPARSE_TAG_CLOUD)]
    public void RootAndMetadataAncestorValidationStopsBeforeCrossingUnsafeDirectory(uint attributes, uint tag)
    {
        var visited = new List<string>();
        Assert.Throws<IOException>(() => ScanPathSafety.ValidateDirectoryChain(@"Z:\cloud\scoop\apps", path =>
        {
            visited.Add(path);
            return new ScanPathSafety.Metadata(V4ScanNative.FILE_ATTRIBUTE_DIRECTORY | (path == @"Z:\cloud" ? attributes : 0),
                path == @"Z:\cloud" ? tag : 0, 123, path);
        }));
        Assert.Equal(new[] { @"Z:\", @"Z:\cloud" }, visited);
        Assert.Throws<IOException>(() => ScanPathSafety.ValidateEntry(@"Z:\manifest.json",
            new(attributes, tag, 123, @"Z:\manifest.json"), 123, isDirectory: false));
    }

    [Fact]
    public void ValidatedRootMustKeepPhysicalPathAndVolumeIdentity()
    {
        Assert.Equal(123u, ScanPathSafety.ValidateDirectoryChain(@"Z:\fixtures\root", p => new(V4ScanNative.FILE_ATTRIBUTE_DIRECTORY, 0, 123, @"\\?\" + p)));
        Assert.Throws<IOException>(() => ScanPathSafety.ValidateDirectoryChain(@"Z:\mount\root",
            p => new(V4ScanNative.FILE_ATTRIBUTE_DIRECTORY, 0, p == @"Z:\" ? 123u : 456u, p)));
        Assert.Throws<IOException>(() => ScanPathSafety.ValidateDirectoryChain(@"Z:\mount\root",
            p => new(V4ScanNative.FILE_ATTRIBUTE_DIRECTORY, 0, 123, p == @"Z:\mount" ? @"Y:\elsewhere" : p)));
        Assert.Throws<IOException>(() => ScanPathSafety.ValidateDirectoryChain(@"Z:\file",
            p => new(p == @"Z:\" ? V4ScanNative.FILE_ATTRIBUTE_DIRECTORY : 0, 0, 123, p)));
    }

    [Fact]
    public void InternalDeadlinePreservesPublishedAnchorsAndMarksChannelIncomplete()
    {
        using var budget = new CancellationTokenSource();
        var channel = new LiveAnchorCollector.ChannelBuffer();
        var anchor = new LiveAnchorRecord("fixture", AnchorKind.Win32RegistryUninstall, "Fixture", null, null, null, null);
        var records = channel.Run(add =>
        {
            add(anchor);
            budget.Cancel();
            budget.Token.ThrowIfCancellationRequested();
        }, budget.Token, CancellationToken.None);
        Assert.Same(anchor, Assert.Single(records));
        Assert.Same(anchor, Assert.Single(channel.Snapshot(out bool complete)));
        Assert.False(complete);
        Assert.False(channel.IsComplete);
    }

    [Fact]
    public void ChannelCompletenessDistinguishesCompletionFailureAndCallerCancellation()
    {
        var complete = new LiveAnchorCollector.ChannelBuffer();
        complete.Run(_ => { }, CancellationToken.None, CancellationToken.None);
        Assert.True(complete.IsComplete);
        var failed = new LiveAnchorCollector.ChannelBuffer();
        Assert.Empty(failed.Run(_ => throw new IOException("fixture"), CancellationToken.None, CancellationToken.None));
        Assert.False(failed.IsComplete);
        using var caller = new CancellationTokenSource();
        caller.Cancel();
        Assert.Throws<OperationCanceledException>(() => new LiveAnchorCollector.ChannelBuffer().Run(_ => { }, caller.Token, caller.Token));
    }

    [Fact]
    public void RunningChannelExposesImmutablePartialSnapshotBeforeCompletion()
    {
        var channel = new LiveAnchorCollector.ChannelBuffer();
        IReadOnlyList<LiveAnchorRecord>? partial = null;
        bool partialComplete = true;
        var anchor = new LiveAnchorRecord("fixture", AnchorKind.StoreAppx, "Fixture", null, null, null, null);
        channel.Run(add =>
        {
            add(anchor);
            partial = channel.Snapshot(out partialComplete);
            add(anchor with { AnchorId = "second" });
        }, CancellationToken.None, CancellationToken.None);
        Assert.NotNull(partial);
        Assert.False(partialComplete);
        Assert.Single(partial);
        Assert.Equal(2, channel.Snapshot().Count);
        Assert.True(channel.IsComplete);
    }

    [Theory]
    [InlineData(2, 1, false, 0L)]
    [InlineData(3, 2, false, 0L)]
    [InlineData(1, 2, false, 4096L)]
    [InlineData(2, 2, false, 4096L)]
    [InlineData(1, 1, true, null)]
    [InlineData(3, 1, true, null)]
    public void MftHeaderLinkCountIsALowerBoundAndIncompleteRecoveryCannotClaimExclusiveBytes(
        int headerLinks, int recoveredNames, bool incomplete, long? expectedExclusive)
    {
        var records = new ParsedMftRecord?[32];
        records[5] = new ParsedMftRecord { RecordNumber = 5, SequenceNumber = 1, IsDirectory = true };
        var file = new ParsedMftRecord { RecordNumber = 30, SequenceNumber = 1, HeaderHardLinkCount = (ushort)headerLinks,
            AllocatedBytes = 4096, LogicalSize = 4096, HasIncompleteAttributeRecovery = incomplete };
        for (int i = 0; i < recoveredNames; i++) file.NameLinks.Add(new(records[5]!.FullFileReferenceNumber, $"link-{i}", 1, 0, 0));
        records[30] = file;
        var arena = InMemoryVolumeScanService.BuildArenaFromParsedMft(records, records.Length, "fixture", "Z:", @"Z:\");
        Assert.Equal(expectedExclusive, arena.GetRollupExclusiveFreeableBytes(arena.RootNodeIdx));
        int child = arena.GetFirstChild(arena.RootNodeIdx);
        Assert.Equal(Math.Max(headerLinks, recoveredNames), arena.BuildNodeRecord(child, child, arena.RootNodeIdx).LinkCount);
        Assert.Equal(!incomplete, arena.IsSlotLinkCountKnown(arena.GetFileSlot(child)));
        if (headerLinks > recoveredNames) Assert.NotEqual(4096L, arena.GetRollupExclusiveFreeableBytes(child));
    }

    [Theory]
    [InlineData(0x20u, 24u)]
    [InlineData(0x30u, 2000u)]
    public void UnverifiedAttributeListAndTruncatedAttributesMarkRecoveryIncomplete(uint type, uint length)
    {
        byte[] raw = new byte[1024];
        "FILE"u8.CopyTo(raw);
        BinaryPrimitives.WriteUInt16LittleEndian(raw.AsSpan(0x10), 1);
        BinaryPrimitives.WriteUInt16LittleEndian(raw.AsSpan(0x12), 1);
        BinaryPrimitives.WriteUInt16LittleEndian(raw.AsSpan(0x14), 0x38);
        BinaryPrimitives.WriteUInt16LittleEndian(raw.AsSpan(0x16), 1);
        BinaryPrimitives.WriteUInt32LittleEndian(raw.AsSpan(0x18), 0x58);
        BinaryPrimitives.WriteUInt32LittleEndian(raw.AsSpan(0x38), type);
        BinaryPrimitives.WriteUInt32LittleEndian(raw.AsSpan(0x3C), length);
        BinaryPrimitives.WriteUInt32LittleEndian(raw.AsSpan(0x50), uint.MaxValue);
        var parsed = MftRecordParser.ParseRecord(raw, 30, 4096);
        Assert.NotNull(parsed);
        Assert.True(parsed.HasIncompleteAttributeRecovery);
    }

    [Fact]
    public void EmptyMftExtentRecoveryFailsInsteadOfFabricatingContiguousDiskCoverage()
    {
        Assert.Throws<IOException>(() => InMemoryVolumeScanService.RequireVerifiedMftRuns([], 16384, 4096));
        var verified = InMemoryVolumeScanService.RequireVerifiedMftRuns([(0, 100, 2), (2, 900, 2)], 16384, 4096);
        Assert.Equal(new[] { (0L, 100L, 2L), (2L, 900L, 2L) }, verified);
        Assert.Throws<IOException>(() => InMemoryVolumeScanService.RequireVerifiedMftRuns([(0, 100, 1)], 16384, 4096));
    }

    [Theory]
    [InlineData(87)]
    [InlineData(50)]
    [InlineData(1)]
    public void Fat32AndExfatUnsupportedTagInfoErrorsFallBackSafelyWhenNotReparsePoint(int win32Error)
    {
        bool ok = V4ScanNative.ResolveAttributeTagFallback(
            tagSucceeded: false,
            lastWin32Error: win32Error,
            tagAttributes: 0u,
            tagReparseTag: 0u,
            knownAttributes: V4ScanNative.FILE_ATTRIBUTE_DIRECTORY,
            out uint attrs,
            out uint reparseTag);

        Assert.True(ok);
        Assert.Equal(V4ScanNative.FILE_ATTRIBUTE_DIRECTORY, attrs);
        Assert.Equal(0u, reparseTag);
    }

    [Fact]
    public void AttributeTagFallbackFailsClosedForReparsePointsAndAccessErrors()
    {
        Assert.True(V4ScanNative.ResolveAttributeTagFallback(
            tagSucceeded: true,
            lastWin32Error: 0,
            tagAttributes: V4ScanNative.FILE_ATTRIBUTE_DIRECTORY | V4ScanNative.FILE_ATTRIBUTE_REPARSE_POINT,
            tagReparseTag: V4ScanNative.IO_REPARSE_TAG_MOUNT_POINT,
            knownAttributes: V4ScanNative.FILE_ATTRIBUTE_DIRECTORY,
            out uint ntfsAttrs,
            out uint ntfsTag));
        Assert.Equal(V4ScanNative.IO_REPARSE_TAG_MOUNT_POINT, ntfsTag);
        Assert.NotEqual(0u, ntfsAttrs & V4ScanNative.FILE_ATTRIBUTE_REPARSE_POINT);

        Assert.False(V4ScanNative.ResolveAttributeTagFallback(
            tagSucceeded: false,
            lastWin32Error: 87,
            tagAttributes: 0u,
            tagReparseTag: 0u,
            knownAttributes: V4ScanNative.FILE_ATTRIBUTE_DIRECTORY | V4ScanNative.FILE_ATTRIBUTE_REPARSE_POINT,
            out _,
            out _));

        Assert.False(V4ScanNative.ResolveAttributeTagFallback(
            tagSucceeded: false,
            lastWin32Error: 5,
            tagAttributes: 0u,
            tagReparseTag: 0u,
            knownAttributes: V4ScanNative.FILE_ATTRIBUTE_DIRECTORY,
            out _,
            out _));
    }
}
