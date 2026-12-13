using System.IO;
using System.Security.Cryptography;
using System.Text.Json;

namespace AiDiskCleaner.Services.Agent;

/// <summary>每次分析独占一份快照。只写入本轮实际使用的条目，避免积累历史路径。</summary>
public sealed class AnalysisCache
{
    public sealed record Identity(string CategoryId, string Purpose);
    public sealed class Snapshot
    {
        public Dictionary<string, Identity> Identities { get; init; } = new();
        public Dictionary<string, JsonElement> Reports { get; init; } = new();
    }

    private const int MaxReports = 4096;
    private const int MaxBytes = 8 * 1024 * 1024;
    private readonly Snapshot _previous;
    private readonly Snapshot _next = new();
    private readonly string _scope;
    private readonly string _path;

    public AnalysisCache(string path, string scope, bool refresh = false)
    {
        _scope = scope;
        _path = path;
        _previous = new Snapshot();
        if (refresh) return;
        try
        {
            if (new FileInfo(path) is { Exists: true, Length: <= MaxBytes })
            {
                using var input = File.OpenRead(path);
                if (JsonSerializer.Deserialize<Snapshot>(input) is { Reports: not null, Identities: not null } data)
                    _previous = data;
            }
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException) { }
    }

    public string Fingerprint<T>(T facts) =>
        Convert.ToHexString(SHA256.HashData(JsonSerializer.SerializeToUtf8Bytes(new { scope = _scope, facts })));

    public Identity? FindIdentity(string key) => _previous.Identities.GetValueOrDefault(key);
    public void RememberIdentity(string key, Identity identity) => _next.Identities[key] = identity;

    internal ReportItem? FindReport(string key, EvidenceCard card)
    {
        if (!_previous.Reports.TryGetValue(key, out var element)) return null;
        // 与新响应完全相同的证据校验，绝不从磁盘恢复路径、体积或选择状态。
        return ReportParser.ValidateItem(element, new(StringComparer.OrdinalIgnoreCase)
        {
            [card.FolderId] = card,
        }, new ParsedBatch());
    }

    internal void RememberReport(string key, ReportItem item)
    {
        if (_next.Reports.Count >= MaxReports || item.Verdict == ReportVerdict.Unknown) return;
        _next.Reports[key] = JsonSerializer.SerializeToElement(new
        {
            folderId = item.FolderId, verdict = item.Verdict.ToString().ToLowerInvariant(),
            confidence = item.Confidence, why = item.Why, risk = item.Risk,
            reclaimableBytes = item.ReclaimableBytes, evidenceRefs = item.Evidence.Select(e => e.Ref),
            categoryId = item.CategoryId, purpose = item.Purpose,
        });
    }

    public bool Save()
    {
        string temp = _path + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(_path))!);
            byte[] data = JsonSerializer.SerializeToUtf8Bytes(_next);
            if (data.Length > MaxBytes) return false;
            File.WriteAllBytes(temp, data);
            File.Move(temp, _path, overwrite: true);
            return true;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            try { File.Delete(temp); } catch (Exception cleanup) when (cleanup is IOException or UnauthorizedAccessException) { }
            return false;
        }
    }
}
