using System.Buffers.Binary;
using System.IO;
using System.Text;
using AiDiskCleaner.Core.Scan;
using AiDiskCleaner.Native;
using Xunit;

namespace AiDiskCleaner.Tests.Scan;

public sealed class MftRecordParserTests
{
    private const int RecordSize = 1024;
    private const int BytesPerCluster = 4096;

    [Fact]
    public void ParseRecord_ResidentData_ReportsLogicalSizeAndZeroAllocatedBytes()
    {
        byte[] raw = new MftRecordBuilder(recordNumber: 42, sequenceNumber: 3, isDirectory: false)
            .AddStandardInfo(V4ScanNative.FILE_ATTRIBUTE_HIDDEN, DateTimeOffset.UtcNow.ToFileTime())
            .AddFileName(parentRecord: 5, name: "tiny.txt", nameSpace: 1)
            .AddResidentData(payloadLength: 512)
            .Build();

        ParsedMftRecord? parsed = MftRecordParser.ParseRecord(raw, 42UL, BytesPerCluster);

        Assert.NotNull(parsed);
        Assert.False(parsed!.IsDirectory);
        Assert.Equal(512L, parsed.LogicalSize);
        // Critical invariant: resident $DATA lives inside MFT record and allocates 0 data clusters!
        Assert.Equal(0L, parsed.AllocatedBytes);
        Assert.False(parsed.IsCloudPlaceholder);
        Assert.False(parsed.IsWofCompressed);
        Assert.Single(parsed.NameLinks);
        Assert.Equal("tiny.txt", parsed.NameLinks[0].Name);
    }

    [Fact]
    public void ParseRecord_NonResidentNormal_DoesNotOverwriteLogicalSizeWithInitializedSize()
    {
        // Data run: 4 clusters at LCN +100
        byte[] runs = BuildRuns((4, 100));
        byte[] raw = new MftRecordBuilder(recordNumber: 50, sequenceNumber: 1, isDirectory: false)
            .AddStandardInfo(0u, DateTimeOffset.UtcNow.ToFileTime())
            .AddFileName(parentRecord: 5, name: "normal.bin", nameSpace: 3)
            .AddNonResidentData(
                streamName: null,
                attrFlags: 0,
                compressionUnit: 0,
                allocatedLength: 16384,
                dataSize: 15000,
                initializedSize: 4096, // Smaller than DataSize — legacy code wrongly overwrote DataSize!
                compressedSize: 0,
                dataRuns: runs)
            .Build();

        ParsedMftRecord? parsed = MftRecordParser.ParseRecord(raw, 50UL, BytesPerCluster);

        Assert.NotNull(parsed);
        Assert.Equal(15000L, parsed!.LogicalSize);
        Assert.Equal(16384L, parsed.AllocatedBytes);
    }

    [Fact]
    public void ParseRecord_SparseDataRuns_SkipsVirtualZeroLcnRunsExactly()
    {
        // 4 real clusters (LCN +10), 1000 sparse virtual clusters (offSize == 0), 2 real clusters (LCN +5)
        byte[] runs = BuildRuns((4, 10), (1000, null), (2, 5));
        byte[] raw = new MftRecordBuilder(recordNumber: 60, sequenceNumber: 1, isDirectory: false)
            .AddStandardInfo(V4ScanNative.FILE_ATTRIBUTE_SPARSE_FILE, DateTimeOffset.UtcNow.ToFileTime())
            .AddFileName(parentRecord: 5, name: "sparse.vhdx", nameSpace: 1)
            .AddNonResidentData(
                streamName: null,
                attrFlags: 0x8000, // Sparse
                compressionUnit: 0,
                allocatedLength: 1006L * BytesPerCluster,
                dataSize: 100L * 1024 * 1024,
                initializedSize: 100L * 1024 * 1024,
                compressedSize: 6L * BytesPerCluster,
                dataRuns: runs)
            .Build();

        ParsedMftRecord? parsed = MftRecordParser.ParseRecord(raw, 60UL, BytesPerCluster);

        Assert.NotNull(parsed);
        Assert.Equal(100L * 1024 * 1024, parsed!.LogicalSize);
        Assert.Equal(6L * BytesPerCluster, parsed.AllocatedBytes);
    }

    [Fact]
    public void ParseRecord_AllSparseVirtualFile_ReportsZeroAllocatedBytes()
    {
        byte[] runs = BuildRuns((512, null));
        byte[] raw = new MftRecordBuilder(recordNumber: 61, sequenceNumber: 1, isDirectory: false)
            .AddStandardInfo(V4ScanNative.FILE_ATTRIBUTE_SPARSE_FILE, DateTimeOffset.UtcNow.ToFileTime())
            .AddFileName(parentRecord: 5, name: "empty_hole.bin", nameSpace: 1)
            .AddNonResidentData(
                streamName: null,
                attrFlags: 0x8000,
                compressionUnit: 0,
                allocatedLength: 512L * BytesPerCluster,
                dataSize: 512L * BytesPerCluster,
                initializedSize: 0,
                compressedSize: 0,
                dataRuns: runs)
            .Build();

        ParsedMftRecord? parsed = MftRecordParser.ParseRecord(raw, 61UL, BytesPerCluster);

        Assert.NotNull(parsed);
        Assert.Equal(512L * BytesPerCluster, parsed!.LogicalSize);
        Assert.Equal(0L, parsed.AllocatedBytes);
    }

    [Fact]
    public void ParseRecord_WofCompressedFile_UsesWofCompressedDataPhysicalClusters()
    {
        // Unnamed $DATA has 1 MiB logical (all sparse/virtual), while :WofCompressedData has 64 real clusters (256 KiB)
        byte[] unnamedSparse = BuildRuns((256, null));
        byte[] wofPhysical = BuildRuns((64, 200));

        byte[] raw = new MftRecordBuilder(recordNumber: 70, sequenceNumber: 2, isDirectory: false)
            .AddStandardInfo(V4ScanNative.FILE_ATTRIBUTE_REPARSE_POINT | V4ScanNative.FILE_ATTRIBUTE_SPARSE_FILE,
                DateTimeOffset.UtcNow.ToFileTime())
            .AddFileName(parentRecord: 5, name: "system.dll", nameSpace: 1)
            .AddReparsePoint(V4ScanNative.IO_REPARSE_TAG_WOF)
            .AddNonResidentData(
                streamName: null,
                attrFlags: 0x8000,
                compressionUnit: 0,
                allocatedLength: 1024 * 1024,
                dataSize: 1024 * 1024,
                initializedSize: 1024 * 1024,
                compressedSize: 0,
                dataRuns: unnamedSparse)
            .AddNonResidentData(
                streamName: "WofCompressedData",
                attrFlags: 0,
                compressionUnit: 0,
                allocatedLength: 64 * BytesPerCluster,
                dataSize: 250_000,
                initializedSize: 250_000,
                compressedSize: 0,
                dataRuns: wofPhysical)
            .Build();

        ParsedMftRecord? parsed = MftRecordParser.ParseRecord(raw, 70UL, BytesPerCluster);

        Assert.NotNull(parsed);
        Assert.True(parsed!.IsWofCompressed);
        Assert.Equal(V4ScanNative.IO_REPARSE_TAG_WOF, parsed.ReparseTag);
        Assert.Equal(1024 * 1024L, parsed.LogicalSize);
        Assert.Equal(64L * BytesPerCluster, parsed.AllocatedBytes);
    }

    [Theory]
    [InlineData(V4ScanNative.FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, 0u)]
    [InlineData(V4ScanNative.FILE_ATTRIBUTE_RECALL_ON_OPEN, 0u)]
    [InlineData(V4ScanNative.FILE_ATTRIBUTE_REPARSE_POINT | V4ScanNative.FILE_ATTRIBUTE_UNPINNED, V4ScanNative.IO_REPARSE_TAG_CLOUD)]
    [InlineData(V4ScanNative.FILE_ATTRIBUTE_REPARSE_POINT | V4ScanNative.FILE_ATTRIBUTE_OFFLINE, 0x9000101Au)]
    public void ParseRecord_CloudPlaceholderDehydrated_ReportsZeroAllocatedAndPreservesCloudLogical(
        uint attrs,
        uint reparseTag)
    {
        const long logical = 500L * 1024 * 1024;
        byte[] runs = BuildRuns((100, 50)); // Even if virtual header claims allocation, unpinned cloud = 0 B!

        var builder = new MftRecordBuilder(recordNumber: 80, sequenceNumber: 1, isDirectory: false)
            .AddStandardInfo(attrs, DateTimeOffset.UtcNow.ToFileTime())
            .AddFileName(parentRecord: 5, name: "cloud_video.mp4", nameSpace: 1)
            .AddNonResidentData(
                streamName: null,
                attrFlags: 0,
                compressionUnit: 0,
                allocatedLength: logical,
                dataSize: logical,
                initializedSize: logical,
                compressedSize: 0,
                dataRuns: runs);

        if (reparseTag != 0)
        {
            builder.AddReparsePoint(reparseTag);
        }

        ParsedMftRecord? parsed = MftRecordParser.ParseRecord(builder.Build(), 80UL, BytesPerCluster);

        Assert.NotNull(parsed);
        Assert.True(parsed!.IsCloudPlaceholder);
        Assert.Equal(logical, parsed.LogicalSize);
        Assert.Equal(logical, parsed.CloudLogicalBytes);
        Assert.Equal(0L, parsed.AllocatedBytes);
    }

    [Fact]
    public void ParseRecord_PinnedHydratedCloudFile_KeepsRealAllocatedBytes()
    {
        const long logical = 65536L;
        byte[] runs = BuildRuns((16, 40));

        byte[] raw = new MftRecordBuilder(recordNumber: 81, sequenceNumber: 1, isDirectory: false)
            .AddStandardInfo(
                V4ScanNative.FILE_ATTRIBUTE_REPARSE_POINT | V4ScanNative.FILE_ATTRIBUTE_PINNED,
                DateTimeOffset.UtcNow.ToFileTime())
            .AddFileName(parentRecord: 5, name: "pinned_doc.pdf", nameSpace: 1)
            .AddReparsePoint(V4ScanNative.IO_REPARSE_TAG_CLOUD)
            .AddNonResidentData(
                streamName: null,
                attrFlags: 0,
                compressionUnit: 0,
                allocatedLength: logical,
                dataSize: logical,
                initializedSize: logical,
                compressedSize: 0,
                dataRuns: runs)
            .Build();

        ParsedMftRecord? parsed = MftRecordParser.ParseRecord(raw, 81UL, BytesPerCluster);

        Assert.NotNull(parsed);
        Assert.True(parsed!.IsCloudPlaceholder);
        Assert.Equal(logical, parsed.CloudLogicalBytes);
        Assert.Equal(logical, parsed.AllocatedBytes);
    }

    [Fact]
    public void ParseRecord_HydratedNonPinnedCloudFile_PreservesAllocatedBytes_AndProjFsNotCloud()
    {
        const long logical = 32768L;
        byte[] runs = BuildRuns((8, 40));

        // Opened-and-hydrated OneDrive file (no RECALL, no UNPINNED, no OFFLINE, no PINNED)
        byte[] hydratedCloud = new MftRecordBuilder(recordNumber: 82, sequenceNumber: 1, isDirectory: false)
            .AddStandardInfo(V4ScanNative.FILE_ATTRIBUTE_REPARSE_POINT, DateTimeOffset.UtcNow.ToFileTime())
            .AddFileName(parentRecord: 5, name: "opened_cloud.pdf", nameSpace: 1)
            .AddReparsePoint(0x9000101Au)
            .AddNonResidentData(null, 0, 0, logical, logical, logical, 0, runs)
            .Build();

        ParsedMftRecord? cloudRec = MftRecordParser.ParseRecord(hydratedCloud, 82UL, BytesPerCluster);
        Assert.NotNull(cloudRec);
        Assert.True(cloudRec!.IsCloudPlaceholder);
        Assert.Equal(logical, cloudRec.AllocatedBytes);

        // IO_REPARSE_TAG_PROJFS (0x9000001C) is NOT CFAPI cloud
        Assert.False(V4ScanNative.IsCloudPlaceholder(V4ScanNative.FILE_ATTRIBUTE_REPARSE_POINT, 0x9000001Cu));
    }

    [Fact]
    public void ParseRecord_NamedNonResidentDataStream_IncludedInPhysicalAllocation()
    {
        byte[] mainRuns = BuildRuns((2, 10));  // 8 KiB unnamed $DATA
        byte[] adsRuns = BuildRuns((5, 50));   // 20 KiB named stream :$J / :extra

        byte[] raw = new MftRecordBuilder(recordNumber: 83, sequenceNumber: 1, isDirectory: false)
            .AddStandardInfo(0u, DateTimeOffset.UtcNow.ToFileTime())
            .AddFileName(parentRecord: 5, name: "$UsnJrnl", nameSpace: 1)
            .AddNonResidentData(null, 0, 0, 2 * BytesPerCluster, 5000, 5000, 0, mainRuns)
            .AddNonResidentData("$J", 0, 0, 5 * BytesPerCluster, 20000, 20000, 0, adsRuns)
            .Build();

        ParsedMftRecord? parsed = MftRecordParser.ParseRecord(raw, 83UL, BytesPerCluster);
        Assert.NotNull(parsed);
        Assert.Equal(5000L, parsed!.LogicalSize); // Unnamed logical size untouched
        Assert.Equal(7L * BytesPerCluster, parsed.AllocatedBytes); // 2 + 5 clusters total physical allocation
    }

    [Fact]
    public void ParseRecord_TornUsaMismatch_IsRejectedSafely()
    {
        byte[] raw = new MftRecordBuilder(recordNumber: 91, sequenceNumber: 1, isDirectory: false)
            .AddStandardInfo(0u, DateTimeOffset.UtcNow.ToFileTime())
            .AddFileName(parentRecord: 5, name: "torn.dat", nameSpace: 1)
            .AddResidentData(payloadLength: 128)
            .BuildWithUsaFixup(usn: 0x1234);

        // Corrupt sector 1 trailer so it no longer matches USN 0x1234
        raw[510] ^= 0xFF;

        ParsedMftRecord? parsed = MftRecordParser.ParseRecord(raw, 91UL, BytesPerCluster, out bool usaMismatch);
        Assert.Null(parsed);
        Assert.True(usaMismatch);
    }

    [Fact]
    public void ParseRecord_PreservesCaseDistinctHardLinksInSameDirectory()
    {
        byte[] raw = new MftRecordBuilder(recordNumber: 92, sequenceNumber: 1, isDirectory: false)
            .AddStandardInfo(0u, DateTimeOffset.UtcNow.ToFileTime())
            .AddFileName(parentRecord: 20, name: "readme.md", nameSpace: 0)
            .AddFileName(parentRecord: 20, name: "README.MD", nameSpace: 0)
            .AddResidentData(payloadLength: 64)
            .Build();

        ParsedMftRecord? parsed = MftRecordParser.ParseRecord(raw, 92UL, BytesPerCluster);
        Assert.NotNull(parsed);
        Assert.Equal(2, parsed!.NameLinks.Count);
    }

    [Fact]
    public void ParseRecord_AppliesUsaFixupWithoutMutatingCallerBuffer()
    {
        byte[] raw = new MftRecordBuilder(recordNumber: 90, sequenceNumber: 1, isDirectory: false)
            .AddStandardInfo(0u, DateTimeOffset.UtcNow.ToFileTime())
            .AddFileName(parentRecord: 5, name: "usa_test.dat", nameSpace: 1)
            .AddResidentData(payloadLength: 600)
            .BuildWithUsaFixup(usn: 0xBEEF);

        byte[] snapshotBefore = (byte[])raw.Clone();
        ParsedMftRecord? parsed = MftRecordParser.ParseRecord(raw, 90UL, BytesPerCluster);

        Assert.NotNull(parsed);
        Assert.Equal("usa_test.dat", parsed!.NameLinks[0].Name);
        Assert.Equal(600L, parsed.LogicalSize);
        Assert.Equal(0L, parsed.AllocatedBytes);
        // Verify input span/array was not mutated
        Assert.Equal(snapshotBefore, raw);
    }

    [Fact]
    public void BuildArenaFromParsedMft_MergesExtensionRecordAndDeduplicatesHardlinksAcrossParents()
    {
        // Build synthetic MFT: root(5), DirA(20), DirB(21), shared file(30) with hardlink in DirA + extension(31) with hardlink in DirB
        var records = new ParsedMftRecord?[40];

        records[5] = MftRecordParser.ParseRecord(
            new MftRecordBuilder(5, 1, isDirectory: true)
                .AddStandardInfo(V4ScanNative.FILE_ATTRIBUTE_DIRECTORY, DateTimeOffset.UtcNow.ToFileTime())
                .AddFileName(5, ".", 3)
                .Build(),
            5UL, BytesPerCluster, finalizeImmediately: false);

        records[20] = MftRecordParser.ParseRecord(
            new MftRecordBuilder(20, 1, isDirectory: true)
                .AddStandardInfo(V4ScanNative.FILE_ATTRIBUTE_DIRECTORY, DateTimeOffset.UtcNow.ToFileTime())
                .AddFileName(5, "DirA", 3)
                .Build(),
            20UL, BytesPerCluster, finalizeImmediately: false);

        records[21] = MftRecordParser.ParseRecord(
            new MftRecordBuilder(21, 1, isDirectory: true)
                .AddStandardInfo(V4ScanNative.FILE_ATTRIBUTE_DIRECTORY, DateTimeOffset.UtcNow.ToFileTime())
                .AddFileName(5, "DirB", 3)
                .Build(),
            21UL, BytesPerCluster, finalizeImmediately: false);

        // Base record 30: DOS 8.3 short name (must be ignored!) + Win32 link in DirA + 64 KiB $DATA
        byte[] fileRuns = BuildRuns((16, 100));
        records[30] = MftRecordParser.ParseRecord(
            new MftRecordBuilder(30, 1, isDirectory: false)
                .AddStandardInfo(0u, DateTimeOffset.UtcNow.ToFileTime())
                .AddFileName(20, "SHARED~1.BIN", 2) // DOS 8.3 namespace — ignored
                .AddFileName(20, "shared_a.bin", 1)
                .AddNonResidentData(null, 0, 0, 65536, 65536, 65536, 0, fileRuns)
                .Build(),
            30UL, BytesPerCluster, finalizeImmediately: false);

        // Extension record 31 pointing to BaseFileRecord = 30, adding second hardlink in DirB
        ParsedMftRecord? ext31 = MftRecordParser.ParseRecord(
            new MftRecordBuilder(31, 1, isDirectory: false, baseRecordNumber: (1UL << 48) | 30)
                .AddFileName(21, "shared_b.bin", 1)
                .Build(),
            31UL, BytesPerCluster, finalizeImmediately: false);

        Assert.NotNull(ext31);
        Assert.True(ext31!.IsExtensionRecord);
        records[30]!.MergeExtension(ext31);

        foreach (var r in records)
        {
            r?.FinalizeMetrics();
        }

        ScanArena arena = InMemoryVolumeScanService.BuildArenaFromParsedMft(
            records, records.Length, "T-MFT", "Z:", @"Z:\");

        // Shared file appears twice in tree, but DedupedMftAllocatedBytes counts 64 KiB ONCE!
        Assert.Equal(65536L, arena.DedupedMftAllocatedBytes);
        Assert.Equal(65536L, arena.HardlinkInflationSavedBytes);

        var top = arena.BuildRootAndTopNodes(i => i, 10);
        var rootNode = top.Single(n => n.ParentId == null);
        var dirANode = top.Single(n => n.Name == "DirA");
        var dirBNode = top.Single(n => n.Name == "DirB");

        Assert.Equal(65536L, rootNode.AllocatedBytes);
        Assert.Equal(65536L, rootNode.ExclusiveFreeableBytes);
        Assert.Equal(0L, rootNode.HardlinkSharedBytes);

        Assert.Equal(65536L, dirANode.AllocatedBytes);
        Assert.Equal(0L, dirANode.ExclusiveFreeableBytes);
        Assert.Equal(65536L, dirANode.HardlinkSharedBytes);

        Assert.Equal(65536L, dirBNode.AllocatedBytes);
        Assert.Equal(0L, dirBNode.ExclusiveFreeableBytes);
        Assert.Equal(65536L, dirBNode.HardlinkSharedBytes);
    }

    [Fact]
    public void MftExtension_RecognizesRecordZeroAndRejectsRecycledBase()
    {
        var ext = MftRecordParser.ParseRecord(
            new MftRecordBuilder(40, 1, false, baseRecordNumber: 2UL << 48).Build(), 40, BytesPerCluster)!;
        Assert.True(ext.IsExtensionRecord);
        Assert.Equal(0UL, ext.BaseRecordNumber);
        var oldBase = new ParsedMftRecord { RecordNumber = 0, SequenceNumber = 2 };
        oldBase.MergeExtension(ext);
        var recycledBase = new ParsedMftRecord { RecordNumber = 0, SequenceNumber = 3 };
        Assert.Throws<IOException>(() => recycledBase.MergeExtension(ext));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void BuildArena_RejectsNamePointingToRecycledParent(bool isDirectory)
    {
        var records = new ParsedMftRecord?[32];
        records[5] = new ParsedMftRecord { RecordNumber = 5, SequenceNumber = 2, IsDirectory = true };
        records[30] = MftRecordParser.ParseRecord(new MftRecordBuilder(30, 1, isDirectory)
            .AddFileName(5, "old-name", 3).Build(), 30, BytesPerCluster);
        Assert.Throws<IOException>(() => InMemoryVolumeScanService.BuildArenaFromParsedMft(
            records, records.Length, "T-MFT", "Z:", @"Z:\"));
    }

    // =========================================================================
    // Synthetic NTFS FILE Record Builder
    // =========================================================================

    private static byte[] BuildRuns(params (long Clusters, long? LcnDelta)[] runs)
    {
        using var ms = new MemoryStream();
        foreach (var (clusters, lcnDelta) in runs)
        {
            byte[] lenBytes = EncodeLeUnsigned(clusters);
            if (!lcnDelta.HasValue)
            {
                ms.WriteByte((byte)lenBytes.Length);
                ms.Write(lenBytes);
            }
            else
            {
                byte[] offBytes = EncodeLeSigned(lcnDelta.Value);
                ms.WriteByte((byte)((offBytes.Length << 4) | lenBytes.Length));
                ms.Write(lenBytes);
                ms.Write(offBytes);
            }
        }

        ms.WriteByte(0); // End-of-runs terminator
        return ms.ToArray();
    }

    private static byte[] EncodeLeUnsigned(long value)
    {
        var list = new List<byte>();
        ulong v = (ulong)value;
        do
        {
            list.Add((byte)(v & 0xFF));
            v >>= 8;
        } while (v > 0);
        return list.ToArray();
    }

    private static byte[] EncodeLeSigned(long value)
    {
        var list = new List<byte>();
        long v = value;
        while (true)
        {
            byte b = (byte)(v & 0xFF);
            list.Add(b);
            v >>= 8;
            bool signBit = (b & 0x80) != 0;
            if ((v == 0 && !signBit) || (v == -1 && signBit))
            {
                break;
            }
        }
        return list.ToArray();
    }

    private sealed class MftRecordBuilder
    {
        private readonly byte[] _buf = new byte[RecordSize];
        private int _pos;

        public MftRecordBuilder(ulong recordNumber, ushort sequenceNumber, bool isDirectory, ulong baseRecordNumber = 0)
        {
            _buf[0] = (byte)'F';
            _buf[1] = (byte)'I';
            _buf[2] = (byte)'L';
            _buf[3] = (byte)'E';
            BinaryPrimitives.WriteUInt16LittleEndian(_buf.AsSpan(0x04), 0x30); // USA offset
            BinaryPrimitives.WriteUInt16LittleEndian(_buf.AsSpan(0x06), 0x00); // USA count (0 unless BuildWithUsaFixup)
            BinaryPrimitives.WriteUInt16LittleEndian(_buf.AsSpan(0x10), sequenceNumber);
            BinaryPrimitives.WriteUInt16LittleEndian(_buf.AsSpan(0x12), 1);
            BinaryPrimitives.WriteUInt16LittleEndian(_buf.AsSpan(0x14), 0x38); // First attribute offset
            ushort flags = (ushort)(0x01 | (isDirectory ? 0x02 : 0x00));
            BinaryPrimitives.WriteUInt16LittleEndian(_buf.AsSpan(0x16), flags);
            BinaryPrimitives.WriteUInt32LittleEndian(_buf.AsSpan(0x1C), RecordSize);
            BinaryPrimitives.WriteUInt64LittleEndian(_buf.AsSpan(0x20), baseRecordNumber);
            BinaryPrimitives.WriteUInt32LittleEndian(_buf.AsSpan(0x2C), (uint)recordNumber);
            _pos = 0x38;
        }

        public MftRecordBuilder AddStandardInfo(uint fileAttributes, long fileTime)
        {
            const int valueOffset = 0x18;
            const int valueLen = 0x30;
            int attrLen = Align8(valueOffset + valueLen);
            Span<byte> s = _buf.AsSpan(_pos, attrLen);

            BinaryPrimitives.WriteUInt32LittleEndian(s[0x00..], 0x10u);
            BinaryPrimitives.WriteUInt32LittleEndian(s[0x04..], (uint)attrLen);
            s[0x08] = 0; // Resident
            BinaryPrimitives.WriteUInt32LittleEndian(s[0x10..], valueLen);
            BinaryPrimitives.WriteUInt16LittleEndian(s[0x14..], valueOffset);

            Span<byte> v = s[valueOffset..];
            BinaryPrimitives.WriteInt64LittleEndian(v[0x00..], fileTime);
            BinaryPrimitives.WriteInt64LittleEndian(v[0x08..], fileTime);
            BinaryPrimitives.WriteInt64LittleEndian(v[0x10..], fileTime);
            BinaryPrimitives.WriteInt64LittleEndian(v[0x18..], fileTime);
            BinaryPrimitives.WriteUInt32LittleEndian(v[0x20..], fileAttributes);

            _pos += attrLen;
            return this;
        }

        public MftRecordBuilder AddFileName(ulong parentRecord, string name, byte nameSpace)
        {
            byte[] nameBytes = Encoding.Unicode.GetBytes(name);
            const int valueOffset = 0x18;
            int valueLen = 0x42 + nameBytes.Length;
            int attrLen = Align8(valueOffset + valueLen);
            Span<byte> s = _buf.AsSpan(_pos, attrLen);

            BinaryPrimitives.WriteUInt32LittleEndian(s[0x00..], 0x30u);
            BinaryPrimitives.WriteUInt32LittleEndian(s[0x04..], (uint)attrLen);
            s[0x08] = 0;
            BinaryPrimitives.WriteUInt32LittleEndian(s[0x10..], (uint)valueLen);
            BinaryPrimitives.WriteUInt16LittleEndian(s[0x14..], valueOffset);

            Span<byte> v = s[valueOffset..];
            BinaryPrimitives.WriteUInt64LittleEndian(v[0x00..], (1UL << 48) | parentRecord);
            long now = DateTimeOffset.UtcNow.ToFileTime();
            BinaryPrimitives.WriteInt64LittleEndian(v[0x10..], now);
            BinaryPrimitives.WriteInt64LittleEndian(v[0x20..], now);
            v[0x40] = (byte)name.Length;
            v[0x41] = nameSpace;
            nameBytes.CopyTo(v[0x42..]);

            _pos += attrLen;
            return this;
        }

        public MftRecordBuilder AddReparsePoint(uint reparseTag)
        {
            const int valueOffset = 0x18;
            const int valueLen = 16;
            int attrLen = Align8(valueOffset + valueLen);
            Span<byte> s = _buf.AsSpan(_pos, attrLen);

            BinaryPrimitives.WriteUInt32LittleEndian(s[0x00..], 0xC0u);
            BinaryPrimitives.WriteUInt32LittleEndian(s[0x04..], (uint)attrLen);
            s[0x08] = 0;
            BinaryPrimitives.WriteUInt32LittleEndian(s[0x10..], valueLen);
            BinaryPrimitives.WriteUInt16LittleEndian(s[0x14..], valueOffset);
            BinaryPrimitives.WriteUInt32LittleEndian(s[valueOffset..], reparseTag);

            _pos += attrLen;
            return this;
        }

        public MftRecordBuilder AddResidentData(int payloadLength)
        {
            const int valueOffset = 0x18;
            int attrLen = Align8(valueOffset + payloadLength);
            Span<byte> s = _buf.AsSpan(_pos, attrLen);

            BinaryPrimitives.WriteUInt32LittleEndian(s[0x00..], 0x80u);
            BinaryPrimitives.WriteUInt32LittleEndian(s[0x04..], (uint)attrLen);
            s[0x08] = 0; // Resident
            BinaryPrimitives.WriteUInt32LittleEndian(s[0x10..], (uint)payloadLength);
            BinaryPrimitives.WriteUInt16LittleEndian(s[0x14..], valueOffset);

            _pos += attrLen;
            return this;
        }

        public MftRecordBuilder AddNonResidentData(
            string? streamName,
            ushort attrFlags,
            ushort compressionUnit,
            long allocatedLength,
            long dataSize,
            long initializedSize,
            long compressedSize,
            byte[] dataRuns)
        {
            byte[] nameBytes = string.IsNullOrEmpty(streamName) ? Array.Empty<byte>() : Encoding.Unicode.GetBytes(streamName);
            bool hasCompressedHeader = (attrFlags & 0x8001) != 0 || compressionUnit > 0;
            int baseHeaderLen = hasCompressedHeader ? 0x48 : 0x40;
            int nameOffset = baseHeaderLen;
            int runsOffset = Align8(nameOffset + nameBytes.Length);
            int attrLen = Align8(runsOffset + dataRuns.Length);
            Span<byte> s = _buf.AsSpan(_pos, attrLen);

            BinaryPrimitives.WriteUInt32LittleEndian(s[0x00..], 0x80u);
            BinaryPrimitives.WriteUInt32LittleEndian(s[0x04..], (uint)attrLen);
            s[0x08] = 1; // Non-resident
            s[0x09] = (byte)(streamName?.Length ?? 0);
            BinaryPrimitives.WriteUInt16LittleEndian(s[0x0A..], (ushort)nameOffset);
            BinaryPrimitives.WriteUInt16LittleEndian(s[0x0C..], attrFlags);
            BinaryPrimitives.WriteInt64LittleEndian(s[0x10..], 0L); // LowestVcn
            BinaryPrimitives.WriteInt64LittleEndian(s[0x18..], Math.Max(0L, (allocatedLength / BytesPerCluster) - 1));
            BinaryPrimitives.WriteUInt16LittleEndian(s[0x20..], (ushort)runsOffset);
            BinaryPrimitives.WriteUInt16LittleEndian(s[0x22..], compressionUnit);
            BinaryPrimitives.WriteInt64LittleEndian(s[0x28..], allocatedLength);
            BinaryPrimitives.WriteInt64LittleEndian(s[0x30..], dataSize);
            BinaryPrimitives.WriteInt64LittleEndian(s[0x38..], initializedSize);
            if (hasCompressedHeader)
            {
                BinaryPrimitives.WriteInt64LittleEndian(s[0x40..], compressedSize);
            }

            if (nameBytes.Length > 0)
            {
                nameBytes.CopyTo(s[nameOffset..]);
            }

            dataRuns.CopyTo(s[runsOffset..]);
            _pos += attrLen;
            return this;
        }

        public byte[] Build()
        {
            BinaryPrimitives.WriteUInt32LittleEndian(_buf.AsSpan(_pos), 0xFFFFFFFFu);
            BinaryPrimitives.WriteUInt32LittleEndian(_buf.AsSpan(0x18), (uint)(_pos + 4));
            return (byte[])_buf.Clone();
        }

        public byte[] BuildWithUsaFixup(ushort usn)
        {
            byte[] data = Build();
            const int usaOffset = 0x30;
            const ushort usaCount = 3; // USN + 2 sectors (512B * 2 = 1024B)
            BinaryPrimitives.WriteUInt16LittleEndian(data.AsSpan(0x04), usaOffset);
            BinaryPrimitives.WriteUInt16LittleEndian(data.AsSpan(0x06), usaCount);
            BinaryPrimitives.WriteUInt16LittleEndian(data.AsSpan(usaOffset), usn);

            // Save real sector-tail bytes into USA and overwrite sector tails with USN
            data[usaOffset + 2] = data[510];
            data[usaOffset + 3] = data[511];
            data[usaOffset + 4] = data[1022];
            data[usaOffset + 5] = data[1023];

            BinaryPrimitives.WriteUInt16LittleEndian(data.AsSpan(510), usn);
            BinaryPrimitives.WriteUInt16LittleEndian(data.AsSpan(1022), usn);
            return data;
        }

        private static int Align8(int n) => (n + 7) & ~7;
    }
}
