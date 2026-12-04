using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;

namespace AiDiskCleaner.Core.Firewall;

/// <summary>
/// Outbound PII/secret redactor, invisible-character stripper, prompt-injection delimiter
/// neutralizer, nonce envelope wrapper, and idempotent cleanliness verifier.
/// </summary>
internal static class OutboundSanitizer
{
    public const string BlockedFallbackInner = "[CONTENT_BLOCKED_BY_FIREWALL]";
    private const string RedactedSecret = "<REDACTED_SECRET>";
    private const string RedactedToken = "<REDACTED_TOKEN>";
    private const string RedactedPem = "[REDACTED_PEM_PRIVATE_KEY]";
    private const string UserToken = "<USER>";
    private const string UserProfileToken = "<USER_PROFILE>";
    private const string MachineToken = "<PC>";
    private const string WxidToken = "<WXID>";
    private const string QqToken = "<QQ_ID>";
    private const string SidToken = "<SID>";
    private const string SteamToken = "<STEAM_ID>";

    private static readonly TimeSpan RegexTimeout = TimeSpan.FromMilliseconds(250);
    private const RegexOptions CompiledCI = RegexOptions.IgnoreCase | RegexOptions.Compiled | RegexOptions.CultureInvariant;
    private const RegexOptions CompiledCS = RegexOptions.Compiled | RegexOptions.CultureInvariant;

    // Outer envelope matcher: unwraps AT MOST ONE outermost <untrusted_disk_data nonce="...">...</untrusted_disk_data>
    private static readonly Regex OuterEnvelopeRegex = new(
        @"\A<untrusted_disk_data nonce=""([A-Za-z0-9_-]{1,64})"">\r?\n([\s\S]*)\r?\n</untrusted_disk_data>\z",
        CompiledCS,
        RegexTimeout);

    // Stage 3: Prompt-injection breakout tags/delimiters
    private static readonly Regex CloseEnvelopeTagRegex = new(
        @"</untrusted_disk_data(?:\s*>)?",
        CompiledCI,
        RegexTimeout);

    private static readonly Regex OpenEnvelopeTagRegex = new(
        @"<untrusted_disk_data(?:\s+[^>\r\n]*>|\s*>)?",
        CompiledCI,
        RegexTimeout);

    private static readonly Regex ImStartRegex = new(@"<\|im_start\|>", CompiledCI, RegexTimeout);
    private static readonly Regex ImEndRegex = new(@"<\|im_end\|>", CompiledCI, RegexTimeout);
    private static readonly Regex InstTagRegex = new(@"\[/?INST\]", CompiledCI, RegexTimeout);

    // Stage 2: Keys, tokens, PEM blocks, URL credentials, connection strings
    private static readonly Regex PemPrivateKeyRegex = new(
        @"-----BEGIN[ \t]+[A-Z0-9 _-]{0,40}PRIVATE[ \t]+KEY-----(?:[\s\S]*?-----END[ \t]+[A-Z0-9 _-]{0,40}PRIVATE[ \t]+KEY-----|(?:\r?\n(?:[A-Za-z0-9+/ \t_-]{4,}={0,2}|Proc-Type:[^\r\n]*|DEK-Info:[^\r\n]*)(?=\r|\n|$))*)",
        CompiledCI,
        RegexTimeout);

    private static readonly Regex UrlCredentialsRegex = new(
        @"(?<keep>\b[a-z][a-z0-9+.\-]{1,15}://[^/\s:@""'<>]{1,64}:)(?!<REDACTED_SECRET>@)[^@/\s""'<>]{1,}(?=@)",
        CompiledCI,
        RegexTimeout);

    private static readonly Regex WellKnownTokenRegex = new(
        @"(?<![A-Za-z0-9])(?:sk-(?:proj-|ant-)?[A-Za-z0-9_\-]{8,}|gh[pousr]_[A-Za-z0-9_]{8,}|github_pat_[A-Za-z0-9_]{8,}|AKIA[0-9A-Z]{12,}|ASIA[0-9A-Z]{12,}|AIza[0-9A-Za-z_\-]{16,}|hf_[A-Za-z0-9_]{10,}|ya29\.[A-Za-z0-9_\-\.]{10,}|xox[baprs]-[A-Za-z0-9\-]{8,}|eyJ[A-Za-z0-9_\-]{6,}\.[A-Za-z0-9_\-]{6,}\.[A-Za-z0-9_\-]{4,})\b",
        CompiledCS,
        RegexTimeout);

    private static readonly Regex AuthorizationBearerRegex = new(
        @"(?<keep>\bAuthorization[ \t]*[:=][ \t]*(?:Bearer|Basic)[ \t]+)(?!<REDACTED_)[A-Za-z0-9._\-+/=]{6,}",
        CompiledCI,
        RegexTimeout);

    private static readonly Regex BearerTokenRegex = new(
        @"(?<keep>\b(?:Bearer|Basic)[ \t]+)(?!<REDACTED_)[A-Za-z0-9._\-+/=]{8,}",
        CompiledCI,
        RegexTimeout);

    private static readonly Regex ConnectionStringSecretRegex = new(
        @"(?<keep>\b(?:Password|Pwd|AccountKey|SharedAccessSignature)[ \t]*=[ \t]*)(?![""']?<REDACTED_)(?:""[^""\r\n]{1,}(?:""|(?=\r|\n|$))|'[^'\r\n]{1,}(?:'|(?=\r|\n|$))|[^;\r\n""'\s]{2,})",
        CompiledCI,
        RegexTimeout);

    private static readonly Regex QueryStringSecretRegex = new(
        @"(?<keep>[?&](?:key|api_key|apikey|token|access_token|secret|sas|sig)=)(?!<REDACTED_)[^&\s""'<>]{2,}",
        CompiledCI,
        RegexTimeout);

    private static readonly Regex SecretKeyValueRegex = new(
        @"(?<keep>[""']?\b(?:api[_-]?key|apikey|client[_-]?secret|access[_-]?token|refresh[_-]?token|auth[_-]?token|private[_-]?key|connection[_-]?string|conn[_-]?string|account[_-]?key|sas[_-]?token|session[_-]?id|secret[_-]?key|access[_-]?key|secret|token|password|passwd|pwd|credential|cookie)\b[""']?[ \t]*[:=](?>\s*))(?![""']?<REDACTED_)(?:[|>][+-]?[ \t]*(?:\r?\n[ \t]+[^\r\n]*)+|""(?:\\[\s\S]|[^""\\])*(?:""|\z)|'(?:''|[^'])*(?:'|\z)|[^\s""',;\r\n}][^\r\n,;""']*?(?=[,;}\r\n]|$))",
        CompiledCI,
        RegexTimeout);

    private static readonly Regex EnvSecretAssignmentRegex = new(
        @"(?<keep>\b[A-Za-z0-9_]*(?:API_KEY|SECRET_KEY|ACCESS_KEY|PRIVATE_KEY|AUTH_KEY|SIGNING_KEY|ENCRYPTION_KEY|ACCOUNT_KEY|TOKEN|SECRET|PASSWORD|PASSWD|PWD|CREDENTIAL|SIGNATURE|SAS_TOKEN|_KEY)\b[ \t]*=[ \t]*)(?![""']?<REDACTED_)(?:""[^""\r\n]{1,}(?:""|(?=\r|\n|$))|'[^'\r\n]{1,}(?:'|(?=\r|\n|$))|[^\s""';,\r\n]{2,})",
        CompiledCI,
        RegexTimeout);

    // Stage 1: PII scrubbing
    private static readonly Regex UsersPathRegex = new(
        @"(?<keep>(?:[\\\/""']|^)Users[\\\/])[^\\/:*?""<>|\r\n,;()\[\]]+",
        CompiledCI,
        RegexTimeout);

    private static readonly Regex WeChatFolderAccountRegex = new(
        @"(?<keep>[\\\/](?:xwechat_files|WeChat Files)[\\\/])(?!(?:All Users|Applet|WMPF|<WXID>)(?:[\\\/]|$))[^\\/:*?""<>|\r\n]+",
        CompiledCI,
        RegexTimeout);

    private static readonly Regex WxidLiteralRegex = new(
        @"(?<![A-Za-z0-9_])wxid_[A-Za-z0-9_-]{4,}(?![A-Za-z0-9_-])",
        CompiledCI,
        RegexTimeout);

    private static readonly Regex QqFolderRegex = new(
        @"(?<keep>[\\\/](?:Tencent Files|QQ)[\\\/])\d{5,12}(?=[\\\/]|$|\s|""|'|,|;)",
        CompiledCI,
        RegexTimeout);

    private static readonly Regex QqUinRegex = new(
        @"(?<keep>\buin[ \t]*=[ \t]*)(?:o0*)?\d{5,12}\b",
        CompiledCI,
        RegexTimeout);

    private static readonly Regex WindowsSidRegex = new(
        @"\bS-1-5-21-[0-9-]+\b",
        CompiledCS,
        RegexTimeout);

    private static readonly Regex SteamUserDataRegex = new(
        @"(?<keep>[\\\/]Steam[\\\/]userdata[\\\/])\d{3,16}(?=[\\\/]|$|\s|""|'|,|;)",
        CompiledCI,
        RegexTimeout);

    private static readonly string[] ProfilePrefixes = BuildProfilePrefixes();
    private static readonly Regex? CurrentUserRegex = BuildWholeWordRegex(SafeGetUserName(), skipGenericUserWord: true);
    private static readonly Regex? CurrentMachineRegex = BuildWholeWordRegex(SafeGetMachineName(), skipGenericUserWord: false);

    public static string SanitizeNonce(string? sessionNonce)
    {
        if (!string.IsNullOrEmpty(sessionNonce))
        {
            var sb = new StringBuilder(Math.Min(sessionNonce.Length, 64));
            foreach (char c in sessionNonce)
            {
                if (sb.Length >= 64)
                {
                    break;
                }

                if (c is (>= 'A' and <= 'Z') or (>= 'a' and <= 'z') or (>= '0' and <= '9') or '_' or '-')
                {
                    sb.Append(c);
                }
            }

            if (sb.Length > 0)
            {
                return sb.ToString();
            }
        }

        return Convert.ToHexString(RandomNumberGenerator.GetBytes(8)).ToLowerInvariant();
    }

    public static string SanitizeOutbound(string? rawText, string? sessionNonce, out int redactedCount)
    {
        var safeNonce = SanitizeNonce(sessionNonce);

        try
        {
            var sanitizedInner = SanitizeInner(rawText ?? string.Empty, out redactedCount);
            var envelope = WrapEnvelope(safeNonce, sanitizedInner);

            if (!AssertLooksClean(envelope))
            {
                redactedCount = Math.Max(redactedCount, 1);
                return WrapEnvelope(safeNonce, BlockedFallbackInner);
            }

            return envelope;
        }
        catch
        {
            redactedCount = 1;
            return WrapEnvelope(safeNonce, BlockedFallbackInner);
        }
    }

    public static string SanitizeInner(string rawText, out int redactedCount)
    {
        redactedCount = 0;
        if (string.IsNullOrEmpty(rawText))
        {
            return string.Empty;
        }

        int total = 0;

        // 1. Strip Unicode zero-width, bidi override, and dangerous C0/DEL control chars FIRST
        //    so obfuscated tokens or tags collapse into their canonical form before matching.
        string s = StripInvisibleAndControlChars(rawText, out int invisibleStripped);
        if (invisibleStripped > 0)
        {
            total += invisibleStripped;
        }

        // 2. Neutralize prompt-injection envelope breakouts & chat template delimiters
        s = ReplaceFixed(s, CloseEnvelopeTagRegex, "[STRIPPED_TAG_CLOSE]", ref total);
        s = ReplaceFixed(s, OpenEnvelopeTagRegex, "[STRIPPED_TAG_OPEN]", ref total);
        s = ReplaceFixed(s, ImStartRegex, "[STRIPPED_IM_START]", ref total);
        s = ReplaceFixed(s, ImEndRegex, "[STRIPPED_IM_END]", ref total);
        s = ReplaceFixed(s, InstTagRegex, "[STRIPPED_INST]", ref total);

        // 3. Redact PEM private keys (full or truncated) before line-level rules
        s = ReplaceFixed(s, PemPrivateKeyRegex, RedactedPem, ref total);

        // 4. Redact URL user:password@host
        s = ReplaceKeep(s, UrlCredentialsRegex, RedactedSecret, ref total);

        // 5. Redact well-known key/token prefixes & JWTs
        s = ReplaceFixed(s, WellKnownTokenRegex, RedactedToken, ref total);

        // 6. Redact Authorization: Bearer/Basic ... & standalone Bearer ...
        s = ReplaceKeep(s, AuthorizationBearerRegex, RedactedToken, ref total);
        s = ReplaceKeep(s, BearerTokenRegex, RedactedToken, ref total);

        // 7. Consume complete multiline values before the narrower line-level rules.
        s = ReplaceKeep(s, SecretKeyValueRegex, RedactedSecret, ref total);

        // 8. Redact connection string & query string secrets
        s = ReplaceKeep(s, ConnectionStringSecretRegex, RedactedSecret, ref total);
        s = ReplaceKeep(s, QueryStringSecretRegex, RedactedSecret, ref total);

        // 9. Redact env assignments
        s = ReplaceKeep(s, EnvSecretAssignmentRegex, RedactedSecret, ref total);

        // 10. Scrub PII: \Users\<name>, UserProfile, username, machine name, WeChat, QQ, SID, Steam
        s = ReplaceKeep(s, UsersPathRegex, UserToken, ref total);
        s = ScrubCurrentUserProfilePrefixes(s, ref total);

        if (CurrentUserRegex is not null)
        {
            s = ReplaceFixed(s, CurrentUserRegex, UserToken, ref total);
        }

        if (CurrentMachineRegex is not null)
        {
            s = ReplaceFixed(s, CurrentMachineRegex, MachineToken, ref total);
        }

        s = ReplaceKeep(s, WeChatFolderAccountRegex, WxidToken, ref total);
        s = ReplaceFixed(s, WxidLiteralRegex, WxidToken, ref total);
        s = ReplaceKeep(s, QqFolderRegex, QqToken, ref total);
        s = ReplaceKeep(s, QqUinRegex, QqToken, ref total);
        s = ReplaceFixed(s, WindowsSidRegex, SidToken, ref total);
        s = ReplaceKeep(s, SteamUserDataRegex, SteamToken, ref total);

        redactedCount = total;
        return s;
    }

    public static bool AssertLooksClean(string? text)
    {
        if (text is null)
        {
            return false;
        }

        if (text.Length == 0)
        {
            return true;
        }

        try
        {
            // Unwrap AT MOST ONE outer <untrusted_disk_data nonce="...">...</untrusted_disk_data> envelope.
            string inner = text;
            var outerMatch = OuterEnvelopeRegex.Match(text);
            if (outerMatch.Success)
            {
                inner = outerMatch.Groups[2].Value;
            }

            if (ContainsInvisibleOrControlChars(inner))
            {
                return false;
            }

            if (CloseEnvelopeTagRegex.IsMatch(inner) ||
                OpenEnvelopeTagRegex.IsMatch(inner) ||
                ImStartRegex.IsMatch(inner) ||
                ImEndRegex.IsMatch(inner) ||
                InstTagRegex.IsMatch(inner))
            {
                return false;
            }

            if (PemPrivateKeyRegex.IsMatch(inner) ||
                UrlCredentialsRegex.IsMatch(inner) ||
                WellKnownTokenRegex.IsMatch(inner) ||
                AuthorizationBearerRegex.IsMatch(inner) ||
                BearerTokenRegex.IsMatch(inner) ||
                ConnectionStringSecretRegex.IsMatch(inner) ||
                QueryStringSecretRegex.IsMatch(inner) ||
                SecretKeyValueRegex.IsMatch(inner) ||
                EnvSecretAssignmentRegex.IsMatch(inner))
            {
                return false;
            }

            if (UsersPathRegex.IsMatch(inner) ||
                ContainsAnyProfilePrefix(inner) ||
                (CurrentUserRegex?.IsMatch(inner) ?? false) ||
                (CurrentMachineRegex?.IsMatch(inner) ?? false) ||
                WeChatFolderAccountRegex.IsMatch(inner) ||
                WxidLiteralRegex.IsMatch(inner) ||
                QqFolderRegex.IsMatch(inner) ||
                QqUinRegex.IsMatch(inner) ||
                WindowsSidRegex.IsMatch(inner) ||
                SteamUserDataRegex.IsMatch(inner))
            {
                return false;
            }

            // Verify idempotence of the inner sanitizer
            var resanitized = SanitizeInner(inner, out int reRedactedCount);
            return reRedactedCount == 0 && string.Equals(inner, resanitized, StringComparison.Ordinal);
        }
        catch
        {
            return false;
        }
    }

    private static string WrapEnvelope(string safeNonce, string sanitizedInner)
        => $"<untrusted_disk_data nonce=\"{safeNonce}\">\n{sanitizedInner}\n</untrusted_disk_data>";

    internal static string StripInvisibleAndControlChars(string input, out int strippedCount)
    {
        strippedCount = 0;
        StringBuilder? sb = null;

        for (int i = 0; i < input.Length; i++)
        {
            if (IsForbiddenInvisibleOrControl(input, i))
            {
                sb ??= new StringBuilder(input.Length).Append(input, 0, i);
                strippedCount++;
                if (char.IsHighSurrogate(input[i]) && i + 1 < input.Length && char.IsLowSurrogate(input[i + 1])) i++;
                continue;
            }

            sb?.Append(input[i]);
        }

        return sb is null ? input : sb.ToString();
    }

    private static bool ContainsInvisibleOrControlChars(string input)
    {
        for (int i = 0; i < input.Length; i++)
        {
            if (IsForbiddenInvisibleOrControl(input, i))
            {
                return true;
            }
        }

        return false;
    }

    private static bool IsForbiddenInvisibleOrControl(string input, int index)
    {
        // Inspect code points, including supplementary-plane format characters.
        var category = CharUnicodeInfo.GetUnicodeCategory(input, index);
        return category == UnicodeCategory.Format ||
            category == UnicodeCategory.Control && input[index] is not ('\r' or '\n' or '\t');
    }

    private static string ReplaceFixed(string input, Regex regex, string replacement, ref int total)
    {
        if (!regex.IsMatch(input))
        {
            return input;
        }

        int hits = 0;
        string result = regex.Replace(input, _ =>
        {
            hits++;
            return replacement;
        });
        total += hits;
        return result;
    }

    private static string ReplaceKeep(string input, Regex regex, string replacement, ref int total)
    {
        if (!regex.IsMatch(input))
        {
            return input;
        }

        int hits = 0;
        string result = regex.Replace(input, m =>
        {
            hits++;
            var keepGroup = m.Groups["keep"];
            return keepGroup.Success ? keepGroup.Value + replacement : replacement;
        });
        total += hits;
        return result;
    }

    private static string ScrubCurrentUserProfilePrefixes(string input, ref int total)
    {
        string result = input;
        foreach (var prefix in ProfilePrefixes)
        {
            if (string.IsNullOrEmpty(prefix) || prefix.Length < 4)
            {
                continue;
            }

            result = ReplacePrefixInsensitive(result, prefix, UserProfileToken, ref total);

            var slashPrefix = prefix.Replace('\\', '/');
            if (!string.Equals(slashPrefix, prefix, StringComparison.Ordinal))
            {
                result = ReplacePrefixInsensitive(result, slashPrefix, UserProfileToken, ref total);
            }
        }

        return result;
    }

    private static bool ContainsAnyProfilePrefix(string input)
    {
        foreach (var prefix in ProfilePrefixes)
        {
            if (string.IsNullOrEmpty(prefix) || prefix.Length < 4)
            {
                continue;
            }

            if (input.Contains(prefix, StringComparison.OrdinalIgnoreCase) ||
                input.Contains(prefix.Replace('\\', '/'), StringComparison.OrdinalIgnoreCase))
            {
                return true;
            }
        }

        return false;
    }

    private static string ReplacePrefixInsensitive(string input, string needle, string replacement, ref int total)
    {
        int idx = input.IndexOf(needle, StringComparison.OrdinalIgnoreCase);
        if (idx < 0)
        {
            return input;
        }

        var sb = new StringBuilder(input.Length);
        int pos = 0;
        while (idx >= 0)
        {
            sb.Append(input, pos, idx - pos);
            sb.Append(replacement);
            total++;
            pos = idx + needle.Length;
            idx = input.IndexOf(needle, pos, StringComparison.OrdinalIgnoreCase);
        }

        sb.Append(input, pos, input.Length - pos);
        return sb.ToString();
    }

    private static string[] BuildProfilePrefixes()
    {
        var list = new List<string>();
        void TryAdd(Environment.SpecialFolder folder)
        {
            try
            {
                var p = Environment.GetFolderPath(folder);
                if (!string.IsNullOrWhiteSpace(p))
                {
                    list.Add(p.TrimEnd('\\', '/'));
                }
            }
            catch
            {
                // Ignore restricted environment queries
            }
        }

        TryAdd(Environment.SpecialFolder.LocalApplicationData);
        TryAdd(Environment.SpecialFolder.ApplicationData);
        TryAdd(Environment.SpecialFolder.UserProfile);

        return list
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .OrderByDescending(static p => p.Length)
            .ToArray();
    }

    private static Regex? BuildWholeWordRegex(string value, bool skipGenericUserWord)
    {
        if (string.IsNullOrWhiteSpace(value) || value.Length < 3)
        {
            return null;
        }

        if (skipGenericUserWord && string.Equals(value, "USER", StringComparison.OrdinalIgnoreCase))
        {
            return null;
        }

        if (!skipGenericUserWord && value.Length <= 3)
        {
            return null;
        }

        return new Regex(
            @"(?<![<A-Za-z0-9_])" + Regex.Escape(value) + @"(?![>A-Za-z0-9_])",
            CompiledCI,
            RegexTimeout);
    }

    private static string SafeGetUserName()
    {
        try
        {
            return Environment.UserName ?? string.Empty;
        }
        catch
        {
            return string.Empty;
        }
    }

    private static string SafeGetMachineName()
    {
        try
        {
            return Environment.MachineName ?? string.Empty;
        }
        catch
        {
            return string.Empty;
        }
    }
}
