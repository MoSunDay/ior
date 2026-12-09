// macOS InputMethodKit entry point for `ior.app`.

import Cocoa
import InputMethodKit

final class IorAppDelegate: NSObject, NSApplicationDelegate {
    func applicationWillTerminate(_ notification: Notification) {
        IorEngineHost.shared.shutdown()
    }
}

let app = NSApplication.shared
let delegate = IorAppDelegate()
app.delegate = delegate

let connectionName = (Bundle.main.object(forInfoDictionaryKey: "InputMethodConnectionName") as? String)
    ?? "ior_1_Connection"
let bundleID = Bundle.main.bundleIdentifier ?? "dev.ior.inputmethod.ior"

guard let server = IMKServer(name: connectionName, bundleIdentifier: bundleID) else {
    fputs("ior: failed to initialize IMKServer (\(connectionName))\n", stderr)
    exit(1)
}

// Keep IMKServer alive for the entire process lifetime and warm up the shared engine.
withExtendedLifetime(server) {
    _ = IorEngineHost.shared
    app.run()
}
