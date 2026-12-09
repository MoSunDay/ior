// Native macOS microphone capture via AVAudioEngine.
// Resamples hardware input (typically 48 kHz Float32) to the engine's
// configured s16le mono PCM sample rate (default 16 kHz) and streams
// raw bytes directly into `ior_host_voice_push_pcm`.

import AVFoundation
import Foundation

final class AudioCapture {
    private let audioEngine = AVAudioEngine()
    private var active = false

    func start(
        sampleRate: UInt32,
        onChunk: @escaping (Data) -> Void,
        onError: @escaping (String) -> Void
    ) {
        stop()
        active = true

        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized:
            beginEngine(sampleRate: sampleRate, onChunk: onChunk, onError: onError)
        case .notDetermined:
            AVCaptureDevice.requestAccess(for: .audio) { [weak self] granted in
                DispatchQueue.main.async {
                    guard let self = self, self.active else { return }
                    if granted {
                        self.beginEngine(sampleRate: sampleRate, onChunk: onChunk, onError: onError)
                    } else {
                        self.active = false
                        onError("microphone permission denied (enable ior in Privacy & Security -> Microphone)")
                    }
                }
            }
        case .denied, .restricted:
            active = false
            onError("microphone permission denied (enable ior in Privacy & Security -> Microphone)")
        @unknown default:
            active = false
            onError("microphone permission status unavailable")
        }
    }

    func stop() {
        active = false
        if audioEngine.isRunning {
            audioEngine.inputNode.removeTap(onBus: 0)
            audioEngine.stop()
            audioEngine.reset()
        } else {
            audioEngine.inputNode.removeTap(onBus: 0)
        }
    }

    private func beginEngine(
        sampleRate: UInt32,
        onChunk: @escaping (Data) -> Void,
        onError: @escaping (String) -> Void
    ) {
        let inputNode = audioEngine.inputNode
        let inputFormat = inputNode.outputFormat(forBus: 0)
        guard inputFormat.sampleRate > 0, inputFormat.channelCount > 0 else {
            active = false
            onError("no active microphone input device")
            return
        }
        guard let targetFormat = AVAudioFormat(
            commonFormat: .pcmFormatInt16,
            sampleRate: Double(sampleRate),
            channels: 1,
            interleaved: true
        ) else {
            active = false
            onError("invalid target PCM audio format")
            return
        }
        guard let converter = AVAudioConverter(from: inputFormat, to: targetFormat) else {
            active = false
            onError("cannot create audio format converter")
            return
        }

        let ratio = targetFormat.sampleRate / inputFormat.sampleRate
        inputNode.removeTap(onBus: 0)
        inputNode.installTap(onBus: 0, bufferSize: 4096, format: inputFormat) { buffer, _ in
            let outCapacity = AVAudioFrameCount(Double(buffer.frameLength) * ratio) + 32
            guard let outBuffer = AVAudioPCMBuffer(
                pcmFormat: targetFormat,
                frameCapacity: max(outCapacity, 64)
            ) else {
                return
            }
            var consumed = false
            var convError: NSError?
            let status = converter.convert(to: outBuffer, error: &convError) { _, outStatus in
                if consumed {
                    outStatus.pointee = .noDataNow
                    return nil
                }
                consumed = true
                outStatus.pointee = .haveData
                return buffer
            }
            if status == .error || outBuffer.frameLength == 0 {
                return
            }
            guard let samples = outBuffer.int16ChannelData else { return }
            let byteCount = Int(outBuffer.frameLength) * MemoryLayout<Int16>.size
            let data = Data(bytes: samples[0], count: byteCount)
            onChunk(data)
        }

        audioEngine.prepare()
        do {
            try audioEngine.start()
        } catch {
            inputNode.removeTap(onBus: 0)
            active = false
            onError("AVAudioEngine start failed: \(error.localizedDescription)")
        }
    }
}
