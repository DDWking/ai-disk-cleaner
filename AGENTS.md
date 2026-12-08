# Repository Guide (`ai-disk-cleaner`)

## Build and Test Rules

- **Never run concurrent `dotnet build`, `dotnet test`, or `tools/run-all-checks.ps1` commands.** Execute build, test, offline check, and publish steps sequentially:

```powershell
dotnet build AiDiskCleaner.sln -c Release --nologo
dotnet test tests/AiDiskCleaner.Tests/AiDiskCleaner.Tests.csproj -c Release --no-build --nologo
pwsh -NoProfile -ExecutionPolicy Bypass -File tools/run-all-checks.ps1
```

- **Opt-in real-`C:` elevated benchmarks** (run only in an elevated Administrator shell):

```powershell
$env:DASHAOHUO_RUN_REAL_C_BENCH="1"
dotnet test tests/AiDiskCleaner.Tests/AiDiskCleaner.Tests.csproj -c Release --no-build --filter "FullyQualifiedName~RealCDriveMftBenchmark|FullyQualifiedName~RealCDriveAggregationBenchmark" --logger "console;verbosity=detailed"
```

## Security & Manifest Guardrails

- **Non-admin default entry (`src/AiDiskCleaner/app.manifest`) uses `asInvoker`**: standard users launch directly with full UI/settings/scan access and receive an optional dismissible elevation advice modal plus titlebar elevation chip (`ElevationHelper.TryRestartAsAdministrator`). Do not switch back to `requireAdministrator`.
- **Single WPF `Application` in tests**: Reuse `MainWindowVisualSmokeTests.StaWpfHost.Invoke` when running WPF/BAML tests in `tests/AiDiskCleaner.Tests`; never call `new App()` inside xUnit.
- **Keep cleanup defaults safe**: Never pre-check cleanup candidates or directory tree items (`IsChecked = false`, `Selected = false`), and keep pre-delete reminders strictly non-blocking.
- **Public repository hygiene**: Never commit API keys, secrets, `.db` files, log files, or machine-specific usernames/paths in rules, fixtures, or documentation.
