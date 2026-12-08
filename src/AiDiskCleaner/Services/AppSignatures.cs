using AiDiskCleaner.Models;

namespace AiDiskCleaner.Services;

public enum SigRisk { Safe, Cautious, Keep, Bloat }

/// <summary>
/// 一条路径签名。Name 是术语（pip / npm / WinSxS），只出现在悬停提示里；
/// Plain 是给普通人看的大白话，开头先说「删了会怎样」。
/// </summary>
public sealed record AppSig(
    string Name,
    string Category,
    SigRisk Risk,
    string[] Needles,
    string[]? Subs = null,
    string? Plain = null,
    string? Migrate = null);

public readonly record struct AppHit(AppSig Sig, string Needle, bool SubHit);

public static class AppSignatures
{
    static readonly string[] CacheSubs = { @"\cache", @"\cacheddata", @"\code cache", @"\gpucache", @"\dawncache" };
    static readonly string[] BrowserSubs = { @"\cache", @"\code cache", @"\gpucache", @"\service worker" };

    public static readonly AppSig[] All =
    {
        // Safe 那批只写「这是什么」——「删了会自动重建」已经写在分组标题上了，每行再喊一遍就是噪音。
        // Cautious / Keep 那批没有默认前提，后果该说就说。
        new("npm", "dev", SigRisk.Safe, N(@"\npm-cache"),
            Plain: "npm 下载的包缓存，删了下次装包会重新下载", Migrate: "npm_config_cache"),
        // `%APPDATA%\npm` 是 npm 的**全局安装目录**（`npm i -g` 装出来的命令行工具在这儿），
        // 不是缓存。以前它和 `\npm-cache` 混在同一条 Safe 签名里，会把全局工具
        // 标成「删了会自动重建」—— 实测过，这是会误删用户工具的。
        new("npm 全局工具", "dev", SigRisk.Keep, N(@"\appdata\roaming\npm"),
            Plain: "npm 全局安装的命令行工具，删了要重新装，别删"),
        new("pip", "dev", SigRisk.Safe, N(@"\pip\cache"),
            Plain: "pip 下载的包缓存，删了下次装包会重新下载", Migrate: "PIP_CACHE_DIR"),
        new("Yarn", "dev", SigRisk.Safe, N(@"\yarn\cache"), Plain: "你装的开发工具留下的安装包备份"),
        new("pnpm", "dev", SigRisk.Cautious, N(@"\.pnpm-store", @"\pnpm\store", @"\pnpm\content-v2"),
            Plain: "pnpm 内容寻址包仓库，直接删除可能导致已链接项目缺包，可用 pnpm store prune", Migrate: "PNPM_HOME"),
        new("uv 缓存", "dev", SigRisk.Safe, N(@"\uv\cache"),
            Plain: "uv 下载的 Python 包缓存，删了下次装包会重新下载", Migrate: "UV_CACHE_DIR"),
        new("Go 编译缓存", "dev", SigRisk.Safe, N(@"\go-build"),
            Plain: "Go 构建产生的编译缓存，下次编译会自动重建", Migrate: "GOCACHE"),
        new("Python 编译缓存", "dev", SigRisk.Safe, N(@"\__pycache__", @"\.pytest_cache", @"\.mypy_cache", @"\.ruff_cache"),
            Plain: "Python 字节码与测试检查缓存，下次运行会自动重建"),
        new("JS/TS 构建缓存", "dev", SigRisk.Safe, N(@"\.next", @"\.nuxt", @"\.turbo", @"\.svelte-kit", @"\.parcel-cache"),
            Plain: "前端构建产物与开发缓存，下次启动开发服务或构建会自动重新生成"),
        new("NuGet", "dev", SigRisk.Cautious, N(@"\.nuget\packages", @"\nuget\v3-cache"), Plain: "开发工具下载的组件备份，删了下次要用时自动重下"),
        new("Cargo", "dev", SigRisk.Safe, N(@"\.cargo\registry", @"\.cargo\git"), Plain: "开发工具下载的组件备份"),
        new("Maven", "dev", SigRisk.Cautious, N(@"\.m2\repository"), Plain: "开发工具下载的组件备份，删了下次构建时自动重下"),
        new("Gradle", "dev", SigRisk.Safe, N(@"\.gradle\caches"), Plain: "开发工具下载的组件备份"),
        new("Go modules", "dev", SigRisk.Safe, N(@"\go\pkg\mod"), Plain: "开发工具下载的组件备份"),
        new("conda", "dev", SigRisk.Safe, N(@"\miniconda3\pkgs", @"\anaconda3\pkgs", @"\conda\pkgs"), Plain: "你装的开发工具留下的安装包备份"),
        new("node_modules", "dev", SigRisk.Cautious, N(@"\node_modules"), Plain: "项目用的组件都堆在这儿，删了要重新装一遍，得联网"),
        new("Python venv", "dev", SigRisk.Cautious, N(@"\.venv", @"\venv\"), Plain: "项目独立的运行环境，删了要重新装一遍项目才跑得起来"),
        new("Android SDK", "dev", SigRisk.Keep, N(@"\android\sdk", @"\android-sdk"), Plain: "做安卓开发用的工具包，删了要重装好几个 G", Migrate: "ANDROID_HOME"),
        new("VS Code 缓存", "ide", SigRisk.Safe, N(@"\appdata\roaming\code"), CacheSubs, Plain: "编辑器留下的临时文件，下次打开会慢一点"),
        new("Cursor 缓存", "ide", SigRisk.Safe, N(@"\appdata\roaming\cursor", @"\appdata\local\cursor"), CacheSubs, Plain: "编辑器留下的临时文件，下次打开会慢一点"),
        new("Windsurf 缓存", "ide", SigRisk.Safe, N(@"\appdata\roaming\windsurf", @"\appdata\local\windsurf"), CacheSubs, Plain: "编辑器留下的临时文件，下次打开会慢一点"),
        new("JetBrains", "ide", SigRisk.Cautious, N(@"\jetbrains"), Plain: "开发工具旧版本留下的缓存"),
        new("Chrome 缓存", "browser", SigRisk.Safe, N(@"\google\chrome\user data"), BrowserSubs, Plain: "缓存子目录里的网页缓存，下次打开会重新加载；书签和密码不在这个范围内"),
        new("Edge 缓存", "browser", SigRisk.Safe, N(@"\microsoft\edge\user data"), BrowserSubs, Plain: "缓存子目录里的网页缓存，下次打开会重新加载；书签和密码不在这个范围内"),
        new("Brave 缓存", "browser", SigRisk.Safe, N(@"\bravesoftware\brave-browser\user data"), new[] { @"\cache", @"\code cache", @"\gpucache", @"\dawncache", @"\shadercache" }, Plain: "缓存子目录里的网页缓存，下次打开会重新加载；书签和密码不在这个范围内"),
        new("Arc 缓存", "browser", SigRisk.Safe, N(@"\arc\user data"), new[] { @"\cache", @"\code cache", @"\gpucache", @"\dawncache", @"\shadercache" }, Plain: "缓存子目录里的网页缓存，下次打开会重新加载；书签与空间数据不在这个范围内"),
        new("Firefox 缓存", "browser", SigRisk.Safe, N(@"\mozilla\firefox"), new[] { @"\cache2", @"\offlinecache" }, Plain: "缓存子目录里的网页缓存，下次打开会重新加载；书签和密码不在这个范围内"),
        new("微信 4.x 聊天数据库", "im", SigRisk.Keep, N(@"\xwechat_files"), new[] { @"\db_storage", @"\msg" }, Plain: "微信 4.x 聊天数据库与聊天消息附件，请勿直接删除"),
        new("微信 4.x 缓存", "im", SigRisk.Safe, N(@"\xwechat_files"), new[] { @"\cache", @"\temp", @"\radium", @"\update", @"\log" }, Plain: "微信 4.x 的缓存、更新与日志子目录；聊天数据库和文件不在这个范围内"),
        new("微信", "im", SigRisk.Cautious, N(@"\wechat files", @"\tencent\xwechat"), new[] { @"\cache", @"\log", @"\filestorage\video", @"\filestorage\image" }, "缓存、日志和收到的图片视频（要重新下载）；文字聊天记录不在这个范围内"),
        new("QQ", "im", SigRisk.Cautious, N(@"\tencent files", @"\tencent\qq"), Plain: "缓存和日志；文字聊天记录不在这个范围内"),
        new("钉钉", "im", SigRisk.Cautious, N(@"\dingtalk", @"\dinglive"), new[] { @"\cache", @"\log" }, "缓存和日志；聊天记录不在这个范围内"),
        new("飞书", "im", SigRisk.Safe, N(@"\larkshell"), CacheSubs, Plain: "缓存子目录里的临时文件；聊天记录不在这个范围内"),
        new("企业微信", "im", SigRisk.Cautious, N(@"\wxwork"), Plain: "缓存和收到的文件。聊天的文字记录别动"),
        new("Discord", "im", SigRisk.Safe, N(@"\discord"), CacheSubs, Plain: "聊天软件留下的临时文件"),
        new("Teams", "im", SigRisk.Safe, N(@"\microsoft\teams"), CacheSubs, Plain: "聊天软件留下的临时文件"),
        new("Slack 缓存", "im", SigRisk.Safe, N(@"\appdata\roaming\slack"), CacheSubs, Plain: "聊天软件留下的临时文件"),
        new("Telegram 会话密钥", "im", SigRisk.Keep, N(@"\telegram desktop"), new[] { @"\tdata\key_datas" }, Plain: "Telegram 登录会话密钥文件，删除后需要重新登录"),
        new("Telegram", "im", SigRisk.Safe, N(@"\telegram desktop"), new[] { @"\cache", @"\tdata\user_data\cache", @"\tdata\user_data\media_cache" }, Plain: "聊天软件留下的媒体与界面临时缓存"),
        new("WPS", "office", SigRisk.Cautious, N(@"\kingsoft\office6", @"\kingsoft\wps"), new[] { @"\cache", @"\log" }, "缓存和日志；这个目录里不放你的文档"),
        new("Office 文件缓存", "office", SigRisk.Safe, N(@"\microsoft\office\officefilecache"), Plain: "Office 留下的临时文件；这个目录里不放你的文档"),
        new("搜狗输入法", "ime", SigRisk.Cautious, N(@"\sogouinput", @"\sogoupy"), Plain: "输入法的缓存，别动你攒的词库"),
        new("火绒", "security", SigRisk.Keep, N(@"\huorong"), Plain: "杀毒软件自己的数据，删了防护会出问题"),
        new("Windows Defender", "security", SigRisk.Cautious, N(@"\windows defender"), Plain: "里面只有旧日志可以清，主程序别动"),
        new("360", "bloat", SigRisk.Bloat, N(@"\360\360safe", @"\360\360zip", @"\360se", @"\360se6"), Plain: "这类软件常驻占用较多，若不用可按需确认清理"),
        new("2345", "bloat", SigRisk.Bloat, N(@"\2345soft", @"\2345explorer"), Plain: "这类软件常驻占用较多，若不用可按需确认清理"),
        new("驱动精灵", "bloat", SigRisk.Bloat, N(@"\mydrivers\drivergenius"), Plain: "这类软件常驻占用较多，若不用可按需确认清理"),
        new("快压", "bloat", SigRisk.Bloat, N(@"\kzip", @"\kuaizip"), Plain: "这类软件常驻占用较多，若不用可按需确认清理"),
        new("好压", "bloat", SigRisk.Bloat, N(@"\haozip"), Plain: "这类软件常驻占用较多，若不用可按需确认清理"),
        new("鲁大师", "bloat", SigRisk.Bloat, N(@"\ludashi"), Plain: "这类软件常驻占用较多，若不用可按需确认清理"),
        new("Docker", "vm", SigRisk.Cautious, N(@"\docker\wsl", @"\appdata\local\docker"), Plain: "里面的镜像和容器是真的，删了会丢。建议搬到别的盘", Migrate: "Docker Desktop 磁盘位置"),
        new("WSL", "vm", SigRisk.Keep, N(@"\lxss", @"\wsl\"), Plain: "Linux 子系统，你的文件都在里面，别删", Migrate: "wsl --export"),
        new("VMware", "vm", SigRisk.Keep, N(@"\virtual machines", @"\vmware"), Plain: "虚拟机里的系统和文件是真的，别删，建议搬到别的盘", Migrate: "挪到大盘"),
        new("VirtualBox", "vm", SigRisk.Keep, N(@"\virtualbox vms"), Plain: "虚拟机里的系统和文件是真的，别删，建议搬到别的盘"),
        new("Steam 下载缓存", "game", SigRisk.Safe, N(@"\steamapps\downloading"), Plain: "正在下载的游戏，删了进度要重来"),
        new("Steam 游戏库", "game", SigRisk.Cautious, N(@"\steamapps\common", @"\steamlibrary"), Plain: "游戏本体，不玩了可确认删除，删后需重新下载"),
        new("Epic", "game", SigRisk.Cautious, N(@"\epic games", @"\epic\epicgameslauncher"), Plain: "游戏本体相关，删了要重新下载，确认一下再动"),
        new("WeGame / Riot 游戏", "game", SigRisk.Cautious, N(@"\wegameapps", @"\riot games"), Plain: "游戏平台或游戏本体，不玩了可确认删除，删后需重新下载"),
        new("Minecraft / 启动器", "game", SigRisk.Cautious, N(@"\.minecraft", @"\hmcl", @"\r2modmanplus-local"), Plain: "游戏整合包、模组或启动器目录，删除前请确认重要存档"),
        new("Adobe 创意软件", "media", SigRisk.Cautious, N(@"\adobe\adobe premiere pro", @"\adobe\adobe after effects", @"\adobe\adobe photoshop", @"\adobe\adobe lightroom", @"\adobe\common\media cache"), Plain: "Adobe 工具或媒体缓存，缓存过大或不再使用时可确认清理"),
        new("网易云缓存", "media", SigRisk.Safe, N(@"\netease\cloudmusic"), new[] { @"\cache", @"\webdata" }, Plain: "缓存和网页数据；你下载的歌不在这个范围内"),
        new("QQ 音乐缓存", "media", SigRisk.Safe, N(@"\qqmusic"), new[] { @"\cache" }, Plain: "缓存子目录；你下载的歌不在这个范围内"),
        new("Spotify 缓存", "media", SigRisk.Safe, N(@"\spotify\data"), Plain: "Spotify 听歌留下的临时文件"),
        new("百度网盘缓存", "cloud", SigRisk.Safe, N(@"\baidunetdisk"), CacheSubs, Plain: "缓存子目录；你网盘里的文件不在这个范围内"),
        new("OneDrive", "cloud", SigRisk.Cautious, N(@"\onedrive"), Plain: "别直接删，打开「按需同步」就能省下空间"),
        new("Ollama 模型", "ai", SigRisk.Cautious, N(@"\.ollama"), Plain: "本地 AI 用的模型文件，很大，删了要重新下载", Migrate: "OLLAMA_MODELS"),
        new("Hugging Face 模型", "ai", SigRisk.Cautious, N(@"\.cache\huggingface", @"\huggingface\hub"), Plain: "本地 AI 模型权重缓存，体积通常较大，删后需重新下载", Migrate: "HF_HOME"),
        new("LM Studio 模型", "ai", SigRisk.Cautious, N(@"\.lmstudio", @"\.cache\lm-studio"), Plain: "LM Studio 本地模型权重，不用时可确认清理", Migrate: "LM_STUDIO_MODELS"),
        new("ComfyUI / SD 模型", "ai", SigRisk.Cautious, N(@"\comfyui", @"\stable-diffusion-webui"), Plain: "AI 生图工作流与模型文件，不用时可确认清理"),
        new("Playwright 浏览器", "ai", SigRisk.Cautious, N(@"\ms-playwright", @"\playwright-browsers"), Plain: "自动化测试下载的浏览器组件，删后可重新安装", Migrate: "PLAYWRIGHT_BROWSERS_PATH"),
        new("Triton 缓存", "ai", SigRisk.Safe, N(@"\.triton\cache"), Plain: "Triton GPU 编译缓存，下次运行会自动重新编译"),
        new("PyTorch 编译缓存", "ai", SigRisk.Safe, N(@"\.cache\torch"), new[] { @"\inductor" }, Plain: "PyTorch Inductor GPU 编译缓存，hub 模型不在此范围内", Migrate: "TORCH_HOME"),
        new("Codex 会话与凭据", "ai", SigRisk.Keep, N(@"\.codex"), new[] { @"\sessions", @"\worktrees", @"\auth.json" }, Plain: "Codex 会话记录、Git 工作区或登录凭据，请勿误删"),
        new("Codex 缓存", "ai", SigRisk.Safe, N(@"\.codex", @"\appdata\roaming\codex"), new[] { @"\.tmp", @"\cache", @"\code cache", @"\gpucache", @"\dawncache", @"\logs" }, Plain: "Codex 临时目录与界面缓存；会话和凭据不受影响"),
        new("Claude 项目与凭据", "ai", SigRisk.Keep, N(@"\.claude"), new[] { @"\projects", @"\credentials", @"\worktrees" }, Plain: "Claude 项目历史、工作区或凭据，请勿误删"),
        new("Claude 缓存", "ai", SigRisk.Safe, N(@"\.claude", @"\appdata\roaming\claude"), new[] { @"\cache", @"\code cache", @"\gpucache", @"\dawncache", @"\logs", @"\debug" }, Plain: "Claude 界面缓存与调试日志；项目与凭据不受影响"),
        new("Gemini 对话与配置", "ai", SigRisk.Keep, N(@"\.gemini"), new[] { @"\brain", @"\config" }, Plain: "Gemini / Antigravity 对话记录、产物与配置，请勿误删"),
        new("Antigravity 缓存", "ai", SigRisk.Safe, N(@"\.gemini", @"\appdata\roaming\antigravity"), new[] { @"\cache", @"\cacheddata", @"\code cache", @"\gpucache", @"\dawncache", @"\logs" }, Plain: "Gemini / Antigravity 界面缓存与日志；对话与插件不受影响"),
        new("Trae 缓存", "ai", SigRisk.Safe, N(@"\trae"), CacheSubs, Plain: "编辑器留下的临时文件"),
        new("Qoder 缓存", "ai", SigRisk.Safe, N(@"\qoder"), CacheSubs, Plain: "编辑器留下的临时文件"),
        new("DirectX / AMD / Intel 着色器缓存", "system", SigRisk.Safe, N(@"\appdata\local\d3dscache", @"\amd\dxcache", @"\amd\glcache", @"\intel\shadercache", @"\nvidia\dxcache", @"\nvidia\glcache"), Plain: "显卡着色器编译缓存，下次运行时会自动重新生成"),
        new("WinSxS", "system", SigRisk.Keep, N(@"\winsxs"), Plain: "Windows 自己的组件库，千万别删，删了系统会坏"),
        new("Windows 更新下载", "system", SigRisk.Safe, N(@"\windows\softwaredistribution\download"), Plain: "Windows 更新下载的临时文件；已安装的更新不在这里"),
        new("NVIDIA 驱动缓存", "system", SigRisk.Safe, N(@"\programdata\nvidia corporation\downloader", @"\programdata\nvidia corporation\nv_cache"), Plain: "显卡驱动的安装包，下次装驱动会重新下"),
        new("软件安装包缓存", "system", SigRisk.Cautious, N(@"\programdata\package cache"), Plain: "软件的安装包，以后修复或卸载可能要重新下载"),
        new("传递优化", "system", SigRisk.Safe, N(@"\deliveryoptimization"), Plain: "Windows 更新用的中转文件"),
        new("Windows 错误报告", "system", SigRisk.Safe, N(@"\windows\wer"), Plain: "程序报错时留下的记录，基本没人看"),
        new("缩略图缓存", "system", SigRisk.Safe, N(@"\microsoft\windows\explorer"), Plain: "图片的缩略图，看图片时会重新生成"),
        new("用户临时目录", "system", SigRisk.Safe, N(@"\appdata\local\temp"), Plain: "各种程序运行时的临时文件，正在用的可能删不掉"),
        new("Windows 临时目录", "system", SigRisk.Safe, N(@"\windows\temp"), Plain: "各种程序运行时的临时文件，正在用的可能删不掉"),
        new("回收站", "system", SigRisk.Cautious, N(@"\$recycle.bin"), Plain: "你之前删掉的东西，清掉就真没了"),
        new("休眠文件", "system", SigRisk.Keep, N(@"\hiberfil.sys"), Plain: "和休眠功能绑在一起，关掉休眠才会释放这块空间"),
        new("页面文件", "system", SigRisk.Keep, N(@"\pagefile.sys"), Plain: "虚拟内存，别直接删，可以搬到别的盘"),
    };

    static string[] N(params string[] x) => x;

    public static AppHit? Match(string? path)
    {
        string p = Norm(path);
        if (p.Length == 0) return null;
        AppHit? best = null;
        foreach (var sig in All)
        {
            foreach (var n in sig.Needles)
            {
                int i = SegmentIndexOf(p, n);
                if (i < 0) continue;
                bool sub = SubHit(p, i + n.TrimEnd('\\').Length, sig.Subs);
                if (best == null || n.Length > best.Value.Needle.Length || (n.Length == best.Value.Needle.Length && sub && !best.Value.SubHit))
                    best = new AppHit(sig, n, sub);
            }
        }
        return best;
    }

    /// <summary>
    /// **目录段边界匹配**：needle 必须以完整的目录段序列出现。
    ///
    /// 以前这里是裸 <c>IndexOf</c> 子串查找，于是：
    /// <list type="bullet">
    /// <item><c>\trae</c> 会命中 <c>C:\...\traefik\</c>、<c>C:\notes\trae-notes\</c>；</item>
    /// <item><c>\npm-cache</c> 会命中 <c>npm-cache-old</c>；</item>
    /// <item><c>\go\pkg\mod</c> 会命中 <c>\go\pkg\models</c>。</item>
    /// </list>
    /// 这类误匹配会把毫不相干的目录标成缓存，进而左右风险判定 —— 清理工具最贵的错误。
    ///
    /// needle 全部自带前导 <c>\</c>，所以左边界天然成立，这里只需守住右边界：
    /// 匹配结束处必须是串尾或另一个 <c>\</c>。
    /// </summary>
    internal static int SegmentIndexOf(string path, string needle, int startAt = 0)
    {
        string n = needle.TrimEnd('\\');
        if (n.Length == 0 || n.Length > path.Length) return -1;
        int i = Math.Max(0, startAt);
        while (i <= path.Length - n.Length)
        {
            i = path.IndexOf(n, i, StringComparison.Ordinal);
            if (i < 0) return -1;
            int end = i + n.Length;
            if (end == path.Length || path[end] == '\\') return i;
            i++;
        }
        return -1;
    }

    /// <summary>悬停提示用的技术细节：命中哪条签名、风险词、能不能搬盘。术语都留在这里。</summary>
    public static string? Describe(string? path)
    {
        var hit = Match(path);
        if (hit == null) return null;
        var s = hit.Value.Sig;
        var bits = new List<string> { s.Name, RiskWord(s.Risk) };
        if (hit.Value.SubHit) bits.Add("cache");
        if (!string.IsNullOrEmpty(s.Migrate) && s.Risk is SigRisk.Cautious or SigRisk.Keep)
            bits.Add("可以搬到别的盘：" + s.Migrate);
        return string.Join(" · ", bits);
    }

    /// <summary>
    /// 普通用户看的位置名：**只有软件/用途名**。
    /// 风险词（safe cache）、内部标签这类技术信息一律不进标题，留在 <see cref="Describe"/> 的悬停里。
    /// </summary>
    public static string? FriendlyName(string? path)
    {
        var hit = Match(path);
        if (hit == null) return null;
        string name = hit.Value.Sig.Name;
        return string.IsNullOrWhiteSpace(name) ? null : name;
    }

    /// <summary>给普通人看的大白话说明（删了会怎样）。没命中签名就返回 null。</summary>
    public static string? PlainNote(string? path) => Match(path)?.Sig.Plain;

    public static bool IsSafeCache(string? path)
    {
        var hit = Match(path);
        if (hit == null) return false;
        var s = hit.Value.Sig;
        if (s.Risk != SigRisk.Safe) return false;
        return s.Subs is not { Length: > 0 } || hit.Value.SubHit;
    }

    /// <summary>用途分类的中文显示名。</summary>
    public static string CategoryName(string? key) => (key ?? "").Trim().ToLowerInvariant() switch
    {
        "system" => Loc.CatSystem,
        "browser" => Loc.CatBrowser,
        "dev" => Loc.CatDev,
        "im" => Loc.CatChat,
        "game" => Loc.CatGame,
        "media" => Loc.CatMedia,
        "cloud" => Loc.CatCloud,
        "vm" => Loc.CatVm,
        "ide" => Loc.CatIde,
        "ai" => Loc.CatAiTool,
        "office" => Loc.CatOffice,
        "security" => Loc.CatSecurity,
        "bloat" => Loc.CatBloat,
        "ime" => Loc.CatIme,
        _ => Loc.CatOther,
    };

    /// <summary>SigRisk（4 档）压成界面上的三档风险。</summary>
    public static CleanRisk ToCleanRisk(SigRisk r) => r switch
    {
        SigRisk.Safe => CleanRisk.Safe,
        SigRisk.Keep => CleanRisk.Keep,
        _ => CleanRisk.Confirm,   // Cautious / Bloat 都要看一眼
    };

    /// <summary>
    /// 按路径识别用途分类、风险、一句大白话说明。认不出来返回 null，由调用方兜底。
    ///
    /// **必须校验子目录命中**：像「Chrome 缓存」这种签名，Needle 只到 `\google\chrome\user data`，
    /// 真正的缓存还得落在 `\cache` / `\code cache` / `\gpucache` 这些子目录里。
    /// 以前这里不看 SubHit，于是 `User Data\Default\History`（书签/历史，用户数据）
    /// 也会被当成「Chrome 缓存」并给出 Safe —— 那会把用户数据标成可安全删除。
    /// 所以要求 Sub 的签名没命中子目录时，一律按「认不出来」处理，把风险交回规则判定。
    /// </summary>
    public static (string Key, string Name, CleanRisk Risk, string Plain)? Classify(string? path)
    {
        var hit = Match(path);
        if (hit == null) return null;
        var s = hit.Value.Sig;
        // 有 Sub 要求但没命中 ⇒ 这条签名不成立（和 IsSafeCache 同一口径）
        if (s.Subs is { Length: > 0 } && !hit.Value.SubHit) return null;
        string key = (s.Category ?? "").Trim().ToLowerInvariant();
        var risk = ToCleanRisk(s.Risk);
        string plain = s.Plain ?? "";
        if (string.IsNullOrEmpty(plain) && hit.Value.SubHit) plain = Loc.NoteCache;
        return (key, CategoryName(key), risk, plain);
    }

    public static IEnumerable<(AppSig Sig, string Sample, long Size)> HitsIn(IEnumerable<Models.FileEntry> dirs)
    {
        var map = new Dictionary<string, (AppSig Sig, string Sample, long Size)>(StringComparer.OrdinalIgnoreCase);
        foreach (var d in dirs)
        {
            var hit = Match(d.FullPath);
            if (hit == null) continue;
            if (!map.TryGetValue(hit.Value.Sig.Name, out var cur) || d.Size > cur.Size)
                map[hit.Value.Sig.Name] = (hit.Value.Sig, d.FullPath ?? "", d.Size);
        }
        return map.Values.OrderByDescending(x => x.Size);
    }

    static bool SubHit(string path, int after, string[]? subs)
    {
        if (subs is not { Length: > 0 }) return false;
        if (after >= path.Length) return false;
        // 子目录同样要整段匹配：`\cache` 不该命中 `\cacheddata`（那条另列），
        // 也不该命中 `\mycache\`。
        foreach (var s in subs)
            if (SegmentIndexOf(path, s, after) >= 0)
                return true;
        return false;
    }

    static string RiskWord(SigRisk r) => r switch
    {
        SigRisk.Safe => "safe cache",
        SigRisk.Cautious => "confirm",
        SigRisk.Keep => "keep",
        SigRisk.Bloat => "bloatware",
        _ => "",
    };

    static string Norm(string? path)
        => (path ?? "").Replace('/', '\\').TrimEnd('\\').ToLowerInvariant();
}
