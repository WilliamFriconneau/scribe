// SPDX-License-Identifier: AGPL-3.0-only
// A meeting, from the button to its note. Everything it says is on the disk
// as it comes, in a folder of its own, and that folder goes only once the
// send box or the notes' folder holds the audio whole: a crash, a full disk
// or a Mac that stops lose nothing that was said before.

import SwiftUI
import AVFoundation
import AppKit

/// What a recording's folder says of itself, for the launch that finds it.
struct Manifest: Codable {
    let title: String
    let start: Date

    enum CodingKeys: String, CodingKey {
        case title = "titre"
        case start = "début"
    }

    private static let name = "reunion.json"

    static func load(_ folder: URL) -> Manifest? {
        guard let text = try? Data(contentsOf: folder.appendingPathComponent(name)) else { return nil }
        return try? JSONDecoder().decode(Manifest.self, from: text)
    }

    func write(_ folder: URL) throws {
        try JSONEncoder().encode(self).write(to: folder.appendingPathComponent(Self.name), options: .atomic)
    }

    static func makeTitle(_ app: CallApp?, _ date: Date) -> String {
        let day = date.formatted(.dateTime.day().month(.wide))
        let hour = date.formatted(.dateTime.hour().minute())
        if let app { return String(localized: "Réunion \(app.name) du \(day) à \(hour)") }
        return String(localized: "Réunion du \(day) à \(hour)")
    }
}

@MainActor
final class Meeting: ObservableObject {
    enum State { case idle, opening, recording }

    @Published private(set) var state = State.idle
    @Published private(set) var app: CallApp?
    @Published private(set) var start = Date()
    /// Started by itself: it can be called off, and leaves nothing.
    @Published private(set) var standalone = false
    /// Recordings being turned into one audio: another meeting can start.
    @Published private(set) var preparing = 0
    /// The call's side gives nothing: said while it can still be mended.
    @Published private(set) var noCall = false
    /// The microphone was refused: how to change the answer.
    @Published var refused = false
    @Published var error: RecordingFailure?

    /// What went wrong, and what became of the words said.
    struct RecordingFailure {
        let title: String
        let details: String
    }

    /// A recording ended by itself or by hand: its call is over for the app.
    var ended: ((CallApp?) -> Void)?

    private struct Capture {
        let folder: URL
        let mine: Track
        let others: Track
        let micro: Source
        var call: Source
        var callOpen = false
        var probe = Date()
    }

    private var capture: Capture?
    private var timer: Timer?
    private var queue: Task<Void, Never>?
    private var resumed = false

    var levelMine: Float { capture?.mine.level ?? 0 }
    var levelOthers: Float { capture?.others.level ?? 0 }
    var busy: Bool { state != .idle || preparing > 0 }

    // MARK: Start

    func start(_ app: CallApp? = nil, standalone: Bool = false) {
        guard state == .idle else { return }
        state = .opening
        Task {
            guard await microphoneAuthorized() else {
                state = .idle
                refused = true
                return
            }
            do {
                try open(app)
                self.standalone = standalone
                if standalone, let app { Notice.recordingStarted(app) }
            } catch {
                state = .idle
                self.error = error as? Refusal == .space
                    ? RecordingFailure(title: String(localized: "Pas assez de place"), details: String(localized: "Il reste moins de 3 Go sur ce Mac : libérez de la place avant d’enregistrer une réunion."))
                    : RecordingFailure(title: String(localized: "Micro indisponible"), details: String(localized: "Le micro n’a pas pu être ouvert. Réessayez, et si cela persiste, vérifiez le micro de ce Mac."))
            }
        }
    }

    private enum Refusal: Error { case space }

    private func microphoneAuthorized() async -> Bool {
        #if DEBUG
        if let mode = FakeSource.mode { return mode != "refused" }
        #endif
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized: return true
        case .notDetermined: return await AVCaptureDevice.requestAccess(for: .audio)
        default: return false
        }
    }

    private func open(_ app: CallApp?) throws {
        if let available = AppPaths.available, available < MeetingRules.startSpace { throw Refusal.space }
        let start = Date()
        let folder = AppPaths.recordings.appendingPathComponent(
            "\(Int(start.timeIntervalSince1970))-\(String(format: "%08x", UInt32.random(in: .min ... .max)))", isDirectory: true
        )
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let mine = Track(side: .mine, folder: folder, start: start)
        let micro = Self.microphoneSource()
        do {
            try Manifest(title: Manifest.makeTitle(app, start), start: start).write(folder)
            try micro.start(towards: mine)
        } catch {
            // Just made, and nothing was said yet.
            try? FileManager.default.removeItem(at: folder)
            throw error
        }
        capture = Capture(
            folder: folder, mine: mine, others: Track(side: .call, folder: folder, start: start),
            micro: micro, call: Self.callSource(app)
        )
        self.app = app
        self.start = start
        noCall = false
        state = .recording
        openCall()
        Notice.remove()
        Announcer.say(String(localized: "Enregistrement commencé"))
        timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.tick() }
        }
    }

    private static func microphoneSource() -> Source {
        #if DEBUG
        if FakeSource.mode != nil { return FakeSource() }
        #endif
        return MicrophoneSource()
    }

    private static func callSource(_ app: CallApp?) -> Source {
        #if DEBUG
        if FakeSource.mode != nil { return FakeSource() }
        #endif
        return CallSource(app: app)
    }

    /// Without the call's sound the meeting is still recorded, and it is said.
    private func openCall() {
        guard let capture else { return }
        let opened = (try? capture.call.start(towards: capture.others)) != nil
        self.capture?.callOpen = opened
        self.capture?.probe = Date()
        if !opened { noCall = true }
    }

    /// The recording was started by hand, and the call begins.
    func attach(_ app: CallApp) {
        guard state == .recording, self.app == nil, let capture,
              Date().timeIntervalSince(start) < MeetingRules.attachWindow
        else { return }
        self.app = app
        try? Manifest(title: Manifest.makeTitle(app, start), start: start).write(capture.folder)
    }

    // MARK: While it runs

    private func tick() {
        guard let capture else { return }
        let now = Date()
        if capture.mine.failure || capture.others.failure || (AppPaths.available ?? .max) < MeetingRules.continueSpace {
            stop()
            error = RecordingFailure(
                title: String(localized: "Enregistrement arrêté"),
                details: String(localized: "Le disque de ce Mac est plein. Ce qui a été dit avant est gardé.")
            )
            return
        }
        // A headset came or went, or the device fell silent: a new file, on
        // the device there is now. Not more often than every five seconds.
        if now.timeIntervalSince(capture.probe) >= 5 {
            if capture.micro.outdated || now.timeIntervalSince(capture.mine.received) > 5 {
                capture.micro.stop()
                capture.mine.cut()
                self.capture?.probe = now
                try? capture.micro.start(towards: capture.mine)
            }
            if !capture.callOpen || capture.call.outdated || now.timeIntervalSince(capture.others.received) > 5 {
                capture.call.stop()
                capture.others.cut()
                openCall()
            }
        }
        let muted = app != nil && !capture.others.speech
            && now.timeIntervalSince(start) > MeetingRules.noCall
        let anyCall = muted || !(self.capture?.callOpen ?? false)
        if anyCall != noCall { noCall = anyCall }
        if MeetingRules.ended(mine: capture.mine.heard, others: capture.others.heard, at: now) { stop() }
    }

    // MARK: End

    func stop() {
        guard let capture else { return }
        close(capture)
        Announcer.say(String(localized: "Enregistrement arrêté"))
        prepare(capture.folder)
        let app = app
        self.app = nil
        ended?(app)
    }

    /// Called off: the recording stops and what it took is erased. No note.
    func cancel() {
        guard standalone, let capture else { return }
        close(capture)
        try? FileManager.default.removeItem(at: capture.folder)
        Announcer.say(String(localized: "Enregistrement annulé"))
        let app = app
        self.app = nil
        ended?(app)
    }

    /// The app quits: what is on the disk is whole, the next launch makes the
    /// note.
    func suspend() {
        if let capture { close(capture) }
    }

    private func close(_ capture: Capture) {
        timer?.invalidate()
        timer = nil
        capture.micro.stop()
        capture.call.stop()
        capture.mine.finish()
        capture.others.finish()
        self.capture = nil
        noCall = false
        standalone = false
        state = .idle
    }

    /// What a crash or a quick quit left becomes notes too, once per launch.
    func resume() {
        guard !resumed else { return }
        resumed = true
        let folders = (try? FileManager.default.contentsOfDirectory(
            at: AppPaths.recordings, includingPropertiesForKeys: nil
        )) ?? []
        for folder in folders.sorted(by: { $0.lastPathComponent < $1.lastPathComponent })
        where folder != capture?.folder && Manifest.load(folder) != nil && !Self.dismissed(folder) {
            prepare(folder)
        }
    }

    /// One after the other: a meeting of hours takes a minute, and the next
    /// one is being recorded meanwhile.
    private func prepare(_ folder: URL) {
        preparing += 1
        let before = queue
        queue = Task {
            await before?.value
            let outcome = await Self.store(folder)
            preparing -= 1
            switch outcome {
            case .kept(let inFolder):
                if inFolder {
                    AppState.folder.refresh()
                } else {
                    AppState.uploads.refresh()
                    AppState.uploads.retry()
                }
            case .empty:
                error = RecordingFailure(
                    title: String(localized: "Enregistrement vide"),
                    details: String(localized: "Aucun son n’a été reçu : il n’y a rien à garder.")
                )
            case .failed(let reason):
                error = RecordingFailure(title: String(localized: "La note n’a pas été créée"), details: reason)
            }
            AppDelegate.leave()
        }
    }

    private enum StorageOutcome {
        case kept(inFolder: Bool), empty, failed(String)
    }

    private nonisolated static func dismissed(_ folder: URL) -> Bool {
        FileManager.default.fileExists(atPath: folder.appendingPathComponent("illisible").path)
    }

    private nonisolated static func store(_ folder: URL) async -> StorageOutcome {
        guard let manifest = Manifest.load(folder) else { return .empty }
        let audio = folder.appendingPathComponent(folder.lastPathComponent + ".m4a")
        if !FileManager.default.fileExists(atPath: audio.path) {
            do {
                try await Mixing.mix(folder, start: manifest.start, towards: audio)
            } catch SoundError.empty {
                try? FileManager.default.removeItem(at: folder)
                return .empty
            } catch {
                // Kept, and not tried at each launch if it cannot be read.
                if case SoundError.unreadable = error {
                    try? Data().write(to: folder.appendingPathComponent("illisible"))
                }
                return .failed(String(localized: "« \(manifest.title) » n’a pas pu devenir une note. Son audio est gardé sur ce Mac, dans « \(folder.path) »."))
            }
        }
        let localMode = AppSettings.folderMode
        let code = localMode
            ? scribe_take_recording_to_folder(AppSettings.folder, audio.path, manifest.title, Int64(manifest.start.timeIntervalSince1970))
            : scribe_take_recording(AppPaths.outbox, audio.path, manifest.title)
        guard code == 0 else {
            let reason = localMode ? Folder.reason(code, manifest.title) : nil
            let waitingMessage = String(localized: "L’audio reste sur ce Mac et sera repris à la prochaine ouverture de Scribe.")
            return .failed([
                reason ?? String(localized: "« \(manifest.title) » n’a pas pu être rangé. Vérifiez la place sur le disque."), waitingMessage,
            ].joined(separator: " "))
        }
        // Held whole elsewhere: only now does its folder go.
        try? FileManager.default.removeItem(at: folder)
        return .kept(inFolder: localMode)
    }
}

// MARK: The button and the bar

/// Records or stops, the same words everywhere.
struct MeetingButton: View {
    @EnvironmentObject private var meeting: Meeting

    var body: some View {
        // While it records, the strip over the page stops it: one button only.
        if meeting.state != .recording {
            Button("Enregistrer une réunion", systemImage: "record.circle") { meeting.start(AppState.calls.call) }
                .labelStyle(.titleAndIcon)
                .help("Enregistrer le micro et le son de l’appel")
                .disabled(meeting.state == .opening)
        }
    }
}

/// What goes on, over the notes: the recording and both sides' sound, or the
/// call that could be recorded.
struct MeetingBanner: View {
    @EnvironmentObject private var meeting: Meeting
    @EnvironmentObject private var calls: Calls

    var body: some View {
        if meeting.state == .recording {
            banner { recordingView }
        } else if let app = calls.offered {
            banner {
                HStack(spacing: 12) {
                    Label("Appel \(app.name) en cours", systemImage: "phone.fill")
                    Spacer()
                    Button("Ignorer") { calls.ignore() }
                    Button("Enregistrer") { meeting.start(app) }
                        .buttonStyle(.borderedProminent)
                }
            }
        } else if meeting.preparing > 0 {
            banner {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Préparation de l’enregistrement…")
                    Spacer()
                }
            }
        }
    }

    private var recordingView: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                Image(systemName: "record.circle.fill")
                    .foregroundStyle(.red)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 1) {
                    if let app = meeting.app {
                        Text("Réunion \(app.name)")
                    } else {
                        Text("Réunion en cours d’enregistrement")
                    }
                    Text(meeting.start, style: .timer)
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                }
                Spacer()
                // Read ten times a second: these bars alone are drawn again.
                TimelineView(.periodic(from: .now, by: 0.1)) { _ in
                    Grid(alignment: .leading, horizontalSpacing: 8, verticalSpacing: 4) {
                        level("Moi", meeting.levelMine)
                        level("Les autres", meeting.levelOthers)
                    }
                }
                if meeting.standalone {
                    Button("Annuler l’enregistrement") { meeting.cancel() }
                }
                Button("Arrêter", systemImage: "stop.fill") { meeting.stop() }
                    .accessibilityLabel("Arrêter l’enregistrement")
            }
            if meeting.noCall {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Label("Aucun son de l’appel pour l’instant : seul le micro est enregistré.", systemImage: "exclamationmark.triangle.fill")
                        .symbolRenderingMode(.multicolor)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Button("Autoriser…") { openSettings("Privacy_ScreenCapture") }
                        .accessibilityLabel("Autoriser l’enregistrement du son dans les Réglages Système")
                }
                .font(.callout)
            }
        }
    }

    private func level(_ name: LocalizedStringKey, _ value: Float) -> some View {
        GridRow {
            Text(name).font(.caption).foregroundStyle(.secondary)
            ProgressView(value: Double(value)).frame(width: 70)
        }
        .accessibilityHidden(true)
    }

    private func banner(@ViewBuilder _ content: () -> some View) -> some View {
        VStack(spacing: 0) {
            content()
                .padding(.horizontal, 16)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity)
            Divider()
        }
        .background(.bar)
    }
}

/// System Settings, at the privacy line that is in the way.
@MainActor
func openSettings(_ line: String) {
    if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?\(line)") {
        NSWorkspace.shared.open(url)
    }
}
