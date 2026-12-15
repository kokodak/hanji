// Run on a dedicated, idle macOS desktop. Only the child we start receives a quit request.
import AppKit
import CryptoKit
import Darwin

enum ProbeError: Error {
    case usage, invalidBundle, lostProcess, missingWindow, quitPending
}

struct Trial: Encodable {
    let document: Bool
    let warmup: Bool
    let windowMS: Double
    let footprintBytes: [UInt64]
    let peakBytes: UInt64
}

struct Report: Encodable {
    let appVersion: String
    let macOS: String
    let documentSHA256: String
    let trials: [Trial]
}

func hasWindow(_ pid: pid_t) -> Bool {
    let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements],
                                          kCGNullWindowID) as? [[String: Any]]
    return info?.contains { window in
        guard window[kCGWindowOwnerPID as String] as? pid_t == pid,
              window[kCGWindowLayer as String] as? Int == 0,
              let alpha = window[kCGWindowAlpha as String] as? CGFloat, alpha > 0,
              let bounds = window[kCGWindowBounds as String] as? [String: CGFloat]
        else { return false }
        return (bounds["Width"] ?? 0) >= 300 && (bounds["Height"] ?? 0) >= 180
    } ?? false
}

func memory(_ pid: pid_t) throws -> rusage_info_v4 {
    var usage = rusage_info_v4()
    let rc = withUnsafeMutablePointer(to: &usage) {
        $0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) {
            proc_pid_rusage(pid, RUSAGE_INFO_V4, $0)
        }
    }
    guard rc == 0 else { throw ProbeError.lostProcess }
    return usage
}

func measure(_ binary: URL, _ file: URL?, warmup: Bool) throws -> Trial {
    let child = Process()
    child.executableURL = binary
    child.arguments = file.map { [$0.path] } ?? []
    child.standardOutput = FileHandle.standardError
    let clock = ProcessInfo.processInfo
    let start = clock.systemUptime
    try child.run()
    let pid = child.processIdentifier
    var requestedQuit = false
    defer {
        if !requestedQuit && child.isRunning {
            NSRunningApplication(processIdentifier: pid)?.terminate()
        }
    }
    while !autoreleasepool(invoking: { hasWindow(pid) }) {
        guard child.isRunning else { throw ProbeError.lostProcess }
        guard clock.systemUptime - start < 20 else { throw ProbeError.missingWindow }
        Thread.sleep(forTimeInterval: 0.008)
    }
    let visible = clock.systemUptime
    var samples = [UInt64]()
    var peak: UInt64 = 0
    for i in 1...(warmup ? 4 : 24) {
        let delay = visible + Double(i) / 4 - clock.systemUptime
        if delay > 0 { Thread.sleep(forTimeInterval: delay) }
        guard child.isRunning else { throw ProbeError.lostProcess }
        let usage = try memory(pid)
        samples.append(usage.ri_phys_footprint)
        peak = usage.ri_lifetime_max_phys_footprint
    }
    requestedQuit = true
    guard child.isRunning, NSRunningApplication(processIdentifier: pid)?.terminate() == true
    else { throw ProbeError.quitPending }
    let deadline = clock.systemUptime + 5
    while child.isRunning {
        guard clock.systemUptime < deadline else { throw ProbeError.quitPending }
        Thread.sleep(forTimeInterval: 0.05)
    }
    return Trial(document: file != nil, warmup: warmup, windowMS: (visible - start) * 1000,
                 footprintBytes: samples, peakBytes: peak)
}

func run() throws {
    guard CommandLine.arguments.count == 3 else { throw ProbeError.usage }
    let app = URL(fileURLWithPath: CommandLine.arguments[1])
    guard let bundle = Bundle(url: app), let binary = bundle.executableURL,
          binary.lastPathComponent == "hanji",
          let version = bundle.infoDictionary?["CFBundleShortVersionString"] as? String
    else { throw ProbeError.invalidBundle }
    let data = try Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[2]))
    let hash = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
    let copy = folder.appendingPathComponent("document.md")
    try data.write(to: copy)
    var trials = [Trial]()
    for i in 0..<9 {
        for document in [i.isMultiple(of: 2), !i.isMultiple(of: 2)] {
            let trial = try measure(binary, document ? copy : nil, warmup: i < 4)
            trials.append(trial)
            let stage = trial.warmup ? "warm-up" : "measured"
            let label = document ? "document" : "welcome"
            FileHandle.standardError.write(Data("\(i+1)/9 \(stage) \(label)\n".utf8))
        }
    }
    let report = Report(appVersion: version, macOS: ProcessInfo.processInfo.operatingSystemVersionString,
                        documentSHA256: hash, trials: trials)
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
    FileHandle.standardOutput.write(try encoder.encode(report))
    // Keep unexpected changes, including any extra files, for inspection.
    if try Data(contentsOf: copy) == data {
        try FileManager.default.removeItem(at: copy)
        _ = rmdir(folder.path)
    }
}

do {
    try run()
} catch {
    FileHandle.standardError.write(Data("Native benchmark stopped: \(error)\n".utf8))
    exit(1)
}
