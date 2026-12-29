// SPDX-License-Identifier: AGPL-3.0-only
// The two sides of a meeting, written as they come: the microphone, and the
// sound of the call. One file per side and per device, readable up to the
// moment a crash cuts it.

import AVFoundation
import CoreAudio

enum SoundError: Error {
    case microphone, call(String), unreadable, empty
}

/// One side of the recording. Its files are named after when they start
/// (Detection.swift), so that a headset taken off opens another one instead
/// of breaking the first. Written from the audio's own thread.
final class Track: @unchecked Sendable {
    /// Quieter than this is nobody speaking.
    private static let threshold: Float = 0.0032 // -50 dB

    let side: Segment.Side
    private let folder: URL
    private let start: Date
    private let lock = NSLock()
    private var file: AVAudioFile?
    private var finished = false
    private var _level: Float = 0
    private var _heard: Date
    private var _received = Date()
    private var _speech = false
    private var _failure = false

    init(side: Segment.Side, folder: URL, start: Date) {
        self.side = side
        self.folder = folder
        self.start = start
        _heard = start
    }

    /// Loudness, 0 to 1 on the scale the eye reads (-50 dB to 0).
    var level: Float { lock.withLock { _level } }
    /// When someone last spoke on this side.
    var heard: Date { lock.withLock { _heard } }
    /// When the device last gave anything, silence too.
    var received: Date { lock.withLock { _received } }
    /// Someone spoke at least once.
    var speech: Bool { lock.withLock { _speech } }
    /// The disk refused what came.
    var failure: Bool { lock.withLock { _failure } }

    func take(_ buffer: AVAudioPCMBuffer) {
        guard let mono = buffer.mono(), mono.frameLength > 0 else { return }
        let rms = mono.rms()
        lock.withLock {
            guard !finished else { return }
            let now = Date()
            _received = now
            _level = max(0, min(1, (20 * log10(max(rms, 0.000_01)) + 50) / 50))
            if rms > Self.threshold {
                _heard = now
                _speech = true
            }
            do {
                if file?.processingFormat.sampleRate != mono.format.sampleRate {
                    let duration = Double(mono.frameLength) / mono.format.sampleRate
                    try open(mono.format, at: now.addingTimeInterval(-duration))
                }
                try file?.write(from: mono)
            } catch {
                _failure = true
            }
        }
    }

    /// The next sound opens another file.
    func cut() {
        lock.withLock {
            file = nil
            _level = 0
            // The device that comes has its own time to give a first sound.
            _received = Date()
        }
    }

    func finish() {
        lock.withLock {
            file = nil
            finished = true
            _level = 0
        }
    }

    private func open(_ format: AVAudioFormat, at instant: Date) throws {
        file = nil
        var ms = Int(instant.timeIntervalSince(start) * 1000)
        var url = folder.appendingPathComponent(Segment(side: side, offset: ms).name)
        while FileManager.default.fileExists(atPath: url.path) {
            ms = max(0, ms) + 1
            url = folder.appendingPathComponent(Segment(side: side, offset: ms).name)
        }
        file = try AVAudioFile(
            forWriting: url,
            settings: [
                AVFormatIDKey: kAudioFormatLinearPCM,
                AVSampleRateKey: format.sampleRate,
                AVNumberOfChannelsKey: 1,
                AVLinearPCMBitDepthKey: 16,
                AVLinearPCMIsFloatKey: false,
                AVLinearPCMIsBigEndianKey: false,
            ],
            commonFormat: .pcmFormatFloat32,
            interleaved: false
        )
    }
}

private extension AVAudioPCMBuffer {
    /// One channel, in a buffer of its own: the bytes given by Core Audio are
    /// only lent. Two channels are averaged; more than two are the separate
    /// microphones of a device, and the first is enough.
    func mono() -> AVAudioPCMBuffer? {
        guard let samples = floatChannelData,
              let voice = AVAudioFormat(standardFormatWithSampleRate: format.sampleRate, channels: 1),
              let copy = AVAudioPCMBuffer(pcmFormat: voice, frameCapacity: max(1, frameLength)),
              let outputDevice = copy.floatChannelData?[0]
        else { return nil }
        let n = Int(frameLength)
        let stereo = format.channelCount == 2
        let left = samples[0]
        let right = stereo ? (format.isInterleaved ? samples[0] + 1 : samples[1]) : samples[0]
        for i in 0..<n {
            outputDevice[i] = stereo ? (left[i * stride] + right[i * stride]) / 2 : left[i * stride]
        }
        copy.frameLength = frameLength
        return copy
    }

    func rms() -> Float {
        guard let samples = floatChannelData?[0], frameLength > 0 else { return 0 }
        var sum: Float = 0
        for i in 0..<Int(frameLength) { sum += samples[i] * samples[i] }
        return (sum / Float(frameLength)).squareRoot()
    }
}

/// What gives a side its sound. Held by reference: stopping it must reach the
/// one that runs.
protocol Source: AnyObject {
    func start(towards track: Track) throws
    func stop()
    /// The device or the apps are not the ones it started on.
    var outdated: Bool { get }
}

/// This Mac's microphone.
final class MicrophoneSource: Source {
    private var engine: AVAudioEngine?
    private var observer: NSObjectProtocol?
    private let lock = NSLock()
    private var changed = false

    var outdated: Bool { lock.withLock { changed } }

    func start(towards track: Track) throws {
        // A new engine each time: it takes the microphone chosen now.
        let engine = AVAudioEngine()
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else { throw SoundError.microphone }
        input.installTap(onBus: 0, bufferSize: 4096, format: format) { buffer, _ in
            track.take(buffer)
        }
        lock.withLock { changed = false }
        observer = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil
        ) { [weak self] _ in
            guard let self else { return }
            lock.withLock { self.changed = true }
        }
        self.engine = engine
        engine.prepare()
        do { try engine.start() } catch {
            stop()
            throw SoundError.microphone
        }
    }

    func stop() {
        if let observer { NotificationCenter.default.removeObserver(observer) }
        observer = nil
        engine?.inputNode.removeTap(onBus: 0)
        engine?.stop()
        engine = nil
    }
}

/// The sound the others make: what the apps of the call play, or the whole
/// Mac but this app when no call is known. macOS asks the person the first
/// time; refused, it gives silence, and says nothing.
final class CallSource: Source {
    private let app: CallApp?
    private var tapID = AudioObjectID(kAudioObjectUnknown)
    private var deviceID = AudioObjectID(kAudioObjectUnknown)
    private var ioProcID: AudioDeviceIOProcID?
    private var targets: Set<AudioObjectID> = []
    private var outputDevice = ""

    init(app: CallApp?) {
        self.app = app
    }

    var outdated: Bool {
        if let outputDevice = MacSound.outputDevice(), outputDevice != self.outputDevice { return true }
        guard let app else { return false }
        // Another process of the call speaks now: a helper that started late.
        return MacSound.processes(app).contains { !targets.contains($0) && MacSound.isPlaying($0) }
    }

    func start(towards track: Track) throws {
        do { try open(towards: track) } catch {
            stop()
            throw error
        }
    }

    private func open(towards track: Track) throws {
        let processes = app.map(MacSound.processes) ?? []
        targets = Set(processes)
        let description = processes.isEmpty
            ? CATapDescription(stereoGlobalTapButExcludeProcesses: MacSound.ourProcesses())
            : CATapDescription(stereoMixdownOfProcesses: processes)
        description.uuid = UUID()
        description.muteBehavior = .unmuted
        description.isPrivate = true
        try check(AudioHardwareCreateProcessTap(description, &tapID), "tap")

        guard var format = MacSound.read(
            tapID, kAudioTapPropertyFormat, AudioStreamBasicDescription()
        ) else { throw SoundError.call("format") }
        guard let outputDevice = MacSound.outputDevice() else { throw SoundError.call("output") }
        self.outputDevice = outputDevice
        let settings: [String: Any] = [
            kAudioAggregateDeviceNameKey: "Loculus Scribe",
            kAudioAggregateDeviceUIDKey: UUID().uuidString,
            kAudioAggregateDeviceMainSubDeviceKey: outputDevice,
            kAudioAggregateDeviceIsPrivateKey: true,
            kAudioAggregateDeviceIsStackedKey: false,
            kAudioAggregateDeviceTapAutoStartKey: true,
            kAudioAggregateDeviceSubDeviceListKey: [[kAudioSubDeviceUIDKey: outputDevice]],
            kAudioAggregateDeviceTapListKey: [[
                kAudioSubTapDriftCompensationKey: true,
                kAudioSubTapUIDKey: description.uuid.uuidString,
            ]],
        ]
        try check(AudioHardwareCreateAggregateDevice(settings as CFDictionary, &deviceID), "device")
        // The sound comes at the rate of the device that reads it, which can
        // differ from the tap's: labelled with the tap's, a meeting lasted
        // longer than it had.
        if let sampleRate = MacSound.read(deviceID, kAudioDevicePropertyNominalSampleRate, Float64(0)), sampleRate > 0 {
            format.mSampleRate = sampleRate
        }
        guard let parsed = AVAudioFormat(streamDescription: &format), parsed.commonFormat == .pcmFormatFloat32
        else { throw SoundError.call("format") }
        let queue = DispatchQueue(label: "dev.scribe.loculus-scribe.appel", qos: .userInitiated)
        try check(AudioDeviceCreateIOProcIDWithBlock(&ioProcID, deviceID, queue) { _, input, _, _, _ in
            guard let buffer = AVAudioPCMBuffer(pcmFormat: parsed, bufferListNoCopy: input, deallocator: nil) else { return }
            track.take(buffer)
        }, "reader")
        try check(AudioDeviceStart(deviceID, ioProcID), "start")
    }

    func stop() {
        if deviceID != kAudioObjectUnknown {
            if let ioProcID {
                AudioDeviceStop(deviceID, ioProcID)
                AudioDeviceDestroyIOProcID(deviceID, ioProcID)
            }
            AudioHardwareDestroyAggregateDevice(deviceID)
        }
        if tapID != kAudioObjectUnknown { AudioHardwareDestroyProcessTap(tapID) }
        deviceID = AudioObjectID(kAudioObjectUnknown)
        tapID = AudioObjectID(kAudioObjectUnknown)
        ioProcID = nil
    }

    private func check(_ state: OSStatus, _ step: String) throws {
        if state != noErr { throw SoundError.call("\(step) \(state)") }
    }
}

/// The few reads of Core Audio a call needs.
enum MacSound {
    private static let system = AudioObjectID(kAudioObjectSystemObject)

    static func read<T>(_ object: AudioObjectID, _ property: AudioObjectPropertySelector, _ empty: T) -> T? {
        var address = address(property)
        var value = empty
        var size = UInt32(MemoryLayout<T>.size)
        let state = withUnsafeMutablePointer(to: &value) {
            AudioObjectGetPropertyData(object, &address, 0, nil, &size, $0)
        }
        return state == noErr ? value : nil
    }

    private static func text(_ object: AudioObjectID, _ property: AudioObjectPropertySelector) -> String? {
        let value: Unmanaged<CFString>?? = read(object, property, nil)
        return value??.takeRetainedValue() as String?
    }

    private static func address(_ property: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress(
            mSelector: property,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
    }

    private static func all() -> [AudioObjectID] {
        var address = address(kAudioHardwarePropertyProcessObjectList)
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(system, &address, 0, nil, &size) == noErr, size > 0 else { return [] }
        var ids = [AudioObjectID](repeating: 0, count: Int(size) / MemoryLayout<AudioObjectID>.size)
        guard AudioObjectGetPropertyData(system, &address, 0, nil, &size, &ids) == noErr else { return [] }
        return Array(ids.prefix(Int(size) / MemoryLayout<AudioObjectID>.size))
    }

    static func identifier(_ processes: AudioObjectID) -> String? {
        text(processes, kAudioProcessPropertyBundleID)
    }

    static func isPlaying(_ processes: AudioObjectID) -> Bool {
        read(processes, kAudioProcessPropertyIsRunningOutput, UInt32(0)) == 1
    }

    static func processes(_ app: CallApp) -> [AudioObjectID] {
        all().filter { identifier($0).map(app.matches) == true }
    }

    static func ourProcesses() -> [AudioObjectID] {
        let us = Bundle.main.bundleIdentifier ?? "-"
        return all().filter { identifier($0)?.hasPrefix(us) == true }
    }

    /// Who holds the microphone now, this app left out.
    static func holders() -> [String] {
        let us = Bundle.main.bundleIdentifier ?? "-"
        return all()
            .filter { read($0, kAudioProcessPropertyIsRunningInput, UInt32(0)) == 1 }
            .compactMap(identifier)
            .filter { !$0.hasPrefix(us) }
    }

    /// Where the Mac's sound goes, which gives the reading its clock.
    static func outputDevice() -> String? {
        guard let deviceID = read(system, kAudioHardwarePropertyDefaultSystemOutputDevice, AudioObjectID(0)),
              deviceID != kAudioObjectUnknown
        else { return nil }
        return text(deviceID, kAudioDevicePropertyDeviceUID)
    }
}

#if DEBUG
/// The trials' sound: no microphone, no call, nothing to allow. A written
/// voice when SCRIBE_FAKE_VOICE names one, a tone otherwise, at the pace of a
/// real device.
final class FakeSource: Source {
    static var mode: String? { ProcessInfo.processInfo.environment["SCRIBE_FAKE_MIC"] }

    /// The disk of a trial: too full to start, or that fills up on the way.
    static var available: Int64? {
        switch mode {
        case "disk-full": 2_000_000_000
        case "disk-filling": startedAt.map { Date().timeIntervalSince($0) > 6 } == true ? 0 : 50_000_000_000
        default: nil
        }
    }

    nonisolated(unsafe) private static var startedAt: Date?

    private var task: Task<Void, Never>?
    let outdated = false

    func start(towards track: Track) throws {
        let voice = ProcessInfo.processInfo.environment["SCRIBE_FAKE_VOICE"]
        let side = track.side
        if side == .mine { Self.startedAt = Date() }
        // What macOS gives when the person said no: silence, and no error.
        let muted = side == .call && Self.mode == "sound-refused"
        if side == .mine, CommandLine.arguments.contains("-killed-in-meeting") {
            DispatchQueue.global().asyncAfter(deadline: .now() + 6) { kill(getpid(), SIGKILL) }
        }
        task = Task.detached(priority: .userInitiated) {
            let loaded = side == .call ? voice.flatMap { try? AVAudioFile(forReading: URL(fileURLWithPath: $0)) } : nil
            let format = loaded?.processingFormat
                ?? AVAudioFormat(standardFormatWithSampleRate: 16_000, channels: 1)!
            let n = AVAudioFrameCount(format.sampleRate / 10)
            while !Task.isCancelled {
                guard let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: n) else { return }
                if let loaded {
                    try? loaded.read(into: buffer, frameCount: n)
                } else if let samples = buffer.floatChannelData?[0] {
                    for i in 0..<Int(n) { samples[i] = voice == nil && !muted ? 0.1 * sin(Float(i) * 0.17) : 0 }
                }
                if buffer.frameLength == 0 {
                    buffer.frameLength = n
                    for c in 0..<Int(format.channelCount) where loaded != nil {
                        if let samples = buffer.floatChannelData?[c] { samples.update(repeating: 0, count: Int(n)) }
                    }
                }
                track.take(buffer)
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
    }

    func stop() {
        task?.cancel()
    }

    /// What a Mac that stops leaves of a meeting: a file whose header still
    /// says its size is unknown, and the sound that just ends.
    static func writeCutMeeting() {
        func bytes<T: FixedWidthInteger>(_ value: T) -> Data {
            withUnsafeBytes(of: value.bigEndian) { Data($0) }
        }
        var caf = Data("caff".utf8) + bytes(UInt16(1)) + bytes(UInt16(0))
        caf += Data("desc".utf8) + bytes(Int64(32)) + bytes(Double(16_000).bitPattern) + Data("lpcm".utf8)
        for field: UInt32 in [0, 2, 1, 1, 16] { caf += bytes(field) }
        caf += Data("data".utf8) + bytes(Int64(-1)) + bytes(UInt32(0))
        // Two seconds of a tone, and half a sample.
        for i in 0..<32_000 { caf += bytes(Int16(3_000 * sin(Double(i) * 0.17))) }
        caf.append(0x11)
        let start = Date(timeIntervalSinceNow: -3_600)
        let folder = AppPaths.recordings.appendingPathComponent("\(Int(start.timeIntervalSince1970))-0000abcd", isDirectory: true)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try? Manifest(title: Manifest.makeTitle(nil, start), start: start).write(folder)
        try? caf.write(to: folder.appendingPathComponent("moi-0.caf"))
    }
}
#endif
