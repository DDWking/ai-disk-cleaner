using System.Diagnostics;
using System.IO;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
using System.Text.Json;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.Core.Execution;

/// <summary>
/// Strictly validated executable + discrete argument list ready for ProcessStartInfo.ArgumentList
/// execution with UseShellExecute = false (zero shell string interpolation).
/// </summary>
public sealed record ValidatedCommandSpec(
    string ExecutablePath,
    IReadOnlyList<string> Arguments,
    string DisplaySummary,
    bool IsReadOnlyProbe = false)
{
    public string? ScriptPath { get; init; }
}

public sealed record CommandRunResult(
    int ExitCode,
    string StandardOutput,
    string StandardError);

public interface IProcessCommandRunner
{
    Task<CommandRunResult> RunAsync(
        ValidatedCommandSpec command,
        CancellationToken ct);
}

/// <summary>
/// Default ProcessStartInfo runner using ArgumentList + UseShellExecute = false exclusively.
/// Enforces trusted executable privilege checks when elevated and translates internal child-process
/// timeouts into per-order <see cref="TimeoutException"/> rather than aborting the whole batch.
/// </summary>
public sealed class ProcessCommandRunner : IProcessCommandRunner
{
    private readonly TimeSpan _timeout;

    public ProcessCommandRunner(TimeSpan? timeout = null)
    {
        _timeout = timeout ?? TimeSpan.FromMinutes(2);
    }

    public async Task<CommandRunResult> RunAsync(ValidatedCommandSpec command, CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();

        if (!Path.IsPathFullyQualified(command.ExecutablePath) || !File.Exists(command.ExecutablePath))
        {
            throw new FileNotFoundException($"Validated command executable was not found at a trusted path: '{command.ExecutablePath}'.");
        }

        if (!NativeCommandValidator.IsExecutableSafeForCurrentPrivilege(command.ExecutablePath))
        {
            throw new UnauthorizedAccessException(
                $"Refused to launch untrusted or user-writable executable '{command.ExecutablePath}' under current privilege level.");
        }

        if (command.ExecutablePath.EndsWith(".cmd", StringComparison.OrdinalIgnoreCase) ||
            command.ExecutablePath.EndsWith(".bat", StringComparison.OrdinalIgnoreCase))
            throw new UnauthorizedAccessException("Batch wrappers must be resolved to a validated executable and CLI script.");
        if (command.ScriptPath is { } script &&
            (command.Arguments.Count == 0 || command.Arguments[0] != script ||
             !NativeCommandValidator.IsExecutableSafeForCurrentPrivilege(script)))
            throw new UnauthorizedAccessException("The CLI script is missing, changed or untrusted.");

        var psi = new ProcessStartInfo
        {
            FileName = command.ExecutablePath,
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8,
        };

        foreach (var arg in command.Arguments)
        {
            psi.ArgumentList.Add(arg);
        }

        using var process = Process.Start(psi)
            ?? throw new IOException($"Failed to start process '{command.ExecutablePath}'.");

        using var timeoutCts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        timeoutCts.CancelAfter(_timeout);

        var stdoutTask = process.StandardOutput.ReadToEndAsync(timeoutCts.Token);
        var stderrTask = process.StandardError.ReadToEndAsync(timeoutCts.Token);

        try
        {
            await process.WaitForExitAsync(timeoutCts.Token).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested)
        {
            // Internal process timeout: kill child tree and throw TimeoutException so only this order fails.
            TryTerminateProcessTree(process);
            throw new TimeoutException($"Command '{command.DisplaySummary}' timed out after {_timeout.TotalSeconds:F0}s.");
        }
        catch (OperationCanceledException)
        {
            TryTerminateProcessTree(process);
            throw;
        }

        var stdout = await stdoutTask.ConfigureAwait(false);
        var stderr = await stderrTask.ConfigureAwait(false);
        return new CommandRunResult(process.ExitCode, stdout, stderr);
    }

    private static void TryTerminateProcessTree(Process process)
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
            // Process already exited or cannot be terminated
        }
    }
}

/// <summary>
/// Strict whitelist and argument-list validator for ExecutorAction.NativeCommand and ExecutorAction.CompactOs.
/// Physically forbids cmd.exe / powershell interpolation, rejects all non-whitelisted tokens,
/// requires WOF flags for both CompactOs modes, and guards against elevated user-writable PATH hijacking.
/// </summary>
public static class NativeCommandValidator
{
    private static readonly char[] ForbiddenShellChars = ['&', '|', ';', '>', '<', '`', '$', '\r', '\n', '\0', '^', '%', '!'];

    private static readonly HashSet<string> AllowedCompactAlgorithms = new(StringComparer.OrdinalIgnoreCase)
    {
        "xpress4k",
        "xpress8k",
        "xpress16k",
        "lzx",
    };

    private static readonly SecurityIdentifier SystemSid = new(WellKnownSidType.LocalSystemSid, null);
    private static readonly SecurityIdentifier AdministratorsSid = new(WellKnownSidType.BuiltinAdministratorsSid, null);
    private static readonly SecurityIdentifier TrustedInstallerSid = new("S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464");

    private sealed record WhitelistEntry(
        string[] ExecutableAliases,
        string CanonicalExecutable,
        bool ResolveFromSystem32,
        bool IsReadOnlyProbe,
        string[] ExactArguments,
        string Summary);

    private static readonly WhitelistEntry[] NativeCommandWhitelist =
    [
        new(["dism", "dism.exe"], "dism.exe", true, true, ["/Online", "/Cleanup-Image", "/AnalyzeComponentStore"], "DISM WinSxS component store analysis"),
        new(["powercfg", "powercfg.exe"], "powercfg.exe", true, true, ["/a"], "PowerCfg sleep/hibernation state probe"),
        new(["uv", "uv.exe"], "uv", false, false, ["cache", "prune"], "uv cache prune"),
        new(["pnpm", "pnpm.exe", "pnpm.cmd"], "pnpm", false, false, ["store", "prune"], "pnpm store prune"),
        new(["npm", "npm.exe", "npm.cmd"], "npm", false, false, ["cache", "clean", "--force"], "npm cache clean --force"),
        new(["go", "go.exe"], "go", false, false, ["clean", "-cache"], "go clean -cache"),
        new(["dotnet", "dotnet.exe"], "dotnet", false, false, ["nuget", "locals", "temp", "--clear"], "dotnet nuget locals temp --clear"),
        new(["hf", "hf.exe"], "hf", false, true, ["cache", "verify"], "Hugging Face cache verify"),
    ];

    public static bool TryValidateNativeCommand(
        string? rawCanonicalCommand,
        out ValidatedCommandSpec? spec,
        out string rejectionReason)
    {
        spec = null;
        rejectionReason = string.Empty;

        if (string.IsNullOrWhiteSpace(rawCanonicalCommand))
        {
            rejectionReason = "NativeCommand requires a non-empty whitelisted CanonicalCommand.";
            return false;
        }

        if (rawCanonicalCommand.IndexOfAny(ForbiddenShellChars) >= 0)
        {
            rejectionReason = "NativeCommand contains forbidden shell metacharacters.";
            return false;
        }

        if (!TryTokenizeStrict(rawCanonicalCommand, out var tokens) || tokens.Count < 2)
        {
            rejectionReason = "NativeCommand failed strict tokenization.";
            return false;
        }

        var exeToken = tokens[0];
        var exeLeaf = Path.GetFileName(exeToken);

        // Explicitly reject shell interpreters regardless of arguments
        if (exeLeaf.Equals("cmd", StringComparison.OrdinalIgnoreCase) ||
            exeLeaf.Equals("cmd.exe", StringComparison.OrdinalIgnoreCase) ||
            exeLeaf.Equals("powershell", StringComparison.OrdinalIgnoreCase) ||
            exeLeaf.Equals("powershell.exe", StringComparison.OrdinalIgnoreCase) ||
            exeLeaf.Equals("pwsh", StringComparison.OrdinalIgnoreCase) ||
            exeLeaf.Equals("pwsh.exe", StringComparison.OrdinalIgnoreCase) ||
            exeLeaf.Equals("wscript.exe", StringComparison.OrdinalIgnoreCase) ||
            exeLeaf.Equals("cscript.exe", StringComparison.OrdinalIgnoreCase) ||
            exeLeaf.Equals("mshta.exe", StringComparison.OrdinalIgnoreCase))
        {
            rejectionReason = $"Shell interpreter '{exeLeaf}' is strictly forbidden in NativeCommand.";
            return false;
        }

        var argCount = tokens.Count - 1;
        foreach (var entry in NativeCommandWhitelist)
        {
            var exeMatches = entry.ExecutableAliases.Any(alias =>
                exeToken.Equals(alias, StringComparison.OrdinalIgnoreCase) ||
                (entry.ResolveFromSystem32 &&
                 exeToken.Equals(Path.Combine(Environment.SystemDirectory, alias), StringComparison.OrdinalIgnoreCase)));

            if (!exeMatches || entry.ExactArguments.Length != argCount)
            {
                continue;
            }

            var allMatch = true;
            for (var i = 0; i < argCount; i++)
            {
                if (!tokens[i + 1].Equals(entry.ExactArguments[i], StringComparison.OrdinalIgnoreCase))
                {
                    allMatch = false;
                    break;
                }
            }

            if (allMatch)
            {
                var resolvedExe = entry.ResolveFromSystem32
                    ? Path.Combine(Environment.SystemDirectory, entry.CanonicalExecutable)
                    : ResolveTrustedNonSystemExecutable(entry.CanonicalExecutable);

                // Always emit a defensive copy of the hardcoded canonical arguments from the whitelist entry itself
                spec = new ValidatedCommandSpec(
                    resolvedExe,
                    entry.ExactArguments.ToArray(),
                    entry.Summary,
                    entry.IsReadOnlyProbe);
                if (resolvedExe.EndsWith(".cmd", StringComparison.OrdinalIgnoreCase))
                {
                    if (!TryResolveNodeWrapper(spec, out spec))
                    {
                        rejectionReason = "Cannot resolve a trusted Node runtime and CLI script for the batch wrapper.";
                        return false;
                    }
                }
                return true;
            }
        }

        rejectionReason = $"Command '{rawCanonicalCommand.Trim()}' is not in the DP7 NativeCommand whitelist.";
        return false;
    }

    public static bool TryValidateCompactOs(
        SignedCleanupOrder order,
        IReadOnlyList<string> normalizedSelectedPaths,
        IExecutionPathFence pathFence,
        out ValidatedCommandSpec? spec,
        out string targetDirectory,
        out string rejectionReason)
    {
        spec = null;
        targetDirectory = string.Empty;
        rejectionReason = string.Empty;

        var args = new List<string>();
        bool hasCompress = false;
        bool hasUncompress = false;
        bool hasQuiet = false;
        bool hasIgnore = false;
        string? exeAlgorithm = null;
        bool bareExeFlag = false;
        string? parsedDir = null;

        if (!string.IsNullOrWhiteSpace(order.CanonicalCommand))
        {
            if (order.CanonicalCommand.IndexOfAny(ForbiddenShellChars) >= 0)
            {
                rejectionReason = "CompactOs command contains forbidden shell metacharacters.";
                return false;
            }

            if (!TryTokenizeStrict(order.CanonicalCommand, out var tokens) || tokens.Count < 2)
            {
                rejectionReason = "CompactOs command failed strict tokenization.";
                return false;
            }

            var exeToken = tokens[0];
            var compactSysPath = Path.Combine(Environment.SystemDirectory, "compact.exe");
            if (!exeToken.Equals("compact", StringComparison.OrdinalIgnoreCase) &&
                !exeToken.Equals("compact.exe", StringComparison.OrdinalIgnoreCase) &&
                !exeToken.Equals(compactSysPath, StringComparison.OrdinalIgnoreCase))
            {
                rejectionReason = "CompactOs only permits compact.exe.";
                return false;
            }

            for (var i = 1; i < tokens.Count; i++)
            {
                var tok = tokens[i];
                if (tok.Equals("/c", StringComparison.OrdinalIgnoreCase))
                {
                    hasCompress = true;
                }
                else if (tok.Equals("/u", StringComparison.OrdinalIgnoreCase))
                {
                    hasUncompress = true;
                }
                else if (tok.Equals("/i", StringComparison.OrdinalIgnoreCase))
                {
                    hasIgnore = true;
                }
                else if (tok.Equals("/q", StringComparison.OrdinalIgnoreCase))
                {
                    hasQuiet = true;
                }
                else if (tok.Equals("/exe", StringComparison.OrdinalIgnoreCase))
                {
                    bareExeFlag = true;
                }
                else if (tok.StartsWith("/exe:", StringComparison.OrdinalIgnoreCase))
                {
                    var algo = tok[5..];
                    if (!AllowedCompactAlgorithms.Contains(algo))
                    {
                        rejectionReason = $"CompactOs algorithm '{algo}' is not allowed (permitted: xpress4k, xpress8k, xpress16k, lzx).";
                        return false;
                    }

                    exeAlgorithm = algo.ToLowerInvariant();
                }
                else if (tok.StartsWith("/s:", StringComparison.OrdinalIgnoreCase))
                {
                    var dir = tok[3..].Trim('"');
                    if (string.IsNullOrWhiteSpace(dir))
                    {
                        rejectionReason = "CompactOs /s:<dir> requires a target directory.";
                        return false;
                    }

                    if (parsedDir is not null)
                    {
                        rejectionReason = "CompactOs accepts only one /s:<dir> target.";
                        return false;
                    }

                    parsedDir = dir;
                }
                else
                {
                    rejectionReason = $"CompactOs flag '{tok}' is not in the strict allowed flag set (/c, /u, /s:<dir>, /i, /q, /exe:...).";
                    return false;
                }
            }
        }
        else
        {
            // Structured ActionOptionsJson fallback when CanonicalCommand is omitted
            if (normalizedSelectedPaths.Count != 1)
            {
                rejectionReason = "CompactOs without CanonicalCommand requires exactly one selected target directory.";
                return false;
            }

            parsedDir = normalizedSelectedPaths[0];
            hasIgnore = true;
            hasQuiet = true;

            try
            {
                using var doc = JsonDocument.Parse(string.IsNullOrWhiteSpace(order.ActionOptionsJson) ? "{}" : order.ActionOptionsJson);
                if (doc.RootElement.ValueKind != JsonValueKind.Object)
                {
                    rejectionReason = "CompactOs ActionOptionsJson must be a JSON object.";
                    return false;
                }

                var root = doc.RootElement;
                var mode = root.TryGetProperty("mode", out var modeProp) && modeProp.ValueKind == JsonValueKind.String
                    ? modeProp.GetString()
                    : "compress";

                if (string.Equals(mode, "uncompress", StringComparison.OrdinalIgnoreCase))
                {
                    hasUncompress = true;
                }
                else if (string.Equals(mode, "compress", StringComparison.OrdinalIgnoreCase))
                {
                    hasCompress = true;
                }
                else
                {
                    rejectionReason = $"Invalid CompactOs mode '{mode}'.";
                    return false;
                }

                if (root.TryGetProperty("algorithm", out var algoProp) && algoProp.ValueKind == JsonValueKind.String)
                {
                    var algo = algoProp.GetString() ?? string.Empty;
                    if (!AllowedCompactAlgorithms.Contains(algo))
                    {
                        rejectionReason = $"Invalid CompactOs algorithm '{algo}'.";
                        return false;
                    }

                    exeAlgorithm = algo.ToLowerInvariant();
                }
                else if (hasCompress)
                {
                    exeAlgorithm = "lzx";
                }
                else
                {
                    bareExeFlag = true;
                }
            }
            catch (JsonException ex)
            {
                rejectionReason = "Invalid CompactOs ActionOptionsJson: " + ex.Message;
                return false;
            }
        }

        if (hasCompress == hasUncompress)
        {
            rejectionReason = "CompactOs requires exactly one of /c (compress) or /u (uncompress).";
            return false;
        }

        // Enforce WOF (/exe) semantics on BOTH compress and uncompress (never fall back to legacy NTFS compression)
        if (hasCompress && exeAlgorithm is null)
        {
            rejectionReason = "CompactOs /c requires an explicit WOF algorithm (/exe:xpress4k|xpress8k|xpress16k|lzx).";
            return false;
        }

        if (hasUncompress && !bareExeFlag && exeAlgorithm is null)
        {
            rejectionReason = "CompactOs /u requires WOF decompression flag (/exe or /exe:<algorithm>).";
            return false;
        }

        if (string.IsNullOrWhiteSpace(parsedDir))
        {
            if (normalizedSelectedPaths.Count == 1)
            {
                parsedDir = normalizedSelectedPaths[0];
            }
            else
            {
                rejectionReason = "CompactOs requires /s:<dir> specifying a single target directory.";
                return false;
            }
        }

        var fence = pathFence.Evaluate(parsedDir, ExecutorAction.CompactOs);
        if (!fence.IsAllowed)
        {
            rejectionReason = "CompactOs target blocked by Gate 3 fence: " + fence.Reason;
            return false;
        }

        // Verify CompactOs target directory is strictly within the signed selected subset
        if (!ReviewSignatureCodec.IsStrictOrEqualPathSubset(new[] { fence.CanonicalPath }, normalizedSelectedPaths))
        {
            rejectionReason = $"CompactOs target '{fence.CanonicalPath}' is outside signed SelectedSubsetPaths.";
            return false;
        }

        targetDirectory = fence.CanonicalPath;

        args.Add(hasCompress ? "/c" : "/u");
        args.Add("/s:" + targetDirectory);
        if (hasIgnore)
        {
            args.Add("/i");
        }

        if (hasQuiet)
        {
            args.Add("/q");
        }

        if (exeAlgorithm is not null)
        {
            args.Add("/exe:" + exeAlgorithm);
        }
        else if (bareExeFlag && hasUncompress)
        {
            args.Add("/exe");
        }

        spec = new ValidatedCommandSpec(
            Path.Combine(Environment.SystemDirectory, "compact.exe"),
            args,
            $"compact.exe {string.Join(' ', args)}",
            IsReadOnlyProbe: false);
        return true;
    }

    internal static bool IsCurrentProcessElevated()
    {
        try
        {
            using var identity = WindowsIdentity.GetCurrent();
            var principal = new WindowsPrincipal(identity);
            return principal.IsInRole(WindowsBuiltInRole.Administrator);
        }
        catch
        {
            return true;
        }
    }

    /// <summary>
    /// Verifies that an executable is safe to launch under the current privilege level:
    /// rejects reparse chains; under elevation, requires privileged ownership and no effective
    /// non-admin mutation grants on the executable or its ancestors.
    /// </summary>
    public static bool IsExecutableSafeForCurrentPrivilege(string executablePath)
        => IsExecutableSafe(executablePath, IsCurrentProcessElevated());

    internal static bool IsExecutableSafe(string executablePath, bool elevated)
    {
        try
        {
            using var retained = RetainedPathHandle.Open(executablePath);
            if (retained.IsDirectory) return false;
            if (!elevated) return true;
            var parent = Path.GetDirectoryName(retained.CanonicalPath);
            for (string? path = retained.CanonicalPath; path is not null; path = Path.GetDirectoryName(path))
            {
                FileSystemSecurity security = Directory.Exists(path)
                    ? new DirectoryInfo(path).GetAccessControl(AccessControlSections.Access | AccessControlSections.Owner)
                    : new FileInfo(path).GetAccessControl(AccessControlSections.Access | AccessControlSections.Owner);
                if (!IsSecurityDescriptorSafe(security, ancestorOnly: path != retained.CanonicalPath && path != parent)) return false;
            }
            return true;
        }
        catch { return false; }
    }

    internal static bool IsSecurityDescriptorSafe(FileSystemSecurity security, bool ancestorOnly = false)
    {
        try
        {
            var descriptor = new RawSecurityDescriptor(security.GetSecurityDescriptorBinaryForm(), 0);
            if (descriptor.DiscretionaryAcl is null || !IsPrivilegedSid(descriptor.Owner)) return false;
            var dangerousWriteRights = FileSystemRights.WriteExtendedAttributes | FileSystemRights.WriteAttributes |
                FileSystemRights.Delete | FileSystemRights.DeleteSubdirectoriesAndFiles |
                FileSystemRights.ChangePermissions |
                FileSystemRights.TakeOwnership;
            // Creating an unrelated sibling in a distant ancestor cannot replace an already pinned component.
            if (!ancestorOnly) dangerousWriteRights |= FileSystemRights.WriteData | FileSystemRights.AppendData;

            var rules = security.GetAccessRules(includeExplicit: true, includeInherited: true, typeof(SecurityIdentifier));
            foreach (FileSystemAccessRule rule in rules)
            {
                if (rule.AccessControlType != AccessControlType.Allow ||
                    (rule.PropagationFlags & PropagationFlags.InheritOnly) != 0)
                {
                    continue;
                }

                if ((rule.FileSystemRights & dangerousWriteRights) == 0)
                {
                    continue;
                }

                if (rule.IdentityReference is not SecurityIdentifier sid || !IsPrivilegedSid(sid))
                {
                    return false;
                }
            }

            return true;
        }
        catch
        {
            // Fail closed when ACL inspection fails under elevation
            return false;
        }
    }

    private static bool IsPrivilegedSid(SecurityIdentifier? sid) =>
        sid == SystemSid || sid == AdministratorsSid || sid == TrustedInstallerSid;

    internal static bool TryResolveNodeWrapper(ValidatedCommandSpec wrapper, out ValidatedCommandSpec? resolved,
        Func<string, bool>? isSafe = null)
    {
        resolved = null;
        isSafe ??= IsExecutableSafeForCurrentPrivilege;
        var command = Path.GetFileNameWithoutExtension(wrapper.ExecutablePath).ToLowerInvariant();
        if (command is not ("npm" or "pnpm") || !File.Exists(wrapper.ExecutablePath) || !isSafe(wrapper.ExecutablePath)) return false;
        var dir = Path.GetDirectoryName(wrapper.ExecutablePath)!;
        var node = Path.Combine(dir, "node.exe");
        if (!File.Exists(node) || !isSafe(node)) node = ResolveTrustedNonSystemExecutable("node");
        if (!Path.IsPathFullyQualified(node) || !File.Exists(node) || !isSafe(node)) return false;
        string[] candidates = command == "npm" ? [Path.Combine(dir, "node_modules", "npm", "bin", "npm-cli.js")]
            : [Path.Combine(dir, "node_modules", "pnpm", "bin", "pnpm.cjs"), Path.Combine(dir, "node_modules", "corepack", "dist", "pnpm.js")];
        var script = candidates.FirstOrDefault(path => File.Exists(path) && isSafe(path));
        if (script is null) return false;
        resolved = wrapper with { ExecutablePath = node, ScriptPath = script, Arguments = new[] { script }.Concat(wrapper.Arguments).ToArray() };
        return true;
    }

    private static string ResolveTrustedNonSystemExecutable(string commandName)
    {
        var pathEnv = Environment.GetEnvironmentVariable("PATH");
        if (!string.IsNullOrWhiteSpace(pathEnv))
        {
            string[] extensions = commandName is "npm" or "pnpm" ? [".exe", ".cmd"] : [".exe"];
            foreach (var dir in pathEnv.Split(Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries))
            {
                var trimmedDir = dir.Trim().Trim('"');
                if (string.IsNullOrWhiteSpace(trimmedDir) || !Path.IsPathFullyQualified(trimmedDir))
                {
                    continue;
                }

                foreach (var ext in extensions)
                {
                    var candidate = Path.Combine(trimmedDir, commandName + ext);
                    if (File.Exists(candidate) && IsExecutableSafeForCurrentPrivilege(candidate))
                    {
                        return candidate;
                    }
                }
            }
        }

        return commandName;
    }

    private static bool TryTokenizeStrict(string input, out List<string> tokens)
    {
        tokens = new List<string>();
        var current = new StringBuilder();
        var inQuotes = false;

        for (var i = 0; i < input.Length; i++)
        {
            var ch = input[i];
            if (ch == '"')
            {
                inQuotes = !inQuotes;
                continue;
            }

            if (!inQuotes && char.IsWhiteSpace(ch))
            {
                if (current.Length > 0)
                {
                    tokens.Add(current.ToString());
                    current.Clear();
                }

                continue;
            }

            current.Append(ch);
        }

        if (inQuotes)
        {
            return false; // Unterminated quote
        }

        if (current.Length > 0)
        {
            tokens.Add(current.ToString());
        }

        return tokens.Count > 0;
    }
}
