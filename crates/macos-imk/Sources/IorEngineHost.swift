// Process-wide singleton hosting one shared `IorEngineC*` instance across
// all macOS IMKInputController clients (matches Linux fcitx5's single-thread
// engine contract and avoids reloading the 15 MB dictionary per application).

import Cocoa
import InputMethodKit

final class IorEngineHost {
    static let shared = IorEngineHost()

    private var raw: OpaquePointer?
    private weak var activeController: IorInputController?
    private var hasMarkedText = false
    private let panel = CandidatePanel()
    private let audio = AudioCapture()
    private lazy var prefsWindow = PreferencesWindowController()

    private var voicePollTimer: Timer?
    private var cuiAnimTimer: Timer?
    private var hintTimer: Timer?
    private var errorTimer: Timer?
    private var cachedPanelOrigin: NSPoint?
    private var cachedPanelSize: NSSize = .zero
    private var cachedVoiceMode: Bool = false
    private var cachedBackingScale: CGFloat = 2.0

    private init() {
        panel.onPointerMove = { [weak self] pt in
            self?.handlePointerMove(pt)
        }
        panel.onPointerLeave = { [weak self] in
            self?.handlePointerLeave()
        }
        panel.onPointerClick = { [weak self] pt in
            self?.handlePointerClick(pt)
        }
        initializeEngine()
    }

    var configDirectoryURL: URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent("Library/Application Support")
        return base.appendingPathComponent("ior", isDirectory: true)
    }

    func setActiveController(_ controller: IorInputController?) {
        activeController = controller
    }

    private func currentClient(_ overrideClient: Any? = nil) -> IMKTextInput? {
        if let direct = overrideClient as? IMKTextInput {
            return direct
        }
        return activeController?.client()
    }

    func asciiMode() -> Bool {
        guard let raw = raw else { return false }
        return ior_engine_ascii_mode(raw) != 0
    }

    func fullWidth() -> Bool {
        guard let raw = raw else { return false }
        return ior_engine_full_width(raw) != 0
    }

    func deleteMode() -> Bool {
        guard let raw = raw else { return false }
        return ior_host_delete_mode(raw) != 0
    }

    func pinMode() -> Bool {
        guard let raw = raw else { return false }
        return ior_host_pin_mode(raw) != 0
    }

    func handleKey(_ key: TranslatedKey, controller: IorInputController, client: Any?) -> Bool {
        guard let raw = raw else { return false }
        setActiveController(controller)
        let actions = ior_host_key_event(
            raw,
            key.keysym,
            key.mods,
            key.isRelease ? 1 : 0,
            key.isRepeat ? 1 : 0
        )
        applyActions(actions, client: currentClient(client))
        return (actions & UInt32(IOR_HOST_ACT_CONSUMED)) != 0
    }

    func selectCandidate(_ index: UInt32) {
        guard let raw = raw else { return }
        applyActions(ior_host_select_candidate(raw, index), client: currentClient())
    }

    func toggleFullWidth() {
        guard let raw = raw else { return }
        applyActions(ior_host_toggle_full_width(raw), client: currentClient())
    }

    func toggleDeleteMode() {
        guard let raw = raw else { return }
        applyActions(ior_host_toggle_delete_mode(raw), client: currentClient())
    }

    func togglePinMode() {
        guard let raw = raw else { return }
        applyActions(ior_host_toggle_pin_mode(raw), client: currentClient())
    }

    func toggleAsciiMode() {
        guard let raw = raw else { return }
        // Synthesize a clean Shift tap so pending preedit commits identically.
        _ = ior_host_key_event(raw, KeyTranslator.xkShiftL, 0, 0, 0)
        applyActions(ior_host_key_event(raw, KeyTranslator.xkShiftL, 0, 1, 0), client: currentClient())
    }

    func reset(controller: IorInputController?, client: Any?) {
        guard let raw = raw else { return }
        if let controller = controller {
            setActiveController(controller)
        }
        applyActions(ior_host_reset(raw), client: currentClient(client))
    }

    func reloadConfig() {
        guard let raw = raw else { return }
        _ = ior_engine_reload_config(raw)
        stopCuiAnimTimer()
        cachedPanelOrigin = nil
        refreshVoicePollTimer()
        updateUI(client: currentClient())
    }

    func openPreferences(initialTab: Int = 0) {
        prefsWindow.onLoad = { [weak self] in self?.readModelConfig() ?? ModelConfigValues(
            asrEndpoint: "", asrModel: "", asrApiKey: "",
            llmEndpoint: "", llmModel: "", llmApiKey: "", llmSystemPrompt: ""
        ) }
        prefsWindow.onDefaultPrompt = { [weak self] in
            self?.copyCString(ior_engine_config_default_llm_system_prompt()) ?? ""
        }
        prefsWindow.onSave = { [weak self] values in
            self?.saveModelConfig(values) ?? -1
        }
        if let raw = raw {
            prefsWindow.lexiconActions = LexiconBridge.makeActions(raw: raw) { [weak self] in
                guard let self = self else { return }
                self.updateUI(client: self.currentClient())
            }
        }
        prefsWindow.showAndPopulate(initialTab: initialTab)
    }

    private func readModelConfig() -> ModelConfigValues {
        guard let raw = raw else {
            return ModelConfigValues(
                asrEndpoint: "", asrModel: "", asrApiKey: "",
                llmEndpoint: "", llmModel: "", llmApiKey: "", llmSystemPrompt: ""
            )
        }
        return ModelConfigValues(
            asrEndpoint: copyCString(ior_engine_config_asr_endpoint(raw)),
            asrModel: copyCString(ior_engine_config_asr_model(raw)),
            asrApiKey: copyCString(ior_engine_config_asr_api_key(raw)),
            llmEndpoint: copyCString(ior_engine_config_llm_endpoint(raw)),
            llmModel: copyCString(ior_engine_config_llm_model(raw)),
            llmApiKey: copyCString(ior_engine_config_llm_api_key(raw)),
            llmSystemPrompt: copyCString(ior_engine_config_llm_system_prompt(raw))
        )
    }

    private func saveModelConfig(_ values: ModelConfigValues) -> Int32 {
        guard let raw = raw else { return -1 }
        let rc = values.asrEndpoint.withCString { asrEp in
            values.asrModel.withCString { asrM in
                values.asrApiKey.withCString { asrK in
                    values.llmEndpoint.withCString { llmEp in
                        values.llmModel.withCString { llmM in
                            values.llmApiKey.withCString { llmK in
                                values.llmSystemPrompt.withCString { prompt in
                                    ior_engine_set_model_config(raw, asrEp, asrM, asrK, llmEp, llmM, llmK, prompt)
                                }
                            }
                        }
                    }
                }
            }
        }
        refreshVoicePollTimer()
        updateUI(client: currentClient())
        return rc
    }

    func openConfigDirectory() {
        let dir = configDirectoryURL
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        NSWorkspace.shared.open(dir)
    }

    func shutdown() {
        voicePollTimer?.invalidate()
        voicePollTimer = nil
        stopCuiAnimTimer()
        hintTimer?.invalidate()
        hintTimer = nil
        errorTimer?.invalidate()
        errorTimer = nil
        audio.stop()
        panel.hide()
        if let raw = raw {
            CuiSurfaceRenderer.hide(raw: raw)
            _ = ior_host_save_default_userdb(raw)
            ior_engine_free(raw)
            self.raw = nil
        }
    }

    private func initializeEngine() {
        let appSupport = configDirectoryURL.path
        let bundleRes = Bundle.main.resourcePath ?? ""
        let created: OpaquePointer? = appSupport.withCString { cfgPtr in
            bundleRes.withCString { resPtr in
                ior_engine_new_with_dirs(cfgPtr, cfgPtr, resPtr)
            }
        }
        guard let raw = created else { return }
        self.raw = raw
        _ = ior_host_load_default_userdb(raw)
        // Use native AVAudioEngine when `voice.capture_command = "auto"`.
        ior_host_voice_set_host_capture(raw, 1)
        refreshVoicePollTimer()
    }

    private func refreshVoicePollTimer() {
        guard let raw = raw else { return }
        if ior_engine_voice_hotkey_keysym(raw) == 0 && ior_engine_opencoder_hotkey_keysym(raw) == 0 {
            voicePollTimer?.invalidate()
            voicePollTimer = nil
            return
        }
        if voicePollTimer == nil {
            voicePollTimer = Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { [weak self] _ in
                self?.pollVoice()
            }
        }
    }

    private func pollVoice() {
        guard let raw = raw else { return }
        applyActions(ior_host_poll_voice(raw), client: currentClient())
    }

    private func applyActions(_ actions: UInt32, client: IMKTextInput?) {
        guard let raw = raw, actions != 0 else { return }

        if (actions & UInt32(IOR_HOST_ACT_CAPTURE_STOP)) != 0 {
            audio.stop()
        }
        if (actions & UInt32(IOR_HOST_ACT_CAPTURE_START)) != 0 {
            let rate = ior_host_voice_sample_rate(raw)
            audio.start(
                sampleRate: rate,
                onChunk: { [weak self] data in
                    guard let engine = self?.raw else { return }
                    let ok = data.withUnsafeBytes { buf -> UInt32 in
                        guard let base = buf.baseAddress?.assumingMemoryBound(to: UInt8.self) else {
                            return 1
                        }
                        return ior_host_voice_push_pcm(engine, base, buf.count)
                    }
                    if ok == 0 {
                        DispatchQueue.main.async { self?.audio.stop() }
                    }
                },
                onError: { [weak self] message in
                    guard let engine = self?.raw else { return }
                    message.withCString { ptr in
                        ior_host_voice_host_capture_eof(engine, ptr)
                    }
                }
            )
        }
        if (actions & UInt32(IOR_HOST_ACT_UPDATE_UI)) != 0 {
            updateUI(client: client)
        }
        if (actions & UInt32(IOR_HOST_ACT_HINT_TIMER)) != 0 {
            let ms = Double(ior_host_hint_duration_ms(raw))
            if ms > 0 {
                armHintTimer(seconds: ms / 1000.0)
            }
        }
        if (actions & UInt32(IOR_HOST_ACT_ERROR_TIMER)) != 0 {
            armErrorTimer()
        }
        if (actions & UInt32(IOR_HOST_ACT_COMMIT)) != 0 {
            let text = copyCString(ior_host_take_commit(raw))
            if !text.isEmpty, let client = client {
                hasMarkedText = false
                client.insertText(text, replacementRange: NSRange(location: NSNotFound, length: NSNotFound))
            }
        }
        if (actions & UInt32(IOR_HOST_ACT_SAVE_USERDB)) != 0 {
            _ = ior_host_save_default_userdb(raw)
        }
        if (actions & UInt32(IOR_HOST_ACT_QUICK_ADD)) != 0 {
            if let raw = self.raw {
                prefsWindow.lexiconActions = LexiconBridge.makeActions(raw: raw) { [weak self] in
                    guard let self = self else { return }
                    self.updateUI(client: self.currentClient())
                }
            }
            prefsWindow.openQuickAddInLexiconTab()
        }
    }

    private func handlePointerMove(_ point: NSPoint) {
        guard let raw = raw else { return }
        if CuiSurfaceRenderer.handlePointerMove(raw: raw, point: point) {
            paintCuiFrame(raw: raw, client: currentClient(), refreshAnchor: false)
        }
    }

    private func handlePointerLeave() {
        guard let raw = raw else { return }
        if CuiSurfaceRenderer.handlePointerLeave(raw: raw) {
            paintCuiFrame(raw: raw, client: currentClient(), refreshAnchor: false)
        }
    }

    private func handlePointerClick(_ point: NSPoint) {
        guard let raw = raw else { return }
        let actions = CuiSurfaceRenderer.handlePointerClick(raw: raw, point: point)
        applyActions(actions, client: currentClient())
    }

    private func syncCuiAnimTimer(raw: OpaquePointer) {
        guard ior_host_panel_visible(raw) != 0,
              CuiSurfaceRenderer.needsAnimation(raw: raw) else {
            stopCuiAnimTimer()
            return
        }
        if cuiAnimTimer == nil {
            let interval = CuiSurfaceRenderer.animationInterval(raw: raw)
            let timer = Timer(timeInterval: interval, repeats: true) { [weak self] _ in
                guard let self = self, let eng = self.raw else { return }
                if ior_host_panel_visible(eng) == 0 || !CuiSurfaceRenderer.needsAnimation(raw: eng) {
                    self.stopCuiAnimTimer()
                    return
                }
                // Reuse cached panel origin during 60fps animation when size &
                // mode stay unchanged so we never issue 60Hz IMK XPC queries.
                self.paintCuiFrame(raw: eng, client: self.currentClient(), refreshAnchor: false)
            }
            RunLoop.main.add(timer, forMode: .common)
            cuiAnimTimer = timer
        }
    }

    private func stopCuiAnimTimer() {
        cuiAnimTimer?.invalidate()
        cuiAnimTimer = nil
    }

    private func paintCuiFrame(
        raw: OpaquePointer,
        client: IMKTextInput?,
        refreshAnchor: Bool
    ) {
        let scale: CGFloat
        if refreshAnchor || cachedPanelOrigin == nil {
            scale = CuiSurfaceRenderer.backingScale(
                for: client,
                fallback: panel.backingScaleFactor()
            )
            cachedBackingScale = scale
        } else {
            scale = cachedBackingScale
        }
        guard let frame = CuiSurfaceRenderer.renderFrame(raw: raw, backingScale: scale) else {
            stopCuiAnimTimer()
            cachedPanelOrigin = nil
            CuiSurfaceRenderer.hide(raw: raw)
            panel.hide()
            return
        }
        let origin: NSPoint
        if !refreshAnchor,
           let saved = cachedPanelOrigin,
           cachedPanelSize == frame.logicalSize,
           cachedVoiceMode == frame.voiceMode {
            origin = saved
        } else {
            origin = CuiSurfaceRenderer.panelOrigin(for: client, frame: frame, raw: raw)
            cachedPanelOrigin = origin
            cachedPanelSize = frame.logicalSize
            cachedVoiceMode = frame.voiceMode
        }
        panel.updateFrame(frame, origin: origin)
        syncCuiAnimTimer(raw: raw)
    }

    private func updateUI(client: IMKTextInput?) {
        guard let raw = raw else { return }
        let ocState = ior_engine_opencoder_state(raw)
        let voiceState = ior_engine_voice_state(raw)
        let visible = ior_host_panel_visible(raw) != 0

        if !visible {
            clearMarkedText(client: client)
            stopCuiAnimTimer()
            cachedPanelOrigin = nil
            CuiSurfaceRenderer.hide(raw: raw)
            panel.hide()
            return
        }

        // Sync inline marked text for pinyin composition only (never voice or
        // OpenCoder mode, so user text selections are never cleared).
        if ocState == UInt32(IOR_OPENCODER_STATE_IDLE)
            && voiceState == UInt32(IOR_VOICE_STATE_IDLE) {
            let preedit = copyCString(ior_host_panel_preedit(raw))
            if !preedit.isEmpty {
                setMarkedText(preedit, client: client)
            } else {
                clearMarkedText(client: client)
            }
        } else {
            clearMarkedText(client: client)
        }

        paintCuiFrame(raw: raw, client: client, refreshAnchor: true)
    }

    private func setMarkedText(_ text: String, client: IMKTextInput?) {
        guard let client = client else { return }
        let attrs: [NSAttributedString.Key: Any] = [.underlineStyle: NSUnderlineStyle.single.rawValue]
        let attributed = NSAttributedString(string: text, attributes: attrs)
        let len = (text as NSString).length
        hasMarkedText = true
        client.setMarkedText(
            attributed,
            selectionRange: NSRange(location: len, length: 0),
            replacementRange: NSRange(location: NSNotFound, length: NSNotFound)
        )
    }

    private func clearMarkedText(client: IMKTextInput?) {
        guard hasMarkedText else { return }
        hasMarkedText = false
        guard let client = client else { return }
        client.setMarkedText(
            "",
            selectionRange: NSRange(location: 0, length: 0),
            replacementRange: NSRange(location: NSNotFound, length: NSNotFound)
        )
    }

    private func armHintTimer(seconds: TimeInterval) {
        hintTimer?.invalidate()
        hintTimer = Timer.scheduledTimer(withTimeInterval: seconds, repeats: false) { [weak self] _ in
            guard let self = self, let raw = self.raw else { return }
            self.applyActions(ior_host_clear_hint(raw), client: self.currentClient())
        }
    }

    private func armErrorTimer() {
        errorTimer?.invalidate()
        errorTimer = Timer.scheduledTimer(withTimeInterval: 8.0, repeats: false) { [weak self] _ in
            guard let self = self, let raw = self.raw else { return }
            self.applyActions(ior_host_dismiss_voice_error(raw), client: self.currentClient())
        }
    }

    private func copyCString(_ ptr: UnsafePointer<CChar>?) -> String {
        guard let ptr = ptr else { return "" }
        return String(cString: ptr)
    }
}
