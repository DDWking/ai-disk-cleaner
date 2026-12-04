using System.Buffers.Binary;
using System.IO;
using System.Text;
using AiDiskCleaner.Native;

namespace AiDiskCleaner.Core.Scan;

/// <summary>
/// A single NTFS <c>$FILE_NAME (0x30)</c> namespace edge parsed from a FILE record.
/// </summary>
public readonly record struct ParsedMftNameLink(
    ulong ParentFileReference,
    string Name,
    byte Namespace,
    long MtimeUtcTicks,
    long AtimeUtcTicks)
{
    public ulong ParentRecordNumber => ParentFileReference & 0x0000FFFFFFFFFFFFUL;
}

/// <summary>
/// Physical metadata parsed from a single raw NTFS MFT <c>FILE</c> record (or merged base + extension records).
/// Eliminates the legacy <c>allocated == 0 -> fallback to logical size</c> defect:
/// resident <c>$DATA</c> has 0 allocated cluster bytes, sparse/compressed runs skip virtual LCN=0 holes,
/// non-resident named ADS streams (including <c>$UsnJrnl:$J</c> and <c>$Secure:$SDS</c>) are summed into physical
/// allocation, WOF streams use <c>:WofCompressedData</c> physical clusters, and dehydrated CFAPI cloud placeholders
/// report 0 allocated bytes while locally hydrated cloud files keep their real physical allocation.
/// </summary>
public sealed class ParsedMftRecord
{
    public ulong RecordNumber { get; init; }
    public ushort SequenceNumber { get; init; }
    public ulong FullFileReferenceNumber => ((ulong)SequenceNumber << 48) | (RecordNumber & 0x0000FFFFFFFFFFFFUL);
    public ulong BaseFileReference { get; init; }
    public ulong BaseRecordNumber => BaseFileReference & 0x0000FFFFFFFFFFFFUL;
    public bool IsExtensionRecord => BaseFileReference != 0;
    public bool IsDirectory { get; init; }
    public ushort HeaderHardLinkCount { get; init; }
    public bool HasIncompleteAttributeRecovery { get; set; }

    public uint FileAttributes { get; set; }
    public uint ReparseTag { get; set; }
    public long MtimeUtcTicks { get; set; }
    public long AtimeUtcTicks { get; set; }

    public long LogicalSize { get; set; }
    public long AllocatedBytes { get; set; }
    public long CloudLogicalBytes { get; set; }

    public bool HasUnnamedData { get; set; }
    public bool IsUnnamedDataResident { get; set; }
    public bool IsUnnamedDataSparseOrCompressed { get; set; }
    public long UnnamedNonSparseRunBytes { get; set; }
    public bool HasUnnamedDataRuns { get; set; }
    public long UnnamedCompressedHeaderSize { get; set; }
    public long UnnamedUnsparsedAllocHeaderSize { get; set; }

    public bool HasWofCompressedDataStream { get; set; }
    public long WofCompressedAllocatedBytes { get; set; }
    public long WofCompressedNonSparseRunBytes { get; set; }
    public bool HasWofDataRuns { get; set; }

    /// <summary>
    /// Physical allocated bytes of non-resident alternate data streams (excluding unnamed $DATA and :WofCompressedData),
    /// including NTFS metadata streams such as <c>$UsnJrnl:$J</c> and <c>$Secure:$SDS</c>.
    /// </summary>
    public long NamedDataStreamsAllocatedBytes { get; set; }

    public bool IsCloudPlaceholder { get; set; }
    public bool IsWofCompressed { get; set; }

    public List<ParsedMftNameLink> NameLinks { get; } = new(2);
    public ParsedMftNameLink? DosFallbackLink { get; set; }

    /// <summary>
    /// Merges attributes parsed from an extension MFT record (where <c>BaseRecordNumber == this.RecordNumber</c>)
    /// into this base record.
    /// </summary>
    public void MergeExtension(ParsedMftRecord ext)
    {
        if (ext.BaseFileReference != FullFileReferenceNumber)
        {
            throw new IOException("An MFT extension refers to a recycled base file record.");
        }

        if (ext.FileAttributes != 0)
        {
            FileAttributes |= ext.FileAttributes;
        }

        if (ext.ReparseTag != 0 && ReparseTag == 0)
        {
            ReparseTag = ext.ReparseTag;
        }

        if (MtimeUtcTicks == 0 && ext.MtimeUtcTicks != 0)
        {
            MtimeUtcTicks = ext.MtimeUtcTicks;
        }

        if (AtimeUtcTicks == 0 && ext.AtimeUtcTicks != 0)
        {
            AtimeUtcTicks = ext.AtimeUtcTicks;
        }

        foreach (var link in ext.NameLinks)
        {
            AddDistinctLink(NameLinks, link);
        }

        DosFallbackLink ??= ext.DosFallbackLink;

        if (ext.HasUnnamedData)
        {
            HasUnnamedData = true;
            if (ext.IsUnnamedDataResident && !HasUnnamedDataRuns && UnnamedUnsparsedAllocHeaderSize == 0)
            {
                IsUnnamedDataResident = true;
            }

            if (ext.LogicalSize > LogicalSize)
            {
                LogicalSize = ext.LogicalSize;
            }

            if (ext.IsUnnamedDataSparseOrCompressed)
            {
                IsUnnamedDataSparseOrCompressed = true;
            }

            if (ext.HasUnnamedDataRuns)
            {
                HasUnnamedDataRuns = true;
                UnnamedNonSparseRunBytes += ext.UnnamedNonSparseRunBytes;
            }

            if (ext.UnnamedUnsparsedAllocHeaderSize > UnnamedUnsparsedAllocHeaderSize)
            {
                UnnamedUnsparsedAllocHeaderSize = ext.UnnamedUnsparsedAllocHeaderSize;
            }

            if (ext.UnnamedCompressedHeaderSize > UnnamedCompressedHeaderSize)
            {
                UnnamedCompressedHeaderSize = ext.UnnamedCompressedHeaderSize;
            }
        }

        if (ext.HasWofCompressedDataStream)
        {
            HasWofCompressedDataStream = true;
            if (ext.HasWofDataRuns)
            {
                HasWofDataRuns = true;
                WofCompressedNonSparseRunBytes += ext.WofCompressedNonSparseRunBytes;
            }

            if (ext.WofCompressedAllocatedBytes > WofCompressedAllocatedBytes)
            {
                WofCompressedAllocatedBytes = ext.WofCompressedAllocatedBytes;
            }
        }

        NamedDataStreamsAllocatedBytes += ext.NamedDataStreamsAllocatedBytes;
        HasIncompleteAttributeRecovery |= ext.HasIncompleteAttributeRecovery;
    }

    /// <summary>
    /// Resolves final <see cref="AllocatedBytes"/>, <see cref="IsWofCompressed"/>,
    /// <see cref="IsCloudPlaceholder"/>, and <see cref="CloudLogicalBytes"/> after all extension records are merged.
    /// </summary>
    public void FinalizeMetrics()
    {
        if (NameLinks.Count == 0 && DosFallbackLink is { } dos)
        {
            NameLinks.Add(dos);
        }

        if (MtimeUtcTicks == 0 && NameLinks.Count > 0)
        {
            MtimeUtcTicks = NameLinks[0].MtimeUtcTicks;
        }

        if (AtimeUtcTicks == 0 && NameLinks.Count > 0)
        {
            AtimeUtcTicks = NameLinks[0].AtimeUtcTicks;
        }

        if (IsDirectory)
        {
            LogicalSize = 0L;
            AllocatedBytes = Math.Max(0L, NamedDataStreamsAllocatedBytes);
            IsWofCompressed = false;
            IsCloudPlaceholder = V4ScanNative.IsCloudPlaceholder(FileAttributes, ReparseTag);
            CloudLogicalBytes = 0L;
            return;
        }

        // 1. Resolve unnamed $DATA physical allocation (ZERO fallback to logical size!)
        long resolvedAllocated = 0L;
        if (HasUnnamedData)
        {
            if (IsUnnamedDataResident)
            {
                resolvedAllocated = 0L;
            }
            else if (IsUnnamedDataSparseOrCompressed)
            {
                resolvedAllocated = HasUnnamedDataRuns
                    ? UnnamedNonSparseRunBytes
                    : UnnamedCompressedHeaderSize;
            }
            else
            {
                resolvedAllocated = UnnamedUnsparsedAllocHeaderSize > 0
                    ? UnnamedUnsparsedAllocHeaderSize
                    : (HasUnnamedDataRuns ? UnnamedNonSparseRunBytes : 0L);
            }
        }

        // 2. WOF (CompactOS / SystemCompression): physical storage lives in :WofCompressedData ADS
        if (ReparseTag == V4ScanNative.IO_REPARSE_TAG_WOF || HasWofCompressedDataStream)
        {
            IsWofCompressed = true;
            if (ReparseTag == 0)
            {
                ReparseTag = V4ScanNative.IO_REPARSE_TAG_WOF;
            }

            if (HasWofCompressedDataStream)
            {
                resolvedAllocated = HasWofDataRuns
                    ? WofCompressedNonSparseRunBytes
                    : WofCompressedAllocatedBytes;
            }
        }

        // 3. Include physical clusters occupied by any other non-resident named $DATA streams
        // (e.g., $UsnJrnl:$J, $Secure:$SDS, ordinary NTFS ADS)
        resolvedAllocated += Math.Max(0L, NamedDataStreamsAllocatedBytes);

        // 4. CFAPI Cloud Placeholder guard (OneDrive / iCloud / Cloud Filter)
        bool isCloud = V4ScanNative.IsCloudPlaceholder(FileAttributes, ReparseTag);
        IsCloudPlaceholder = isCloud;
        if (isCloud)
        {
            CloudLogicalBytes = LogicalSize;
            if (V4ScanNative.IsDehydratedCloudPlaceholder(FileAttributes, ReparseTag))
            {
                resolvedAllocated = 0L;
            }
        }
        else
        {
            CloudLogicalBytes = 0L;
        }

        AllocatedBytes = Math.Max(0L, resolvedAllocated);
    }

    /// <summary>
    /// Deduplicates exact (ParentRecordNumber, Name) entries while preserving case-distinct hard links
    /// inside NTFS case-sensitive directories (ordinal comparison).
    /// </summary>
    internal static void AddDistinctLink(List<ParsedMftNameLink> list, ParsedMftNameLink candidate)
    {
        for (int i = 0; i < list.Count; i++)
        {
            if (list[i].ParentFileReference == candidate.ParentFileReference &&
                string.Equals(list[i].Name, candidate.Name, StringComparison.Ordinal))
            {
                return;
            }
        }

        list.Add(candidate);
    }
}

/// <summary>
/// Pure, allocation-frugal NTFS MFT <c>FILE</c> record parser supporting strict USA fixup validation,
/// resident/non-resident/sparse/compressed <c>$DATA</c>, named ADS streams, <c>:WofCompressedData</c>,
/// <c>$REPARSE_POINT (0xC0)</c>, <c>$STANDARD_INFORMATION (0x10)</c>, and <c>$FILE_NAME (0x30)</c>.
/// </summary>
public static class MftRecordParser
{
    private const uint AttrStandardInformation = 0x10u;
    private const uint AttrAttributeList = 0x20u;
    private const uint AttrFileName = 0x30u;
    private const uint AttrData = 0x80u;
    private const uint AttrReparsePoint = 0xC0u;
    private const uint AttrEndMarker = 0xFFFFFFFFu;

    private const ushort AttrFlagCompressed = 0x0001;
    private const ushort AttrFlagSparse = 0x8000;

    private const long MaxPlausibleFileBytes = 64L * 1024L * 1024L * 1024L * 1024L;

    public static ParsedMftRecord? ParseRecord(
        ReadOnlySpan<byte> rawRecord,
        ulong recordNumber,
        int bytesPerCluster,
        bool finalizeImmediately = true)
        => ParseRecord(rawRecord, recordNumber, bytesPerCluster, out _, finalizeImmediately);

    public static ParsedMftRecord? ParseRecord(
        ReadOnlySpan<byte> rawRecord,
        ulong recordNumber,
        int bytesPerCluster,
        out bool usaMismatch,
        bool finalizeImmediately = true)
    {
        usaMismatch = false;
        int recordSize = rawRecord.Length;
        if (recordSize < 48)
        {
            return null;
        }

        if (rawRecord[0] != (byte)'F' || rawRecord[1] != (byte)'I' ||
            rawRecord[2] != (byte)'L' || rawRecord[3] != (byte)'E')
        {
            return null;
        }

        byte[]? rented = null;
        Span<byte> b = recordSize <= 4096
            ? stackalloc byte[recordSize]
            : (rented = new byte[recordSize]);
        rawRecord.CopyTo(b);

        if (!ApplyUsaFixup(b))
        {
            usaMismatch = true;
            return null;
        }

        ushort flags = BinaryPrimitives.ReadUInt16LittleEndian(b[0x16..]);
        if ((flags & 0x01) == 0)
        {
            return null;
        }

        ushort sequenceNumber = BinaryPrimitives.ReadUInt16LittleEndian(b[0x10..]);
        ushort hardLinkCount = BinaryPrimitives.ReadUInt16LittleEndian(b[0x12..]);
        ushort attrOffset = BinaryPrimitives.ReadUInt16LittleEndian(b[0x14..]);
        uint usedSize = BinaryPrimitives.ReadUInt32LittleEndian(b[0x18..]);
        ulong baseRef = BinaryPrimitives.ReadUInt64LittleEndian(b[0x20..]);
        bool isDirectory = (flags & 0x02) != 0;

        int end = (int)Math.Min(usedSize, (uint)recordSize);
        if (attrOffset < 42 || attrOffset >= end)
        {
            return null;
        }

        var record = new ParsedMftRecord
        {
            RecordNumber = recordNumber,
            SequenceNumber = sequenceNumber,
            BaseFileReference = baseRef,
            IsDirectory = isDirectory,
            HeaderHardLinkCount = hardLinkCount,
        };

        int pos = attrOffset;
        bool reachedEnd = false;
        while (pos + 4 <= end)
        {
            uint attrType = BinaryPrimitives.ReadUInt32LittleEndian(b[pos..]);
            if (attrType == AttrEndMarker)
            {
                reachedEnd = true;
                break;
            }
            if (pos + 16 > end) break;

            uint attrLength = BinaryPrimitives.ReadUInt32LittleEndian(b[(pos + 4)..]);
            if (attrLength < 16 || attrLength > (uint)(end - pos))
            {
                record.HasIncompleteAttributeRecovery = true;
                break;
            }

            int next = pos + (int)attrLength;
            byte nonResident = b[pos + 8];
            byte nameLengthChars = b[pos + 9];
            ushort nameOffset = BinaryPrimitives.ReadUInt16LittleEndian(b[(pos + 10)..]);
            ushort attrFlags = BinaryPrimitives.ReadUInt16LittleEndian(b[(pos + 12)..]);

            switch (attrType)
            {
                case AttrAttributeList:
                    // shortcut: listed extents stay uncertain until every attribute-list entry is verified after merging.
                    record.HasIncompleteAttributeRecovery = true;
                    break;
                case AttrStandardInformation when nonResident == 0:
                    ParseStandardInformation(b.Slice(pos, next - pos), record);
                    break;

                case AttrFileName when nonResident == 0:
                    ParseFileName(b.Slice(pos, next - pos), record);
                    break;

                case AttrReparsePoint when nonResident == 0:
                    ParseReparsePoint(b.Slice(pos, next - pos), record);
                    break;

                case AttrData:
                    if (!isDirectory || nameLengthChars > 0)
                    {
                        ParseDataAttribute(
                            b.Slice(pos, next - pos),
                            nonResident,
                            nameLengthChars,
                            nameOffset,
                            attrFlags,
                            bytesPerCluster,
                            record);
                    }
                    break;
            }

            pos = next;
        }
        record.HasIncompleteAttributeRecovery |= !reachedEnd;

        if (finalizeImmediately)
        {
            record.FinalizeMetrics();
        }

        _ = rented;
        return record;
    }

    /// <summary>
    /// Verifies that every 512-byte sector trailer matches the NTFS Update Sequence Number (USN),
    /// then restores the original 2-byte trailers from the Update Sequence Array (USA).
    /// Returns <c>false</c> without modifying <paramref name="record"/> when a torn/corrupt sector is detected.
    /// </summary>
    public static bool ApplyUsaFixup(Span<byte> record)
    {
        if (record.Length < 48)
        {
            return false;
        }

        ushort usaOffset = BinaryPrimitives.ReadUInt16LittleEndian(record[4..]);
        ushort usaCount = BinaryPrimitives.ReadUInt16LittleEndian(record[6..]);
        if (usaCount == 0)
        {
            return true; // Synthetic record without USA fixup array
        }

        if (usaCount < 2 || usaOffset < 42 || usaOffset + usaCount * 2 > record.Length)
        {
            return false;
        }

        byte usnLo = record[usaOffset];
        byte usnHi = record[usaOffset + 1];
        int sectors = usaCount - 1;

        // Pass 1: validate ALL sector trailers match the USN before mutating any byte
        for (int i = 1; i <= sectors; i++)
        {
            int dest = i * 512 - 2;
            if (dest + 1 >= record.Length)
            {
                return false;
            }

            if (record[dest] != usnLo || record[dest + 1] != usnHi)
            {
                return false;
            }
        }

        // Pass 2: restore original trailer bytes
        for (int i = 1; i <= sectors; i++)
        {
            int dest = i * 512 - 2;
            int src = usaOffset + i * 2;
            record[dest] = record[src];
            record[dest + 1] = record[src + 1];
        }

        return true;
    }

    /// <summary>
    /// Counts physical allocated clusters in an NTFS mapping-pairs data run stream,
    /// explicitly skipping virtual/sparse holes (<c>offSize == 0</c>).
    /// </summary>
    public static (long NonSparseClusters, bool HadAnyRun) CountNonSparseRunClusters(ReadOnlySpan<byte> runData)
    {
        long nonSparseClusters = 0L;
        bool hadAnyRun = false;
        int pos = 0;

        while (pos < runData.Length)
        {
            byte header = runData[pos++];
            if (header == 0)
            {
                break;
            }

            int lenSize = header & 0x0F;
            int offSize = header >> 4;
            if (lenSize == 0 || lenSize > 8 || offSize > 8 || pos + lenSize + offSize > runData.Length)
            {
                break;
            }

            long clusters = ReadLeUnsigned(runData.Slice(pos, lenSize));
            pos += lenSize;
            hadAnyRun = true;

            if (offSize == 0)
            {
                continue;
            }

            pos += offSize;
            if (clusters > 0)
            {
                nonSparseClusters += clusters;
            }
        }

        return (nonSparseClusters, hadAnyRun);
    }

    public static List<(long Vcn, long Lcn, long Clusters)> ParseDataRuns(ReadOnlySpan<byte> runData, long startVcn = 0)
    {
        var runs = new List<(long, long, long)>();
        long lcn = 0L;
        long vcn = startVcn;
        int pos = 0;

        while (pos < runData.Length)
        {
            byte header = runData[pos++];
            if (header == 0)
            {
                break;
            }

            int lenSize = header & 0x0F;
            int offSize = header >> 4;
            if (lenSize == 0 || lenSize > 8 || offSize > 8 || pos + lenSize + offSize > runData.Length)
            {
                break;
            }

            long clusters = ReadLeUnsigned(runData.Slice(pos, lenSize));
            pos += lenSize;

            if (offSize == 0)
            {
                vcn += clusters;
                continue;
            }

            long delta = ReadLeSigned(runData.Slice(pos, offSize));
            lcn += delta;
            pos += offSize;

            if (clusters > 0 && lcn >= 0)
            {
                runs.Add((vcn, lcn, clusters));
            }

            vcn += clusters;
        }

        return runs;
    }

    public static List<(long Vcn, long Lcn, long Clusters)> ExtractUnnamedDataRuns(ReadOnlySpan<byte> fixedUpRecord)
    {
        var runs = new List<(long, long, long)>();
        if (fixedUpRecord.Length < 48)
        {
            return runs;
        }

        ushort attrOffset = BinaryPrimitives.ReadUInt16LittleEndian(fixedUpRecord[0x14..]);
        uint usedSize = BinaryPrimitives.ReadUInt32LittleEndian(fixedUpRecord[0x18..]);
        int end = (int)Math.Min(usedSize, (uint)fixedUpRecord.Length);
        int pos = attrOffset;

        while (pos + 16 <= end)
        {
            uint attrType = BinaryPrimitives.ReadUInt32LittleEndian(fixedUpRecord[pos..]);
            if (attrType == AttrEndMarker)
            {
                break;
            }

            uint attrLength = BinaryPrimitives.ReadUInt32LittleEndian(fixedUpRecord[(pos + 4)..]);
            if (attrLength < 16 || attrLength > (uint)(end - pos))
            {
                break;
            }

            int next = pos + (int)attrLength;
            byte nonResident = fixedUpRecord[pos + 8];
            byte nameLen = fixedUpRecord[pos + 9];

            if (attrType == AttrData && nonResident != 0 && nameLen == 0 && pos + 0x22 <= next)
            {
                ushort mappingOff = BinaryPrimitives.ReadUInt16LittleEndian(fixedUpRecord[(pos + 0x20)..]);
                long startVcn = pos + 0x18 <= next
                    ? BinaryPrimitives.ReadInt64LittleEndian(fixedUpRecord[(pos + 0x10)..])
                    : 0L;
                if (mappingOff < next - pos)
                {
                    runs.AddRange(ParseDataRuns(fixedUpRecord.Slice(pos + mappingOff, next - pos - mappingOff), startVcn));
                }
            }

            pos = next;
        }

        return runs;
    }

    /// <summary>
    /// Extracts extension record numbers referencing unnamed <c>$DATA</c> from a resident or externally read
    /// <c>$ATTRIBUTE_LIST (0x20)</c> payload.
    /// </summary>
    public static void ParseAttributeListDataRecords(ReadOnlySpan<byte> attrListPayload, List<ulong> targetRecords)
    {
        int p = 0;
        while (p + 26 <= attrListPayload.Length)
        {
            ushort entryLen = BinaryPrimitives.ReadUInt16LittleEndian(attrListPayload[(p + 4)..]);
            if (entryLen < 26 || p + entryLen > attrListPayload.Length)
            {
                break;
            }

            uint type = BinaryPrimitives.ReadUInt32LittleEndian(attrListPayload[p..]);
            byte nameLen = attrListPayload[p + 6];
            if (type == AttrData && nameLen == 0)
            {
                ulong rec = BinaryPrimitives.ReadUInt64LittleEndian(attrListPayload[(p + 16)..]) & 0x0000FFFFFFFFFFFFUL;
                if (rec != 0 && !targetRecords.Contains(rec))
                {
                    targetRecords.Add(rec);
                }
            }

            p += entryLen;
        }
    }

    /// <summary>
    /// Extracts either resident <c>$ATTRIBUTE_LIST</c> bytes or non-resident data runs + dataSize
    /// from a fixed-up MFT record (for fragmented <c>$MFT</c> extent resolution).
    /// </summary>
    public static bool TryExtractAttributeList(
        ReadOnlySpan<byte> fixedUpRecord,
        out byte[]? residentBytes,
        out List<(long Vcn, long Lcn, long Clusters)>? nonResidentRuns,
        out long nonResidentDataSize)
    {
        residentBytes = null;
        nonResidentRuns = null;
        nonResidentDataSize = 0L;

        if (fixedUpRecord.Length < 48)
        {
            return false;
        }

        ushort attrOffset = BinaryPrimitives.ReadUInt16LittleEndian(fixedUpRecord[0x14..]);
        uint usedSize = BinaryPrimitives.ReadUInt32LittleEndian(fixedUpRecord[0x18..]);
        int end = (int)Math.Min(usedSize, (uint)fixedUpRecord.Length);
        int pos = attrOffset;

        while (pos + 16 <= end)
        {
            uint attrType = BinaryPrimitives.ReadUInt32LittleEndian(fixedUpRecord[pos..]);
            if (attrType == AttrEndMarker)
            {
                break;
            }

            uint attrLength = BinaryPrimitives.ReadUInt32LittleEndian(fixedUpRecord[(pos + 4)..]);
            if (attrLength < 16 || attrLength > (uint)(end - pos))
            {
                break;
            }

            int next = pos + (int)attrLength;
            if (attrType == AttrAttributeList)
            {
                byte nonResident = fixedUpRecord[pos + 8];
                if (nonResident == 0 && pos + 0x16 <= next)
                {
                    uint valLen = BinaryPrimitives.ReadUInt32LittleEndian(fixedUpRecord[(pos + 0x10)..]);
                    ushort valOff = BinaryPrimitives.ReadUInt16LittleEndian(fixedUpRecord[(pos + 0x14)..]);
                    if (valOff < next - pos)
                    {
                        int avail = (int)Math.Min(valLen, (uint)(next - pos - valOff));
                        residentBytes = fixedUpRecord.Slice(pos + valOff, avail).ToArray();
                        return true;
                    }
                }
                else if (nonResident != 0 && pos + 0x38 <= next)
                {
                    ushort mappingOff = BinaryPrimitives.ReadUInt16LittleEndian(fixedUpRecord[(pos + 0x20)..]);
                    nonResidentDataSize = BinaryPrimitives.ReadInt64LittleEndian(fixedUpRecord[(pos + 0x30)..]);
                    if (mappingOff < next - pos)
                    {
                        nonResidentRuns = ParseDataRuns(fixedUpRecord.Slice(pos + mappingOff, next - pos - mappingOff));
                        return true;
                    }
                }
            }

            pos = next;
        }

        return false;
    }

    private static void ParseStandardInformation(ReadOnlySpan<byte> attr, ParsedMftRecord record)
    {
        if (attr.Length < 0x16)
        {
            return;
        }

        ushort valueOffset = BinaryPrimitives.ReadUInt16LittleEndian(attr[0x14..]);
        if (valueOffset + 0x24 > attr.Length)
        {
            return;
        }

        ReadOnlySpan<byte> val = attr[valueOffset..];
        long mtimeFt = BinaryPrimitives.ReadInt64LittleEndian(val[0x08..]);
        long atimeFt = BinaryPrimitives.ReadInt64LittleEndian(val[0x18..]);
        uint attrs = BinaryPrimitives.ReadUInt32LittleEndian(val[0x20..]);

        record.FileAttributes |= attrs;
        long mtimeUtc = V4ScanNative.FileTimeToUtcTicks(mtimeFt);
        long atimeUtc = V4ScanNative.FileTimeToUtcTicks(atimeFt);
        if (mtimeUtc != 0)
        {
            record.MtimeUtcTicks = mtimeUtc;
        }

        if (atimeUtc != 0)
        {
            record.AtimeUtcTicks = atimeUtc;
        }
    }

    private static void ParseFileName(ReadOnlySpan<byte> attr, ParsedMftRecord record)
    {
        if (attr.Length < 0x16)
        {
            return;
        }

        ushort valueOffset = BinaryPrimitives.ReadUInt16LittleEndian(attr[0x14..]);
        if (valueOffset + 0x42 > attr.Length)
        {
            return;
        }

        ReadOnlySpan<byte> val = attr[valueOffset..];
        byte fnLenChars = val[0x40];
        byte nameSpace = val[0x41];
        int nameBytes = fnLenChars * 2;
        if (0x42 + nameBytes > val.Length || fnLenChars == 0)
        {
            return;
        }

        ulong parentRec = BinaryPrimitives.ReadUInt64LittleEndian(val[0x00..]);
        long mtimeUtc = V4ScanNative.FileTimeToUtcTicks(BinaryPrimitives.ReadInt64LittleEndian(val[0x10..]));
        long atimeUtc = V4ScanNative.FileTimeToUtcTicks(BinaryPrimitives.ReadInt64LittleEndian(val[0x20..]));
        string name = Encoding.Unicode.GetString(val.Slice(0x42, nameBytes));

        var link = new ParsedMftNameLink(parentRec, name, nameSpace, mtimeUtc, atimeUtc);
        if (nameSpace == 2)
        {
            record.DosFallbackLink ??= link;
        }
        else
        {
            ParsedMftRecord.AddDistinctLink(record.NameLinks, link);
        }
    }

    private static void ParseReparsePoint(ReadOnlySpan<byte> attr, ParsedMftRecord record)
    {
        if (attr.Length < 0x16)
        {
            return;
        }

        uint valueLen = BinaryPrimitives.ReadUInt32LittleEndian(attr[0x10..]);
        ushort valueOffset = BinaryPrimitives.ReadUInt16LittleEndian(attr[0x14..]);
        if (valueLen < 4 || valueOffset + 4 > attr.Length)
        {
            return;
        }

        uint tag = BinaryPrimitives.ReadUInt32LittleEndian(attr[valueOffset..]);
        if (tag != 0)
        {
            record.ReparseTag = tag;
            record.FileAttributes |= V4ScanNative.FILE_ATTRIBUTE_REPARSE_POINT;
        }
    }

    private static void ParseDataAttribute(
        ReadOnlySpan<byte> attr,
        byte nonResident,
        byte nameLengthChars,
        ushort nameOffset,
        ushort attrFlags,
        int bytesPerCluster,
        ParsedMftRecord record)
    {
        bool isUnnamed = nameLengthChars == 0;
        bool isWofStream = false;

        if (!isUnnamed)
        {
            int nameBytes = nameLengthChars * 2;
            if (nameLengthChars == 17 && nameOffset + nameBytes <= attr.Length)
            {
                string streamName = Encoding.Unicode.GetString(attr.Slice(nameOffset, nameBytes));
                isWofStream = string.Equals(streamName, "WofCompressedData", StringComparison.OrdinalIgnoreCase);
            }

            if (isWofStream)
            {
                record.HasWofCompressedDataStream = true;
                if (nonResident == 0 || attr.Length < 0x40)
                {
                    return;
                }

                long lowestVcn = BinaryPrimitives.ReadInt64LittleEndian(attr[0x10..]);
                ushort dataRunsOffset = BinaryPrimitives.ReadUInt16LittleEndian(attr[0x20..]);
                ushort compUnit = BinaryPrimitives.ReadUInt16LittleEndian(attr[0x22..]);
                bool isSparseOrComp = (attrFlags & (AttrFlagCompressed | AttrFlagSparse)) != 0 || compUnit > 0;

                if (lowestVcn == 0)
                {
                    long allocHdr = ClampPlausible(BinaryPrimitives.ReadInt64LittleEndian(attr[0x28..]));
                    if (isSparseOrComp && dataRunsOffset >= 0x48 && attr.Length >= 0x48)
                    {
                        allocHdr = ClampPlausible(BinaryPrimitives.ReadInt64LittleEndian(attr[0x40..]));
                    }

                    if (allocHdr > record.WofCompressedAllocatedBytes)
                    {
                        record.WofCompressedAllocatedBytes = allocHdr;
                    }
                }

                if (dataRunsOffset < attr.Length && bytesPerCluster > 0)
                {
                    var (clusters, hadRuns) = CountNonSparseRunClusters(attr[dataRunsOffset..]);
                    if (hadRuns)
                    {
                        record.HasWofDataRuns = true;
                        record.WofCompressedNonSparseRunBytes += ClampPlausible(clusters * (long)bytesPerCluster);
                    }
                }

                return;
            }

            // Other non-resident named $DATA streams (ADS, $UsnJrnl:$J, $Secure:$SDS):
            // include physical cluster allocation without altering unnamed $DATA LogicalSize.
            if (nonResident == 0 || attr.Length < 0x40)
            {
                return;
            }

            long adsLowestVcn = BinaryPrimitives.ReadInt64LittleEndian(attr[0x10..]);
            ushort adsRunsOff = BinaryPrimitives.ReadUInt16LittleEndian(attr[0x20..]);
            ushort adsCompShift = BinaryPrimitives.ReadUInt16LittleEndian(attr[0x22..]);
            bool adsSparseOrComp = (attrFlags & (AttrFlagCompressed | AttrFlagSparse)) != 0 || adsCompShift > 0;

            if (adsRunsOff < attr.Length && bytesPerCluster > 0)
            {
                var (clusters, hadRuns) = CountNonSparseRunClusters(attr[adsRunsOff..]);
                if (hadRuns)
                {
                    record.NamedDataStreamsAllocatedBytes += ClampPlausible(clusters * (long)bytesPerCluster);
                    return;
                }
            }

            if (adsLowestVcn == 0)
            {
                long adsAlloc = adsSparseOrComp && adsRunsOff >= 0x48 && attr.Length >= 0x48
                    ? ClampPlausible(BinaryPrimitives.ReadInt64LittleEndian(attr[0x40..]))
                    : ClampPlausible(BinaryPrimitives.ReadInt64LittleEndian(attr[0x28..]));
                record.NamedDataStreamsAllocatedBytes += adsAlloc;
            }

            return;
        }

        // Unnamed $DATA stream
        record.HasUnnamedData = true;
        if (nonResident == 0)
        {
            if (attr.Length < 0x16)
            {
                return;
            }

            uint valLen = BinaryPrimitives.ReadUInt32LittleEndian(attr[0x10..]);
            record.IsUnnamedDataResident = true;
            record.LogicalSize = valLen;
            return;
        }

        if (attr.Length < 0x40)
        {
            return;
        }

        long lowestVcnUnnamed = BinaryPrimitives.ReadInt64LittleEndian(attr[0x10..]);
        ushort runsOff = BinaryPrimitives.ReadUInt16LittleEndian(attr[0x20..]);
        ushort compShift = BinaryPrimitives.ReadUInt16LittleEndian(attr[0x22..]);
        bool sparseOrComp = (attrFlags & (AttrFlagCompressed | AttrFlagSparse)) != 0 || compShift > 0;

        if (sparseOrComp)
        {
            record.IsUnnamedDataSparseOrCompressed = true;
        }

        if (lowestVcnUnnamed == 0)
        {
            long dataSize = ClampPlausible(BinaryPrimitives.ReadInt64LittleEndian(attr[0x30..]));
            long allocLength = ClampPlausible(BinaryPrimitives.ReadInt64LittleEndian(attr[0x28..]));
            record.LogicalSize = dataSize;
            record.UnnamedUnsparsedAllocHeaderSize = allocLength;

            if (sparseOrComp && runsOff >= 0x48 && attr.Length >= 0x48)
            {
                record.UnnamedCompressedHeaderSize = ClampPlausible(BinaryPrimitives.ReadInt64LittleEndian(attr[0x40..]));
            }
        }

        if (runsOff < attr.Length && bytesPerCluster > 0)
        {
            var (clusters, hadRuns) = CountNonSparseRunClusters(attr[runsOff..]);
            if (hadRuns)
            {
                record.HasUnnamedDataRuns = true;
                record.UnnamedNonSparseRunBytes += ClampPlausible(clusters * (long)bytesPerCluster);
            }
        }
    }

    private static long ClampPlausible(long value)
    {
        if (value <= 0 || value > MaxPlausibleFileBytes)
        {
            return 0L;
        }

        return value;
    }

    private static long ReadLeUnsigned(ReadOnlySpan<byte> bytes)
    {
        ulong v = 0;
        for (int i = 0; i < bytes.Length; i++)
        {
            v |= (ulong)bytes[i] << (8 * i);
        }

        return unchecked((long)v);
    }

    private static long ReadLeSigned(ReadOnlySpan<byte> bytes)
    {
        ulong v = 0;
        for (int i = 0; i < bytes.Length; i++)
        {
            v |= (ulong)bytes[i] << (8 * i);
        }

        if (bytes.Length > 0 && bytes.Length < 8 && (bytes[^1] & 0x80) != 0)
        {
            v |= ~0UL << (8 * bytes.Length);
        }

        return unchecked((long)v);
    }
}
