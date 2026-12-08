using System.Diagnostics;
using System.Net.Http;
using System.Security.Authentication;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Llm;
using AiDiskCleaner.Services.Agent;

namespace AiDiskCleaner.Services;

/// <summary>官方推荐预设：严格仅保留 DeepSeek 与 Gemini。</summary>
public enum AiSetupPreset
{
    DeepSeek,
    Gemini,
}

public sealed record AiSetupPresetInfo(
    AiSetupPreset Id,
    string PresetKey,
    string Name,
    string Description,
    string BaseUrl,
    string Model,
    string Protocol,
    LlmWireProtocol WireProtocol,
    bool RequiresApiKey);

/// <summary>自定义模式下可选的 4 种标准通讯协议。</summary>
public sealed record AiCustomProtocolInfo(string Key, LlmWireProtocol WireProtocol, string DisplayName);

public enum AiDiagnosticKind
{
    Success,
    MissingConfiguration,
    Network,
    Authentication,
    Model,
    Protocol,
    /// <summary>证书链不受信任 / 域名解析被污染：连接被中间设备拦截。</summary>
    TlsInterception,
    Timeout,
    Unknown,
}

public sealed record AiDiagnosticResult(
    AiDiagnosticKind Kind,
    string Summary,
    string NextStep,
    string? Model,
    long ElapsedMs,
    double Confidence)
{
    public bool IsSuccess => Kind == AiDiagnosticKind.Success;
}

/// <summary>
/// AI 接入与连通性诊断（纯业务层）：
/// 1) 预设模式只提供 DeepSeek 与 Gemini，地址与协议锁定不可误改；
/// 2) 自定义模式支持任意地址与 4 种显式协议（OpenAI Chat / Responses / Anthropic / Gemini）；
/// 3) 连通性测试走显式单协议探针（无猜测回退），并对 401/402/404/429/TLS/超时给出可读中文诊断。
/// </summary>
public static class AiConfigurationService
{
    public const string ChatProtocol = "openai-completions";

    public static IReadOnlyList<AiSetupPresetInfo> Presets { get; } = new[]
    {
        new AiSetupPresetInfo(
            AiSetupPreset.DeepSeek,
            "deepseek",
            "DeepSeek",
            "官方预设（OpenAI Chat Completions 协议已锁定），填密钥即可使用。",
            "https://api.deepseek.com/v1",
            "deepseek-chat",
            "openai-completions",
            LlmWireProtocol.OpenAiCompletions,
            true),
        new AiSetupPresetInfo(
            AiSetupPreset.Gemini,
            "gemini",
            "Gemini",
            "Google 官方预设（Gemini 原生协议已锁定），填密钥即可使用。",
            "https://generativelanguage.googleapis.com/v1beta",
            "gemini-2.5-flash",
            "gemini",
            LlmWireProtocol.GeminiGenerateContent,
            true),
    };

    public static IReadOnlyList<AiCustomProtocolInfo> SupportedCustomProtocols { get; } = new[]
    {
        new AiCustomProtocolInfo("openai-completions", LlmWireProtocol.OpenAiCompletions, "OpenAI Chat Completions"),
        new AiCustomProtocolInfo("openai-responses", LlmWireProtocol.OpenAiResponses, "OpenAI Responses"),
        new AiCustomProtocolInfo("anthropic", LlmWireProtocol.AnthropicMessages, "Anthropic Messages"),
        new AiCustomProtocolInfo("gemini", LlmWireProtocol.GeminiGenerateContent, "Gemini"),
    };

    public static AiSetupPresetInfo Preset(AiSetupPreset preset)
        => Presets.First(x => x.Id == preset);

    public static AiSetupPresetInfo? PresetByKey(string? presetKey)
    {
        if (string.IsNullOrWhiteSpace(presetKey)) return null;
        string trimmed = presetKey.Trim();
        return Presets.FirstOrDefault(x => string.Equals(x.PresetKey, trimmed, StringComparison.OrdinalIgnoreCase));
    }

    public static string NormalizeProtocolKey(string? raw)
    {
        string key = (raw ?? "").Trim().ToLowerInvariant();
        return key switch
        {
            "openai-responses" or "responses" => "openai-responses",
            "anthropic" or "anthropic-messages" or "claude" => "anthropic",
            "gemini" or "gemini-generate-content" => "gemini",
            "chat" or "decisions" or "systemone" or "completions" or "openai-completions" or "" => "openai-completions",
            _ => "openai-completions",
        };
    }

    public static LlmWireProtocol ParseProtocol(string? raw)
        => NormalizeProtocolKey(raw) switch
        {
            "openai-responses" => LlmWireProtocol.OpenAiResponses,
            "anthropic" => LlmWireProtocol.AnthropicMessages,
            "gemini" => LlmWireProtocol.GeminiGenerateContent,
            _ => LlmWireProtocol.OpenAiCompletions,
        };

    public static string ToProtocolKey(LlmWireProtocol protocol)
        => protocol switch
        {
            LlmWireProtocol.OpenAiResponses => "openai-responses",
            LlmWireProtocol.AnthropicMessages => "anthropic",
            LlmWireProtocol.GeminiGenerateContent => "gemini",
            _ => "openai-completions",
        };

    public static string ProtocolDisplayName(LlmWireProtocol protocol)
        => SupportedCustomProtocols.FirstOrDefault(x => x.WireProtocol == protocol)?.DisplayName
           ?? "OpenAI Chat Completions";

    /// <summary>发一次最小聊天请求，只验证地址、协议、密钥和模型能不能用。</summary>
    public static ChatRequest BuildProbe(string? baseUrl, string? model, bool english)
    {
        return new ChatRequest
        {
            Model = (model ?? "").Trim(),
            Messages = new[]
            {
                new ChatMessage(ChatRole.System, english
                    ? "You are a connectivity probe. Reply with exactly: OK"
                    : "你是连通性测试。只回复两个字：可以"),
                new ChatMessage(ChatRole.User, english ? "ping" : "在吗"),
            },
            Temperature = 0,
            MaxTokens = 64,
            JsonMode = false,
        };
    }

    public static void ValidateProbe(ChatResponse reply, bool english)
    {
        if (!string.IsNullOrWhiteSpace(reply.Content)) return;
        if (!string.IsNullOrWhiteSpace(reply.Reasoning)) return;
        throw new ChatModelException(
            english ? "The service replied without any content." : "服务已响应，但没有返回任何内容。",
            ChatErrorKind.Protocol,
            retryable: true);
    }

    /// <summary>按当前供应商的显式协议发单次连通测试请求（不猜协议、不重试）。</summary>
    public static async Task<AiDiagnosticResult> TestConnectionAsync(
        AiProviderCfg? provider,
        string? modelOverride,
        bool english,
        HttpMessageHandler? httpHandler = null,
        CancellationToken ct = default)
    {
        string url = provider?.ResolveBaseUrl() ?? "";
        string model = string.IsNullOrWhiteSpace(modelOverride)
            ? (provider?.ModelLabel ?? "")
            : modelOverride.Trim();

        if (provider == null || string.IsNullOrWhiteSpace(url) || string.IsNullOrWhiteSpace(model))
            return Missing(english);

        var sw = Stopwatch.StartNew();
        try
        {
            var cfg = new SingleModelConfig(
                BaseUrl: url,
                ApiKey: provider.ApiKey ?? "",
                ModelId: model,
                PreferredProtocol: provider.ResolveWireProtocol(),
                MaxOutputTokens: 64,
                EnableThinking: false);
            var probeGate = new LlmRateGate(maxConcurrency: 1, maxRetries: 0);
            var client = new UnifiedChatModelAdapter(cfg, httpHandler, probeGate, useStreaming: false);
            var req = BuildProbe(url, model, english);
            var reply = await client.CompleteAsync(req, ct).ConfigureAwait(false);
            ValidateProbe(reply, english);
            sw.Stop();
            string resolved = reply.Model.Length > 0 ? reply.Model : model;
            return new AiDiagnosticResult(
                AiDiagnosticKind.Success,
                english ? $"Connected ({resolved}, {sw.ElapsedMilliseconds} ms)" : $"连接成功 · {resolved} · {sw.ElapsedMilliseconds} ms",
                "",
                resolved,
                sw.ElapsedMilliseconds,
                1.0);
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested)
        {
            throw;
        }
        catch (Exception ex)
        {
            sw.Stop();
            return Diagnose(ex, sw.ElapsedMilliseconds, english);
        }
    }

    public static AiDiagnosticResult Diagnose(Exception ex, long elapsedMs, bool english)
    {
        if (IsCertificateFailure(ex))
        {
            return Result(AiDiagnosticKind.TlsInterception,
                english ? "The connection was intercepted (untrusted certificate)." : "连接被拦截，证书不受信任。",
                english
                    ? "Plain DNS is being tampered with. Turn on your proxy or encrypted DNS (DoH); switching to another plain DNS server does not help."
                    : "明文 DNS 正在被投毒。请开启代理，或启用系统加密 DNS（DoH）。换一台普通 DNS 服务器没有用。",
                elapsedMs);
        }

        if (ex is ChatModelException { Kind: var chatKind })
        {
            if (chatKind == ChatErrorKind.Quota || LooksLikeInsufficientBalance(ex.Message))
            {
                return Result(AiDiagnosticKind.Authentication,
                    english ? "Your AI account balance or quota is exhausted." : "AI 账户余额或额度不足（HTTP 402）。",
                    english
                        ? "Top up your provider account, or switch to another available model / API key in Settings."
                        : "请前往服务商控制台充值，或在设置中切换到其他可用模型 / API Key。",
                    elapsedMs);
            }

            return chatKind switch
            {
                ChatErrorKind.Auth => Result(AiDiagnosticKind.Authentication,
                    english ? "The API key was rejected (HTTP 401/403)." : "密钥无效或被拒绝（HTTP 401/403）。",
                    english ? "Check the key, account quota, and service permissions." : "检查密钥是否填错、过期或缺少该接口权限。",
                    elapsedMs),
                ChatErrorKind.RateLimited => Result(AiDiagnosticKind.Network,
                    english ? "Rate limit exceeded (HTTP 429)." : "请求过于频繁或触发限流（HTTP 429）。",
                    english ? "Wait briefly and retry, or check your provider RPM/TPM limits." : "请稍后再试，或检查服务商的并发与频率配额。",
                    elapsedMs),
                ChatErrorKind.Network => Result(AiDiagnosticKind.Network,
                    english ? "Could not reach the service." : "无法连接服务。",
                    english ? "Check the endpoint address, proxy, or network." : "检查接口地址、代理或网络连接。",
                    elapsedMs),
                ChatErrorKind.Timeout => Result(AiDiagnosticKind.Timeout,
                    english ? "The connectivity test timed out." : "连接测试超时。",
                    english ? "Check service load and address, or enable DoH/proxy." : "检查服务负载和接口地址；若长期超时可开启代理或系统 DoH。",
                    elapsedMs),
                ChatErrorKind.Protocol when LooksLikeModelName(ex.Message) => Result(AiDiagnosticKind.Model,
                    english ? "The service does not recognize this model name." : "服务不认识这个模型名（HTTP 404/400）。",
                    english
                        ? "Fetch the model list and pick one matching the selected protocol."
                        : "点「获取模型列表」从上游拉取可用模型，或确认模型名与所选协议一致。",
                    elapsedMs),
                ChatErrorKind.Protocol when LooksLikeEmptyReply(ex.Message) => Result(AiDiagnosticKind.Model,
                    english ? "The model is reachable, but returned no text." : "模型已连通，但没有返回正文。",
                    english
                        ? "Switch to a standard chat model or retry."
                        : "推理模型可能把额度全部用在思考上了，可换用常规模型或重试。",
                    elapsedMs),
                ChatErrorKind.Protocol => Result(AiDiagnosticKind.Protocol,
                    english ? "The endpoint replied in an unexpected protocol format." : "接口返回与当前所选协议不匹配。",
                    english ? "Verify Base URL and selected wire protocol match your provider." : "请核对接口地址与所选通讯协议是否匹配。",
                    elapsedMs),
                _ => Unknown(ex, elapsedMs, english),
            };
        }

        return AppError.Classify(ex) switch
        {
            AppErrorKind.Auth => Result(AiDiagnosticKind.Authentication,
                english ? "The API key was rejected." : "密钥无效或被拒绝。",
                english ? "Check the key, account quota, and service permissions." : "检查密钥、账户额度和服务权限。", elapsedMs),
            AppErrorKind.Network => Result(AiDiagnosticKind.Network,
                english ? "Could not reach the service." : "无法连接服务。",
                english ? "Check the address or network." : "检查接口地址或网络。", elapsedMs),
            AppErrorKind.Parse => Result(AiDiagnosticKind.Protocol,
                english ? "The endpoint replied in an unexpected format." : "服务返回的格式与当前协议不匹配。",
                english ? "Verify Base URL and selected protocol." : "请核对接口地址与所选通讯协议。", elapsedMs),
            _ when ex is TimeoutException or TaskCanceledException => Result(AiDiagnosticKind.Timeout,
                english ? "The connectivity test timed out." : "连接测试超时。",
                english ? "Check service load and address." : "检查服务负载和接口地址。", elapsedMs),
            _ => Unknown(ex, elapsedMs, english),
        };
    }

    private static bool LooksLikeModelName(string? message)
    {
        if (string.IsNullOrWhiteSpace(message)) return false;
        return message.Contains("模型不存在", StringComparison.OrdinalIgnoreCase)
            || message.Contains("模型名", StringComparison.OrdinalIgnoreCase)
            || message.Contains("model not exist", StringComparison.OrdinalIgnoreCase)
            || message.Contains("model_not_found", StringComparison.OrdinalIgnoreCase)
            || message.Contains("invalid model", StringComparison.OrdinalIgnoreCase)
            || message.Contains("unknown model", StringComparison.OrdinalIgnoreCase)
            || message.Contains("does not exist", StringComparison.OrdinalIgnoreCase)
            || message.Contains("HTTP 404", StringComparison.OrdinalIgnoreCase);
    }

    private static bool LooksLikeInsufficientBalance(string? message)
        => !string.IsNullOrWhiteSpace(message)
           && (message.Contains("HTTP 402", StringComparison.OrdinalIgnoreCase)
               || message.Contains("insufficient balance", StringComparison.OrdinalIgnoreCase)
               || message.Contains("insufficient_quota", StringComparison.OrdinalIgnoreCase)
               || message.Contains("quota exceeded", StringComparison.OrdinalIgnoreCase)
               || message.Contains("余额", StringComparison.Ordinal)
               || message.Contains("额度不足", StringComparison.Ordinal));

    private static bool LooksLikeEmptyReply(string? message)
        => !string.IsNullOrWhiteSpace(message)
           && (message.Contains("空内容", StringComparison.Ordinal)
               || message.Contains("没有返回", StringComparison.Ordinal)
               || message.Contains("empty content", StringComparison.OrdinalIgnoreCase));

    private static AiDiagnosticResult Unknown(Exception ex, long elapsedMs, bool english)
        => Result(AiDiagnosticKind.Unknown,
            english ? "The connectivity test failed." : "连接测试失败。",
            english ? "Open technical details or verify the endpoint configuration." : "查看技术详情，或重新检查接口配置。",
            elapsedMs);

    /// <summary>异常链里有没有 TLS 证书校验失败（<c>SEC_E_UNTRUSTED_ROOT</c> 一类）。</summary>
    public static bool IsCertificateFailure(Exception? ex)
    {
        for (var e = ex; e != null; e = e.InnerException)
        {
            if (e is AuthenticationException) return true;
        }
        return false;
    }

    public static AiDiagnosticResult Missing(bool english)
        => Result(AiDiagnosticKind.MissingConfiguration,
            english ? "Enter an endpoint and model first." : "请先填写接口地址和模型。",
            english ? "Choose a preset or enter a custom endpoint and protocol." : "请选择 DeepSeek / Gemini 预设，或在自定义模式填写地址与协议。", 0);

    private static AiDiagnosticResult Result(AiDiagnosticKind kind, string summary, string next, long elapsed)
        => new(kind, summary, next, null, elapsed, 0);
}
