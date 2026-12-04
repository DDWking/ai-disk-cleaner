# Repository Guide (`ai-disk-cleaner`)

## Build and Test Rules

- **Never run concurrent `dotnet build` or `dotnet test` commands.** `AiDiskCleaner` and `AiDiskCleaner.Tests` reference shared subprojects under `vendor/Bulk-Crap-Uninstaller`, which fails with `CS2012` file locks on `UninstallTools.dll` when Debug and Release build simultaneously. Always build and test sequentially:

```powershell
dotnet build AiDiskCleaner.sln -c Debug --nologo
dotnet build AiDiskCleaner.sln -c Release --nologo
dotnet test tests/AiDiskCleaner.Tests/AiDiskCleaner.Tests.csproj -c Release --no-build --nologo
```

- **Opt-in real-`C:` elevated benchmarks** (run only in an elevated Administrator shell):

```powershell
$env:DASHAOHUO_RUN_REAL_C_BENCH="1"
dotnet test tests/AiDiskCleaner.Tests/AiDiskCleaner.Tests.csproj -c Release --no-build --filter "FullyQualifiedName~RealCDriveMftBenchmark|FullyQualifiedName~RealCDriveAggregationBenchmark" --logger "console;verbosity=detailed"
```

## Security & Manifest Guardrails

- **Do not modify `src/AiDiskCleaner/app.manifest` (`requireAdministrator`)** unless the release model changes intentionally.
- **Single WPF `Application` in tests**: Reuse `MainWindowVisualSmokeTests.StaWpfHost.Invoke` when running WPF/BAML tests in `tests/AiDiskCleaner.Tests`; never call `new App()` inside xUnit.
- **Keep cleanup defaults safe**: Never pre-check cleanup candidates, directory tree items, or BCU junk leftovers (`Selected = false`, `IsSelected = false`).
- **Public repository hygiene**: Never commit API keys, secrets, `.db` files, log files, or machine-specific usernames/paths in rules, fixtures, or documentation.
