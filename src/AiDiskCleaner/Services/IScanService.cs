namespace AiDiskCleaner.Services;

/// <summary>扫描进度快照。Percent 0–100；未知总量时为 -1（界面用不确定进度条）。</summary>
public record ScanProgress(int FileCount, string CurrentDirectory, int Percent = -1);
