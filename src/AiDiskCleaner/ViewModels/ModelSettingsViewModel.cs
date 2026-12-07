using System.Windows.Input;
using AiDiskCleaner.Core;
using AiDiskCleaner.Core.Contracts;

namespace AiDiskCleaner.ViewModels;

public sealed class ModelSettingsViewModel : ObservableObject
{
    private static readonly IReadOnlyList<ModelProtocolOption> ProtocolOptionsValue = Array.AsReadOnly<ModelProtocolOption>(
    [
        new(LlmWireProtocol.OpenAiCompletions, "OpenAI Chat Completions"),
        new(LlmWireProtocol.OpenAiResponses, "OpenAI Responses"),
        new(LlmWireProtocol.AnthropicMessages, "Anthropic Messages"),
        new(LlmWireProtocol.GeminiGenerateContent, "Gemini"),
    ]);

    private readonly V4ModelConfigStore _store;
    private readonly IUnifiedLlmClient _llmClient;
    private readonly IUiDispatcher _dispatcher;
    private readonly Func<bool>? _getIsDarkTheme;
    private readonly Action<bool>? _applyTheme;
    private SingleModelConfig _loadedConfig = new(string.Empty, string.Empty, string.Empty);
    private CancellationTokenSource? _testCts;
    private int _testGeneration;
    private string _baseUrl = string.Empty;
    private string _apiKey = string.Empty;
    private string _modelId = string.Empty;
    private LlmWireProtocol _preferredProtocol;
    private bool _isTesting;
    private bool _isDarkTheme;
    private string? _testStatusText;
    private bool? _lastTestSucceeded;
    private string? _saveErrorText;

    public ModelSettingsViewModel(V4ModelConfigStore store, IUnifiedLlmClient llmClient, IUiDispatcher dispatcher,
        Func<bool>? getIsDarkTheme = null, Action<bool>? applyTheme = null)
    {
        _store = store ?? throw new ArgumentNullException(nameof(store));
        _llmClient = llmClient ?? throw new ArgumentNullException(nameof(llmClient));
        _dispatcher = dispatcher ?? throw new ArgumentNullException(nameof(dispatcher));
        _getIsDarkTheme = getIsDarkTheme;
        _applyTheme = applyTheme;
        TestConnectionCommand = new AsyncRelayCommand(TestConnectionAsync, () => !IsTesting, allowConcurrentExecution: true);
        SaveCommand = new RelayCommand(Save);
        ApplyPresetCommand = new RelayCommand<string>(ApplyPreset);
        ReloadFromStore();
    }

    public string BaseUrl { get => _baseUrl; set { if (SetProperty(ref _baseUrl, value ?? string.Empty)) { OnPropertyChanged(nameof(IsConfigured)); OnPropertyChanged(nameof(ActivePresetName)); } } }
    public string ApiKey { get => _apiKey; set => SetProperty(ref _apiKey, value ?? string.Empty); }
    public string ModelId { get => _modelId; set { if (SetProperty(ref _modelId, value ?? string.Empty)) { OnPropertyChanged(nameof(IsConfigured)); OnPropertyChanged(nameof(ActivePresetName)); } } }
    public LlmWireProtocol PreferredProtocol { get => _preferredProtocol; set { if (SetProperty(ref _preferredProtocol, value)) OnPropertyChanged(nameof(ActivePresetName)); } }
    public string ActivePresetName => (BaseUrl.Trim().TrimEnd('/'), PreferredProtocol) switch
    {
        ("https://api.deepseek.com/v1", LlmWireProtocol.OpenAiCompletions) => "DeepSeek",
        ("https://api.openai.com/v1", LlmWireProtocol.OpenAiResponses) => "OpenAI",
        ("https://api.anthropic.com/v1", LlmWireProtocol.AnthropicMessages) => "Anthropic",
        ("https://generativelanguage.googleapis.com/v1beta", LlmWireProtocol.GeminiGenerateContent) => "Gemini",
        ("http://localhost:11434/v1", LlmWireProtocol.OpenAiCompletions) => "Ollama 本地",
        _ => "自定义",
    };
    public IReadOnlyList<ModelProtocolOption> ProtocolOptions => ProtocolOptionsValue;
    public bool IsTesting { get => _isTesting; private set { if (SetProperty(ref _isTesting, value)) ((AsyncRelayCommand)TestConnectionCommand).RaiseCanExecuteChanged(); } }
    public bool IsDarkTheme
    {
        get => _isDarkTheme;
        set
        {
            if (!SetProperty(ref _isDarkTheme, value)) return;
            _dispatcher.Invoke(() => _applyTheme?.Invoke(value));
        }
    }
    public string? TestStatusText { get => _testStatusText; private set => SetProperty(ref _testStatusText, value); }
    public bool? LastTestSucceeded
    {
        get => _lastTestSucceeded;
        private set
        {
            if (!SetProperty(ref _lastTestSucceeded, value)) return;
            OnPropertyChanged(nameof(HasTestSuccess));
            OnPropertyChanged(nameof(HasTestFailure));
        }
    }
    public bool HasTestSuccess => LastTestSucceeded == true;
    public bool HasTestFailure => LastTestSucceeded == false;
    public string? SaveErrorText { get => _saveErrorText; private set => SetProperty(ref _saveErrorText, value); }
    public bool IsConfigured => V4ModelConfigStore.IsConfiguredForAi(new SingleModelConfig(BaseUrl, ApiKey, ModelId, PreferredProtocol));

    public ICommand TestConnectionCommand { get; }
    public ICommand SaveCommand { get; }
    public ICommand ApplyPresetCommand { get; }
    public event Action? SavedSuccessfully;

    private void ApplyPreset(string? name)
    {
        CancelPendingTest();
        var preset = name switch
        {
            "DeepSeek" => ("https://api.deepseek.com/v1", LlmWireProtocol.OpenAiCompletions, "deepseek-chat"),
            "OpenAI" => ("https://api.openai.com/v1", LlmWireProtocol.OpenAiResponses, "gpt-4o-mini"),
            "Anthropic" => ("https://api.anthropic.com/v1", LlmWireProtocol.AnthropicMessages, "claude-sonnet-4-5"),
            "Gemini" => ("https://generativelanguage.googleapis.com/v1beta", LlmWireProtocol.GeminiGenerateContent, "gemini-2.5-flash"),
            "Ollama 本地" => ("http://localhost:11434/v1", LlmWireProtocol.OpenAiCompletions, "qwen2.5:7b"),
            _ => (BaseUrl, PreferredProtocol, ModelId),
        };
        (BaseUrl, PreferredProtocol, ModelId) = preset;
        OnPropertyChanged(nameof(ActivePresetName));
        TestStatusText = null;
        LastTestSucceeded = null;
    }

    public void ReloadFromStore()
    {
        CancelPendingTest();
        var config = _store.Load();
        _loadedConfig = config;
        _baseUrl = config.BaseUrl;
        _apiKey = config.ApiKey;
        _modelId = config.ModelId;
        _preferredProtocol = config.PreferredProtocol;
        _isDarkTheme = _getIsDarkTheme?.Invoke() ?? _isDarkTheme;
        OnPropertyChanged(nameof(BaseUrl));
        OnPropertyChanged(nameof(ApiKey));
        OnPropertyChanged(nameof(ModelId));
        OnPropertyChanged(nameof(PreferredProtocol));
        OnPropertyChanged(nameof(ActivePresetName));
        OnPropertyChanged(nameof(IsDarkTheme));
        OnPropertyChanged(nameof(IsConfigured));
        SaveErrorText = null;
    }

    public void CancelPendingTest()
    {
        _testGeneration++;
        var pending = _testCts;
        _testCts = null;
        IsTesting = false;
        TestStatusText = null;
        LastTestSucceeded = null;
        pending?.Cancel();
    }

    private async Task TestConnectionAsync()
    {
        CancelPendingTest();
        int generation = _testGeneration;
        if (!IsConfigured)
        {
            LastTestSucceeded = false;
            TestStatusText = "请先填写服务地址和模型名称。";
            return;
        }

        var cts = new CancellationTokenSource(TimeSpan.FromSeconds(30));
        _testCts = cts;
        IsTesting = true;
        TestStatusText = "正在测试连接…";
        try
        {
            var result = await _llmClient.ProbeSingleModelAsync(BuildConfig(), cts.Token);
            if (generation != _testGeneration) return;
            LastTestSucceeded = result.Success;
            string elapsed = result.LatencyMs < 1000
                ? $"{result.LatencyMs} ms"
                : FormattableString.Invariant($"{result.LatencyMs / 1000.0:0.0} s");
            TestStatusText = result.Success
                ? $"连接成功 · {ProtocolLabel(result.ResolvedProtocol)} · {elapsed}"
                : "连接失败，请检查服务地址、模型名称和密钥。";
        }
        catch (OperationCanceledException)
        {
            if (generation != _testGeneration) return;
            LastTestSucceeded = false;
            TestStatusText = "连接测试已取消或超时。";
        }
        catch
        {
            if (generation != _testGeneration) return;
            LastTestSucceeded = false;
            TestStatusText = "连接失败，请检查网络和模型配置。";
        }
        finally
        {
            if (ReferenceEquals(_testCts, cts)) _testCts = null;
            cts.Dispose();
            if (generation == _testGeneration) IsTesting = false;
        }
    }

    private void Save()
    {
        CancelPendingTest();
        if (!_store.Save(BuildConfig(), out _))
        {
            SaveErrorText = "保存失败，请检查配置目录权限和系统加密服务。";
            return;
        }

        SaveErrorText = null;
        _dispatcher.Invoke(() => _applyTheme?.Invoke(IsDarkTheme));
        SavedSuccessfully?.Invoke();
    }

    private SingleModelConfig BuildConfig() => _loadedConfig with
    {
        BaseUrl = BaseUrl.Trim(),
        ApiKey = ApiKey,
        ModelId = ModelId.Trim(),
        PreferredProtocol = PreferredProtocol,
    };
    private string ProtocolLabel(LlmWireProtocol protocol) => ProtocolOptions.FirstOrDefault(option => option.Value == protocol)?.LabelZh ?? "未知协议";
}
