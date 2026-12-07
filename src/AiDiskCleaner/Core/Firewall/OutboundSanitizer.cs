using System.Globalization;
using System.Net;
using System.Net.Sockets;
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
    private const string RedactedEmail = "<REDACTED_EMAIL>";
    private const string RedactedIp = "<REDACTED_IP>";
    private const string RedactedPhone = "<REDACTED_PHONE>";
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
    private static readonly Regex EmailRegex = new(
        @"(?<![A-Z0-9.!#$%&'*+=?^_`{|}~-])[A-Z0-9.!#$%&'*+=?^_`{|}~-]+@(?:[A-Z0-9]+(?:-[A-Z0-9]+)*\.)+[A-Z]{2,}(?![A-Z0-9.-])",
        CompiledCI, RegexTimeout);
    private const string Ipv4Octet = @"(?:25[0-5]|2[0-4][0-9]|[01]?[0-9]?[0-9])";
    private static readonly Regex Ipv4Regex = new(
        @"(?<![A-Z0-9.])" + Ipv4Octet + @"(?:\." + Ipv4Octet + @"){3}(?![0-9]|\.[0-9])", CompiledCI, RegexTimeout);
    private static readonly Regex Ipv6Regex = new(
        @"(?<![A-Z0-9:])(?:[0-9A-F]{0,4}:){2,7}(?:(?:[0-9]{1,3}\.){3}[0-9]{1,3}|[0-9A-F]{1,4})?(?:%[A-Z0-9]+)?(?![A-Z0-9:])",
        CompiledCI, RegexTimeout);
    private static readonly Regex PhoneRegex = new(
        @"(?<![0-9])(?:\+[1-9][0-9]{0,2}(?:[ ()-]*[0-9]){6,14}|\([0-9]{3}\)[ -]?[0-9]{3}-[0-9]{4}|[0-9]{3}-[0-9]{3}-[0-9]{4}|1[3-9][0-9][ \t-][0-9]{4}[ \t-][0-9]{4}|\(0[1-9][0-9]{1,2}\)[ \t-]?[0-9]{7,8}|0[1-9][0-9]{1,2}[ \t-][0-9]{7,8}|1[3-9][0-9]{9})(?![0-9])",
        CompiledCS, RegexTimeout);
    private static readonly Regex UnitIdPrefixRegex = new(@"(?:^|[\r\n\s{,;""':=])unit_[A-Za-z0-9_-]*$", CompiledCI, RegexTimeout);
    private static readonly Regex UnitIdSuffixRegex = new(@"\A[A-Za-z0-9_-]*(?=$|[\r\n\s"",;}\]|'）），。])", CompiledCI, RegexTimeout);
    private static readonly Regex SizePrefixRegex = new(
        @"(?:^|[\r\n{,;|（(，])[ \t]*""?(?:容量|已用|可用|占用|净可省|文件|子目录|系统保护|规则与活动应用|待分析目录|零散文件|[A-Z_]*Bytes|size)""?[ \t]*[:：=][ \t]*$", CompiledCI, RegexTimeout);
    private static readonly Regex SizeSuffixRegex = new(
        @"\A[ \t]+(?:字节|bytes?\b|[KMGTPE]?i?B\b)(?![.\w])", CompiledCI, RegexTimeout);
    private static readonly Regex NumericStartBoundaryRegex = new(@"(?:^|[\r\n\s{,;|:=（(，""])$", CompiledCS, RegexTimeout);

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

    private static readonly Regex[] ProfilePrefixes = BuildProfilePrefixes()
        .SelectMany(p => new[] { p, p.Replace('\\', '/') }).Distinct(StringComparer.OrdinalIgnoreCase)
        .Select(p => new Regex(Regex.Escape(p), CompiledCI, RegexTimeout)).ToArray();
    private static readonly Regex? CurrentUserRegex = BuildWholeWordRegex(SafeGetUserName(), skipGenericUserWord: true);
    private static readonly Regex? CurrentMachineRegex = BuildWholeWordRegex(SafeGetMachineName(), skipGenericUserWord: false);

    public static string SanitizeNonce(string? sessionNonce)
    {
        string nonce = new((sessionNonce ?? string.Empty)
            .Where(c => char.IsAsciiLetterOrDigit(c) || c is '_' or '-').Take(64).ToArray());
        return nonce.Length > 0 ? nonce : Convert.ToHexString(RandomNumberGenerator.GetBytes(8)).ToLowerInvariant();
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

    internal static string SanitizeUntrustedSegment(string? rawText)
        => SanitizeInner(rawText ?? string.Empty, out _, allowStructuredNumericExemptions: false);

    private static bool IsValidNumericEndBoundary(string after)
        => after.Length == 0 || char.IsWhiteSpace(after[0]) || ",;}]|\"')），。".Contains(after[0]);

    public static string SanitizeInner(string rawText, out int redactedCount, bool allowStructuredNumericExemptions = true)
    {
        redactedCount = 0;
        if (string.IsNullOrEmpty(rawText)) return string.Empty;

        int total = 0;

        // 1. Strip Unicode zero-width, bidi override, and dangerous C0/DEL control chars FIRST
        //    so obfuscated tokens or tags collapse into their canonical form before matching.
        string s = StripInvisibleAndControlChars(rawText, out int invisibleStripped);
        total += invisibleStripped;

        s = ReplaceFixed(s, CloseEnvelopeTagRegex, "[STRIPPED_TAG_CLOSE]", ref total);
        s = ReplaceFixed(s, OpenEnvelopeTagRegex, "[STRIPPED_TAG_OPEN]", ref total);
        s = ReplaceFixed(s, ImStartRegex, "[STRIPPED_IM_START]", ref total);
        s = ReplaceFixed(s, ImEndRegex, "[STRIPPED_IM_END]", ref total);
        s = ReplaceFixed(s, InstTagRegex, "[STRIPPED_INST]", ref total);

        s = ReplaceFixed(s, PemPrivateKeyRegex, RedactedPem, ref total);

        s = ReplaceKeep(s, UrlCredentialsRegex, RedactedSecret, ref total);

        s = ReplaceFixed(s, WellKnownTokenRegex, RedactedToken, ref total);

        s = ReplaceKeep(s, AuthorizationBearerRegex, RedactedToken, ref total);
        s = ReplaceKeep(s, BearerTokenRegex, RedactedToken, ref total);

        s = ReplaceKeep(s, SecretKeyValueRegex, RedactedSecret, ref total);

        s = ReplaceKeep(s, ConnectionStringSecretRegex, RedactedSecret, ref total);
        s = ReplaceKeep(s, QueryStringSecretRegex, RedactedSecret, ref total);

        s = ReplaceKeep(s, EnvSecretAssignmentRegex, RedactedSecret, ref total);

        s = ReplaceKeep(s, UsersPathRegex, UserToken, ref total);
        s = ScrubCurrentUserProfilePrefixes(s, ref total);

        if (CurrentUserRegex is not null) s = ReplaceFixed(s, CurrentUserRegex, UserToken, ref total);
        if (CurrentMachineRegex is not null) s = ReplaceFixed(s, CurrentMachineRegex, MachineToken, ref total);

        s = ReplaceKeep(s, WeChatFolderAccountRegex, WxidToken, ref total);
        s = ReplaceFixed(s, WxidLiteralRegex, WxidToken, ref total);
        s = ReplaceKeep(s, QqFolderRegex, QqToken, ref total);
        s = ReplaceKeep(s, QqUinRegex, QqToken, ref total);
        s = ReplaceFixed(s, WindowsSidRegex, SidToken, ref total);
        s = ReplaceKeep(s, SteamUserDataRegex, SteamToken, ref total);
        s = ReplaceFixed(s, EmailRegex, RedactedEmail, ref total);
        s = Ipv6Regex.Replace(s, m =>
        {
            if (m.Value == "::" || !IPAddress.TryParse(m.Value, out var ip) || ip.AddressFamily != AddressFamily.InterNetworkV6) return m.Value;
            total++;
            return RedactedIp;
        });
        s = ReplaceFixed(s, Ipv4Regex, RedactedIp, ref total);
        string metadata = s;
        s = PhoneRegex.Replace(metadata, m =>
        {
            // Phone-shaped runs can also be legitimate scan byte counts or generated unit IDs.
            string prefix = metadata[..m.Index];
            var field = SizePrefixRegex.Match(prefix);
            string beforeField = field.Success ? prefix[..field.Index] : prefix;
            int pathSeparator = beforeField.LastIndexOfAny(['\\', '/']);
            bool structuredField = field.Success && (pathSeparator < 0 ||
                pathSeparator < beforeField.LastIndexOfAny(['\r', '\n', '"', '|']));
            string after = metadata[(m.Index + m.Length)..];
            var unit = UnitIdPrefixRegex.Match(prefix);
            string beforeUnit = unit.Success ? prefix[..unit.Index] : prefix;
            int unitPathSeparator = beforeUnit.LastIndexOfAny(['\\', '/']);
            bool structuredUnit = unit.Success && (unitPathSeparator < 0 ||
                unitPathSeparator < beforeUnit.LastIndexOfAny(['\r', '\n', '"', '|']));
            var unitSuffix = UnitIdSuffixRegex.Match(after);
            bool exemptUnitId = allowStructuredNumericExemptions && structuredUnit && unitSuffix.Success &&
                m.Value.All(c => char.IsAsciiDigit(c) || c == '-') && (unit.Length + m.Length + unitSuffix.Length <= 81);
            bool exemptStructuredNumber = allowStructuredNumericExemptions && m.Value.All(char.IsAsciiDigit) &&
                IsValidNumericEndBoundary(after) && (structuredField || (NumericStartBoundaryRegex.IsMatch(prefix) && SizeSuffixRegex.IsMatch(after)));
            if (exemptUnitId || exemptStructuredNumber) return m.Value;
            total++;
            return RedactedPhone;
        });

        redactedCount = total;
        return s;
    }

    public static bool AssertLooksClean(string? text)
    {
        if (text is null) return false;

        try
        {
            // Unwrap AT MOST ONE outer <untrusted_disk_data nonce="...">...</untrusted_disk_data> envelope.
            var outerMatch = OuterEnvelopeRegex.Match(text);
            string inner = outerMatch.Success ? outerMatch.Groups[2].Value : text;
            // A second pass covers every rule without maintaining a duplicate detection list.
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

    private static bool IsForbiddenInvisibleOrControl(string input, int index)
    {
        // Inspect code points, including supplementary-plane format characters.
        var category = CharUnicodeInfo.GetUnicodeCategory(input, index);
        return category == UnicodeCategory.Format ||
            category == UnicodeCategory.Control && input[index] is not ('\r' or '\n' or '\t');
    }

    private static string ReplaceFixed(string input, Regex regex, string replacement, ref int total)
        => ReplaceKeep(input, regex, replacement, ref total);

    private static string ReplaceKeep(string input, Regex regex, string replacement, ref int total)
    {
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
            result = ReplaceFixed(result, prefix, UserProfileToken, ref total);
        }

        return result;
    }

    private static string[] BuildProfilePrefixes()
    {
        var list = new List<string>();
        void TryAdd(Environment.SpecialFolder folder)
        {
            try
            {
                var p = Environment.GetFolderPath(folder);
                if (!string.IsNullOrWhiteSpace(p) && p.Length >= 4) list.Add(p.TrimEnd('\\', '/'));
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
        if (string.IsNullOrWhiteSpace(value) || value.Length < 3 ||
            skipGenericUserWord && string.Equals(value, "USER", StringComparison.OrdinalIgnoreCase) ||
            !skipGenericUserWord && value.Length <= 3) return null;

        return new Regex(
            @"(?<![<A-Za-z0-9_])" + Regex.Escape(value) + @"(?![>A-Za-z0-9_])",
            CompiledCI,
            RegexTimeout);
    }

    private static string SafeGetUserName()
    {
        try { return Environment.UserName ?? string.Empty; }
        catch { return string.Empty; }
    }

    private static string SafeGetMachineName()
    {
        try { return Environment.MachineName ?? string.Empty; }
        catch { return string.Empty; }
    }
}
