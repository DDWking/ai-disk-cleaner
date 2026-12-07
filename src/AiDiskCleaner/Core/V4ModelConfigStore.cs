using System.IO;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Services;

namespace AiDiskCleaner.Core;

/// <summary>
/// Persistent store for AiDiskCleaner v4's single global <see cref="SingleModelConfig"/>.
/// Commits provider endpoint metadata and DPAPI-encrypted credentials atomically together (rolling back
/// if either file cannot be replaced so a new endpoint is NEVER paired with a stale credential),
/// migrates active v3 <c>settings.json</c> + <c>secrets.dat</c> providers on first launch,
/// and NEVER writes plaintext API keys to JSON.
/// </summary>
public sealed class V4ModelConfigStore
{
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        WriteIndented = true,
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        Converters = { new StoredProtocolConverter() },
    };

    private readonly string? _configDirectoryOverride;
    private readonly object _gate = new();

    public V4ModelConfigStore(string? configDirectoryOverride = null)
    {
        _configDirectoryOverride = string.IsNullOrWhiteSpace(configDirectoryOverride)
            ? null
            : configDirectoryOverride.Trim();
    }

    public string ConfigDirectory => _configDirectoryOverride ?? AppPaths.ConfigDirectory;
    public string ConfigFilePath => Path.Combine(ConfigDirectory, "v4-model-config.json");
    public string SecretFilePath => Path.Combine(ConfigDirectory, "v4-model-secret.dpapi");

    public SingleModelConfig Load()
    {
        lock (_gate)
        {
            using var storageLock = new StorageLock(ConfigDirectory);
            if (!File.Exists(ConfigFilePath))
            {
                var migrated = TryMigrateLegacyV3Config();
                if (migrated is not null)
                {
                    return migrated;
                }
            }

            PersistedModelDto? dto = null;
            try
            {
                if (File.Exists(ConfigFilePath))
                {
                    var raw = File.ReadAllText(ConfigFilePath, Encoding.UTF8);
                    dto = JsonSerializer.Deserialize<PersistedModelDto>(raw, JsonOptions);
                }
            }
            catch (Exception ex)
            {
                AppLog.Error("V4ModelConfig", "Failed to read v4-model-config.json; falling back to defaults.", ex);
            }

            string apiKey = LoadEncryptedApiKey(dto?.BaseUrl);

            if (dto is null)
            {
                return new SingleModelConfig(
                    BaseUrl: string.Empty,
                    ApiKey: apiKey,
                    ModelId: string.Empty,
                    PreferredProtocol: LlmWireProtocol.OpenAiCompletions,
                    ContextWindowTokens: 128_000,
                    MaxOutputTokens: 8_192,
                    EnableThinking: true);
            }

            return new SingleModelConfig(
                BaseUrl: (dto.BaseUrl ?? string.Empty).Trim(),
                ApiKey: apiKey,
                ModelId: (dto.ModelId ?? string.Empty).Trim(),
                PreferredProtocol: dto.PreferredProtocol,
                ContextWindowTokens: Math.Clamp(dto.ContextWindowTokens, 8_192, 2_000_000),
                MaxOutputTokens: Math.Clamp(dto.MaxOutputTokens, 512, 131_072),
                EnableThinking: dto.EnableThinking,
                ReasoningEffort: dto.ReasoningEffort);
        }
    }

    /// <summary>
    /// Atomically persists both the DPAPI-encrypted credential and the non-secret JSON config.
    /// If updating or clearing the secret file fails (e.g., DPAPI unavailable or file locked),
    /// the config file is NOT modified so the previous endpoint/key pair stays intact.
    /// If replacing the config file fails after updating the secret file, the prior secret is rolled back.
    /// </summary>
    public bool Save(SingleModelConfig config, out string? errorMessage)
    {
        ArgumentNullException.ThrowIfNull(config);
        errorMessage = null;

        lock (_gate)
        {
            var utf8NoBom = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false);
            var tmpConfig = ConfigFilePath + "." + Guid.NewGuid().ToString("N")[..8] + ".tmp";
            var tmpSecret = SecretFilePath + "." + Guid.NewGuid().ToString("N")[..8] + ".tmp";

            byte[]? priorSecretBackup = null;
            bool hadPriorSecret = false;
            bool secretMutated = false;
            StorageLock? storageLock = null;

            try
            {
                storageLock = new StorageLock(ConfigDirectory);
                Directory.CreateDirectory(ConfigDirectory);

                var normalizedBaseUrl = (config.BaseUrl ?? string.Empty).Trim();
                var plainKey = config.ApiKey ?? string.Empty;
                string? encryptedCipher = null;
                if (plainKey.Length > 0)
                {
                    // Bind the encrypted API key to the target BaseUrl inside DPAPI ciphertext so even a
                    // crash between file renames can NEVER pair a new key with a previous provider's endpoint!
                    var envelopeJson = JsonSerializer.Serialize(new BoundSecretEnvelope
                    {
                        Version = 2,
                        BaseUrl = normalizedBaseUrl,
                        ApiKey = plainKey,
                    });
                    encryptedCipher = SecretProtector.Protect(envelopeJson);
                    if (string.IsNullOrEmpty(encryptedCipher))
                    {
                        errorMessage = "API Key DPAPI 加密失败，配置未保存（已保留原有配置，绝不写入明文）。";
                        return false;
                    }
                }

                var dto = new PersistedModelDto
                {
                    BaseUrl = normalizedBaseUrl,
                    ModelId = (config.ModelId ?? string.Empty).Trim(),
                    PreferredProtocol = config.PreferredProtocol,
                    ContextWindowTokens = Math.Clamp(config.ContextWindowTokens, 8_192, 2_000_000),
                    MaxOutputTokens = Math.Clamp(config.MaxOutputTokens, 512, 131_072),
                    EnableThinking = config.EnableThinking,
                    ReasoningEffort = config.ReasoningEffort,
                };

                var json = JsonSerializer.Serialize(dto, JsonOptions);

                // Stage both temp files before mutating live files
                File.WriteAllText(tmpConfig, json, utf8NoBom);
                if (encryptedCipher is not null)
                {
                    File.WriteAllText(tmpSecret, encryptedCipher, utf8NoBom);
                }

                // Capture prior secret bytes in memory for rollback if config replacement fails
                if (File.Exists(SecretFilePath))
                {
                    hadPriorSecret = true;
                    priorSecretBackup = File.ReadAllBytes(SecretFilePath);
                }

                // Step 1: Commit secret file FIRST (fails immediately if locked, leaving old config untouched!)
                if (encryptedCipher is not null)
                {
                    File.Move(tmpSecret, SecretFilePath, overwrite: true);
                    secretMutated = true;
                }
                else if (hadPriorSecret)
                {
                    File.Delete(SecretFilePath);
                    secretMutated = true;
                }

                // Step 2: Commit JSON config file
                File.Move(tmpConfig, ConfigFilePath, overwrite: true);
                return true;
            }
            catch (Exception ex)
            {
                // Roll back secret file if Step 1 succeeded but Step 2 failed
                if (secretMutated)
                {
                    try
                    {
                        if (hadPriorSecret && priorSecretBackup is not null)
                        {
                            File.WriteAllBytes(SecretFilePath, priorSecretBackup);
                        }
                        else if (!hadPriorSecret && File.Exists(SecretFilePath))
                        {
                            File.Delete(SecretFilePath);
                        }
                    }
                    catch (Exception rollbackEx)
                    {
                        AppLog.Error("V4ModelConfig", "Failed rolling back secret file after config write error.", rollbackEx);
                    }
                }

                AppLog.Error("V4ModelConfig", "Failed to atomically save v4 model config.", ex);
                errorMessage = "保存模型配置失败（原有配置与密钥已保留未改动）：" + ex.Message;
                return false;
            }
            finally
            {
                TryDeleteTemp(tmpConfig);
                TryDeleteTemp(tmpSecret);
                storageLock?.Dispose();
            }
        }
    }

    public bool TryClearApiKey(out string? errorMessage)
    {
        errorMessage = null;
        lock (_gate)
        {
            try
            {
                using var storageLock = new StorageLock(ConfigDirectory);
                if (File.Exists(SecretFilePath))
                {
                    File.Delete(SecretFilePath);
                }

                return !File.Exists(SecretFilePath);
            }
            catch (Exception ex)
            {
                AppLog.Error("V4ModelConfig", "Failed to clear encrypted API key.", ex);
                errorMessage = "清除加密密钥文件失败（文件可能被占用或无写权限）：" + ex.Message;
                return false;
            }
        }
    }

    public void ClearApiKey() => _ = TryClearApiKey(out _);

    internal static string GetStorageMutexName(string directory)
    {
        string normalized = directory.Replace('/', '\\');
        if (normalized.StartsWith(@"\\?\UNC\", StringComparison.OrdinalIgnoreCase)) normalized = @"\\" + normalized[8..];
        else if (normalized.StartsWith(@"\\?\", StringComparison.Ordinal)) normalized = normalized[4..];
        normalized = Path.TrimEndingDirectorySeparator(Path.GetFullPath(normalized));
        string hash = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(normalized.ToUpperInvariant())));
        return @"Global\AiDiskCleaner.V4ModelConfig." + hash;
    }

    private sealed class StorageLock : IDisposable
    {
        private readonly Mutex _mutex;

        public StorageLock(string directory)
        {
            _mutex = new Mutex(false, GetStorageMutexName(directory));
            try { _mutex.WaitOne(); }
            catch (AbandonedMutexException) { /* Ownership transfers to this thread; endpoint binding still guards crash leftovers. */ }
            catch { _mutex.Dispose(); throw; }
        }

        public void Dispose()
        {
            _mutex.ReleaseMutex();
            _mutex.Dispose();
        }
    }

    public static bool IsConfiguredForAi(SingleModelConfig? config)
        => config is not null
           && !string.IsNullOrWhiteSpace(config.BaseUrl)
           && !string.IsNullOrWhiteSpace(config.ModelId);

    /// <summary>
    /// On first launch after upgrading from v3, imports the active provider and its DPAPI-encrypted
    /// credential from <c>settings.json</c> + <c>secrets.dat</c> inside <see cref="ConfigDirectory"/>.
    /// </summary>
    private SingleModelConfig? TryMigrateLegacyV3Config()
    {
        try
        {
            var legacySettingsPath = Path.Combine(ConfigDirectory, "settings.json");
            if (!File.Exists(legacySettingsPath))
            {
                return null;
            }

            var rawSettings = File.ReadAllText(legacySettingsPath, Encoding.UTF8);
            var legacy = JsonSerializer.Deserialize<AppSettings>(rawSettings);
            if (legacy is null)
            {
                return null;
            }

            legacy.Migrate();
            var provider = legacy.DecisionProvider();
            var modelId = legacy.DecisionModelId();
            if (provider is null || string.IsNullOrWhiteSpace(provider.BaseUrl) || string.IsNullOrWhiteSpace(modelId))
            {
                return null;
            }

            var legacySecrets = LoadLegacySecretsFromDirectory(ConfigDirectory, out bool secretsReadFailed);
            if (secretsReadFailed)
            {
                // Do not persist a keyless v4 config if secrets.dat existed but could not be read (e.g. transiently locked);
                // stay eligible for clean retry on the next launch.
                AppLog.Warn("V4ModelConfig", "Deferred v3 config migration because legacy secrets.dat could not be read.");
                return null;
            }

            // Strictly match ONLY the selected provider's exact ID — NEVER fall back to "default" key for a different provider!
            string apiKey = string.Empty;
            if (!string.IsNullOrWhiteSpace(provider.Id) && legacySecrets.TryGetValue(provider.Id, out var k))
            {
                apiKey = k;
            }

            var migrated = new SingleModelConfig(
                BaseUrl: provider.BaseUrl.Trim(),
                ApiKey: apiKey,
                ModelId: modelId.Trim(),
                PreferredProtocol: LlmWireProtocol.OpenAiCompletions,
                ContextWindowTokens: 128_000,
                MaxOutputTokens: 8_192,
                EnableThinking: true);

            // Persist migrated v4 config cleanly (best-effort; return migrated config even if read-only)
            _ = Save(migrated, out _);
            AppLog.Info("V4ModelConfig", "Migrated active v3 model provider into v4 SingleModelConfig.");
            return migrated;
        }
        catch (Exception ex)
        {
            AppLog.Warn("V4ModelConfig", "Legacy v3 config migration skipped: " + ex.Message);
            return null;
        }
    }

    private static Dictionary<string, string> LoadLegacySecretsFromDirectory(string dir, out bool readFailed)
    {
        readFailed = false;
        var result = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        var secretsPath = Path.Combine(dir, "secrets.dat");
        if (!File.Exists(secretsPath))
        {
            return result;
        }

        try
        {
            using var doc = JsonDocument.Parse(File.ReadAllText(secretsPath, Encoding.UTF8));
            if (doc.RootElement.ValueKind != JsonValueKind.Object)
            {
                return result;
            }

            JsonElement itemsEl;
            if (!doc.RootElement.TryGetProperty("Items", out itemsEl) &&
                !doc.RootElement.TryGetProperty("items", out itemsEl))
            {
                return result;
            }

            if (itemsEl.ValueKind != JsonValueKind.Object)
            {
                return result;
            }

            foreach (var prop in itemsEl.EnumerateObject())
            {
                var cipher = prop.Value.GetString();
                if (string.IsNullOrEmpty(cipher)) continue;
                var plain = SecretProtector.Unprotect(cipher);
                if (!string.IsNullOrEmpty(plain))
                {
                    result[prop.Name] = plain;
                }
            }
        }
        catch (Exception ex)
        {
            readFailed = true;
            AppLog.Warn("V4ModelConfig", "Failed reading legacy secrets.dat during migration: " + ex.Message);
        }

        return result;
    }

    private string LoadEncryptedApiKey(string? expectedBaseUrl)
    {
        try
        {
            if (!File.Exists(SecretFilePath))
            {
                return string.Empty;
            }

            var cipher = File.ReadAllText(SecretFilePath, Encoding.UTF8).Trim();
            if (cipher.Length == 0)
            {
                return string.Empty;
            }

            var plain = SecretProtector.Unprotect(cipher);
            if (plain is null)
            {
                AppLog.Warn("V4ModelConfig", "Stored v4 API key could not be decrypted via DPAPI and was dropped.");
                return string.Empty;
            }

            // Older v4 raw credentials contain no endpoint to verify; the user must re-enter them.
            if (!plain.StartsWith('{')) return string.Empty;
            var envelope = JsonSerializer.Deserialize<BoundSecretEnvelope>(plain);
            if (envelope?.Version != 2 || string.IsNullOrWhiteSpace(expectedBaseUrl)
                || !string.Equals(envelope.BaseUrl, expectedBaseUrl.Trim(), StringComparison.Ordinal))
            {
                AppLog.Warn("V4ModelConfig", "Stored API key does not match the configured endpoint.");
                return string.Empty;
            }

            return envelope.ApiKey ?? string.Empty;
        }
        catch (Exception ex)
        {
            AppLog.Error("V4ModelConfig", "Failed to read DPAPI model secret.", ex);
            return string.Empty;
        }
    }

    private sealed class BoundSecretEnvelope
    {
        public int Version { get; set; } = 2;
        public string BaseUrl { get; set; } = string.Empty;
        public string ApiKey { get; set; } = string.Empty;
    }

    private static void TryDeleteTemp(string path)
    {
        try
        {
            if (File.Exists(path))
            {
                File.Delete(path);
            }
        }
        catch
        {
            // Ignore temp cleanup errors
        }
    }

    private sealed class StoredProtocolConverter : JsonConverter<LlmWireProtocol>
    {
        public override LlmWireProtocol Read(ref Utf8JsonReader reader, Type type, JsonSerializerOptions options)
        {
            if (reader.TokenType == JsonTokenType.String)
            {
                string? value = reader.GetString();
                if (value is "Auto" or "AutoDetect") return LlmWireProtocol.OpenAiCompletions;
                if (Enum.TryParse<LlmWireProtocol>(value, true, out var protocol) && Enum.IsDefined(protocol)) return protocol;
            }
            else if (reader.TokenType == JsonTokenType.Number && reader.TryGetInt32(out int value))
            {
                if (Enum.IsDefined((LlmWireProtocol)value)) return (LlmWireProtocol)value;
            }
            return LlmWireProtocol.OpenAiCompletions;
        }

        public override void Write(Utf8JsonWriter writer, LlmWireProtocol value, JsonSerializerOptions options)
            => writer.WriteStringValue(value.ToString());
    }

    private sealed class PersistedModelDto
    {
        public string BaseUrl { get; set; } = string.Empty;
        public string ModelId { get; set; } = string.Empty;
        public LlmWireProtocol PreferredProtocol { get; set; } = LlmWireProtocol.OpenAiCompletions;
        public int ContextWindowTokens { get; set; } = 128_000;
        public int MaxOutputTokens { get; set; } = 8_192;
        public bool EnableThinking { get; set; } = true;
        [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
        public string? ReasoningEffort { get; set; }
    }
}
