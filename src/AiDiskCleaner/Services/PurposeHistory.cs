using AiDiskCleaner.Models;

namespace AiDiskCleaner.Services;

// Reuse the existing cache key. Only descriptive fields are restored; never selection or eligibility.
internal sealed class PurposeHistory
{
    private readonly Lazy<RecognitionStore> _cache = new(() => new RecognitionStore());
    private readonly Lazy<FolderPurposeService> _corrections = new(() =>
    {
        var service = new FolderPurposeService();
        service.LoadCorrections();
        return service;
    });

    public static string Signature(AppSettings settings)
    {
        var provider = settings.DecisionProvider();
        return $"{provider?.Id}|{provider?.BaseUrl}|{settings.DecisionModelId()}|{settings.AiSendFullPaths}";
    }

    public FolderPurposeResult? Restore(FolderSummary summary, string signature)
    {
        if (_corrections.Value.TryGetUserCorrection(summary.Id) is { } correction) return correction;
        if (!_cache.Value.TryGetPurpose(FolderPurposeService.PurposeKey(summary, signature), summary.Id, out var result))
            return null;
        return result.HasConclusion ? result : null;
    }

    public void Remember(FileEntry folder, string signature, string purpose, string category, string basis)
    {
        if (!folder.IsDirectory || string.IsNullOrWhiteSpace(purpose)) return;
        var id = new FolderId(folder.FullPath, 0);
        if (_corrections.Value.TryGetUserCorrection(id) != null) return;
        var summary = FolderPurposeRules.Summarize(folder, id, 0, folder.Name);
        var key = FolderPurposeService.PurposeKey(summary, signature);
        if (_cache.Value.TryGetPurpose(key, id, out var previous) && previous.PurposeName == purpose &&
            previous.Category == category && previous.Basis == basis) return;
        _cache.Value.PutPurpose(key,
            new FolderPurposeResult(id, purpose, category, basis, PurposeSource.Ai, true, FolderKind.Unknown));
    }
}
