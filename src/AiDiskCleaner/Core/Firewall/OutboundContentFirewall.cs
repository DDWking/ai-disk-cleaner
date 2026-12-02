using System.Buffers.Binary;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Text;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.Core.Firewall;

/// <summary>
/// DP2 Outbound Content Firewall &amp; 5-Tier Sampler implementing strict Tier 4 &gt; Tier 3 &gt; Tier 2 &gt; Tier 1 &gt; Tier 0
/// precedence, Win32 pre-open cloud/reparse/TOCTOU gates, GB18030/UTF-8 decoding, PII/secret scrubbing,
/// and nonce-isolated prompt-injection defense.
/// </summary>
public sealed class OutboundContentFirewall : IV4ContentSampler
{
    private const int MagicReadBytes = 4096;
    private const int Tier2PerFileReadBytes = 4096;
    private const int Tier2TotalRawBudgetBytes = 12 * 1024;
    private const int Tier2MaxManifestFiles = 8;
    private const long Tier2RegularManifestMaxBytes = 128 * 1024;
    private const long Tier2SquirrelLogMaxBytes = 512 * 1024;
    private const int Tier3MaxStratifiedFiles = 3;
    private const int Tier3WindowBytes = 4096;
    private const int Tier3MaxLinesPerSide = 30;
    private const int Tier3MaxZipEntries = 20;
    private const int MaxSanitizedInnerChars = 7800;
    private const int Tier3WalkMaxDepth = 2;
    private const int Tier3WalkMaxFiles = 1000;

    private static readonly byte[] SqliteMagic = "SQLite format 3\0"u8.ToArray();
    private static readonly byte[] VhdxMagic = "vhdxfile"u8.ToArray();
    private static readonly byte[] GgufMagic = "GGUF"u8.ToArray();
    private static readonly byte[] ParquetMagic = "PAR1"u8.ToArray();
    private static readonly byte[] SevenZipMagic = [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C];
    private static readonly byte[] LnkClsid =
    [
        0x4C, 0x00, 0x00, 0x00,
        0x01, 0x14, 0x02, 0x00,
        0x00, 0x00, 0x00, 0x00,
        0xC0, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x46,
    ];

    private readonly Func<string, uint>? _getFileAttributesOverride;

    public string Name => "OutboundContentFirewall";

    public string DisplayName => "DP2 Outbound Content Firewall & 5-Tier Sampler";

    public OutboundContentFirewall() : this(null)
    {
    }

    public OutboundContentFirewall(Func<string, uint>? getFileAttributesOverride)
    {
        _getFileAttributesOverride = getFileAttributesOverride;
    }

    public ContentInspectionTier ClassifyPath(string fullPath)
        => PathTierClassifier.ClassifyPath(fullPath);

    public string SanitizeOutbound(string rawText, string sessionNonce)
        => OutboundSanitizer.SanitizeOutbound(rawText, sessionNonce, out _);

    public bool AssertLooksClean(string text)
        => OutboundSanitizer.AssertLooksClean(text);

    public Task<ContentSampleResult> SamplePathAsync(
        string canonicalPath,
        ContentInspectionTier requestedMaxTier,
        string sessionNonce,
        CancellationToken ct)
        => SamplePathAsync(canonicalPath, requestedMaxTier, sessionNonce, ct, static _ => true);

    public Task<ContentSampleResult> SamplePathAsync(
        string canonicalPath,
        ContentInspectionTier requestedMaxTier,
        string sessionNonce,
        CancellationToken ct,
        Func<string, bool> allowPath)
    {
        ArgumentNullException.ThrowIfNull(allowPath);
        if (ct.IsCancellationRequested)
        {
            return Task.FromCanceled<ContentSampleResult>(ct);
        }

        try
        {
            // Gate 1: Reject empty / UNC / '..' traversal and normalize path cleanly.
            if (!PathTierClassifier.TryValidateAndNormalizeLocalPath(canonicalPath, out var normalizedPath, out var invalidCode))
            {
                return Task.FromResult(BuildBlockedResult(
                    canonicalPath?.Trim() ?? string.Empty,
                    ContentInspectionTier.Tier0MetadataOnly,
                    wasBlockedByTier4: false,
                    invalidCode ?? "ERR_INVALID_PATH",
                    "[ERR_INVALID_PATH]",
                    sessionNonce));
            }

            if (!allowPath(normalizedPath))
            {
                return Task.FromResult(BuildBlockedResult(normalizedPath, ContentInspectionTier.Tier0MetadataOnly,
                    false, "ERR_OUT_OF_SCOPE", "[ERR_OUT_OF_SCOPE]", sessionNonce));
            }

            // Gate 2: Run ClassifyPath FIRST before touching the filesystem or opening any stream.
            var classifiedTier = PathTierClassifier.ClassifyPath(normalizedPath);
            if (classifiedTier == ContentInspectionTier.Tier4HardDeny)
            {
                return Task.FromResult(new ContentSampleResult(
                    CanonicalPath: normalizedPath,
                    EffectiveTier: ContentInspectionTier.Tier4HardDeny,
                    WasBlockedByTier4: true,
                    ErrorCode: "ERR_TIER4_HARD_DENY",
                    DetectedEncoding: "none",
                    SanitizedEnvelopeText: OutboundSanitizer.SanitizeOutbound("[TIER4_HARD_DENY]", sessionNonce, out _),
                    RedactedTokenCount: 0,
                    SampledFiles: Array.Empty<string>()));
            }

            // Gate 3: Check Win32 attributes (or test override) & ancestor reparse-point escape defense.
            if (!SafeNativeFileReader.ProbePathSafety(normalizedPath, _getFileAttributesOverride, out uint targetAttrs, out var safetyError))
            {
                return Task.FromResult(BuildBlockedResult(
                    normalizedPath,
                    ContentInspectionTier.Tier0MetadataOnly,
                    wasBlockedByTier4: false,
                    safetyError ?? "ERR_PROBE_FAILED",
                    $"[{safetyError ?? "ERR_PROBE_FAILED"}]",
                    sessionNonce));
            }

            bool isDirectory = (targetAttrs & SafeNativeFileReader.FileAttributeDirectory) != 0;

            // Tier 0 requested (or invalid Tier 4 requested): metadata-only, 0 bytes read.
            if (requestedMaxTier == ContentInspectionTier.Tier0MetadataOnly ||
                requestedMaxTier == ContentInspectionTier.Tier4HardDeny)
            {
                return Task.FromResult(SampleMetadataOnly(normalizedPath, isDirectory, sessionNonce));
            }

            if (isDirectory)
            {
                return Task.FromResult(SampleDirectory(normalizedPath, requestedMaxTier, sessionNonce, ct, allowPath));
            }

            return Task.FromResult(SampleSingleFile(normalizedPath, classifiedTier, requestedMaxTier, sessionNonce));
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested)
        {
            return Task.FromCanceled<ContentSampleResult>(ct);
        }
    }

    private ContentSampleResult SampleMetadataOnly(string normalizedPath, bool isDirectory, string sessionNonce)
    {
        var summary = BuildFileOrDirMetadataSummary(normalizedPath, isDirectory);
        return FinalizeSample(
            normalizedPath,
            ContentInspectionTier.Tier0MetadataOnly,
            errorCode: null,
            detectedEncoding: "none",
            rawInnerText: summary,
            sampledFiles: Array.Empty<string>(),
            sessionNonce: sessionNonce);
    }

    private ContentSampleResult SampleSingleFile(
        string normalizedPath,
        ContentInspectionTier classifiedTier,
        ContentInspectionTier requestedMaxTier,
        string sessionNonce)
    {
        var sanitizedFileName = OutboundSanitizer.SanitizeInner(Path.GetFileName(normalizedPath), out _);

        if (classifiedTier == ContentInspectionTier.Tier0MetadataOnly)
        {
            return SampleMetadataOnly(normalizedPath, isDirectory: false, sessionNonce);
        }

        // Tier 1 requested, or path classified as binary header target
        if (requestedMaxTier == ContentInspectionTier.Tier1HeaderMagic ||
            classifiedTier == ContentInspectionTier.Tier1HeaderMagic)
        {
            var (ok, magicLine, errorCode) = ReadSingleFileHeaderMagic(normalizedPath);
            if (!ok)
            {
                return BuildBlockedResult(
                    normalizedPath,
                    ContentInspectionTier.Tier1HeaderMagic,
                    wasBlockedByTier4: string.Equals(errorCode, "ERR_TIER4_HARD_DENY", StringComparison.Ordinal),
                    errorCode ?? "ERR_OPEN_FAILED",
                    $"[{errorCode ?? "ERR_OPEN_FAILED"}]",
                    sessionNonce);
            }

            return FinalizeSample(
                normalizedPath,
                ContentInspectionTier.Tier1HeaderMagic,
                errorCode: null,
                detectedEncoding: "binary/header",
                rawInnerText: magicLine,
                sampledFiles: [sanitizedFileName],
                sessionNonce: sessionNonce);
        }

        bool isManifest = PathTierClassifier.IsTier2Manifest(normalizedPath);
        if (requestedMaxTier == ContentInspectionTier.Tier2SelectiveCensus)
        {
            if (!isManifest)
            {
                return FinalizeSample(
                    normalizedPath,
                    ContentInspectionTier.Tier0MetadataOnly,
                    errorCode: null,
                    detectedEncoding: "none",
                    rawInnerText: BuildFileOrDirMetadataSummary(normalizedPath, isDirectory: false) + " note=non_manifest_skipped_at_tier2",
                    sampledFiles: Array.Empty<string>(),
                    sessionNonce: sessionNonce);
            }

            var (ok, text, encoding, _, err) = ReadManifestFile(normalizedPath, Tier2PerFileReadBytes);
            if (!ok)
            {
                return BuildBlockedResult(
                    normalizedPath,
                    ContentInspectionTier.Tier2SelectiveCensus,
                    wasBlockedByTier4: string.Equals(err, "ERR_TIER4_HARD_DENY", StringComparison.Ordinal),
                    err ?? "ERR_OPEN_FAILED",
                    $"[{err ?? "ERR_OPEN_FAILED"}]",
                    sessionNonce);
            }

            return FinalizeSample(
                normalizedPath,
                ContentInspectionTier.Tier2SelectiveCensus,
                errorCode: null,
                detectedEncoding: encoding,
                rawInnerText: $"[{sanitizedFileName}]\n{text}",
                sampledFiles: [sanitizedFileName],
                sessionNonce: sessionNonce);
        }

        if (isManifest || classifiedTier == ContentInspectionTier.Tier2SelectiveCensus)
        {
            var (ok, text, encoding, _, err) = ReadManifestFile(normalizedPath, Tier2PerFileReadBytes);
            if (!ok)
            {
                return BuildBlockedResult(
                    normalizedPath,
                    ContentInspectionTier.Tier2SelectiveCensus,
                    wasBlockedByTier4: string.Equals(err, "ERR_TIER4_HARD_DENY", StringComparison.Ordinal),
                    err ?? "ERR_OPEN_FAILED",
                    $"[{err ?? "ERR_OPEN_FAILED"}]",
                    sessionNonce);
            }

            return FinalizeSample(
                normalizedPath,
                ContentInspectionTier.Tier2SelectiveCensus,
                errorCode: null,
                detectedEncoding: encoding,
                rawInnerText: $"[{sanitizedFileName}]\n{text}",
                sampledFiles: [sanitizedFileName],
                sessionNonce: sessionNonce);
        }

        if (IsZipPath(normalizedPath))
        {
            var (ok, zipText, err) = ReadZipCentralDirectory(normalizedPath);
            if (!ok)
            {
                return BuildBlockedResult(
                    normalizedPath,
                    ContentInspectionTier.Tier3StratifiedSample,
                    wasBlockedByTier4: string.Equals(err, "ERR_TIER4_HARD_DENY", StringComparison.Ordinal),
                    err ?? "ERR_OPEN_FAILED",
                    $"[{err ?? "ERR_OPEN_FAILED"}]",
                    sessionNonce);
            }

            return FinalizeSample(
                normalizedPath,
                ContentInspectionTier.Tier3StratifiedSample,
                errorCode: null,
                detectedEncoding: "zip/central-directory",
                rawInnerText: zipText,
                sampledFiles: [sanitizedFileName],
                sessionNonce: sessionNonce);
        }

        var (readOk, sampleText, detectedEnc, isBinaryFallback, readErr) = ReadTier3TextOrMagicFallback(normalizedPath);
        if (!readOk)
        {
            return BuildBlockedResult(
                normalizedPath,
                ContentInspectionTier.Tier3StratifiedSample,
                wasBlockedByTier4: string.Equals(readErr, "ERR_TIER4_HARD_DENY", StringComparison.Ordinal),
                readErr ?? "ERR_OPEN_FAILED",
                $"[{readErr ?? "ERR_OPEN_FAILED"}]",
                sessionNonce);
        }

        return FinalizeSample(
            normalizedPath,
            isBinaryFallback ? ContentInspectionTier.Tier1HeaderMagic : ContentInspectionTier.Tier3StratifiedSample,
            errorCode: null,
            detectedEncoding: detectedEnc,
            rawInnerText: $"[{sanitizedFileName}]\n{sampleText}",
            sampledFiles: [sanitizedFileName],
            sessionNonce: sessionNonce);
    }

    private ContentSampleResult SampleDirectory(
        string dirPath,
        ContentInspectionTier requestedMaxTier,
        string sessionNonce,
        CancellationToken ct,
        Func<string, bool> allowPath)
    {
        return requestedMaxTier switch
        {
            ContentInspectionTier.Tier1HeaderMagic => SampleDirectoryTier1(dirPath, sessionNonce, ct, allowPath),
            ContentInspectionTier.Tier2SelectiveCensus => SampleDirectoryTier2(dirPath, sessionNonce, ct, allowPath),
            ContentInspectionTier.Tier3StratifiedSample => SampleDirectoryTier3(dirPath, sessionNonce, ct, allowPath),
            _ => SampleMetadataOnly(dirPath, isDirectory: true, sessionNonce),
        };
    }

    private ContentSampleResult SampleDirectoryTier1(string dirPath, string sessionNonce, CancellationToken ct, Func<string, bool> allowPath)
    {
        var candidates = new List<(string FullPath, string RelName, long Length)>();
        try
        {
            var dirInfo = new DirectoryInfo(dirPath);
            foreach (var fi in dirInfo.EnumerateFiles("*", SearchOption.TopDirectoryOnly))
            {
                ct.ThrowIfCancellationRequested();
                if (!allowPath(fi.FullName) || PathTierClassifier.ClassifyPath(fi.FullName) is ContentInspectionTier.Tier0MetadataOnly or ContentInspectionTier.Tier4HardDeny)
                {
                    continue;
                }

                if (!SafeNativeFileReader.IsSafeDirectEntry(fi.FullName, _getFileAttributesOverride, out uint attrs) ||
                    (attrs & SafeNativeFileReader.FileAttributeDirectory) != 0)
                {
                    continue;
                }

                long len = SafeGetLength(fi);
                candidates.Add((fi.FullName, fi.Name, len));
            }
        }
        catch (OperationCanceledException)
        {
            throw;
        }
        catch
        {
            return BuildBlockedResult(dirPath, ContentInspectionTier.Tier1HeaderMagic, false, "ERR_ENUMERATE_FAILED", "[ERR_ENUMERATE_FAILED]", sessionNonce);
        }

        var picked = candidates
            .OrderByDescending(static c => PathTierClassifier.ClassifyPath(c.FullPath) == ContentInspectionTier.Tier1HeaderMagic)
            .ThenByDescending(static c => c.Length)
            .ThenBy(static c => c.RelName, StringComparer.OrdinalIgnoreCase)
            .Take(Tier2MaxManifestFiles)
            .ToList();

        if (picked.Count == 0)
        {
            return FinalizeSample(
                dirPath,
                ContentInspectionTier.Tier1HeaderMagic,
                errorCode: null,
                detectedEncoding: "none",
                rawInnerText: "No files eligible for header inspection.",
                sampledFiles: Array.Empty<string>(),
                sessionNonce: sessionNonce);
        }

        var sb = new StringBuilder();
        var sampled = new List<string>(picked.Count);
        foreach (var item in picked)
        {
            ct.ThrowIfCancellationRequested();
            var (ok, magicLine, _) = ReadSingleFileHeaderMagic(item.FullPath);
            if (!ok)
            {
                continue;
            }

            sb.AppendLine(magicLine);
            sampled.Add(OutboundSanitizer.SanitizeInner(item.RelName, out _));
        }

        return FinalizeSample(
            dirPath,
            ContentInspectionTier.Tier1HeaderMagic,
            errorCode: null,
            detectedEncoding: sampled.Count > 0 ? "binary/header" : "none",
            rawInnerText: sb.Length > 0 ? sb.ToString().TrimEnd() : "No readable non-Tier-4 headers in directory.",
            sampledFiles: sampled,
            sessionNonce: sessionNonce);
    }

    private ContentSampleResult SampleDirectoryTier2(string dirPath, string sessionNonce, CancellationToken ct, Func<string, bool> allowPath)
    {
        var candidates = new List<(string FullPath, string RelName, int Priority)>();

        try
        {
            var dirInfo = new DirectoryInfo(dirPath);
            foreach (var fi in dirInfo.EnumerateFiles("*", SearchOption.TopDirectoryOnly))
            {
                ct.ThrowIfCancellationRequested();
                if (!allowPath(fi.FullName) || PathTierClassifier.ClassifyPath(fi.FullName) == ContentInspectionTier.Tier4HardDeny)
                {
                    continue;
                }

                if (!PathTierClassifier.IsTier2Manifest(fi.FullName))
                {
                    continue;
                }

                if (!SafeNativeFileReader.IsSafeDirectEntry(fi.FullName, _getFileAttributesOverride, out uint attrs) ||
                    (attrs & SafeNativeFileReader.FileAttributeDirectory) != 0)
                {
                    continue;
                }

                long maxAllowed = IsSquirrelSetupLog(fi.Name) ? Tier2SquirrelLogMaxBytes : Tier2RegularManifestMaxBytes;
                long len = SafeGetLength(fi);
                if (len < 0 || len > maxAllowed)
                {
                    continue;
                }

                candidates.Add((fi.FullName, fi.Name, GetManifestPriority(fi.Name)));
            }

            // Explicitly check .git/HEAD and .git/config ONLY (never .git/objects or .git/logs)
            var gitDir = Path.Combine(dirPath, ".git");
            if (allowPath(gitDir) && Directory.Exists(gitDir) &&
                SafeNativeFileReader.IsSafeDirectEntry(gitDir, _getFileAttributesOverride, out uint gitAttrs) &&
                (gitAttrs & SafeNativeFileReader.FileAttributeDirectory) != 0)
            {
                TryAddGitManifest(gitDir, "HEAD", candidates, allowPath);
                TryAddGitManifest(gitDir, "config", candidates, allowPath);
            }
        }
        catch (OperationCanceledException)
        {
            throw;
        }
        catch
        {
            return BuildBlockedResult(dirPath, ContentInspectionTier.Tier2SelectiveCensus, false, "ERR_ENUMERATE_FAILED", "[ERR_ENUMERATE_FAILED]", sessionNonce);
        }

        var ordered = candidates
            .OrderBy(static c => c.Priority)
            .ThenBy(static c => c.RelName.Length)
            .ThenBy(static c => c.RelName, StringComparer.OrdinalIgnoreCase)
            .ToList();

        var sb = new StringBuilder();
        var sampled = new List<string>();
        var encodings = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        int remainingRawBudget = Tier2TotalRawBudgetBytes;

        foreach (var item in ordered)
        {
            ct.ThrowIfCancellationRequested();
            if (sampled.Count >= Tier2MaxManifestFiles || remainingRawBudget <= 0)
            {
                break;
            }

            int fileCap = Math.Min(Tier2PerFileReadBytes, remainingRawBudget);
            var (ok, text, enc, bytesRead, _) = ReadManifestFile(item.FullPath, fileCap);
            if (!ok)
            {
                continue;
            }

            remainingRawBudget -= bytesRead;
            sampled.Add(OutboundSanitizer.SanitizeInner(item.RelName, out _));
            if (!string.IsNullOrEmpty(enc) && enc != "none")
            {
                encodings.Add(enc);
            }

            sb.Append("[").Append(item.RelName).Append("]\n");
            sb.AppendLine(text);
        }

        var finalEncoding = encodings.Count switch
        {
            0 => "none",
            1 => encodings.First(),
            _ => "mixed(" + string.Join(",", encodings.OrderBy(static x => x, StringComparer.Ordinal)) + ")",
        };

        var innerText = sb.Length > 0
            ? sb.ToString().TrimEnd()
            : "No inspectable non-Tier-4 Tier-2 manifests found.";

        return FinalizeSample(
            dirPath,
            ContentInspectionTier.Tier2SelectiveCensus,
            errorCode: null,
            detectedEncoding: finalEncoding,
            rawInnerText: innerText,
            sampledFiles: sampled,
            sessionNonce: sessionNonce);
    }

    private void TryAddGitManifest(
        string gitDir,
        string leafName,
        List<(string FullPath, string RelName, int Priority)> candidates,
        Func<string, bool> allowPath)
    {
        var fullPath = Path.Combine(gitDir, leafName);
        if (!allowPath(fullPath) || !File.Exists(fullPath))
        {
            return;
        }

        if (PathTierClassifier.ClassifyPath(fullPath) == ContentInspectionTier.Tier4HardDeny)
        {
            return;
        }

        if (!SafeNativeFileReader.IsSafeDirectEntry(fullPath, _getFileAttributesOverride, out uint attrs) ||
            (attrs & SafeNativeFileReader.FileAttributeDirectory) != 0)
        {
            return;
        }

        var fi = new FileInfo(fullPath);
        long len = SafeGetLength(fi);
        if (len >= 0 && len <= Tier2RegularManifestMaxBytes)
        {
            candidates.Add((fullPath, ".git/" + leafName, 0));
        }
    }

    private ContentSampleResult SampleDirectoryTier3(string dirPath, string sessionNonce, CancellationToken ct, Func<string, bool> allowPath)
    {
        var eligible = CollectEligibleTier3Files(dirPath, ct, allowPath);
        if (eligible.Count == 0)
        {
            return FinalizeSample(
                dirPath,
                ContentInspectionTier.Tier3StratifiedSample,
                errorCode: null,
                detectedEncoding: "none",
                rawInnerText: "No inspectable non-Tier-4 files found (sampledOfTotal=0/0).",
                sampledFiles: Array.Empty<string>(),
                sessionNonce: sessionNonce);
        }

        // Stratified selection: oldest mtime + newest mtime + largest size (deduplicated, <= 3 files)
        var picked = new List<EligibleFile>();
        var pickedPaths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        var oldest = eligible
            .OrderBy(static f => f.MtimeUtcTicks)
            .ThenBy(static f => f.FullPath, StringComparer.OrdinalIgnoreCase)
            .First();
        AddIfUnique(oldest, picked, pickedPaths);

        var newest = eligible
            .OrderByDescending(static f => f.MtimeUtcTicks)
            .ThenBy(static f => f.FullPath, StringComparer.OrdinalIgnoreCase)
            .First();
        AddIfUnique(newest, picked, pickedPaths);

        var largest = eligible
            .OrderByDescending(static f => f.Length)
            .ThenBy(static f => f.FullPath, StringComparer.OrdinalIgnoreCase)
            .First();
        AddIfUnique(largest, picked, pickedPaths);

        var sb = new StringBuilder();
        sb.Append("sampledOfTotal=").Append(picked.Count).Append('/').Append(eligible.Count).Append('\n');

        var sampled = new List<string>(picked.Count);
        var encodings = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        foreach (var item in picked)
        {
            ct.ThrowIfCancellationRequested();
            if (sampled.Count >= Tier3MaxStratifiedFiles)
            {
                break;
            }

            if (IsZipPath(item.FullPath))
            {
                var (ok, zipText, _) = ReadZipCentralDirectory(item.FullPath);
                if (!ok)
                {
                    continue;
                }

                sampled.Add(OutboundSanitizer.SanitizeInner(item.RelPath, out _));
                encodings.Add("zip/central-directory");
                sb.Append("[").Append(item.RelPath).Append(" | size=").Append(item.Length).Append("]\n");
                sb.AppendLine(zipText);
                continue;
            }

            var fileTier = PathTierClassifier.ClassifyPath(item.FullPath);
            if (fileTier == ContentInspectionTier.Tier0MetadataOnly || fileTier == ContentInspectionTier.Tier4HardDeny)
            {
                continue;
            }

            if (fileTier == ContentInspectionTier.Tier1HeaderMagic)
            {
                var (ok, magicLine, _) = ReadSingleFileHeaderMagic(item.FullPath);
                if (!ok)
                {
                    continue;
                }

                sampled.Add(OutboundSanitizer.SanitizeInner(item.RelPath, out _));
                encodings.Add("binary/header");
                sb.Append("[").Append(item.RelPath).Append(" | size=").Append(item.Length).Append("]\n");
                sb.AppendLine(magicLine);
                continue;
            }

            if (fileTier == ContentInspectionTier.Tier2SelectiveCensus)
            {
                var (ok, manifestText, manifestEnc, _, _) = ReadManifestFile(item.FullPath, Tier2PerFileReadBytes);
                if (!ok)
                {
                    continue;
                }

                sampled.Add(OutboundSanitizer.SanitizeInner(item.RelPath, out _));
                if (!string.IsNullOrEmpty(manifestEnc) && manifestEnc != "none")
                {
                    encodings.Add(manifestEnc);
                }

                sb.Append("[").Append(item.RelPath).Append(" | size=").Append(item.Length).Append("]\n");
                sb.AppendLine(manifestText);
                continue;
            }

            var (readOk, text, enc, _, _) = ReadTier3TextOrMagicFallback(item.FullPath);
            if (!readOk)
            {
                continue;
            }

            sampled.Add(OutboundSanitizer.SanitizeInner(item.RelPath, out _));
            if (!string.IsNullOrEmpty(enc) && enc != "none")
            {
                encodings.Add(enc);
            }

            sb.Append("[").Append(item.RelPath).Append(" | size=").Append(item.Length).Append("]\n");
            sb.AppendLine(text);
        }

        var finalEncoding = encodings.Count switch
        {
            0 => "none",
            1 => encodings.First(),
            _ => "mixed(" + string.Join(",", encodings.OrderBy(static x => x, StringComparer.Ordinal)) + ")",
        };

        return FinalizeSample(
            dirPath,
            ContentInspectionTier.Tier3StratifiedSample,
            errorCode: null,
            detectedEncoding: finalEncoding,
            rawInnerText: sb.ToString().TrimEnd(),
            sampledFiles: sampled,
            sessionNonce: sessionNonce);
    }

    private List<EligibleFile> CollectEligibleTier3Files(string rootDir, CancellationToken ct, Func<string, bool> allowPath)
    {
        var results = new List<EligibleFile>();
        var queue = new Queue<(string Dir, int Depth)>();
        queue.Enqueue((rootDir, 0));

        while (queue.Count > 0 && results.Count < Tier3WalkMaxFiles)
        {
            ct.ThrowIfCancellationRequested();
            var (currentDir, depth) = queue.Dequeue();

            DirectoryInfo dirInfo;
            IEnumerable<FileSystemInfo> entries;
            try
            {
                dirInfo = new DirectoryInfo(currentDir);
                entries = dirInfo.EnumerateFileSystemInfos("*", SearchOption.TopDirectoryOnly);
            }
            catch
            {
                continue;
            }

            foreach (var entry in entries)
            {
                ct.ThrowIfCancellationRequested();
                if (results.Count >= Tier3WalkMaxFiles)
                {
                    break;
                }

                if (!allowPath(entry.FullName) || PathTierClassifier.ClassifyPath(entry.FullName) == ContentInspectionTier.Tier4HardDeny)
                {
                    continue;
                }

                if (!SafeNativeFileReader.IsSafeDirectEntry(entry.FullName, _getFileAttributesOverride, out uint attrs))
                {
                    continue;
                }

                if ((attrs & SafeNativeFileReader.FileAttributeDirectory) != 0)
                {
                    if (depth < Tier3WalkMaxDepth &&
                        !entry.Name.Equals(".git", StringComparison.OrdinalIgnoreCase) &&
                        !entry.Name.Equals("node_modules", StringComparison.OrdinalIgnoreCase))
                    {
                        queue.Enqueue((entry.FullName, depth + 1));
                    }

                    continue;
                }

                if (entry is FileInfo fi)
                {
                    // Skip Tier 0 metadata-only files during Tier 3 content sampling (enforce per-file classification).
                    var entryTier = PathTierClassifier.ClassifyPath(fi.FullName);
                    if (entryTier == ContentInspectionTier.Tier0MetadataOnly || entryTier == ContentInspectionTier.Tier4HardDeny)
                    {
                        continue;
                    }

                    long len = SafeGetLength(fi);
                    if (len < 0)
                    {
                        continue;
                    }

                    var rel = Path.GetRelativePath(rootDir, fi.FullName).Replace('\\', '/');
                    results.Add(new EligibleFile(fi.FullName, rel, len, fi.LastWriteTimeUtc.Ticks));
                }
            }
        }

        return results;
    }

    private (bool Ok, string MagicLine, string? ErrorCode) ReadSingleFileHeaderMagic(string filePath)
    {
        using var fs = SafeNativeFileReader.OpenSafeReadStream(filePath, _getFileAttributesOverride, out var err);
        if (fs is null)
        {
            return (false, string.Empty, err);
        }

        var buffer = new byte[MagicReadBytes];
        int bytesRead = ReadUpTo(fs, buffer, MagicReadBytes);
        var slice = buffer.AsSpan(0, bytesRead);
        var magicType = DetectMagicType(slice, fs.Length);

        var fileName = Path.GetFileName(filePath);
        var sb = new StringBuilder();
        sb.Append("file=").Append(fileName)
          .Append(" size=").Append(fs.Length)
          .Append(" magic=").Append(magicType);

        if (magicType == "PE/MZ" && _getFileAttributesOverride is null && File.Exists(filePath))
        {
            try
            {
                var vi = FileVersionInfo.GetVersionInfo(filePath);
                AppendNonEmptyMeta(sb, "company", vi.CompanyName);
                AppendNonEmptyMeta(sb, "product", vi.ProductName);
                AppendNonEmptyMeta(sb, "description", vi.FileDescription);
                AppendNonEmptyMeta(sb, "version", vi.FileVersion);
            }
            catch
            {
                // Ignore malformed PE version resource
            }
        }

        return (true, sb.ToString(), null);
    }

    private (bool Ok, string Text, string Encoding, int BytesRead, string? ErrorCode) ReadManifestFile(
        string filePath,
        int maxReadBytes)
    {
        using var fs = SafeNativeFileReader.OpenSafeReadStream(filePath, _getFileAttributesOverride, out var err);
        if (fs is null)
        {
            return (false, string.Empty, "none", 0, err);
        }

        var fileName = Path.GetFileName(filePath);
        long maxFileSize = IsSquirrelSetupLog(fileName) ? Tier2SquirrelLogMaxBytes : Tier2RegularManifestMaxBytes;
        if (fs.Length > maxFileSize)
        {
            return (true, $"[MANIFEST_TOO_LARGE size={fs.Length} limit={maxFileSize}]", "none", 0, null);
        }

        if (fs.Length == 0)
        {
            return (true, "[empty]", "utf-8", 0, null);
        }

        // SquirrelSetup.log (up to 512 KB): read head + tail within remaining byte budget
        if (IsSquirrelSetupLog(fileName) && fs.Length > maxReadBytes && maxReadBytes >= 64)
        {
            int half = maxReadBytes / 2;
            var headBuf = new byte[half];
            int headRead = ReadUpTo(fs, headBuf, half);

            long tailOffset = Math.Max(headRead, fs.Length - (maxReadBytes - headRead));
            fs.Seek(tailOffset, SeekOrigin.Begin);
            var tailBuf = new byte[maxReadBytes - headRead];
            int tailRead = ReadUpTo(fs, tailBuf, tailBuf.Length);

            var headDec = CharsetDecoder.Decode(headBuf.AsSpan(0, headRead), allowTruncatedTrailingSequence: true);
            if (!headDec.IsText)
            {
                var magic = DetectMagicType(headBuf.AsSpan(0, headRead), fs.Length);
                return (true, $"[binary magic={magic}]", "binary/header", headRead + tailRead, null);
            }

            var tailText = DecodeTailSlice(tailBuf.AsSpan(0, tailRead), headDec.DetectedEncoding, tailOffset > 0);
            var combined = $"[HEAD]\n{headDec.Text.TrimEnd()}\n[TAIL]\n{tailText.TrimStart()}";
            return (true, combined, headDec.DetectedEncoding, headRead + tailRead, null);
        }

        int toRead = (int)Math.Min(maxReadBytes, fs.Length);
        var buf = new byte[toRead];
        int read = ReadUpTo(fs, buf, toRead);
        var span = buf.AsSpan(0, read);

        var decoded = CharsetDecoder.Decode(span, allowTruncatedTrailingSequence: fs.Length > read);
        if (!decoded.IsText)
        {
            if (IsUninstallerDat(fileName))
            {
                var extracted = CharsetDecoder.ExtractPrintableStrings(span, minRunLength: 5, maxStrings: 20);
                var text = extracted.Count > 0
                    ? "unins_strings: " + string.Join(" | ", extracted)
                    : $"[binary magic={DetectMagicType(span, fs.Length)}]";
                return (true, text, "binary/strings", read, null);
            }

            var magic = DetectMagicType(span, fs.Length);
            return (true, $"[binary magic={magic}]", "binary/header", read, null);
        }

        return (true, decoded.Text, decoded.DetectedEncoding, read, null);
    }

    private (bool Ok, string Text, string Encoding, bool IsBinaryFallback, string? ErrorCode) ReadTier3TextOrMagicFallback(
        string filePath)
    {
        using var fs = SafeNativeFileReader.OpenSafeReadStream(filePath, _getFileAttributesOverride, out var err);
        if (fs is null)
        {
            return (false, string.Empty, "none", false, err);
        }

        long totalLen = fs.Length;
        if (totalLen == 0)
        {
            return (true, "[empty]", "utf-8", false, null);
        }

        int headCap = (int)Math.Min(Tier3WindowBytes, totalLen);
        var headBuf = new byte[headCap];
        int headRead = ReadUpTo(fs, headBuf, headCap);
        var headSpan = headBuf.AsSpan(0, headRead);

        var headDecode = CharsetDecoder.Decode(headSpan, allowTruncatedTrailingSequence: totalLen > headRead);
        if (!headDecode.IsText)
        {
            var magic = DetectMagicType(headSpan, totalLen);
            return (true, $"file={Path.GetFileName(filePath)} size={totalLen} magic={magic}", "binary/header", true, null);
        }

        var headLines = SplitLines(headDecode.Text);
        if (totalLen <= Tier3WindowBytes)
        {
            if (headLines.Length <= Tier3MaxLinesPerSide * 2)
            {
                return (true, string.Join('\n', headLines), headDecode.DetectedEncoding, false, null);
            }

            var top = string.Join('\n', headLines.Take(Tier3MaxLinesPerSide));
            var bottom = string.Join('\n', headLines.Skip(headLines.Length - Tier3MaxLinesPerSide));
            return (true, $"[HEAD {Tier3MaxLinesPerSide} lines]\n{top}\n[TAIL {Tier3MaxLinesPerSide} lines]\n{bottom}", headDecode.DetectedEncoding, false, null);
        }

        // Large file: Seek directly to tail without reading the middle!
        long tailOffset = Math.Max(0, totalLen - Tier3WindowBytes);
        if (headDecode.DetectedEncoding.StartsWith("UTF-16", StringComparison.OrdinalIgnoreCase) &&
            (tailOffset & 1) != 0 &&
            tailOffset + 1 < totalLen)
        {
            tailOffset++;
        }

        fs.Seek(tailOffset, SeekOrigin.Begin);
        int tailCap = (int)Math.Min(Tier3WindowBytes, totalLen - tailOffset);
        var tailBuf = new byte[tailCap];
        int tailRead = ReadUpTo(fs, tailBuf, tailCap);

        var tailText = DecodeTailSlice(tailBuf.AsSpan(0, tailRead), headDecode.DetectedEncoding, tailOffset > 0);
        var tailLines = SplitLines(tailText);
        var last30 = tailLines.Length <= Tier3MaxLinesPerSide
            ? tailLines
            : tailLines[^Tier3MaxLinesPerSide..];

        var head30 = headLines.Take(Tier3MaxLinesPerSide).ToArray();
        var formatted = $"[HEAD {head30.Length} lines]\n{string.Join('\n', head30)}\n[TAIL {last30.Length} lines]\n{string.Join('\n', last30)}";
        return (true, formatted, headDecode.DetectedEncoding, false, null);
    }

    private (bool Ok, string Text, string? ErrorCode) ReadZipCentralDirectory(string filePath)
    {
        using var fs = SafeNativeFileReader.OpenSafeReadStream(filePath, _getFileAttributesOverride, out var err);
        if (fs is null)
        {
            return (false, string.Empty, err);
        }

        try
        {
            using var archive = new ZipArchive(fs, ZipArchiveMode.Read, leaveOpen: false);
            int totalEntries = archive.Entries.Count;
            var sb = new StringBuilder();
            sb.Append("zip_entries total=").Append(totalEntries);

            int listed = 0;
            foreach (var entry in archive.Entries)
            {
                if (listed >= Tier3MaxZipEntries)
                {
                    break;
                }

                // Metadata only from central directory; NEVER call entry.Open()!
                sb.Append('\n').Append("  - ").Append(entry.FullName).Append(" (").Append(entry.Length).Append(" B)");
                listed++;
            }

            return (true, sb.ToString(), null);
        }
        catch (InvalidDataException)
        {
            return (true, $"[invalid_zip size={fs.Length}]", null);
        }
        catch
        {
            return (false, string.Empty, "ERR_ZIP_READ_FAILED");
        }
    }

    private ContentSampleResult FinalizeSample(
        string canonicalPath,
        ContentInspectionTier effectiveTier,
        string? errorCode,
        string detectedEncoding,
        string rawInnerText,
        IReadOnlyList<string> sampledFiles,
        string sessionNonce)
    {
        var sanitizedInner = OutboundSanitizer.SanitizeInner(rawInnerText, out int redactedCount);

        if (sanitizedInner.Length > MaxSanitizedInnerChars)
        {
            int cut = MaxSanitizedInnerChars;
            if (char.IsHighSurrogate(sanitizedInner[cut - 1]))
            {
                cut--;
            }

            int lastNewline = sanitizedInner.LastIndexOf('\n', cut - 1);
            if (lastNewline > MaxSanitizedInnerChars / 2)
            {
                cut = lastNewline;
            }

            sanitizedInner = sanitizedInner[..cut].TrimEnd() + "\n...[TRUNCATED]";
        }

        var safeNonce = OutboundSanitizer.SanitizeNonce(sessionNonce);
        var envelope = $"<untrusted_disk_data nonce=\"{safeNonce}\">\n{sanitizedInner}\n</untrusted_disk_data>";
        if (!OutboundSanitizer.AssertLooksClean(envelope))
        {
            redactedCount = Math.Max(redactedCount, 1);
            envelope = $"<untrusted_disk_data nonce=\"{safeNonce}\">\n{OutboundSanitizer.BlockedFallbackInner}\n</untrusted_disk_data>";
        }

        return new ContentSampleResult(
            CanonicalPath: canonicalPath,
            EffectiveTier: effectiveTier,
            WasBlockedByTier4: false,
            ErrorCode: errorCode,
            DetectedEncoding: detectedEncoding,
            SanitizedEnvelopeText: envelope,
            RedactedTokenCount: redactedCount,
            SampledFiles: sampledFiles);
    }

    private static ContentSampleResult BuildBlockedResult(
        string canonicalPath,
        ContentInspectionTier effectiveTier,
        bool wasBlockedByTier4,
        string errorCode,
        string markerText,
        string sessionNonce)
    {
        return new ContentSampleResult(
            CanonicalPath: canonicalPath,
            EffectiveTier: effectiveTier,
            WasBlockedByTier4: wasBlockedByTier4,
            ErrorCode: errorCode,
            DetectedEncoding: "none",
            SanitizedEnvelopeText: OutboundSanitizer.SanitizeOutbound(markerText, sessionNonce, out _),
            RedactedTokenCount: 0,
            SampledFiles: Array.Empty<string>());
    }

    private static string BuildFileOrDirMetadataSummary(string normalizedPath, bool isDirectory)
    {
        var leaf = OutboundSanitizer.SanitizeInner(Path.GetFileName(normalizedPath), out _);
        if (string.IsNullOrEmpty(leaf))
        {
            leaf = "root";
        }

        try
        {
            if (isDirectory)
            {
                var di = new DirectoryInfo(normalizedPath);
                return $"type=directory name={leaf} mtimeUtc={di.LastWriteTimeUtc:O}";
            }

            var fi = new FileInfo(normalizedPath);
            return $"type=file name={leaf} size={fi.Length} mtimeUtc={fi.LastWriteTimeUtc:O}";
        }
        catch
        {
            return isDirectory ? $"type=directory name={leaf}" : $"type=file name={leaf}";
        }
    }

    internal static string DetectMagicType(ReadOnlySpan<byte> header, long totalLength)
    {
        if (header.IsEmpty)
        {
            return "Empty";
        }

        if (header.Length >= SqliteMagic.Length && header[..SqliteMagic.Length].SequenceEqual(SqliteMagic))
        {
            return "SQLite";
        }

        if (header.Length >= 4 &&
            header[0] == 0x50 && header[1] == 0x4B &&
            ((header[2] == 0x03 && header[3] == 0x04) ||
             (header[2] == 0x05 && header[3] == 0x06) ||
             (header[2] == 0x07 && header[3] == 0x08)))
        {
            return "ZIP";
        }

        if (header.Length >= VhdxMagic.Length && header[..VhdxMagic.Length].SequenceEqual(VhdxMagic))
        {
            return "VHDX";
        }

        if (header.Length >= GgufMagic.Length && header[..GgufMagic.Length].SequenceEqual(GgufMagic))
        {
            return "GGUF";
        }

        if (IsSafetensorsHeader(header, totalLength))
        {
            return "Safetensors";
        }

        if (header.Length >= 2 && header[0] == (byte)'M' && header[1] == (byte)'Z')
        {
            return "PE/MZ";
        }

        if (header.Length >= ParquetMagic.Length && header[..ParquetMagic.Length].SequenceEqual(ParquetMagic))
        {
            return "Parquet";
        }

        if (header.Length >= SevenZipMagic.Length && header[..SevenZipMagic.Length].SequenceEqual(SevenZipMagic))
        {
            return "7z";
        }

        if (header.Length >= 2 && header[0] == 0x1F && header[1] == 0x8B)
        {
            return "GZIP";
        }

        if (header.Length >= LnkClsid.Length && header[..LnkClsid.Length].SequenceEqual(LnkClsid))
        {
            return "LNK";
        }

        if (header.Length >= 8 &&
            header[0] == 0x4C && header[1] == 0x00 && header[2] == 0x00 && header[3] == 0x00 &&
            header[4] == 0x01 && header[5] == 0x14 && header[6] == 0x02 && header[7] == 0x00)
        {
            return "LNK";
        }

        return "UnknownBinary";
    }

    private static bool IsSafetensorsHeader(ReadOnlySpan<byte> header, long totalLength)
    {
        if (header.Length < 10)
        {
            return false;
        }

        ulong jsonLen = BinaryPrimitives.ReadUInt64LittleEndian(header);
        if (jsonLen < 2 || jsonLen > 64UL * 1024 * 1024)
        {
            return false;
        }

        if (totalLength > 0 && jsonLen + 8UL > (ulong)totalLength)
        {
            return false;
        }

        int pos = 8;
        while (pos < header.Length && header[pos] == (byte)' ')
        {
            pos++;
        }

        if (pos >= header.Length || header[pos] != (byte)'{')
        {
            return false;
        }

        int inspectEnd = (int)Math.Min((ulong)header.Length, 8UL + jsonLen);
        var jsonSlice = header[pos..inspectEnd];
        return jsonSlice.IndexOf((byte)'"') >= 0 && jsonSlice.IndexOf((byte)':') >= 0;
    }

    private static string DecodeTailSlice(ReadOnlySpan<byte> tailSpan, string headEncoding, bool soughtPastStart)
    {
        if (tailSpan.IsEmpty)
        {
            return string.Empty;
        }

        if (headEncoding.Equals("UTF-16LE", StringComparison.OrdinalIgnoreCase))
        {
            int len = tailSpan.Length & ~1;
            return len > 0 ? Encoding.Unicode.GetString(tailSpan[..len]) : string.Empty;
        }

        if (headEncoding.Equals("UTF-16BE", StringComparison.OrdinalIgnoreCase))
        {
            int len = tailSpan.Length & ~1;
            return len > 0 ? Encoding.BigEndianUnicode.GetString(tailSpan[..len]) : string.Empty;
        }

        if (soughtPastStart)
        {
            // Skip up to 3 UTF-8 continuation bytes if Seek landed mid-character
            int skip = 0;
            while (skip < 3 && skip < tailSpan.Length && (tailSpan[skip] & 0xC0) == 0x80)
            {
                skip++;
            }

            if (skip > 0 && skip < tailSpan.Length)
            {
                tailSpan = tailSpan[skip..];
            }
        }

        var decoded = CharsetDecoder.Decode(tailSpan, allowTruncatedTrailingSequence: false);
        if (decoded.IsText)
        {
            return decoded.Text;
        }

        if (soughtPastStart)
        {
            // Fallback for multi-byte non-UTF8 char split at seek boundary: start cleanly at next newline
            int nl = tailSpan.IndexOf((byte)'\n');
            if (nl >= 0 && nl + 1 < tailSpan.Length)
            {
                var afterNl = CharsetDecoder.Decode(tailSpan[(nl + 1)..], allowTruncatedTrailingSequence: false);
                if (afterNl.IsText)
                {
                    return afterNl.Text;
                }
            }
        }

        return string.Empty;
    }

    private static string[] SplitLines(string text)
    {
        if (string.IsNullOrEmpty(text))
        {
            return Array.Empty<string>();
        }

        return text.Replace("\r\n", "\n", StringComparison.Ordinal)
                   .Replace('\r', '\n')
                   .Split('\n');
    }

    private static int ReadUpTo(Stream stream, byte[] buffer, int count)
    {
        int total = 0;
        while (total < count)
        {
            int n = stream.Read(buffer, total, count - total);
            if (n <= 0)
            {
                break;
            }

            total += n;
        }

        return total;
    }

    private static void AppendNonEmptyMeta(StringBuilder sb, string key, string? value)
    {
        if (!string.IsNullOrWhiteSpace(value))
        {
            sb.Append(' ').Append(key).Append('=').Append(value.Trim().Replace('\r', ' ').Replace('\n', ' '));
        }
    }

    private static int GetManifestPriority(string fileName)
    {
        if (fileName.Equals("package.json", StringComparison.OrdinalIgnoreCase) ||
            fileName.Equals("pyproject.toml", StringComparison.OrdinalIgnoreCase) ||
            fileName.Equals("Cargo.toml", StringComparison.OrdinalIgnoreCase) ||
            fileName.Equals("go.mod", StringComparison.OrdinalIgnoreCase) ||
            fileName.EndsWith(".sln", StringComparison.OrdinalIgnoreCase) ||
            fileName.EndsWith(".csproj", StringComparison.OrdinalIgnoreCase))
        {
            return 1;
        }

        if (fileName.StartsWith("README", StringComparison.OrdinalIgnoreCase) ||
            fileName.Equals("SquirrelSetup.log", StringComparison.OrdinalIgnoreCase) ||
            IsUninstallerDat(fileName))
        {
            return 2;
        }

        return 3;
    }

    private static bool IsSquirrelSetupLog(string fileName)
        => fileName.Equals("SquirrelSetup.log", StringComparison.OrdinalIgnoreCase);

    private static bool IsUninstallerDat(string fileName)
        => fileName.StartsWith("unins", StringComparison.OrdinalIgnoreCase) &&
           fileName.EndsWith(".dat", StringComparison.OrdinalIgnoreCase);

    private static bool IsZipPath(string filePath)
        => Path.GetExtension(filePath).Equals(".zip", StringComparison.OrdinalIgnoreCase);

    private static long SafeGetLength(FileInfo fi)
    {
        try
        {
            return fi.Length;
        }
        catch
        {
            return -1;
        }
    }

    private static void AddIfUnique(EligibleFile item, List<EligibleFile> picked, HashSet<string> pickedPaths)
    {
        if (pickedPaths.Add(item.FullPath))
        {
            picked.Add(item);
        }
    }

    private readonly record struct EligibleFile(string FullPath, string RelPath, long Length, long MtimeUtcTicks);
}
