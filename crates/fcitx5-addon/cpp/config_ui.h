// fcitx5 configuration schema for ior's speech-recognition ([asr]) and polish
// ([llm]) model settings, including the editable built-in polish prompt.
// Rendered automatically by fcitx5-configtool; values are synced with
// config.toml under the user's home directory through the Rust C ABI.
#ifndef FCITX5_IOR_CONFIG_UI_H_
#define FCITX5_IOR_CONFIG_UI_H_

#include <fcitx-config/configuration.h>
#include <fcitx-config/option.h>

#include <string>

// Single-line display form of Rust's built-in llm::prompt::SYSTEM_PROMPT
// (implemented in config_ui.cpp so Rust stays the single source of truth).
std::string iorDefaultPolishPromptForUi();

FCITX_CONFIGURATION(
    IorAsrConfig,
    fcitx::OptionWithAnnotation<std::string, fcitx::ToolTipAnnotation> endpoint{
        this,
        "Endpoint",
        "模型 URL",
        "http://node02:8000/v1/audio/transcriptions",
        {},
        {},
        fcitx::ToolTipAnnotation(
            "OpenAI 兼容语音识别接口 URL（支持 http:// 和 https://），"
            "例如 https://api.openai.com/v1/audio/transcriptions")};
    fcitx::OptionWithAnnotation<std::string, fcitx::ToolTipAnnotation> model{
        this,
        "Model",
        "模型名称",
        "auto",
        {},
        {},
        fcitx::ToolTipAnnotation(
            "语音识别模型名称；填写 auto 时自动探测服务端 /v1/models")};
    fcitx::OptionWithAnnotation<std::string, fcitx::ToolTipAnnotation> apiKey{
        this,
        "ApiKey",
        "验证密钥",
        "",
        {},
        {},
        fcitx::ToolTipAnnotation(
            "Bearer API Key；留空时回退环境变量 IOR_ASR_API_KEY")};);

FCITX_CONFIGURATION(
    IorLlmConfig,
    fcitx::OptionWithAnnotation<std::string, fcitx::ToolTipAnnotation> endpoint{
        this,
        "Endpoint",
        "模型 URL",
        "http://node04:8081/v1/chat/completions",
        {},
        {},
        fcitx::ToolTipAnnotation(
            "OpenAI 兼容润色接口 URL（支持 http:// 和 https://），"
            "例如 https://api.openai.com/v1/chat/completions")};
    fcitx::OptionWithAnnotation<std::string, fcitx::ToolTipAnnotation> model{
        this,
        "Model",
        "模型名称",
        "Qwen3.8-27B",
        {},
        {},
        fcitx::ToolTipAnnotation("润色模型名称，例如 Qwen3.8-27B 或 gpt-4o-mini")};
    fcitx::OptionWithAnnotation<std::string, fcitx::ToolTipAnnotation> apiKey{
        this,
        "ApiKey",
        "验证密钥",
        "",
        {},
        {},
        fcitx::ToolTipAnnotation(
            "Bearer API Key；留空时回退环境变量 IOR_LLM_API_KEY")};
    fcitx::OptionWithAnnotation<std::string, fcitx::ToolTipAnnotation> systemPrompt{
        this,
        "SystemPrompt",
        "润色提示词",
        iorDefaultPolishPromptForUi(),
        {},
        {},
        fcitx::ToolTipAnnotation(
            "润色系统提示词（支持 \\n 换行）；默认显示内置提示词，"
            "修改后持久化到配置文件，留空或重置可恢复内置提示词")};);

FCITX_CONFIGURATION(
    IorConfig,
    fcitx::Option<IorAsrConfig> asr{this, "ASR", "语音识别模型"};
    fcitx::Option<IorLlmConfig> llm{this, "Polish", "润色模型"};);

#endif // FCITX5_IOR_CONFIG_UI_H_
