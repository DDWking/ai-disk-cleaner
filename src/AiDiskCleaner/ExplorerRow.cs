using System.ComponentModel;
using AiDiskCleaner.Models;
using AiDiskCleaner.Services.Agent;

namespace AiDiskCleaner;

public sealed class ExplorerRow : INotifyPropertyChanged
{
    private readonly string _localAdvice;
    private readonly bool _corrected;
    private string? _reportAdvice;
    private readonly Action<ExplorerRow> _selectionChanged;
    private string _reason, _keepReason = "";
    private bool _selected;

    internal ExplorerRow(FileEntry entry, string purpose, string category, string advice, string reason,
        Action<ExplorerRow> selectionChanged, bool corrected = false)
    {
        Entry = entry;
        Purpose = purpose;
        Category = category;
        _localAdvice = advice;
        _corrected = corrected;
        _reason = reason;
        _selectionChanged = selectionChanged;
    }

    public event PropertyChangedEventHandler? PropertyChanged;
    private void Changed(string property) => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(property));

    public FileEntry Entry { get; }
    public string Name => Entry.Name;
    public string Path => Entry.FullPath;
    public bool IsFolder => Entry.IsDirectory;
    public string Glyph => IsFolder ? "\uE8B7" : "\uE8A5";
    public string IconColor => IsFolder ? "#DC850E" : "#777C83";
    public string DotColor => Advice switch
    {
        "可清理" => "#258064", "建议整理" => "#EC921C", "保护" => "#7584A0", _ => "#A4A39F"
    };
    public long Bytes => Entry.Size;
    public string SizeText => Entry.SizeText;
    public string DateText => Entry.Modified == DateTime.MinValue ? "—" : Entry.Modified.ToString("yyyy-MM-dd");
    public string Purpose { get; private set; }
    public string Category { get; private set; }
    public string Advice => !CanSelect ? "保护" : _reportAdvice ?? _localAdvice;
    public string Reason => _keepReason.Length > 0 ? _keepReason : _reason;
    public bool CanSelect => _keepReason.Length == 0 && _localAdvice != "保护";
    public bool Selected
    {
        get => _selected;
        set
        {
            if (_selected == value || (value && !CanSelect)) return;
            _selected = value;
            _selectionChanged(this);
            Changed(nameof(Selected));
        }
    }

    internal void SetKept(bool kept, bool containsKept)
    {
        string reason = kept ? "此项目或上级目录已加入白名单。" :
            containsKept ? "包含白名单项目，可进入目录单独查看其他内容。" : "";
        if (_keepReason == reason) return;
        _keepReason = reason;
        if (!CanSelect) Selected = false;
        Changed(nameof(CanSelect));
        Changed(nameof(Advice));
        Changed(nameof(DotColor));
        Changed(nameof(Reason));
    }

    internal void Annotate(string purpose, string reason, string? category, ReportVerdict? verdict = null)
    {
        if (!_corrected && !string.IsNullOrWhiteSpace(purpose)) Purpose = purpose;
        if (!_corrected && !string.IsNullOrWhiteSpace(category)) Category = category;
        if (!string.IsNullOrWhiteSpace(reason) && CanSelect) _reason = reason;
        // A recommendation changes presentation, never the local guard or selection.
        _reportAdvice = verdict switch
        {
            ReportVerdict.Recommend => "可清理",
            ReportVerdict.Keep => "保护",
            ReportVerdict.Consider or ReportVerdict.Unknown when _localAdvice != "建议整理" => "待看",
            _ => null
        };
        Changed(nameof(Purpose));
        Changed(nameof(Category));
        Changed(nameof(Reason));
        Changed(nameof(Advice));
        Changed(nameof(DotColor));
    }
}
