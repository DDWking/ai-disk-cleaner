using System.Buffers.Binary;
using System.Diagnostics.CodeAnalysis;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using AiDiskCleaner.Native;

namespace AiDiskCleaner.Core.Scan;

/// <summary>
/// Metadata extracted from a Windows Shell Link (.lnk) binary file according to [MS-SHLLINK].
/// </summary>
public sealed record ParsedShellLink(
    string? TargetPath,
    string? RelativePath,
    string? WorkingDirectory,
    string? Arguments,
    string? IconLocation,
    string? Description,
    bool IsNetworkTarget);

/// <summary>
/// Pure managed binary parser for Windows Shell Link (.lnk) files.
/// Strictly bounded and zero-COM/zero-STA so hundreds of shortcuts can be inspected safely off the UI thread.
/// </summary>
public static class BinaryShellLinkParser
{
    public const int MaxLnkFileBytes = 256 * 1024;

    private const int ShellLinkHeaderSize = 0x4C;
    private const uint CpAcp = 0u;

    // LinkFlags ([MS-SHLLINK] 2.1.1)
    private const uint LinkFlagsHasLinkTargetIdList = 0x00000001u;
    private const uint LinkFlagsHasLinkInfo = 0x00000002u;
    private const uint LinkFlagsHasName = 0x00000004u;
    private const uint LinkFlagsHasRelativePath = 0x00000008u;
    private const uint LinkFlagsHasWorkingDir = 0x00000010u;
    private const uint LinkFlagsHasArguments = 0x00000020u;
    private const uint LinkFlagsHasIconLocation = 0x00000040u;
    private const uint LinkFlagsIsUnicode = 0x00000080u;
    private const uint LinkFlagsForceNoLinkInfo = 0x00000100u;

    // LinkInfoFlags ([MS-SHLLINK] 2.3)
    private const uint LinkInfoVolumeIdAndLocalBasePath = 0x00000001u;
    private const uint LinkInfoCommonNetworkRelativeLinkAndPathSuffix = 0x00000002u;

    // ExtraData signatures ([MS-SHLLINK] 2.5)
    private const uint EnvironmentVariableDataBlockSignature = 0xA0000001u;
    private const uint EnvironmentVariableDataBlockMinSize = 0x00000314u;

    private static readonly Guid ExpectedLinkClsid =
        new(0x00021401u, 0x0000, 0x0000, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46);

    [DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern int MultiByteToWideChar(
        uint codePage,
        uint dwFlags,
        byte[] lpMultiByteStr,
        int cbMultiByte,
        [Out] char[]? lpWideCharStr,
        int cchWideChar);

    /// <summary>
    /// Parses an in-memory .lnk payload according to [MS-SHLLINK] with strict bounds checking.
    /// </summary>
    public static bool TryParse(ReadOnlySpan<byte> data, [NotNullWhen(true)] out ParsedShellLink? result)
        => TryParseCore(data, lnkFilePath: null, out result);

    /// <summary>
    /// Parses already available bytes, using the supplied path only to resolve relative targets.
    /// </summary>
    public static bool TryParse(ReadOnlySpan<byte> data, string lnkPath, [NotNullWhen(true)] out ParsedShellLink? result)
        => TryParseCore(data, lnkPath, out result);

    /// <summary>Reads a bounded local shortcut without recalling cloud data or following reparse points.</summary>
    public static bool TryParseFile(string lnkPath, [NotNullWhen(true)] out ParsedShellLink? result)
        => TryParseFile(lnkPath, out result, strict: false);

    internal static bool TryParseFile(string lnkPath, [NotNullWhen(true)] out ParsedShellLink? result, bool strict)
    {
        result = null;
        try
        {
            string? parent = Path.GetDirectoryName(lnkPath);
            if (string.IsNullOrEmpty(parent)) return false;
            using var chain = ScanPathSafety.OpenDirectory(parent);
            using var handle = ScanPathSafety.OpenPinned(lnkPath, V4ScanNative.GENERIC_READ);
            ScanPathSafety.ValidateEntry(lnkPath, ScanPathSafety.InspectHandle(handle), chain.VolumeSerial, isDirectory: false);
            using var stream = new FileStream(handle, FileAccess.Read);
            long length = stream.Length;
            if (length < ShellLinkHeaderSize || length > MaxLnkFileBytes) return false;

            byte[] buffer = new byte[(int)length];
            int totalRead = 0;
            while (totalRead < buffer.Length)
            {
                int read = stream.Read(buffer, totalRead, buffer.Length - totalRead);
                if (read == 0) return false;
                totalRead += read;
            }

            return TryParseCore(buffer.AsSpan(0, totalRead), lnkPath, out result);
        }
        catch (Exception ex) when (!strict && (ex is IOException or UnauthorizedAccessException or ArgumentException))
        {
            return false;
        }
    }

    private static bool TryParseCore(
        ReadOnlySpan<byte> data,
        string? lnkFilePath,
        [NotNullWhen(true)] out ParsedShellLink? result)
    {
        result = null;

        if (data.Length < ShellLinkHeaderSize || data.Length > MaxLnkFileBytes)
        {
            return false;
        }

        uint headerSize = BinaryPrimitives.ReadUInt32LittleEndian(data.Slice(0x00, 4));
        if (headerSize != ShellLinkHeaderSize)
        {
            return false;
        }

        var linkClsid = new Guid(data.Slice(0x04, 16));
        if (linkClsid != ExpectedLinkClsid)
        {
            return false;
        }

        uint linkFlags = BinaryPrimitives.ReadUInt32LittleEndian(data.Slice(0x14, 4));
        int offset = ShellLinkHeaderSize;

        // 1. Optional LinkTargetIDList
        if ((linkFlags & LinkFlagsHasLinkTargetIdList) != 0)
        {
            if (offset + 2 > data.Length)
            {
                return false;
            }

            ushort idListSize = BinaryPrimitives.ReadUInt16LittleEndian(data.Slice(offset, 2));
            offset += 2;
            if (idListSize > data.Length - offset)
            {
                return false;
            }

            offset += idListSize;
        }

        // 2. Optional LinkInfo
        string? targetPath = null;
        bool isNetworkTarget = false;

        if ((linkFlags & LinkFlagsHasLinkInfo) != 0)
        {
            if (offset + 4 > data.Length)
            {
                return false;
            }

            uint linkInfoSize = BinaryPrimitives.ReadUInt32LittleEndian(data.Slice(offset, 4));
            if (linkInfoSize < 0x1Cu || linkInfoSize > (uint)(data.Length - offset))
            {
                return false;
            }

            ReadOnlySpan<byte> linkInfo = data.Slice(offset, (int)linkInfoSize);
            offset += (int)linkInfoSize;

            uint linkInfoHeaderSize = BinaryPrimitives.ReadUInt32LittleEndian(linkInfo.Slice(0x04, 4));
            if (linkInfoHeaderSize < 0x1Cu || linkInfoHeaderSize > linkInfoSize)
            {
                return false;
            }

            uint linkInfoFlags = BinaryPrimitives.ReadUInt32LittleEndian(linkInfo.Slice(0x08, 4));
            uint localBasePathOffset = BinaryPrimitives.ReadUInt32LittleEndian(linkInfo.Slice(0x10, 4));
            uint commonNetRelLinkOffset = BinaryPrimitives.ReadUInt32LittleEndian(linkInfo.Slice(0x14, 4));
            uint commonPathSuffixOffset = BinaryPrimitives.ReadUInt32LittleEndian(linkInfo.Slice(0x18, 4));

            uint localBasePathOffsetUnicode = 0;
            uint commonPathSuffixOffsetUnicode = 0;
            if (linkInfoHeaderSize >= 0x24u)
            {
                localBasePathOffsetUnicode = BinaryPrimitives.ReadUInt32LittleEndian(linkInfo.Slice(0x1C, 4));
                commonPathSuffixOffsetUnicode = BinaryPrimitives.ReadUInt32LittleEndian(linkInfo.Slice(0x20, 4));
            }

            bool hasLocalBasePathFlag = (linkInfoFlags & LinkInfoVolumeIdAndLocalBasePath) != 0;
            bool hasCommonNetRelLinkFlag = (linkInfoFlags & LinkInfoCommonNetworkRelativeLinkAndPathSuffix) != 0;

            string? commonPathSuffix = null;
            if (commonPathSuffixOffsetUnicode != 0 && commonPathSuffixOffsetUnicode < linkInfoSize)
            {
                commonPathSuffix = ReadNullTerminatedUnicode(linkInfo, (int)commonPathSuffixOffsetUnicode);
            }
            else if (commonPathSuffixOffset != 0 && commonPathSuffixOffset < linkInfoSize)
            {
                commonPathSuffix = ReadNullTerminatedAnsi(linkInfo, (int)commonPathSuffixOffset);
            }

            if (hasLocalBasePathFlag)
            {
                string? localBasePath = null;
                if (localBasePathOffsetUnicode != 0 && localBasePathOffsetUnicode < linkInfoSize)
                {
                    localBasePath = ReadNullTerminatedUnicode(linkInfo, (int)localBasePathOffsetUnicode);
                }
                else if (localBasePathOffset != 0 && localBasePathOffset < linkInfoSize)
                {
                    localBasePath = ReadNullTerminatedAnsi(linkInfo, (int)localBasePathOffset);
                }

                if ((linkFlags & LinkFlagsForceNoLinkInfo) == 0)
                {
                    targetPath = CombineLinkPaths(localBasePath, commonPathSuffix);
                }
            }

            if (hasCommonNetRelLinkFlag && string.IsNullOrEmpty(targetPath))
            {
                isNetworkTarget = true;
                if ((linkFlags & LinkFlagsForceNoLinkInfo) == 0 &&
                    commonNetRelLinkOffset != 0 &&
                    commonNetRelLinkOffset <= linkInfoSize - 0x14u)
                {
                    string? netName = TryReadCommonNetworkShare(linkInfo.Slice((int)commonNetRelLinkOffset));
                    targetPath = CombineLinkPaths(netName, commonPathSuffix);
                }
            }
        }

        // 3. Optional StringData (strict MS-SHLLINK flag order)
        bool isUnicode = (linkFlags & LinkFlagsIsUnicode) != 0;
        string? description = null;
        string? relativePath = null;
        string? workingDirectory = null;
        string? arguments = null;
        string? iconLocation = null;

        if ((linkFlags & LinkFlagsHasName) != 0 &&
            !TryReadStringData(data, ref offset, isUnicode, out description))
        {
            return false;
        }

        if ((linkFlags & LinkFlagsHasRelativePath) != 0 &&
            !TryReadStringData(data, ref offset, isUnicode, out relativePath))
        {
            return false;
        }

        if ((linkFlags & LinkFlagsHasWorkingDir) != 0 &&
            !TryReadStringData(data, ref offset, isUnicode, out workingDirectory))
        {
            return false;
        }

        if ((linkFlags & LinkFlagsHasArguments) != 0 &&
            !TryReadStringData(data, ref offset, isUnicode, out arguments))
        {
            return false;
        }

        if ((linkFlags & LinkFlagsHasIconLocation) != 0 &&
            !TryReadStringData(data, ref offset, isUnicode, out iconLocation))
        {
            return false;
        }

        // 4. Optional ExtraData blocks (stop when blockSize < 4)
        string? envFallbackTarget = null;
        while (offset + 4 <= data.Length)
        {
            uint blockSize = BinaryPrimitives.ReadUInt32LittleEndian(data.Slice(offset, 4));
            if (blockSize < 4u)
            {
                break;
            }

            if (blockSize < 8u || blockSize > (uint)(data.Length - offset))
            {
                return false;
            }

            uint signature = BinaryPrimitives.ReadUInt32LittleEndian(data.Slice(offset + 4, 4));
            if (signature == EnvironmentVariableDataBlockSignature &&
                blockSize >= EnvironmentVariableDataBlockMinSize)
            {
                ReadOnlySpan<byte> block = data.Slice(offset, (int)blockSize);
                string? unicodeEnvTarget = ReadNullTerminatedUnicode(block.Slice(268, 520), 0);
                string? ansiEnvTarget = ReadNullTerminatedAnsi(block.Slice(8, 260), 0);
                string? rawEnvTarget = !string.IsNullOrWhiteSpace(unicodeEnvTarget)
                    ? unicodeEnvTarget
                    : ansiEnvTarget;

                if (!string.IsNullOrWhiteSpace(rawEnvTarget))
                {
                    envFallbackTarget = Environment.ExpandEnvironmentVariables(rawEnvTarget.Trim());
                }
            }

            offset += (int)blockSize;
        }

        if (string.IsNullOrWhiteSpace(targetPath) && !string.IsNullOrWhiteSpace(envFallbackTarget))
        {
            targetPath = envFallbackTarget;
        }

        if (string.IsNullOrWhiteSpace(targetPath) &&
            !string.IsNullOrWhiteSpace(relativePath) &&
            !string.IsNullOrWhiteSpace(lnkFilePath))
        {
            targetPath = TryResolveRelativePath(lnkFilePath, relativePath);
        }

        if (!string.IsNullOrWhiteSpace(targetPath) &&
            targetPath.StartsWith(@"\\", StringComparison.Ordinal))
        {
            isNetworkTarget = true;
        }

        result = new ParsedShellLink(
            TargetPath: string.IsNullOrWhiteSpace(targetPath) ? null : targetPath,
            RelativePath: relativePath,
            WorkingDirectory: workingDirectory,
            Arguments: arguments,
            IconLocation: iconLocation,
            Description: description,
            IsNetworkTarget: isNetworkTarget);
        return true;
    }

    private static string? TryReadCommonNetworkShare(ReadOnlySpan<byte> netLink)
    {
        if (netLink.Length < 0x14)
        {
            return null;
        }

        uint netSize = BinaryPrimitives.ReadUInt32LittleEndian(netLink.Slice(0x00, 4));
        if (netSize < 0x14u || netSize > (uint)netLink.Length)
        {
            return null;
        }

        ReadOnlySpan<byte> slice = netLink[..(int)netSize];
        uint netNameOffset = BinaryPrimitives.ReadUInt32LittleEndian(slice.Slice(0x08, 4));
        if (netNameOffset > 0x14u && netSize >= 0x18u)
        {
            uint netNameOffsetUnicode = BinaryPrimitives.ReadUInt32LittleEndian(slice.Slice(0x14, 4));
            if (netNameOffsetUnicode != 0 && netNameOffsetUnicode < netSize)
            {
                return ReadNullTerminatedUnicode(slice, (int)netNameOffsetUnicode);
            }
        }

        if (netNameOffset != 0 && netNameOffset < netSize)
        {
            return ReadNullTerminatedAnsi(slice, (int)netNameOffset);
        }

        return null;
    }

    private static string? CombineLinkPaths(string? basePath, string? suffix)
    {
        if (string.IsNullOrWhiteSpace(basePath))
        {
            return string.IsNullOrWhiteSpace(suffix) ? null : suffix;
        }

        if (string.IsNullOrWhiteSpace(suffix))
        {
            return basePath;
        }

        string trimmedBase = basePath.TrimEnd('\\');
        string trimmedSuffix = suffix.TrimStart('\\');
        return trimmedSuffix.Length == 0
            ? basePath
            : $"{trimmedBase}\\{trimmedSuffix}";
    }

    private static bool TryReadStringData(
        ReadOnlySpan<byte> data,
        ref int offset,
        bool isUnicode,
        out string? value)
    {
        value = null;
        if (offset + 2 > data.Length)
        {
            return false;
        }

        ushort charCount = BinaryPrimitives.ReadUInt16LittleEndian(data.Slice(offset, 2));
        offset += 2;
        int byteCount = isUnicode ? charCount * 2 : charCount;
        if (byteCount > data.Length - offset)
        {
            return false;
        }

        if (byteCount > 0)
        {
            ReadOnlySpan<byte> strBytes = data.Slice(offset, byteCount);
            string decoded = isUnicode
                ? Encoding.Unicode.GetString(strBytes)
                : DecodeAnsi(strBytes);
            decoded = decoded.TrimEnd('\0');
            value = string.IsNullOrEmpty(decoded) ? null : decoded;
        }

        offset += byteCount;
        return true;
    }

    private static string? ReadNullTerminatedAnsi(ReadOnlySpan<byte> span, int offset)
    {
        if (offset < 0 || offset >= span.Length)
        {
            return null;
        }

        ReadOnlySpan<byte> slice = span[offset..];
        int nul = slice.IndexOf((byte)0);
        ReadOnlySpan<byte> text = nul >= 0 ? slice[..nul] : slice;
        if (text.IsEmpty)
        {
            return null;
        }

        string decoded = DecodeAnsi(text);
        return string.IsNullOrEmpty(decoded) ? null : decoded;
    }

    private static string? ReadNullTerminatedUnicode(ReadOnlySpan<byte> span, int offset)
    {
        if (offset < 0 || offset + 1 >= span.Length)
        {
            return null;
        }

        ReadOnlySpan<byte> slice = span[offset..];
        int byteLength = 0;
        while (byteLength + 1 < slice.Length)
        {
            if (slice[byteLength] == 0 && slice[byteLength + 1] == 0)
            {
                break;
            }

            byteLength += 2;
        }

        if (byteLength <= 0)
        {
            return null;
        }

        string decoded = Encoding.Unicode.GetString(slice[..byteLength]);
        return string.IsNullOrEmpty(decoded) ? null : decoded;
    }

    private static string DecodeAnsi(ReadOnlySpan<byte> bytes)
    {
        if (bytes.IsEmpty)
        {
            return string.Empty;
        }

        bool allAscii = true;
        for (int i = 0; i < bytes.Length; i++)
        {
            if (bytes[i] >= 0x80)
            {
                allAscii = false;
                break;
            }
        }

        if (allAscii)
        {
            return Encoding.ASCII.GetString(bytes);
        }

        if (OperatingSystem.IsWindows())
        {
            byte[] raw = bytes.ToArray();
            int charCount = MultiByteToWideChar(CpAcp, 0u, raw, raw.Length, null, 0);
            if (charCount > 0)
            {
                char[] chars = new char[charCount];
                int written = MultiByteToWideChar(CpAcp, 0u, raw, raw.Length, chars, chars.Length);
                if (written > 0)
                {
                    return new string(chars, 0, written);
                }
            }
        }

        return Encoding.Latin1.GetString(bytes);
    }

    private static string? TryResolveRelativePath(string lnkFilePath, string relativePath)
    {
        try
        {
            string? lnkDir = Path.GetDirectoryName(lnkFilePath);
            if (string.IsNullOrWhiteSpace(lnkDir))
            {
                return null;
            }

            string trimmedRel = relativePath.Trim();
            if (trimmedRel.Length == 0 || trimmedRel.IndexOfAny(Path.GetInvalidPathChars()) >= 0)
            {
                return null;
            }

            string combined = Path.Combine(lnkDir, trimmedRel);
            return Path.GetFullPath(combined);
        }
        catch
        {
            return null;
        }
    }
}
