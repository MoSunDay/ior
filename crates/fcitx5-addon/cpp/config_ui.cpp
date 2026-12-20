// ior fcitx5 addon: bridges fcitx5's Configuration UI (getConfig / setConfig /
// reloadConfig) to the Rust engine's config.toml persistence and hot reload.
// All validation and file I/O live in Rust (crates/fcitx5-addon/src/config_store.rs).
#include "ioraddon.h"

#include <fcitx/inputcontext.h>

#include <cstdio>
#include <string>

namespace {
// fcitx5-configtool renders String options in a single-line QLineEdit.
// Encode real newlines as literal "\n" (and "\" as "\\") so multiline prompts
// display cleanly without Qt collapsing/corrupting line breaks when untouched.
std::string encodeSingleLinePrompt(const std::string& raw) {
    std::string out;
    out.reserve(raw.size() + 16);
    for (char ch : raw) {
        if (ch == '\r') {
            continue;
        }
        if (ch == '\\') {
            out += "\\\\";
        } else if (ch == '\n') {
            out += "\\n";
        } else {
            out.push_back(ch);
        }
    }
    return out;
}

std::string decodeSingleLinePrompt(const std::string& shown) {
    std::string out;
    out.reserve(shown.size());
    for (size_t i = 0; i < shown.size(); ++i) {
        if (shown[i] == '\\' && i + 1 < shown.size()) {
            const char next = shown[i + 1];
            if (next == 'n') {
                out.push_back('\n');
                ++i;
                continue;
            }
            if (next == '\\') {
                out.push_back('\\');
                ++i;
                continue;
            }
        }
        out.push_back(shown[i]);
    }
    return out;
}
} // namespace

std::string iorDefaultPolishPromptForUi() {
    const char* builtin = ior_engine_config_default_llm_system_prompt();
    return encodeSingleLinePrompt(builtin != nullptr ? builtin : "");
}

void IorEngine::syncConfigFromEngine() {
    if (raw_ == nullptr) {
        return;
    }
    // Copy each FFI string immediately (valid until the next ior_* call).
    const std::string asrEndpoint = ior_engine_config_asr_endpoint(raw_);
    const std::string asrModel = ior_engine_config_asr_model(raw_);
    const std::string asrApiKey = ior_engine_config_asr_api_key(raw_);
    const std::string llmEndpoint = ior_engine_config_llm_endpoint(raw_);
    const std::string llmModel = ior_engine_config_llm_model(raw_);
    const std::string llmApiKey = ior_engine_config_llm_api_key(raw_);
    const std::string llmPrompt =
        encodeSingleLinePrompt(ior_engine_config_llm_system_prompt(raw_));

    auto* asr = config_.asr.mutableValue();
    asr->endpoint.setValue(asrEndpoint);
    asr->model.setValue(asrModel);
    asr->apiKey.setValue(asrApiKey);

    auto* llm = config_.llm.mutableValue();
    llm->endpoint.setValue(llmEndpoint);
    llm->model.setValue(llmModel);
    llm->apiKey.setValue(llmApiKey);
    llm->systemPrompt.setValue(llmPrompt);
}

const fcitx::Configuration* IorEngine::getConfig() const {
    return &config_;
}

void IorEngine::setConfig(const fcitx::RawConfig& rawConfig) {
    if (raw_ == nullptr) {
        return;
    }
    // Partial load over the live snapshot: explicit empty strings clear keys
    // (including ApiKey and SystemPrompt), full fcitx5-configtool forms update
    // every field, and partial DBus SetConfig calls preserve untouched fields.
    IorConfig candidate = config_;
    candidate.load(rawConfig, true);

    const std::string asrEndpoint = *candidate.asr->endpoint;
    const std::string asrModel = *candidate.asr->model;
    const std::string asrApiKey = *candidate.asr->apiKey;
    const std::string llmEndpoint = *candidate.llm->endpoint;
    const std::string llmModel = *candidate.llm->model;
    const std::string llmApiKey = *candidate.llm->apiKey;
    const std::string llmPrompt =
        decodeSingleLinePrompt(*candidate.llm->systemPrompt);

    const int32_t rc = ior_engine_set_model_config(
        raw_, asrEndpoint.c_str(), asrModel.c_str(), asrApiKey.c_str(),
        llmEndpoint.c_str(), llmModel.c_str(), llmApiKey.c_str(),
        llmPrompt.c_str());
    if (rc != 0) {
        fprintf(stderr,
                "ior: config: setConfig rejected (code %d); keeping previous settings\n",
                rc);
    }
    // Always mirror the validated & active Rust state back into config_ so a
    // rejected edit never lingers in the UI and cleared prompts re-display the
    // built-in default.
    syncConfigFromEngine();
    refreshVoicePollTimer();
    hasVoiceLayout_ = false;
    if (auto* ic = lastIc_.get(); ic != nullptr) {
        updateUI(*ic);
    }
}

void IorEngine::reloadConfig() {
    if (raw_ == nullptr) {
        return;
    }
    ior_engine_reload_config(raw_);
    if (!ior::cuiFcitxActive(cuiHost_) && cuiHost_.overlay.visible) {
        ior::hideCuiFcitxHost(cuiHost_);
    }
    syncConfigFromEngine();
    refreshVoicePollTimer();
    hasVoiceLayout_ = false;
    if (auto* ic = lastIc_.get(); ic != nullptr) {
        updateUI(*ic);
    }
}
