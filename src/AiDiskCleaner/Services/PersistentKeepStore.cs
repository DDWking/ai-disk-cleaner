using System.IO;
using System.Text.Json;

namespace AiDiskCleaner.Services;

public sealed record KeptPathEntry(string Path, string Note, DateTimeOffset AddedAt);

/// <summary>
/// 用户显式「记住并保留」的目录持久仓库（轻量化单文件 JSON 原子写入，不引入 SQLite）。
/// 被记住的目录在扫描或发起 AI 深度分析时自动跳过，同时可在「常规设置」中随时查看或取消。
/// </summary>
public sealed class PersistentKeepStore
{
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        WriteIndented = true,
    };

    private readonly object _gate = new();
    private readonly string _filePath;
    private List<KeptPathEntry> _entries = new();

    public PersistentKeepStore(string? filePath = null)
    {
        _filePath = string.IsNullOrWhiteSpace(filePath) ? AppPaths.KeepListFile : filePath;
        Load();
    }

    public string FilePath => _filePath;

    public void Load()
    {
        lock (_gate)
        {
            try
            {
                if (!File.Exists(_filePath))
                {
                    _entries = new List<KeptPathEntry>();
                    return;
                }

                string json = File.ReadAllText(_filePath);
                if (string.IsNullOrWhiteSpace(json))
                {
                    _entries = new List<KeptPathEntry>();
                    return;
                }

                var parsed = JsonSerializer.Deserialize<List<KeptPathEntry>>(json, JsonOptions);
                var cleaned = new List<KeptPathEntry>();
                var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                if (parsed != null)
                {
                    foreach (var item in parsed)
                    {
                        if (item == null) continue;
                        string norm = NormalizePath(item.Path);
                        if (norm.Length == 0 || IsDriveRoot(norm) || !seen.Add(norm)) continue;
                        cleaned.Add(new KeptPathEntry(norm, item.Note ?? "", item.AddedAt));
                    }
                }

                _entries = cleaned;
            }
            catch (Exception ex)
            {
                AppLog.Warn("KeepStore", $"无法读取保留列表，已重置为空：{ex.Message}");
                _entries = new List<KeptPathEntry>();
            }
        }
    }

    public void Save()
    {
        lock (_gate)
        {
            SaveUnlocked();
        }
    }

    public bool Add(string path, string? note = null)
    {
        string norm = NormalizePath(path);
        if (norm.Length == 0 || IsDriveRoot(norm)) return false;

        lock (_gate)
        {
            string cleanNote = (note ?? "").Trim();
            int existing = _entries.FindIndex(e => string.Equals(e.Path, norm, StringComparison.OrdinalIgnoreCase));
            var entry = new KeptPathEntry(norm, cleanNote, DateTimeOffset.Now);
            if (existing >= 0)
            {
                if (string.Equals(_entries[existing].Note, cleanNote, StringComparison.Ordinal))
                    return false;
                _entries[existing] = entry;
            }
            else
            {
                _entries.Add(entry);
            }

            SaveUnlocked();
            return true;
        }
    }

    public bool Remove(string path)
    {
        string norm = NormalizePath(path);
        if (norm.Length == 0) return false;

        lock (_gate)
        {
            int removed = _entries.RemoveAll(e => string.Equals(e.Path, norm, StringComparison.OrdinalIgnoreCase));
            if (removed <= 0) return false;
            SaveUnlocked();
            return true;
        }
    }

    public void Clear()
    {
        lock (_gate)
        {
            if (_entries.Count == 0 && !File.Exists(_filePath)) return;
            _entries.Clear();
            SaveUnlocked();
        }
    }

    public IReadOnlyList<KeptPathEntry> ListAll()
    {
        lock (_gate)
        {
            return _entries
                .OrderByDescending(e => e.AddedAt)
                .ThenBy(e => e.Path, StringComparer.OrdinalIgnoreCase)
                .ToList();
        }
    }

    /// <summary>
    /// 严格目录边界匹配：必须相等或作为完整父前缀（<c>D:\app</c> 仅匹配 <c>D:\app</c> 与 <c>D:\app\sub</c>，
    /// 绝不误伤兄弟路径 <c>D:\app2</c>）。
    /// </summary>
    public bool IsKept(string? path) => FindCoveringEntry(path) != null;

    /// <summary>
    /// 返回命中 <paramref name="path"/> 的最深（最长）已保留条目：
    /// 自身被精确保留返回自身条目；因上级被保留而受保护返回对应上级条目；未命中返回 null。
    /// </summary>
    public KeptPathEntry? FindCoveringEntry(string? path)
    {
        string norm = NormalizePath(path);
        if (norm.Length == 0 || IsDriveRoot(norm)) return null;

        lock (_gate)
        {
            KeptPathEntry? best = null;
            foreach (var entry in _entries)
            {
                string kept = entry.Path;
                bool matches = string.Equals(norm, kept, StringComparison.OrdinalIgnoreCase)
                    || (norm.Length > kept.Length
                        && norm[kept.Length] == '\\'
                        && norm.StartsWith(kept, StringComparison.OrdinalIgnoreCase));
                if (!matches) continue;

                if (best == null || kept.Length > best.Path.Length)
                    best = entry;
            }

            return best;
        }
    }

    private void SaveUnlocked()
    {
        string? dir = Path.GetDirectoryName(_filePath);
        if (!string.IsNullOrWhiteSpace(dir))
            Directory.CreateDirectory(dir);

        string json = JsonSerializer.Serialize(_entries, JsonOptions);
        string tmp = _filePath + ".tmp";
        File.WriteAllText(tmp, json);
        File.Move(tmp, _filePath, overwrite: true);
    }

    internal static string NormalizePath(string? path)
    {
        string raw = (path ?? "").Replace('/', '\\').Trim();
        if (raw.Length == 0) return "";
        if (raw.Length == 2 && raw[1] == ':' && char.IsLetter(raw[0]))
            return raw + "\\";
        if (raw.Length == 3 && raw[1] == ':' && raw[2] == '\\' && char.IsLetter(raw[0]))
            return raw;
        return raw.TrimEnd('\\');
    }

    private static bool IsDriveRoot(string norm)
        => norm.Length == 3 && norm[1] == ':' && norm[2] == '\\' && char.IsLetter(norm[0]);
}
