//! What counts as a key of a model service. One list: what the server, its engines and the panes keep from the commands a
//! model runs.

/// A model service's key or login, by the names thClaws and omp read them from the environment.
pub fn is_model_key(name: &str) -> bool {
    const NAMES: [&str; 8] = [
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_OAUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "COPILOT_GITHUB_TOKEN",
        "HF_TOKEN",
        "AWS_BEARER_TOKEN_BEDROCK",
        "THCLAWS_API_TOKEN",
        "GLM_API_KEY",
    ];
    const SERVICES: [&str; 31] = [
        "ZAI",
        "Z_AI",
        "ZHIPU",
        "ZHIPUAI",
        "ANTHROPIC",
        "OPENAI",
        "OPENAI_COMPAT",
        "GEMINI",
        "GOOGLE",
        "OPENROUTER",
        "DEEPSEEK",
        "DASHSCOPE",
        "QWENCLOUD",
        "MOONSHOT",
        "KIMI",
        "MINIMAX",
        "XAI",
        "GROQ",
        "MISTRAL",
        "CEREBRAS",
        "NVIDIA",
        "LITELLM",
        "OLLAMA_CLOUD",
        "OPENCODE",
        "OPENCODE_GO",
        "REQUESTY",
        "TOKENROUTER",
        "META",
        "THAILLM",
        "AZURE_AI_FOUNDRY",
        "AZURE_OPENAI",
    ];
    NAMES.contains(&name)
        || name.strip_suffix("_API_KEY").is_some_and(|s| SERVICES.contains(&s) || s.starts_with("THCLAWS_") || s.starts_with("AISERVER"))
}
