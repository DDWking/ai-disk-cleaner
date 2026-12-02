using System.Text;

namespace AiDiskCleaner.Core.Firewall;

/// <summary>
/// Result of decoding raw file bytes through the DP2 charset and binary-gate pipeline.
/// </summary>
public readonly record struct CharsetDecodeResult(
    bool IsText,
    string Text,
    string DetectedEncoding);

/// <summary>
/// DP2 charset detector &amp; binary gate:
/// BOM check -&gt; 4 KB null-byte &amp; control-char binary gate (with BOM-less UTF-16LE heuristic)
/// -&gt; strict UTF-8 -&gt; GB18030 fallback.
/// </summary>
public static class CharsetDecoder
{
    private const int BinaryProbeBytes = 4096;
    private const double MaxControlCharRatio = 0.10;
    private const double MinUtf16AlternatingNullRatio = 0.30;
    private const double MaxReplacementRatio = 0.15;

    private static readonly UTF8Encoding StrictUtf8 = new(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: true);
    private static readonly UnicodeEncoding StrictUtf16Le = new(bigEndian: false, byteOrderMark: false, throwOnInvalidBytes: true);
    private static readonly UnicodeEncoding StrictUtf16Be = new(bigEndian: true, byteOrderMark: false, throwOnInvalidBytes: true);
    private static readonly Encoding StrictGb18030;
    private static readonly Encoding LenientGb18030;

    static CharsetDecoder()
    {
        Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
        StrictGb18030 = Encoding.GetEncoding(
            "GB18030",
            EncoderFallback.ExceptionFallback,
            DecoderFallback.ExceptionFallback);
        LenientGb18030 = Encoding.GetEncoding("GB18030");
    }

    /// <summary>
    /// Decodes a byte buffer using BOM detection, binary gating, strict UTF-8, and GB18030 fallback.
    /// </summary>
    public static CharsetDecodeResult Decode(
        ReadOnlySpan<byte> bytes,
        bool allowTruncatedTrailingSequence = false)
    {
        if (bytes.IsEmpty)
        {
            return new CharsetDecodeResult(true, string.Empty, "utf-8");
        }

        // 1. BOM detection
        if (bytes.Length >= 3 && bytes[0] == 0xEF && bytes[1] == 0xBB && bytes[2] == 0xBF)
        {
            return DecodeUtf8OrFallback(bytes[3..], "UTF-8-BOM", allowTruncatedTrailingSequence);
        }

        if (bytes.Length >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE)
        {
            return DecodeUtf16(bytes[2..], StrictUtf16Le, "UTF-16LE", allowTruncatedTrailingSequence);
        }

        if (bytes.Length >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF)
        {
            return DecodeUtf16(bytes[2..], StrictUtf16Be, "UTF-16BE", allowTruncatedTrailingSequence);
        }

        // 2. Null-byte / control-char binary gate on first 4 KB
        int probeLen = Math.Min(bytes.Length, BinaryProbeBytes);
        var probe = bytes[..probeLen];

        int totalNulls = 0;
        int evenNulls = 0;
        int oddNulls = 0;
        int controlChars = 0;

        for (int i = 0; i < probe.Length; i++)
        {
            byte b = probe[i];
            if (b == 0x00)
            {
                totalNulls++;
                if ((i & 1) == 0)
                {
                    evenNulls++;
                }
                else
                {
                    oddNulls++;
                }

                continue;
            }

            if (b < 0x20 && b != (byte)'\r' && b != (byte)'\n' && b != (byte)'\t')
            {
                controlChars++;
            }
        }

        int pairs = probe.Length / 2;
        if (pairs >= 4 &&
            (double)oddNulls / pairs > MinUtf16AlternatingNullRatio &&
            (double)evenNulls / pairs < 0.05)
        {
            return DecodeUtf16(bytes, StrictUtf16Le, "UTF-16LE", allowTruncatedTrailingSequence);
        }

        if (totalNulls > 0 || (double)controlChars / probe.Length > MaxControlCharRatio)
        {
            return new CharsetDecodeResult(false, string.Empty, "binary");
        }

        // 3. Strict UTF-8 -> GB18030 fallback
        return DecodeUtf8OrFallback(bytes, "UTF-8", allowTruncatedTrailingSequence);
    }

    /// <summary>
    /// Extracts printable ASCII and UTF-16LE strings from binary installer manifests such as unins*.dat.
    /// </summary>
    public static IReadOnlyList<string> ExtractPrintableStrings(
        ReadOnlySpan<byte> bytes,
        int minRunLength = 5,
        int maxStrings = 20)
    {
        if (bytes.IsEmpty || minRunLength < 1 || maxStrings <= 0)
        {
            return Array.Empty<string>();
        }

        var results = new List<string>(Math.Min(maxStrings, 20));
        var seen = new HashSet<string>(StringComparer.Ordinal);
        var sb = new StringBuilder(64);

        // Pass 1: ASCII printable runs
        for (int i = 0; i < bytes.Length && results.Count < maxStrings; i++)
        {
            byte b = bytes[i];
            if (b is >= 0x20 and <= 0x7E)
            {
                sb.Append((char)b);
            }
            else
            {
                FlushPrintable(sb, minRunLength, maxStrings, results, seen);
            }
        }

        FlushPrintable(sb, minRunLength, maxStrings, results, seen);

        // Pass 2: UTF-16LE printable ASCII runs (common in Inno Setup unins*.dat)
        for (int i = 0; i + 1 < bytes.Length && results.Count < maxStrings; i += 2)
        {
            byte lo = bytes[i];
            byte hi = bytes[i + 1];
            if (hi == 0x00 && lo is >= 0x20 and <= 0x7E)
            {
                sb.Append((char)lo);
            }
            else
            {
                FlushPrintable(sb, minRunLength, maxStrings, results, seen);
            }
        }

        FlushPrintable(sb, minRunLength, maxStrings, results, seen);
        return results;
    }

    private static void FlushPrintable(
        StringBuilder sb,
        int minRunLength,
        int maxStrings,
        List<string> results,
        HashSet<string> seen)
    {
        if (sb.Length >= minRunLength && results.Count < maxStrings)
        {
            var s = sb.ToString().Trim();
            if (s.Length >= minRunLength && seen.Add(s))
            {
                results.Add(s);
            }
        }

        sb.Clear();
    }

    private static CharsetDecodeResult DecodeUtf16(
        ReadOnlySpan<byte> payload,
        UnicodeEncoding encoding,
        string encodingName,
        bool allowTruncatedTrailingSequence)
    {
        var slice = payload;
        if (allowTruncatedTrailingSequence && (slice.Length & 1) != 0)
        {
            slice = slice[..^1];
        }

        if (slice.IsEmpty)
        {
            return new CharsetDecodeResult(true, string.Empty, encodingName);
        }

        try
        {
            var text = encoding.GetString(slice);
            if (HasExcessiveControlChars(text))
            {
                return new CharsetDecodeResult(false, string.Empty, "binary");
            }

            return new CharsetDecodeResult(true, text, encodingName);
        }
        catch (DecoderFallbackException)
        {
            return new CharsetDecodeResult(false, string.Empty, "binary");
        }
    }

    private static CharsetDecodeResult DecodeUtf8OrFallback(
        ReadOnlySpan<byte> payload,
        string utf8Label,
        bool allowTruncatedTrailingSequence)
    {
        var utf8Slice = allowTruncatedTrailingSequence
            ? TrimTrailingIncompleteUtf8(payload)
            : payload;

        try
        {
            var text = StrictUtf8.GetString(utf8Slice);
            if (HasExcessiveControlChars(text))
            {
                return new CharsetDecodeResult(false, string.Empty, "binary");
            }

            return new CharsetDecodeResult(true, text, utf8Label);
        }
        catch (DecoderFallbackException)
        {
            // Fallback to GB18030
            try
            {
                var gbText = StrictGb18030.GetString(payload);
                if (HasExcessiveControlChars(gbText))
                {
                    return new CharsetDecodeResult(false, string.Empty, "binary");
                }

                return new CharsetDecodeResult(true, gbText, "GB18030");
            }
            catch (DecoderFallbackException)
            {
                var lenientText = LenientGb18030.GetString(payload);
                if (lenientText.Length == 0)
                {
                    return new CharsetDecodeResult(true, string.Empty, "GB18030");
                }

                int replacements = 0;
                foreach (char c in lenientText)
                {
                    if (c == '\uFFFD')
                    {
                        replacements++;
                    }
                }

                if ((double)replacements / lenientText.Length > MaxReplacementRatio ||
                    HasExcessiveControlChars(lenientText))
                {
                    return new CharsetDecodeResult(false, string.Empty, "binary");
                }

                return new CharsetDecodeResult(true, lenientText.Replace('\uFFFD', ' '), "GB18030");
            }
        }
    }

    private static ReadOnlySpan<byte> TrimTrailingIncompleteUtf8(ReadOnlySpan<byte> bytes)
    {
        if (bytes.IsEmpty)
        {
            return bytes;
        }

        int len = bytes.Length;
        int checkStart = Math.Max(0, len - 3);

        // Find the last UTF-8 leading byte in the trailing 3 bytes and verify whether it has enough continuation bytes.
        for (int i = len - 1; i >= checkStart; i--)
        {
            byte b = bytes[i];
            if (b < 0x80)
            {
                return bytes;
            }

            if ((b & 0xC0) == 0xC0)
            {
                int expectedBytes = b switch
                {
                    >= 0xF0 => 4,
                    >= 0xE0 => 3,
                    >= 0xC2 => 2,
                    _ => 1,
                };

                int available = len - i;
                return available < expectedBytes ? bytes[..i] : bytes;
            }
        }

        return bytes;
    }

    private static bool HasExcessiveControlChars(string text)
    {
        if (text.Length == 0)
        {
            return false;
        }

        int bad = 0;
        foreach (char c in text)
        {
            if (c == '\0')
            {
                return true;
            }

            if (c < 0x20 && c != '\r' && c != '\n' && c != '\t')
            {
                bad++;
            }
        }

        return (double)bad / text.Length > MaxControlCharRatio;
    }
}
