using System.IO;
using AiDiskCleaner.Core.Contracts;
using AiDiskCleaner.Core.Graph;
using Xunit;

namespace AiDiskCleaner.Tests.Graph;

public sealed class RulePackAndResolverTests
{
    private static RulePackLoadResult LoadRepoPacks()
    {
        var rulesDir = RulePackLoader.ResolveDefaultRulesDirectory();
        Assert.NotNull(rulesDir);
        return new RulePackLoader().LoadFromDirectory(rulesDir!);
    }

    [Fact]
    public void CandidateIndexPreservesDynamicWildcardAndCompetingProtectedRules()
    {
        var safe = new RuleDefinition("cache", "Cache", "dev-cache", RiskTier.T1SafeRegenerable,
            new RuleAnchors(PathSegments: ["Acme/Cache"], EnvVars: ["REDIRECTED"]), DirectDeleteAllowed: true);
        var protect = new RuleDefinition("protect", "Private", "dev-cache", RiskTier.T2ReviewConfirm,
            new RuleAnchors(PathSegments: ["app-*/Cache", "scratch*"]), ProtectSubs: ["private"]);
        var evaluator = new RulePackEvaluator([new RulePackDocument("test", "1", null, [safe, protect])],
            [new ResolvedDynamicPath("REDIRECTED", "env", @"D:\cache\relocated", "dev", "fixture")]);

        Assert.Equal("cache", evaluator.Evaluate(@"D:\cache\RELOCATED\file")?.Rule.Id);
        Assert.True(evaluator.Evaluate(@"C:\app-X\Cache\Acme\CACHE\private")?.IsProtectedSubMatch);
        Assert.True(evaluator.Evaluate(@"C:\scratch_x\PRIVATE\file")?.IsProtectedSubMatch);
        Assert.Null(evaluator.Evaluate(@"C:\Acme\Sub\Cache"));
    }

    [Fact]
    public void AllThreeRulePacks_LoadCleanly_ConformToSchema_AndCover50PlusEcosystems()
    {
        var result = LoadRepoPacks();

        Assert.True(result.IsValid, string.Join(Environment.NewLine, result.Errors.Select(e => $"{e.SourceFile} [{e.RuleId}]: {e.Message}")));
        Assert.Equal(3, result.Packs.Count);
        Assert.Contains(result.Packs, p => p.PackId == "windows-apps");
        Assert.Contains(result.Packs, p => p.PackId == "dev-ecosystems");
        Assert.Contains(result.Packs, p => p.PackId == "ai-agents");
        Assert.True(result.AllRules.Count >= 50, $"Expected 50+ rules, got {result.AllRules.Count}.");
    }

    [Fact]
    public void RulePackLoader_RejectsInvalidSchemaAndUnsafeNeverBlanketCombinations()
    {
        var tempFile = Path.Combine(Path.GetTempPath(), $"invalid_rule_{Guid.NewGuid():N}.json");
        try
        {
            File.WriteAllText(tempFile, """
                {
                  "packId": "bad-pack",
                  "version": "1.0.0",
                  "rules": [
                    {
                      "id": "INVALID_UPPERCASE",
                      "displayName": "Bad Rule",
                      "category": "not-a-category",
                      "riskTier": "T3ProtectedAsset",
                      "anchors": { "pathSegments": ["foo"] },
                      "directDeleteAllowed": true,
                      "neverBlanket": true
                    }
                  ]
                }
                """);

            var loadResult = new RulePackLoader().LoadFromFiles(new[] { tempFile });
            Assert.False(loadResult.IsValid);
            Assert.Empty(loadResult.Packs);
            Assert.Empty(loadResult.AllRules);
            Assert.Contains(loadResult.Errors, e => e.Message.Contains("category", StringComparison.OrdinalIgnoreCase));
        }
        finally
        {
            if (File.Exists(tempFile)) File.Delete(tempFile);
        }
    }

    [Fact]
    public void AstraAudit_ProtectSubsOverridesCompetingNestedCache_AndUnscopedOrRiskyRulesAreBlocked()
    {
        var evaluator = new RulePackEvaluator(LoadRepoPacks().Packs);

        // Competing rule protectSubs: QQ FileRecv\Slack\Cache MUST stay protected by QQ's FileRecv!
        var nestedSlackInQq = evaluator.Evaluate(@"D:\Users\Demo\Documents\Tencent Files\100001\FileRecv\Slack\Cache");
        Assert.NotNull(nestedSlackInQq);
        Assert.Equal("im.qq-tencent-files", nestedSlackInQq!.Rule.Id);
        Assert.True(nestedSlackInQq.IsProtectedSubMatch);
        Assert.False(nestedSlackInQq.DirectDeleteEligible);

        // Unscoped source repo ending in -updater MUST NOT match T1 updater rule!
        Assert.Null(evaluator.Evaluate(@"D:\Projects\firmware-updater"));

        // Installed Google Updater binaries MUST NOT match T1 updater rule!
        Assert.Null(evaluator.Evaluate(@"C:\Program Files (x86)\Google\GoogleUpdater"));

        // Office Document Cache (pending uploads) MUST NOT be DirectDelete T1 (elevated to T3ProtectedAsset via neverBlanket)!
        var officeCache = evaluator.Evaluate(@"C:\Users\Demo\AppData\Local\Microsoft\Office\OfficeFileCache");
        Assert.NotNull(officeCache);
        Assert.False(officeCache!.DirectDeleteEligible);
        Assert.True(officeCache.Rule.NeverBlanket);
        Assert.Equal(RiskTier.T3ProtectedAsset, officeCache.EffectiveRiskTier);

        // Steam standard layout: shadercache is T1, while steamapps\common\Game\logs stays protected!
        var steamShader = evaluator.Evaluate(@"C:\Program Files (x86)\Steam\steamapps\shadercache");
        Assert.NotNull(steamShader);
        Assert.True(steamShader!.DirectDeleteEligible);
        Assert.Equal(RiskTier.T1SafeRegenerable, steamShader.EffectiveRiskTier);

        var gameLogs = evaluator.Evaluate(@"C:\Program Files (x86)\Steam\steamapps\common\MyGame\logs");
        Assert.NotNull(gameLogs);
        Assert.True(gameLogs!.IsProtectedSubMatch);
        Assert.False(gameLogs.DirectDeleteEligible);
    }

    [Fact]
    public async Task AstraAudit_SingleDirEnvVarWithSemicolon_NotSplit_AndYarnAndroidPlaywrightResolved()
    {
        var envMap = new Dictionary<string, string?>(StringComparer.OrdinalIgnoreCase)
        {
            ["TEMP"] = @"D:\Work;Temporary",
            ["YARN_CACHE_FOLDER"] = @"D:\CustomYarn",
            ["ANDROID_HOME"] = @"D:\AndroidSdk",
            ["PLAYWRIGHT_BROWSERS_PATH"] = @"D:\PwBrowsers",
            ["GOPATH"] = @"D:\Go1;D:\Go2",
        };

        var resolver = new EnvAndCliPathResolver(envGetter: k => envMap.TryGetValue(k, out var v) ? v : null);
        var resolved = await resolver.ResolveAllAsync(enableCliProbes: false, CancellationToken.None);

        // Single-dir TEMP must NOT split on ';' into D:\Work!
        Assert.DoesNotContain(resolved, p => p.CanonicalPath.Equals(@"D:\Work", StringComparison.OrdinalIgnoreCase));
        Assert.Contains(resolved, p => p.Key == "TEMP" && p.CanonicalPath.Equals(@"D:\Work;Temporary", StringComparison.OrdinalIgnoreCase));

        // GOPATH is a path list -> splits cleanly
        Assert.Contains(resolved, p => p.Key == "GOPATH" && p.CanonicalPath.Equals(@"D:\Go1", StringComparison.OrdinalIgnoreCase));
        Assert.Contains(resolved, p => p.Key == "GOPATH" && p.CanonicalPath.Equals(@"D:\Go2", StringComparison.OrdinalIgnoreCase));

        // Android & Playwright env anchors resolved
        Assert.Contains(resolved, p => p.Key == "ANDROID_HOME" && p.CanonicalPath.Equals(@"D:\AndroidSdk", StringComparison.OrdinalIgnoreCase));
        Assert.Contains(resolved, p => p.Key == "PLAYWRIGHT_BROWSERS_PATH" && p.CanonicalPath.Equals(@"D:\PwBrowsers", StringComparison.OrdinalIgnoreCase));

        // Custom YARN_CACHE_FOLDER must NOT be blanket T1 DirectDelete (may be Yarn Berry PnP)!
        var evaluator = new RulePackEvaluator(LoadRepoPacks().Packs, resolved);
        var customYarn = evaluator.Evaluate(@"D:\CustomYarn");
        Assert.NotNull(customYarn);
        Assert.False(customYarn!.DirectDeleteEligible);
        Assert.Equal(RiskTier.T3ProtectedAsset, customYarn.EffectiveRiskTier);
    }

    [Fact]
    public void Regression_LegacyBug1_QqSplit_AllowsSafeCaches_AndProtectsNtMsgNtDbFileRecvAndRoot()
    {
        var evaluator = new RulePackEvaluator(LoadRepoPacks().Packs);

        foreach (var safePath in new[]
        {
            @"D:\Users\Demo\Documents\Tencent Files\100001\nt_qq\nt_temp",
            @"D:\Users\Demo\Documents\Tencent Files\100001\Cache",
            @"D:\Users\Demo\Documents\Tencent Files\100001\VideoCache",
            @"D:\Users\Demo\Documents\Tencent Files\100001\Thumb",
        })
        {
            var hit = evaluator.Evaluate(safePath);
            Assert.NotNull(hit);
            Assert.Equal("im.qq-tencent-files", hit!.Rule.Id);
            Assert.True(hit.IsSafeSubMatch);
            Assert.True(hit.DirectDeleteEligible);
            Assert.Equal(RiskTier.T1SafeRegenerable, hit.EffectiveRiskTier);
        }

        // Protected chat databases -> T4SystemHardStop
        foreach (var hardDenyPath in new[]
        {
            @"D:\Users\Demo\Documents\Tencent Files\100001\nt_qq\nt_msg",
            @"D:\Users\Demo\Documents\Tencent Files\100001\nt_qq\nt_db",
            @"D:\Users\Demo\Documents\Tencent Files\100001\Msg3.0.db",
        })
        {
            var hit = evaluator.Evaluate(hardDenyPath);
            Assert.NotNull(hit);
            Assert.True(hit!.IsProtectedSubMatch);
            Assert.False(hit.DirectDeleteEligible);
            Assert.Equal(RiskTier.T4SystemHardStop, hit.EffectiveRiskTier);
        }

        // FileRecv -> T3ProtectedAsset
        var fileRecv = evaluator.Evaluate(@"D:\Users\Demo\Documents\Tencent Files\100001\FileRecv");
        Assert.NotNull(fileRecv);
        Assert.True(fileRecv!.IsProtectedSubMatch);
        Assert.False(fileRecv.DirectDeleteEligible);
        Assert.Equal(RiskTier.T3ProtectedAsset, fileRecv.EffectiveRiskTier);

        // Root account folder MUST NOT be blanket-deleted
        var root = evaluator.Evaluate(@"D:\Users\Demo\Documents\Tencent Files\100001");
        Assert.NotNull(root);
        Assert.True(root!.Rule.NeverBlanket);
        Assert.False(root.DirectDeleteEligible);
        Assert.Equal(RiskTier.T3ProtectedAsset, root.EffectiveRiskTier);
    }

    [Fact]
    public void Regression_LegacyBug5_WeChat3xAnd4xSplit_SeparatesSafeCacheFromChatMediaAndDbStorage()
    {
        var evaluator = new RulePackEvaluator(LoadRepoPacks().Packs);

        // WeChat 4.x safe caches -> T1 DirectDelete
        foreach (var safePath in new[]
        {
            @"D:\Users\Demo\xwechat_files\acc_demo\cache",
            @"D:\Users\Demo\xwechat_files\acc_demo\temp",
            @"D:\Users\Demo\xwechat_files\acc_demo\radium",
            @"C:\Users\Demo\AppData\Roaming\Tencent\xwechat\update",
            @"D:\Users\Demo\Documents\WeChat Files\acc_demo\FileStorage\Cache",
        })
        {
            var hit = evaluator.Evaluate(safePath);
            Assert.NotNull(hit);
            Assert.True(hit!.IsSafeSubMatch);
            Assert.True(hit.DirectDeleteEligible);
            Assert.Equal(RiskTier.T1SafeRegenerable, hit.EffectiveRiskTier);
        }

        // WeChat 4.x & 3.x media -> T3ProtectedAsset
        foreach (var mediaPath in new[]
        {
            @"D:\Users\Demo\xwechat_files\acc_demo\msg\video",
            @"D:\Users\Demo\xwechat_files\acc_demo\msg\file",
            @"D:\Users\Demo\Documents\WeChat Files\acc_demo\FileStorage\Video",
            @"D:\Users\Demo\Documents\WeChat Files\acc_demo\FileStorage\File",
        })
        {
            var hit = evaluator.Evaluate(mediaPath);
            Assert.NotNull(hit);
            Assert.True(hit!.IsProtectedSubMatch);
            Assert.False(hit.DirectDeleteEligible);
            Assert.Equal(RiskTier.T3ProtectedAsset, hit.EffectiveRiskTier);
        }

        // WeChat 4.x db_storage & 3.x Msg -> T4SystemHardStop
        var dbStorage = evaluator.Evaluate(@"D:\Users\Demo\xwechat_files\acc_demo\db_storage");
        Assert.NotNull(dbStorage);
        Assert.Equal(RiskTier.T4SystemHardStop, dbStorage!.EffectiveRiskTier);
        Assert.False(dbStorage.DirectDeleteEligible);

        var v3Msg = evaluator.Evaluate(@"D:\Users\Demo\Documents\WeChat Files\acc_demo\Msg");
        Assert.NotNull(v3Msg);
        Assert.Equal(RiskTier.T4SystemHardStop, v3Msg!.EffectiveRiskTier);
        Assert.False(v3Msg.DirectDeleteEligible);
    }

    [Fact]
    public void Regression_LegacyBug2_Browsers_AllowSafeCaches_AndExplicitlyForbidServiceWorker()
    {
        var evaluator = new RulePackEvaluator(LoadRepoPacks().Packs);

        foreach (var safePath in new[]
        {
            @"C:\Users\Demo\AppData\Local\Google\Chrome\User Data\Default\Cache",
            @"C:\Users\Demo\AppData\Local\Google\Chrome\User Data\Default\Code Cache",
            @"C:\Users\Demo\AppData\Local\Google\Chrome\User Data\Default\GPUCache",
            @"C:\Users\Demo\AppData\Local\Google\Chrome\User Data\Default\DawnCache",
            @"C:\Users\Demo\AppData\Local\Microsoft\Edge\User Data\Default\ShaderCache",
            @"C:\Users\Demo\AppData\Local\BraveSoftware\Brave-Browser\User Data\Default\Cache",
            @"C:\Users\Demo\AppData\Local\Arc\User Data\Default\GPUCache",
            @"C:\Users\Demo\AppData\Local\Mozilla\Firefox\Profiles\abc.default\cache2",
        })
        {
            var hit = evaluator.Evaluate(safePath);
            Assert.NotNull(hit);
            Assert.True(hit!.IsSafeSubMatch);
            Assert.True(hit.DirectDeleteEligible);
            Assert.Equal(RiskTier.T1SafeRegenerable, hit.EffectiveRiskTier);
        }

        // Service Worker & CacheStorage & ScriptCache MUST be explicitly forbidden!
        foreach (var protectedPath in new[]
        {
            @"C:\Users\Demo\AppData\Local\Google\Chrome\User Data\Default\Service Worker",
            @"C:\Users\Demo\AppData\Local\Google\Chrome\User Data\Default\Service Worker\CacheStorage",
            @"C:\Users\Demo\AppData\Local\Google\Chrome\User Data\Default\Service Worker\ScriptCache",
            @"C:\Users\Demo\AppData\Local\Microsoft\Edge\User Data\Default\Service Worker\CacheStorage",
        })
        {
            var hit = evaluator.Evaluate(protectedPath);
            Assert.NotNull(hit);
            Assert.True(hit!.IsProtectedSubMatch);
            Assert.False(hit.IsSafeSubMatch);
            Assert.False(hit.DirectDeleteEligible);
            Assert.True(hit.EffectiveRiskTier >= RiskTier.T3ProtectedAsset);
        }
    }

    [Fact]
    public void Regression_LegacyBug8_DingTalkVersionedDir_AndUpdatersAndShaders_MatchAccurately()
    {
        var evaluator = new RulePackEvaluator(LoadRepoPacks().Packs);

        var dingCache = evaluator.Evaluate(@"C:\Users\Demo\AppData\Local\DingTalk_133\cache");
        Assert.NotNull(dingCache);
        Assert.Equal("im.dingtalk", dingCache!.Rule.Id);
        Assert.True(dingCache.DirectDeleteEligible);

        var updater = evaluator.Evaluate(@"C:\Users\Demo\AppData\Local\antigravity-updater");
        Assert.NotNull(updater);
        Assert.Equal("updater.electron-and-app-pending", updater!.Rule.Id);
        Assert.True(updater.DirectDeleteEligible);

        var nvShader = evaluator.Evaluate(@"C:\Users\Demo\AppData\Local\NVIDIA\DXCache");
        Assert.NotNull(nvShader);
        Assert.Equal("system.nvidia-shader-cache", nvShader!.Rule.Id);
        Assert.True(nvShader.DirectDeleteEligible);

        var crashDumps = evaluator.Evaluate(@"C:\Users\Demo\AppData\Local\CrashDumps");
        Assert.NotNull(crashDumps);
        Assert.Equal("system.windows-temp-and-crashdumps", crashDumps!.Rule.Id);
        Assert.True(crashDumps.DirectDeleteEligible);
    }

    [Fact]
    public void BuildArtifacts_RequireNextToOrContainsMarkers_RejectingUnrelatedSameNamedFolders()
    {
        var evaluator = new RulePackEvaluator(LoadRepoPacks().Packs);

        // target WITHOUT Cargo.toml/pom.xml/build.sbt -> REJECTED!
        Assert.Null(evaluator.Evaluate(@"D:\Photos\target", siblingNames: new[] { "album.jpg" }));

        // target WITH sibling Cargo.toml -> MATCHED!
        var rustTarget = evaluator.Evaluate(@"D:\Repos\my-crate\target", siblingNames: new[] { "Cargo.toml", "src" });
        Assert.NotNull(rustTarget);
        Assert.Equal("dev.build.rust-java-target", rustTarget!.Rule.Id);
        Assert.Equal("nextTo:Cargo.toml", rustTarget.MatchedMarkerName);

        // bin WITHOUT *.csproj -> REJECTED!
        Assert.Null(evaluator.Evaluate(@"D:\Tools\bin", siblingNames: new[] { "readme.txt" }));

        // bin WITH sibling MyApp.csproj -> MATCHED!
        var dotnetBin = evaluator.Evaluate(@"D:\Repos\MyApp\bin", siblingNames: new[] { "MyApp.csproj", "Program.cs" });
        Assert.NotNull(dotnetBin);
        Assert.Equal("dev.build.dotnet-bin-obj", dotnetBin!.Rule.Id);
        Assert.Equal("nextTo:MyApp.csproj", dotnetBin.MatchedMarkerName);

        // obj WITH internal project.assets.json -> MATCHED!
        var dotnetObj = evaluator.Evaluate(@"D:\Repos\MyApp\obj", childNames: new[] { "project.assets.json" });
        Assert.NotNull(dotnetObj);
        Assert.Equal("dev.build.dotnet-bin-obj", dotnetObj!.Rule.Id);
        Assert.Equal("contains:project.assets.json", dotnetObj.MatchedMarkerName);

        // node_modules WITHOUT package.json or internal markers -> REJECTED!
        Assert.Null(evaluator.Evaluate(@"D:\Archive\node_modules", siblingNames: new[] { "notes.md" }));

        // node_modules WITH sibling package.json -> MATCHED!
        var nodeModules = evaluator.Evaluate(@"D:\Repos\web\node_modules", siblingNames: new[] { "package.json" });
        Assert.NotNull(nodeModules);
        Assert.Equal("dev.build.node-modules", nodeModules!.Rule.Id);

        // .venv WITHOUT pyvenv.cfg -> REJECTED!
        Assert.Null(evaluator.Evaluate(@"D:\Notes\.venv", childNames: new[] { "memo.txt" }));

        // .venv WITH pyvenv.cfg -> MATCHED!
        var pyVenv = evaluator.Evaluate(@"D:\Repos\ml\.venv", childNames: new[] { "pyvenv.cfg", "Scripts" });
        Assert.NotNull(pyVenv);
        Assert.Equal("dev.build.python-venv", pyVenv!.Rule.Id);
    }

    [Fact]
    public void MoleGuard_ModelWeightsAndStores_AreModelWeightsT3NeverBlanket()
    {
        var evaluator = new RulePackEvaluator(LoadRepoPacks().Packs);

        foreach (var modelPath in new[]
        {
            @"D:\Models\qwen2.5-14b-q4_k_m.gguf",
            @"D:\Models\flux-dev.safetensors",
            @"D:\Models\sdxl-base.ckpt",
            @"D:\Models\whisper-large.onnx",
            @"D:\AI\hf-cache\hub\models--org--demo\blobs\abc123",
            @"C:\Users\Demo\.ollama\models\blobs\sha256-deadbeef",
        })
        {
            var hit = evaluator.Evaluate(modelPath);
            Assert.NotNull(hit);
            Assert.Equal(EntityComponentRole.ModelWeights, hit!.ComponentRole);
            Assert.Equal(RiskTier.T3ProtectedAsset, hit.EffectiveRiskTier);
            Assert.True(hit.Rule.NeverBlanket);
            Assert.False(hit.DirectDeleteEligible);
        }
    }

    [Fact]
    public async Task EnvAndCliPathResolver_ResolvesRedirectedEnvAndMockCliPaths_AndBindsRules()
    {
        var envMap = new Dictionary<string, string?>(StringComparer.OrdinalIgnoreCase)
        {
            ["TEMP"] = @"D:\CustomTmp",
            ["GOCACHE"] = @"D:\DevCache\Go\build",
            ["UV_CACHE_DIR"] = @"D:\DevCache\uv-cache",
            ["HF_HOME"] = @"D:\AiStore\hf",
            ["OLLAMA_MODELS"] = @"D:\AiStore\ollama",
            ["NPM_CONFIG_CACHE"] = @"D:\DevCache\npm",
        };

        var mockCli = new FakeCliProbeRunner(new Dictionary<string, string?>
        {
            ["pnpm store path"] = @"D:\.pnpm-store\v10",
            ["dotnet nuget locals all --list"] = "http-cache: D:\\DevCache\\NuGetHttp\ntemp: D:\\DevCache\\NuGetTemp\nglobal-packages: D:\\DevCache\\NuGetPkgs\n",
        });

        var resolver = new EnvAndCliPathResolver(
            envGetter: k => envMap.TryGetValue(k, out var v) ? v : null,
            cliRunner: mockCli);

        var dynamicPaths = await resolver.ResolveAllAsync(enableCliProbes: true, CancellationToken.None);

        Assert.Contains(dynamicPaths, p => p.Key == "TEMP" && p.CanonicalPath == @"D:\CustomTmp");
        Assert.Contains(dynamicPaths, p => p.Key == "GOCACHE" && p.CanonicalPath == @"D:\DevCache\Go\build");
        Assert.Contains(dynamicPaths, p => p.Key == "UV_CACHE_DIR" && p.CanonicalPath == @"D:\DevCache\uv-cache");
        Assert.Contains(dynamicPaths, p => p.Key == "HF_HOME" && p.CanonicalPath == @"D:\AiStore\hf");
        Assert.Contains(dynamicPaths, p => p.Key == "OLLAMA_MODELS" && p.CanonicalPath == @"D:\AiStore\ollama");
        Assert.Contains(dynamicPaths, p => p.Key == "pnpm store path" && p.CanonicalPath == @"D:\.pnpm-store\v10");
        Assert.Contains(dynamicPaths, p => p.Key == "dotnet nuget locals temp" && p.CanonicalPath == @"D:\DevCache\NuGetTemp");

        // Verify RulePackEvaluator dynamically matches redirected D: paths via ENV & CLI probes!
        var evaluator = new RulePackEvaluator(LoadRepoPacks().Packs, dynamicPaths);

        var customTemp = evaluator.Evaluate(@"D:\CustomTmp");
        Assert.NotNull(customTemp);
        Assert.Equal("system.windows-temp-and-crashdumps", customTemp!.Rule.Id);
        Assert.True(customTemp.DirectDeleteEligible);

        var redirectedHf = evaluator.Evaluate(@"D:\AiStore\hf");
        Assert.NotNull(redirectedHf);
        Assert.Equal("ai.huggingface-hub-models", redirectedHf!.Rule.Id);
        Assert.Equal(EntityComponentRole.ModelWeights, redirectedHf.ComponentRole);
        Assert.Equal(RiskTier.T3ProtectedAsset, redirectedHf.EffectiveRiskTier);
        Assert.False(redirectedHf.DirectDeleteEligible);

        var redirectedNugetTemp = evaluator.Evaluate(@"D:\DevCache\NuGetTemp");
        Assert.NotNull(redirectedNugetTemp);
        Assert.Equal("dev.nuget-temp-caches", redirectedNugetTemp!.Rule.Id);
        Assert.True(redirectedNugetTemp.DirectDeleteEligible);
    }

    private sealed class FakeCliProbeRunner : ICliProbeRunner
    {
        private readonly Dictionary<string, string?> _responses;

        public FakeCliProbeRunner(Dictionary<string, string?> responses) => _responses = responses;

        public Task<string?> RunReadOnlyAsync(string fileName, IReadOnlyList<string> arguments, TimeSpan timeout, CancellationToken ct)
        {
            var key = $"{fileName} {string.Join(' ', arguments)}";
            return Task.FromResult(_responses.TryGetValue(key, out var val) ? val : null);
        }
    }
}
