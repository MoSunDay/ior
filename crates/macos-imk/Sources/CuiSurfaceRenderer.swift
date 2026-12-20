// Pure-functional macOS CUI pixel-buffer bridge (0 `class` declarations).
//
// Pulls pre-rasterized premultiplied BGRA8888 frames directly from Rust
// `ior_cui_render` (which renders liquid glass cards, PingFang SC / SF Pro
// CoreText typography, and 60fps Siri fluid orb & silk waves) and wraps them
// into zero-swizzle `CGImage` instances for bare `CALayer.contents` display.

import Cocoa
import CoreGraphics
import InputMethodKit

struct CuiRenderedFrame {
    let image: CGImage
    let logicalSize: NSSize
    let backingScale: CGFloat
    let voiceMode: Bool
    let bottomCenterDock: Bool
}

enum CuiSurfaceRenderer {
    static func isEnabled(raw: OpaquePointer) -> Bool {
        ior_cui_is_enabled(raw) != 0
    }

    static func needsAnimation(raw: OpaquePointer) -> Bool {
        ior_cui_needs_animation(raw) != 0
    }

    static func animationInterval(raw: OpaquePointer) -> TimeInterval {
        let fps = max(15, min(120, Int(ior_cui_animation_fps(raw))))
        return 1.0 / Double(fps)
    }

    static func nowMs() -> UInt64 {
        DispatchTime.now().uptimeNanoseconds / 1_000_000
    }

    static func systemIsDark() -> Bool {
        let match = NSApp.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua])
        return match == .darkAqua
    }

    static func renderFrame(raw: OpaquePointer, backingScale: CGFloat) -> CuiRenderedFrame? {
        let clampedScale = max(1.0, min(3.0, backingScale > 0 ? backingScale : 2.0))
        var widthPx: UInt32 = 0
        var heightPx: UInt32 = 0
        var logicalW: UInt32 = 0
        var logicalH: UInt32 = 0

        guard let ptr = ior_cui_render(
            raw,
            Double(clampedScale),
            systemIsDark() ? 1 : 0,
            nowMs(),
            &widthPx,
            &heightPx,
            &logicalW,
            &logicalH
        ) else {
            return nil
        }
        guard widthPx > 0, heightPx > 0, logicalW > 0, logicalH > 0 else {
            return nil
        }

        let w = Int(widthPx)
        let h = Int(heightPx)
        let bytesPerRow = w * 4
        let byteCount = bytesPerRow * h
        // Copy into immutable Data so CGImage owns its backing store safely
        // across subsequent `ior_*` calls on the engine.
        let pixelData = Data(bytes: ptr, count: byteCount)
        guard let provider = CGDataProvider(data: pixelData as CFData) else {
            return nil
        }
        let bitmapInfo = CGBitmapInfo(
            rawValue: CGImageAlphaInfo.premultipliedFirst.rawValue
                | CGBitmapInfo.byteOrder32Little.rawValue
        )
        guard let cgImage = CGImage(
            width: w,
            height: h,
            bitsPerComponent: 8,
            bitsPerPixel: 32,
            bytesPerRow: bytesPerRow,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: bitmapInfo,
            provider: provider,
            decode: nil,
            shouldInterpolate: true,
            intent: .defaultIntent
        ) else {
            return nil
        }

        let voiceMode = ior_cui_is_voice_mode(raw) != 0
        let bottomCenter = ior_cui_voice_dock_mode(raw) == UInt32(IOR_VOICE_DOCK_BOTTOM_CENTER)
        let effectiveScale = CGFloat(widthPx) / CGFloat(logicalW)
        return CuiRenderedFrame(
            image: cgImage,
            logicalSize: NSSize(width: CGFloat(logicalW), height: CGFloat(logicalH)),
            backingScale: max(1.0, effectiveScale),
            voiceMode: voiceMode,
            bottomCenterDock: bottomCenter
        )
    }

    static func backingScale(for client: IMKTextInput?, fallback: CGFloat) -> CGFloat {
        let target = CaretLocator.targetBackingScale(for: client)
        return target > 0 ? target : fallback
    }

    static func panelOrigin(
        for client: IMKTextInput?,
        frame: CuiRenderedFrame,
        raw: OpaquePointer
    ) -> NSPoint {
        if frame.voiceMode && frame.bottomCenterDock {
            return CaretLocator.bottomCenterOrigin(
                for: client,
                panelSize: frame.logicalSize,
                bottomMargin: 42
            )
        }
        let uScale = CGFloat(max(0.75, ior_cui_user_scale(raw)))
        let padX = CGFloat(ior_cui_shadow_pad_x()) * uScale
        let padTop = CGFloat(ior_cui_shadow_pad_top()) * uScale
        let padBottom = CGFloat(ior_cui_shadow_pad_bottom()) * uScale
        return CaretLocator.caretAlignedOrigin(
            for: client,
            panelSize: frame.logicalSize,
            shadowPadX: padX,
            shadowPadTop: padTop,
            shadowPadBottom: padBottom
        )
    }

    static func handlePointerMove(raw: OpaquePointer, point: NSPoint) -> Bool {
        ior_cui_pointer_move(raw, Float(point.x), Float(point.y)) != 0
    }

    static func handlePointerLeave(raw: OpaquePointer) -> Bool {
        ior_cui_pointer_leave(raw) != 0
    }

    static func handlePointerClick(raw: OpaquePointer, point: NSPoint) -> UInt32 {
        ior_cui_pointer_click(raw, Float(point.x), Float(point.y))
    }

    static func hide(raw: OpaquePointer) {
        ior_cui_hide(raw)
    }
}
