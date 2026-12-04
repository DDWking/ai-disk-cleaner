using System.Diagnostics;
using System.IO;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text.Json;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Scan;

namespace AiDiskCleaner.Core.Graph;

/// <summary>
/// A dynamically resolved cache/data directory discovered via environment variables,
/// bounded-timeout whitelisted CLI probes, or user config files (never hardcoded solely to C:).
/// </summary>
public sealed record ResolvedDynamicPath(
    string Key,
    string SourceKind,
    string CanonicalPath,
    string Ecosystem,
    string Evidence);

/// <summary>
/// Abstraction over bounded-timeout read-only official CLI probing for deterministic testing.
/// </summary>
public interface ICliProbeRunner
{
    Task<string?> RunReadOnlyAsync(
        string fileName,
        IReadOnlyList<string> arguments,
        TimeSpan timeout,
        CancellationToken ct);
}

/// <summary>
/// Abstraction over dynamic ENV + safe CLI path resolution consumed by DP1 EntityGraphEngine.
/// </summary>
public interface IEnvAndCliPathResolver : INamed
{
    Task<IReadOnlyList<ResolvedDynamicPath>> ResolveAllAsync(
        bool enableCliProbes,
        CancellationToken ct);
}

/// <summary>
/// Production bounded-timeout CLI probe runner using ProcessStartInfo.ArgumentList
/// (zero cmd.exe / powershell shell string interpolation).
/// Resolves absolute executable paths and enforces trusted install-root checks when running elevated,
/// while supporting standard Windows npm.cmd / pnpm.cmd Node launchers via sibling node.exe.
/// </summary>
public sealed class ProcessCliProbeRunner : ICliProbeRunner
{
    private static readonly Lazy<bool> IsElevatedProcess = new(CheckIsElevated);

    public async Task<string?> RunReadOnlyAsync(
        string fileName,
        IReadOnlyList<string> arguments,
        TimeSpan timeout,
        CancellationToken ct)
    {
        if (!TryResolveTrustedExecutable(fileName, arguments, out var resolvedExe, out var effectiveArgs))
        {
            return null;
        }

        var psi = new ProcessStartInfo
        {
            FileName = resolvedExe,
            UseShellExecute = false,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            CreateNoWindow = true,
        };

        foreach (var arg in effectiveArgs)
        {
            psi.ArgumentList.Add(arg);
        }

        using var process = new Process { StartInfo = psi };
        try
        {
            if (!process.Start())
            {
                return null;
            }
        }
        catch (Exception ex) when (ex is System.ComponentModel.Win32Exception or FileNotFoundException or InvalidOperationException)
        {
            return null;
        }

        using var linkedCts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        linkedCts.CancelAfter(timeout);

        try
        {
            var stdoutTask = process.StandardOutput.ReadToEndAsync(linkedCts.Token);
            var stderrTask = process.StandardError.ReadToEndAsync(linkedCts.Token);
            await process.WaitForExitAsync(linkedCts.Token).ConfigureAwait(false);
            var stdout = await stdoutTask.ConfigureAwait(false);
            _ = await stderrTask.ConfigureAwait(false);
            return process.ExitCode == 0 ? stdout : null;
        }
        catch (OperationCanceledException)
        {
            try
            {
                if (!process.HasExited)
                {
                    process.Kill(entireProcessTree: true);
                }
            }
            catch
            {
                // Best-effort cleanup on probe timeout.
            }

            return null;
        }
        catch (Exception)
        {
            return null;
        }
    }

    internal static bool TryResolveTrustedExecutable(
        string commandName,
        IReadOnlyList<string> arguments,
        out string executablePath,
        out IReadOnlyList<string> effectiveArguments)
    {
        executablePath = string.Empty;
        effectiveArguments = arguments;

        if (string.IsNullOrWhiteSpace(commandName) || commandName.IndexOfAny(['\\', '/', ':']) >= 0)
        {
            return false;
        }

        var pathEnv = Environment.GetEnvironmentVariable("PATH") ?? string.Empty;
        var searchDirs = pathEnv
            .Split(';', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .ToArray();

        bool elevated = IsElevatedProcess.Value;

        // 1. Try direct .exe in trusted PATH directories (never CWD).
        var exeName = commandName.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)
            ? commandName
            : commandName + ".exe";

        foreach (var dir in searchDirs)
        {
            if (elevated && !IsTrustedAdminOwnedDirectory(dir))
            {
                continue;
            }

            var candidate = Path.Combine(dir, exeName);
            if (File.Exists(candidate) && (!elevated || IsTrustedAdminOwnedFile(candidate)))
            {
                executablePath = candidate;
                effectiveArguments = arguments;
                return true;
            }
        }

        // 2. Support standard Windows npm.cmd / pnpm.cmd launchers via sibling node.exe + CLI script
        //    (avoids cmd.exe shell invocation and works cleanly with UseShellExecute = false).
        if (commandName.Equals("npm", StringComparison.OrdinalIgnoreCase)
            || commandName.Equals("pnpm", StringComparison.OrdinalIgnoreCase))
        {
            foreach (var dir in searchDirs)
            {
                if (elevated && !IsTrustedAdminOwnedDirectory(dir))
                {
                    continue;
                }

                var cmdPath = Path.Combine(dir, commandName + ".cmd");
                if (!File.Exists(cmdPath) || (elevated && !IsTrustedAdminOwnedFile(cmdPath)))
                {
                    continue;
                }

                var nodeExe = Path.Combine(dir, "node.exe");
                if (!File.Exists(nodeExe) || (elevated && !IsTrustedAdminOwnedFile(nodeExe)))
                {
                    // Try resolving trusted node.exe from PATH.
                    nodeExe = searchDirs
                        .Where(d => !elevated || IsTrustedAdminOwnedDirectory(d))
                        .Select(d => Path.Combine(d, "node.exe"))
                        .FirstOrDefault(p => File.Exists(p) && (!elevated || IsTrustedAdminOwnedFile(p))) ?? string.Empty;
                }

                if (string.IsNullOrEmpty(nodeExe))
                {
                    continue;
                }

                var scriptCandidates = commandName.Equals("npm", StringComparison.OrdinalIgnoreCase)
                    ? new[] { Path.Combine(dir, "node_modules", "npm", "bin", "npm-cli.js") }
                    : new[]
                    {
                        Path.Combine(dir, "node_modules", "pnpm", "bin", "pnpm.cjs"),
                        Path.Combine(dir, "node_modules", "corepack", "dist", "pnpm.js"),
                    };

                var cliScript = scriptCandidates.FirstOrDefault(p => File.Exists(p) && (!elevated || IsTrustedAdminOwnedFile(p)));
                if (!string.IsNullOrEmpty(cliScript))
                {
                    executablePath = nodeExe;
                    var list = new List<string>(arguments.Count + 1) { cliScript };
                    list.AddRange(arguments);
                    effectiveArguments = list;
                    return true;
                }
            }
        }

        return false;
    }

    internal static bool IsTrustedAdminOwnedDirectory(string directoryPath)
    {
        return IsTrustedAdminOwnedPath(directoryPath, isDirectory: true);
    }

    private static bool IsTrustedAdminOwnedFile(string path) => IsTrustedAdminOwnedPath(path, isDirectory: false);

    private static bool IsTrustedAdminOwnedPath(string path, bool isDirectory)
    {
        if (!OperatingSystem.IsWindows() || !IsWithinTrustedInstallRoot(path,
                Environment.GetFolderPath(Environment.SpecialFolder.Windows),
                Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
                Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86))) return false;
        try
        {
            string directory = isDirectory ? path : Path.GetDirectoryName(path)!;
            using var chain = ScanPathSafety.OpenDirectory(directory);
            for (string? current = directory; current is not null; current = Path.GetDirectoryName(Path.TrimEndingDirectorySeparator(current)))
            {
                var acl = new DirectoryInfo(current).GetAccessControl(AccessControlSections.Access | AccessControlSections.Owner);
                if (!HasAdminOnlyWriteAccess(new RawSecurityDescriptor(acl.GetSecurityDescriptorBinaryForm(), 0))) return false;
            }
            if (isDirectory) return true;
            using var file = ScanPathSafety.OpenPinned(path, AiDiskCleaner.Native.V4ScanNative.FILE_READ_ATTRIBUTES);
            ScanPathSafety.ValidateEntry(path, ScanPathSafety.InspectHandle(file), chain.VolumeSerial, isDirectory: false);
            var fileAcl = new FileInfo(path).GetAccessControl(AccessControlSections.Access | AccessControlSections.Owner);
            return HasAdminOnlyWriteAccess(new RawSecurityDescriptor(fileAcl.GetSecurityDescriptorBinaryForm(), 0));
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or System.Security.SecurityException)
        {
            return false;
        }
    }

    internal static bool IsWithinTrustedInstallRoot(string path, string windows, params string[] programRoots)
    {
        if (!UnifiedPathGuard.TryNormalizeLocalWindowsPath(path, out var normalized, out _, out _)) return false;
        var roots = programRoots.AsEnumerable();
        if (!string.IsNullOrWhiteSpace(windows)) roots = roots.Concat([Path.Join(windows, "System32"), Path.Join(windows, "SysWOW64")]);
        return roots.Any(root => UnifiedPathGuard.TryNormalizeLocalWindowsPath(root, out var normRoot, out _, out _)
            && (normalized.Equals(normRoot, StringComparison.OrdinalIgnoreCase)
                || normalized.StartsWith(normRoot.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase)));
    }

    internal static bool HasAdminOnlyWriteAccess(RawSecurityDescriptor descriptor)
    {
        static bool Trusted(SecurityIdentifier? sid) => sid?.Value is "S-1-5-18" or "S-1-5-32-544"
            or "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";
        if (!Trusted(descriptor.Owner) || descriptor.DiscretionaryAcl is not { } dacl) return false;
        const int mutation = (int)(FileSystemRights.Write | FileSystemRights.Delete | FileSystemRights.DeleteSubdirectoriesAndFiles
            | FileSystemRights.ChangePermissions | FileSystemRights.TakeOwnership) | unchecked((int)0x50000000); // GENERIC_WRITE / ALL
        foreach (GenericAce entry in dacl)
        {
            if ((entry.AceFlags & AceFlags.InheritOnly) != 0) continue;
            if (entry is not CommonAce ace || ace.IsCallback) return false;
            // Conservative effective-access bound: group membership and deny interactions cannot widen this allowlist.
            if (ace.AceQualifier == AceQualifier.AccessAllowed && !Trusted(ace.SecurityIdentifier)
                && (ace.AccessMask & mutation) != 0) return false;
        }
        return true;
    }

    private static bool CheckIsElevated()
    {
        if (!OperatingSystem.IsWindows())
        {
            return false;
        }

        try
        {
            using var identity = WindowsIdentity.GetCurrent();
            var principal = new WindowsPrincipal(identity);
            return principal.IsInRole(WindowsBuiltInRole.Administrator);
        }
        catch
        {
            return true; // Fail-closed: assume elevated if check fails.
        }
    }
}

/// <summary>
/// Dynamically resolves redirected Windows/Dev/AI cache and model roots from environment variables
/// and strictly whitelisted bounded-timeout official read-only CLI queries.
/// </summary>
public sealed class EnvAndCliPathResolver : IEnvAndCliPathResolver
{
    public static readonly TimeSpan DefaultCliTimeout = TimeSpan.FromMilliseconds(1500);

    private static readonly (string EnvVar, string Ecosystem, bool IsPathList)[] TrackedEnvVars =
    {
        ("TEMP", "system-temp", false),
        ("TMP", "system-temp", false),
        ("NPM_CONFIG_CACHE", "npm", false),
        ("npm_config_cache", "npm", false),
        ("PNPM_HOME", "pnpm", false),
        ("PNPM_STORE_DIR", "pnpm", false),
        ("YARN_CACHE_FOLDER", "yarn", false),
        ("PIP_CACHE_DIR", "pip", false),
        ("UV_CACHE_DIR", "uv", false),
        ("CARGO_HOME", "cargo", false),
        ("RUSTUP_HOME", "rustup", false),
        ("CARGO_TARGET_DIR", "cargo", false),
        ("GOCACHE", "go", false),
        ("GOMODCACHE", "go", false),
        ("GOPATH", "go", true),
        ("NUGET_PACKAGES", "nuget", false),
        ("NUGET_HTTP_CACHE_PATH", "nuget", false),
        ("NUGET_SCRATCH", "nuget", false),
        ("GRADLE_USER_HOME", "gradle", false),
        ("ANDROID_HOME", "android", false),
        ("ANDROID_SDK_ROOT", "android", false),
        ("PLAYWRIGHT_BROWSERS_PATH", "playwright", false),
        ("HF_HOME", "huggingface", false),
        ("HF_HUB_CACHE", "huggingface", false),
        ("HUGGINGFACE_HUB_CACHE", "huggingface", false),
        ("TORCH_HOME", "pytorch", false),
        ("OLLAMA_MODELS", "ollama", false),
        ("LM_STUDIO_MODELS", "lm-studio", false),
        ("LM_STUDIO_HOME", "lm-studio", false),
    };

    private readonly Func<string, string?> _envGetter;
    private readonly ICliProbeRunner _cliRunner;
    private readonly TimeSpan _cliTimeout;
    private readonly IReadOnlyList<string> _extraEnvVars;

    public EnvAndCliPathResolver(
        Func<string, string?>? envGetter = null,
        ICliProbeRunner? cliRunner = null,
        TimeSpan? cliTimeout = null,
        IEnumerable<string>? additionalEnvVars = null)
    {
        _envGetter = envGetter ?? Environment.GetEnvironmentVariable;
        _cliRunner = cliRunner ?? new ProcessCliProbeRunner();
        _cliTimeout = cliTimeout ?? DefaultCliTimeout;
        _extraEnvVars = additionalEnvVars?
            .Where(static v => !string.IsNullOrWhiteSpace(v))
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .ToArray() ?? Array.Empty<string>();
    }

    public string Name => nameof(EnvAndCliPathResolver);
    public string DisplayName => "ENV & Official CLI Path Resolver (DP1)";

    public async Task<IReadOnlyList<ResolvedDynamicPath>> ResolveAllAsync(
        bool enableCliProbes,
        CancellationToken ct)
    {
        var results = new List<ResolvedDynamicPath>();
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        void TryAdd(string key, string sourceKind, string? rawPath, string ecosystem, string evidence, bool isPathList)
        {
            if (string.IsNullOrWhiteSpace(rawPath))
            {
                return;
            }

            // ONLY split path-list variables (e.g. GOPATH). Single-directory env vars (like TEMP) may legally
            // contain ';' in Windows folder names and MUST NOT be split on ';'!
            IEnumerable<string> candidates = isPathList
                ? rawPath.Split(';', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
                : new[] { rawPath.Trim() };

            foreach (var candidate in candidates)
            {
                if (!UnifiedPathGuard.TryNormalizeLocalWindowsPath(candidate, out var normalized, out _, out _))
                {
                    continue;
                }

                // Never treat a bare drive root (C:\, D:\) as a cache directory.
                if (normalized.Length <= 3)
                {
                    continue;
                }

                var dedupeKey = $"{key}|{normalized}";
                if (seen.Add(dedupeKey))
                {
                    results.Add(new ResolvedDynamicPath(key, sourceKind, normalized, ecosystem, evidence));
                }
            }
        }

        // 1. Environment variables (0 ms, cross-drive aware).
        var queriedEnvKeys = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var (envVar, ecosystem, isPathList) in TrackedEnvVars)
        {
            ct.ThrowIfCancellationRequested();
            queriedEnvKeys.Add(envVar);
            var value = _envGetter(envVar);
            if (!string.IsNullOrWhiteSpace(value))
            {
                TryAdd(envVar, "ENV", value, ecosystem, $"Environment variable {envVar}={value}", isPathList);
            }
        }

        // Also resolve any additional envVars declared dynamically by loaded external rule packs.
        foreach (var extraEnv in _extraEnvVars)
        {
            ct.ThrowIfCancellationRequested();
            if (!queriedEnvKeys.Add(extraEnv))
            {
                continue;
            }

            var value = _envGetter(extraEnv);
            if (!string.IsNullOrWhiteSpace(value))
            {
                TryAdd(extraEnv, "ENV", value, "rule-pack-env", $"Rule-declared environment variable {extraEnv}={value}", isPathList: false);
            }
        }

        // Check LM Studio settings file under USERPROFILE if available.
        var userProfile = _envGetter("USERPROFILE");
        if (!string.IsNullOrWhiteSpace(userProfile))
        {
            var lmSettingsPath = Path.Combine(userProfile, ".lmstudio", "settings.json");
            var lmModelsDir = TryReadLmStudioModelsDirectory(lmSettingsPath);
            if (!string.IsNullOrWhiteSpace(lmModelsDir))
            {
                TryAdd("LM_STUDIO_MODELS", "CONFIG", lmModelsDir, "lm-studio", $"LM Studio settings.json downloadsDirectory={lmModelsDir}", isPathList: false);
            }
        }

        if (!enableCliProbes)
        {
            return results;
        }

        // 2. Bounded-timeout official read-only CLI probes (run concurrently).
        var probeTasks = new List<Task<IReadOnlyList<(string Key, string Path, string Ecosystem, string Evidence)>>>
        {
            ProbeSingleLineAsync("go env GOCACHE", "go", new[] { "env", "GOCACHE" }, "go", ct),
            ProbeSingleLineAsync("go env GOMODCACHE", "go", new[] { "env", "GOMODCACHE" }, "go", ct),
            ProbeSingleLineAsync("uv cache dir", "uv", new[] { "cache", "dir" }, "uv", ct),
            ProbeSingleLineAsync("pnpm store path", "pnpm", new[] { "store", "path" }, "pnpm", ct),
            ProbeSingleLineAsync("npm config get cache", "npm", new[] { "config", "get", "cache" }, "npm", ct),
            ProbeNugetLocalsAsync(ct),
        };

        var probeOutputs = await Task.WhenAll(probeTasks).ConfigureAwait(false);
        foreach (var batch in probeOutputs)
        {
            foreach (var item in batch)
            {
                TryAdd(item.Key, "CLI", item.Path, item.Ecosystem, item.Evidence, isPathList: false);
            }
        }

        return results;
    }

    private async Task<IReadOnlyList<(string Key, string Path, string Ecosystem, string Evidence)>> ProbeSingleLineAsync(
        string probeKey,
        string executable,
        string[] args,
        string ecosystem,
        CancellationToken ct)
    {
        var output = await _cliRunner.RunReadOnlyAsync(executable, args, _cliTimeout, ct).ConfigureAwait(false);
        if (string.IsNullOrWhiteSpace(output))
        {
            return Array.Empty<(string, string, string, string)>();
        }

        var firstLine = output
            .Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
            .FirstOrDefault();

        if (string.IsNullOrWhiteSpace(firstLine)
            || firstLine.Equals("undefined", StringComparison.OrdinalIgnoreCase)
            || firstLine.Equals("null", StringComparison.OrdinalIgnoreCase))
        {
            return Array.Empty<(string, string, string, string)>();
        }

        return new[] { (probeKey, firstLine, ecosystem, $"CLI probe '{probeKey}' -> {firstLine}") };
    }

    private async Task<IReadOnlyList<(string Key, string Path, string Ecosystem, string Evidence)>> ProbeNugetLocalsAsync(
        CancellationToken ct)
    {
        var output = await _cliRunner
            .RunReadOnlyAsync("dotnet", new[] { "nuget", "locals", "all", "--list" }, _cliTimeout, ct)
            .ConfigureAwait(false);

        if (string.IsNullOrWhiteSpace(output))
        {
            return Array.Empty<(string, string, string, string)>();
        }

        var list = new List<(string Key, string Path, string Ecosystem, string Evidence)>();
        foreach (var line in output.Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            var colon = line.IndexOf(':');
            if (colon <= 0 || colon >= line.Length - 1)
            {
                continue;
            }

            var label = line[..colon].Trim().ToLowerInvariant();
            var path = line[(colon + 1)..].Trim();
            if (string.IsNullOrWhiteSpace(path))
            {
                continue;
            }

            var key = label switch
            {
                "http-cache" => "dotnet nuget locals http-cache",
                "temp" => "dotnet nuget locals temp",
                "plugins-cache" => "dotnet nuget locals plugins-cache",
                "global-packages" => "NUGET_PACKAGES",
                _ => "dotnet nuget locals all --list",
            };

            list.Add((key, path, "nuget", $"CLI probe 'dotnet nuget locals all --list' ({label}) -> {path}"));
        }

        return list;
    }

    private static string? TryReadLmStudioModelsDirectory(string settingsPath)
    {
        if (!File.Exists(settingsPath))
        {
            return null;
        }

        try
        {
            using var doc = JsonDocument.Parse(File.ReadAllText(settingsPath));
            if (doc.RootElement.ValueKind != JsonValueKind.Object)
            {
                return null;
            }

            if (doc.RootElement.TryGetProperty("downloadsDirectory", out var dirEl)
                && dirEl.ValueKind == JsonValueKind.String)
            {
                return dirEl.GetString();
            }

            if (doc.RootElement.TryGetProperty("modelsDirectory", out var modelsEl)
                && modelsEl.ValueKind == JsonValueKind.String)
            {
                return modelsEl.GetString();
            }
        }
        catch
        {
            // Ignore unreadable or non-standard local config.
        }

        return null;
    }
}
