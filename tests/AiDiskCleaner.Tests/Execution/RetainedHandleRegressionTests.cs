using System.IO;
using System.Buffers.Binary;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Execution;
using Xunit;

namespace AiDiskCleaner.Tests.Execution;

public sealed class RetainedHandleRegressionTests : IDisposable
{
    private readonly string _root = Directory.CreateTempSubdirectory("retained-execution-").FullName;

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void AncestorOnlyPinBlocksRenamesButAllowsLeafRemoval(bool directory)
    {
        var parent = Directory.CreateDirectory(Path.Combine(_root, "parent")).FullName;
        var path = Path.Combine(parent, "leaf");
        if (directory) Directory.CreateDirectory(path); else File.WriteAllText(path, "cache");
        using (RetainedPathHandle.OpenAncestors(path))
        {
            Assert.ThrowsAny<IOException>(() => Directory.Move(parent, parent + ".swapped"));
            Assert.ThrowsAny<IOException>(() => Directory.Move(_root, _root + ".swapped"));
            if (directory) Directory.Delete(path); else File.Delete(path);
            Assert.False(Path.Exists(path));
        }
        Directory.Move(parent, parent + ".released");
    }

    [Fact]
    public void AncestorOnlyPinRejectsDriveRoot()
    {
        var ex = Assert.Throws<IOException>(() => RetainedPathHandle.OpenAncestors(Path.GetPathRoot(_root)!));
        Assert.Equal("Cannot mutate a drive root.", ex.Message);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void ApprovedObjectAndAncestorsRemainPinnedThroughDeletion(bool directory)
    {
        var parent = Directory.CreateDirectory(Path.Combine(_root, "parent")).FullName;
        var target = Path.Combine(parent, "target");
        if (directory)
        {
            Directory.CreateDirectory(target);
            File.WriteAllText(Path.Combine(target, "child.dat"), "delete");
        }
        else File.WriteAllText(target, "delete");
        var options = ReviewTargetIdentity.CaptureOptions([target]);
        using (var retained = RetainedPathHandle.Open(target, deleteAccess: true))
        {
            retained.VerifyApproval(options);
            Assert.ThrowsAny<IOException>(() => Directory.Move(parent, parent + ".swapped"));
            if (directory) Assert.ThrowsAny<IOException>(() => Directory.Move(target, target + ".swapped"));
            else Assert.ThrowsAny<IOException>(() => File.Move(target, target + ".swapped"));
            Assert.True(ReviewTargetIdentity.VerifyTarget(options, target, retained.Handle));
            SafeFileOperations.DeleteRetained(retained, default);
        }
        Assert.False(Path.Exists(target));
        Assert.True(Directory.Exists(parent));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void HandleRenamePinsBothChainsAndPreservesIdentity(bool directory)
    {
        var parent = Directory.CreateDirectory(Path.Combine(_root, "source")).FullName;
        var target = Path.Combine(parent, "payload");
        if (directory) Directory.CreateDirectory(target); else File.WriteAllText(target, "payload");
        var destination = Path.Combine(_root, "vault", "transaction", "container");
        string identity;
        using (var source = RetainedPathHandle.Open(target, deleteAccess: true))
        using (var container = RetainedPathHandle.Open(destination, directoryOnly: true, createDirectories: true))
        {
            identity = source.Identity;
            Assert.ThrowsAny<IOException>(() => Directory.Move(parent, parent + ".swapped"));
            Assert.ThrowsAny<IOException>(() => Directory.Move(Path.Combine(_root, "vault"), Path.Combine(_root, "swapped-vault")));
            source.RenameTo(container, "payload");
            Assert.Equal(identity, source.Identity);
        }
        Assert.False(Path.Exists(target));
        using var moved = RetainedPathHandle.Open(Path.Combine(destination, "payload"));
        Assert.Equal(identity, moved.Identity);
    }

    [Fact]
    public void RenameCannotOverwriteAnExistingDestination()
    {
        var sourcePath = Path.Combine(_root, "source.dat");
        var destination = Directory.CreateDirectory(Path.Combine(_root, "destination")).FullName;
        File.WriteAllText(sourcePath, "source");
        File.WriteAllText(Path.Combine(destination, "payload.dat"), "retain");
        using (var source = RetainedPathHandle.Open(sourcePath, deleteAccess: true))
        using (var container = RetainedPathHandle.Open(destination, directoryOnly: true))
            Assert.Throws<IOException>(() => source.RenameTo(container, "payload.dat"));
        Assert.Equal("source", File.ReadAllText(sourcePath));
        Assert.Equal("retain", File.ReadAllText(Path.Combine(destination, "payload.dat")));
    }

    [Fact]
    public void SameVolumeAncestorJunctionIsRejectedBeforeRenameOrDelete()
    {
        var physical = Directory.CreateDirectory(Path.Combine(_root, "physical")).FullName;
        File.WriteAllText(Path.Combine(physical, "payload.dat"), "retain");
        var link = Path.Combine(_root, "junction");
        CreateJunction(link, physical);
        Assert.Throws<IOException>(() => RetainedPathHandle.Open(Path.Combine(link, "payload.dat"), deleteAccess: true));
        Assert.Throws<IOException>(() => RetainedPathHandle.Open(Path.Combine(link, "created"), directoryOnly: true, createDirectories: true));
        Assert.False(Directory.Exists(Path.Combine(physical, "created")));
        Assert.Equal("retain", File.ReadAllText(Path.Combine(physical, "payload.dat")));
    }

    [Fact]
    public void DestinationChangedToJunctionOnRetainedHandleCannotRedirectRename()
    {
        var sourcePath = Path.Combine(_root, "source.dat");
        File.WriteAllText(sourcePath, "retain");
        var destination = Directory.CreateDirectory(Path.Combine(_root, "destination")).FullName;
        var outside = Directory.CreateDirectory(Path.Combine(_root, "outside")).FullName;
        using (var source = RetainedPathHandle.Open(sourcePath, deleteAccess: true))
        using (var container = RetainedPathHandle.Open(destination, directoryOnly: true))
        {
            SetJunction(destination, outside);
            Assert.Throws<IOException>(() => source.RenameTo(container, "payload.dat"));
            Assert.Throws<IOException>(() => RetainedPathHandle.Open(Path.Combine(destination, "created"),
                directoryOnly: true, createDirectories: true));
        }
        Assert.Empty(Directory.EnumerateFileSystemEntries(outside));
        Assert.Equal("retain", File.ReadAllText(sourcePath));
    }

    internal static void CreateJunction(string directory, string target)
    {
        Directory.CreateDirectory(directory);
        SetJunction(directory, target);
    }

    private static void SetJunction(string directory, string target)
    {
        var substitute = Encoding.Unicode.GetBytes(@"\??\" + target);
        var printable = Encoding.Unicode.GetBytes(target);
        var buffer = new byte[16 + substitute.Length + 2 + printable.Length + 2];
        BinaryPrimitives.WriteUInt32LittleEndian(buffer, 0xA0000003);
        BinaryPrimitives.WriteUInt16LittleEndian(buffer.AsSpan(4), checked((ushort)(buffer.Length - 8)));
        BinaryPrimitives.WriteUInt16LittleEndian(buffer.AsSpan(10), checked((ushort)substitute.Length));
        BinaryPrimitives.WriteUInt16LittleEndian(buffer.AsSpan(12), checked((ushort)(substitute.Length + 2)));
        BinaryPrimitives.WriteUInt16LittleEndian(buffer.AsSpan(14), checked((ushort)printable.Length));
        substitute.CopyTo(buffer, 16);
        printable.CopyTo(buffer, 16 + substitute.Length + 2);
        using var handle = ExecutionNative.CreateFileW(directory, 0x40000000, 7, IntPtr.Zero, 3,
            ExecutionNative.FILE_FLAG_BACKUP_SEMANTICS | ExecutionNative.FILE_FLAG_OPEN_REPARSE_POINT, IntPtr.Zero);
        Assert.False(handle.IsInvalid);
        Assert.True(DeviceIoControl(handle, 0x000900A4, buffer, (uint)buffer.Length, IntPtr.Zero, 0, out _, IntPtr.Zero));
    }

    [DllImport("kernel32.dll", SetLastError = true, ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool DeviceIoControl(SafeFileHandle handle, uint code, byte[] input, uint inputLength,
        IntPtr output, uint outputLength, out uint bytesReturned, IntPtr overlapped);

    public void Dispose() => SafeFileOperations.SafeDeleteNoReparse(_root);
}
