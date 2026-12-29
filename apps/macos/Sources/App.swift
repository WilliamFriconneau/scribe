// SPDX-License-Identifier: AGPL-3.0-only
// The Loculus Scribe macOS app. A first screen to get in (Home.swift),
// then the audios: to a Scribe server (UploadQueue.swift), or to a folder of notes
// (Folder.swift). Swift only wraps the Rust core; the network and the audios
// never hold the main thread.

import SwiftUI
import AppKit
import UniformTypeIdentifiers

@main
struct ScribeApp: App {
    @NSApplicationDelegateAdaptor private var appDelegate: AppDelegate
    @StateObject private var session = AppState.session
    @StateObject private var uploads = AppState.uploads
    @StateObject private var folder = AppState.folder
    @StateObject private var meeting = AppState.meeting
    @StateObject private var calls = AppState.calls
    @StateObject private var model = AppState.model
    @StateObject private var cloudSync = AppState.cloudSync
    @AppStorage(Preferences.menuBarKey) private var menuBar = true

    /// Read as the rest of the app reads it: what a launch argument says is a
    /// text, which `@AppStorage` takes for its default. The icon would stay and
    /// keep an app that believes it has none.
    private var icon: Binding<Bool> {
        let kept = $menuBar
        // Read here too: a change in the settings redraws the scene.
        _ = menuBar
        return Binding(get: { Preferences.menuBar }, set: { kept.wrappedValue = $0 })
    }

    init() {
        #if DEBUG
        // Each trial starts as a first launch, whatever the one before left.
        if CommandLine.arguments.contains("-as-new") {
            Keychain.clear()
            AppSettings.reset()
            UserDefaults.standard.removeObject(forKey: Page.selectedKey)
            UserDefaults.standard.removeObject(forKey: Pane.chosenKey)
            try? FileManager.default.removeItem(atPath: AppPaths.outbox)
            try? FileManager.default.removeItem(at: AppPaths.recordings)
            Preferences.reset()
            CloudSync.reset()
            // Everything was set, and the access is gone.
            if CommandLine.arguments.contains("-access-lost") { AppSettings.useServer() }
            // Signed in before the service changed its address.
            if CommandLine.arguments.contains("-old-access") {
                _ = Keychain.store(#"{"server":"https://arcula.loculus.dev","bearer":"trial","expires_at":0}"#)
                AppSettings.useServer()
            }
        }
        if CommandLine.arguments.contains("-cut-meeting") { FakeSource.writeCutMeeting() }
        #endif
    }

    var body: some Scene {
        Window("Loculus Scribe", id: "principale") {
            RootView()
                .environmentObject(session)
                .environmentObject(uploads)
                .environmentObject(folder)
                .environmentObject(meeting)
                .environmentObject(calls)
                .environmentObject(model)
                .environmentObject(cloudSync)
        }
        .windowResizability(.contentMinSize)
        .defaultSize(width: 720, height: 600)
        .commands {
            CommandGroup(replacing: .newItem) {
                FileCommands(session: session, uploads: uploads, folder: folder, meeting: meeting)
            }
        }

        MenuBarExtra(isInserted: icon) {
            MenuBarView(meeting: meeting, calls: calls)
        } label: {
            // The state in words too: an icon alone says nothing to VoiceOver.
            Image(systemName: meeting.state == .recording ? "record.circle.fill" : "waveform")
                .accessibilityLabel(meeting.state == .recording ? Text("Loculus Scribe, enregistrement en cours") : Text(verbatim: "Loculus Scribe"))
        }

        Settings {
            SettingsView()
                .environmentObject(session)
                .environmentObject(uploads)
                .environmentObject(model)
                .environmentObject(cloudSync)
        }
    }
}

/// One of each for the whole app: the window, the menu bar and the closing
/// share them.
@MainActor
enum AppState {
    static let session = Session()
    static let uploads = UploadQueue(session: session)
    static let folder = Folder()
    static let meeting = Meeting()
    static let calls = Calls(meeting: meeting)
    static let model = Model()
    static let cloudSync = CloudSync()
}

/// With its icon in the menu bar, the app stays and notices the calls. Without
/// it, an app of one window quits with it: a file on its way leaves first, the
/// app stays in the Dock until then, and quits by itself.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private static var windowClosed = false
    private static var busy: Bool {
        AppState.uploads.isLeaving || AppState.folder.inProgress > 0 || AppState.meeting.busy || AppState.model.busy
    }

    private static var stays: Bool {
        Preferences.menuBar && UserDefaults.standard.bool(forKey: AppSettings.done)
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        AppState.calls.watch()
        AppState.meeting.resume()
        AppState.cloudSync.start()
        // Without its window, nothing else would ask for the folder.
        if AppSettings.folderMode { AppState.folder.refresh() }
    }

    /// A meeting is never cut without a word.
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard AppState.meeting.state == .recording else { return .terminateNow }
        let question = NSAlert()
        question.messageText = String(localized: "Arrêter l’enregistrement et quitter ?")
        question.informativeText = String(localized: "Ce qui est déjà enregistré est gardé. La note se fera à la prochaine ouverture de Scribe.")
        question.addButton(withTitle: String(localized: "Arrêter et quitter"))
        question.addButton(withTitle: String(localized: "Annuler"))
        guard question.runModal() == .alertFirstButtonReturn else { return .terminateCancel }
        AppState.meeting.suspend()
        return .terminateNow
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ application: NSApplication) -> Bool {
        Self.windowClosed = Self.busy || Self.stays
        return !Self.windowClosed
    }

    /// Called when a file has left: nothing keeps an app without its window.
    /// Never for a shortcut, which has no window to close.
    static func leave() {
        guard windowClosed, !busy, !stays else { return }
        windowClosed = false
        if !NSApp.windows.contains(where: { $0.isVisible && $0.canBecomeMain }) { NSApp.terminate(nil) }
    }
}

/// The app's own folder in Application Support: only what waits lives there,
/// never a key.
enum AppPaths {
    static let base: URL = {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Loculus Scribe", isDirectory: true)
        try? FileManager.default.createDirectory(at: base, withIntermediateDirectories: true)
        return base
    }()

    static let outbox = base.appendingPathComponent("outbox", isDirectory: true).path
    /// The meetings being recorded, or not yet handed over.
    static let recordings = base.appendingPathComponent("enregistrements", isDirectory: true)

    /// What the disk can still take; `nil` when it does not say.
    static var available: Int64? {
        #if DEBUG
        if let fake = FakeSource.available { return fake }
        #endif
        // Asked again each time: a URL remembers its first answer.
        return try? URL(fileURLWithPath: base.path)
            .resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])
            .volumeAvailableCapacityForImportantUsage
    }
}

/// What the app keeps in its settings. How it gets in lives in the Keychain,
/// never here.
enum AppSettings {
    /// The first launch is done.
    static let done = "réglages-faits"
    static let folderOnlyKey = "mode-dossier-seul"
    static let folderMarkdownKey = "dossier-markdown"

    static var folderMode: Bool {
        UserDefaults.standard.bool(forKey: folderOnlyKey)
    }

    static var folder: String {
        UserDefaults.standard.string(forKey: folderMarkdownKey) ?? ""
    }

    static func useFolder(_ path: String) {
        UserDefaults.standard.set(path, forKey: folderMarkdownKey)
        UserDefaults.standard.set(true, forKey: folderOnlyKey)
        UserDefaults.standard.set(true, forKey: done)
    }

    static func useServer() {
        UserDefaults.standard.set(false, forKey: folderOnlyKey)
        UserDefaults.standard.set(true, forKey: done)
    }

    /// Back to the first screen: the person chooses again.
    static func reset() {
        UserDefaults.standard.set(false, forKey: folderOnlyKey)
        UserDefaults.standard.set(false, forKey: done)
    }
}

/// The audios the app takes, by the panel or by a drop.
enum Audio {
    /// Formats macOS does not always count as audio, and that both the server
    /// and the folder take.
    private static let others = ["ogg", "oga", "opus", "amr"]

    static var formats: String {
        String(localized: "MP3, M4A, AAC, WAV, AIFF, FLAC, OGG, OPUS, CAF ou AMR")
    }

    @MainActor
    static func choose() -> [URL] {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = true
        panel.allowedContentTypes = [.audio] + others.compactMap { UTType(filenameExtension: $0) }
        return panel.runModal() == .OK ? panel.urls : []
    }

    static func matches(_ url: URL) -> Bool {
        guard url.isFileURL else { return false }
        let suffix = url.pathExtension.lowercased()
        return others.contains(suffix)
            || UTType(filenameExtension: suffix)?.conforms(to: .audio) == true
    }

    /// Why a dropped file is left aside, by its name: never in silence.
    static func refusal(_ url: URL) -> String? {
        matches(url) ? nil : String(localized: "« \(url.lastPathComponent) » n’est pas un fichier audio.")
    }
}

/// The screen follows the settings, without a restart.
struct RootView: View {
    @AppStorage(AppSettings.done) private var done = false
    @AppStorage(AppSettings.folderOnlyKey) private var folderOnly = false
    @EnvironmentObject private var meeting: Meeting

    private var failed: Binding<Bool> {
        Binding(get: { meeting.error != nil }, set: { if !$0 { meeting.error = nil } })
    }

    var body: some View {
        Group {
            if !done {
                Home()
            } else {
                MainWindow()
            }
        }
        // The microphone was refused: the way to change the answer, in words.
        .alert("Le micro est refusé", isPresented: $meeting.refused) {
            Button("Ouvrir les Réglages Système") { openSettings("Privacy_Microphone") }
            Button("Annuler", role: .cancel) {}
        } message: {
            Text("Pour enregistrer, autorisez « Loculus Scribe » à utiliser le micro, dans les Réglages Système, puis réessayez.")
        }
        // A recording that could not be kept is never lost in silence: the
        // file stays in the recordings folder, and it is said.
        .alert(meeting.error?.title ?? "", isPresented: failed) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(meeting.error?.details ?? "")
        }
        // The first screen shows its three places at once.
        .frame(minWidth: done ? 680 : 520, maxWidth: .infinity, minHeight: done ? 420 : 580, maxHeight: .infinity)
        #if DEBUG
        .onAppear {
            // The trial looks at both appearances on one machine.
            if let name = UserDefaults.standard.string(forKey: "appearance") {
                NSApplication.shared.appearance = NSAppearance(named: name == "dark" ? .darkAqua : .aqua)
            }
        }
        #endif
    }
}

/// Audios dropped on the window, which shows that it takes them.
struct DropTarget: ViewModifier {
    var isActive = true
    let take: ([URL]) -> Void
    @State private var hovering = false

    func body(content: Content) -> some View {
        content
            .dropDestination(for: URL.self) { urls, _ in
                guard isActive, !urls.isEmpty else { return false }
                take(urls)
                return true
            } isTargeted: {
                hovering = $0
            }
            .overlay {
                if hovering, isActive {
                    RoundedRectangle(cornerRadius: 8)
                        .strokeBorder(.tint, lineWidth: 3)
                        .padding(4)
                        .allowsHitTesting(false)
                }
            }
    }
}

/// The File menu: what the window does, for the keyboard and for who looks
/// there first. Edit > Delete takes a line away.
struct FileCommands: View {
    @ObservedObject var session: Session
    @ObservedObject var uploads: UploadQueue
    @ObservedObject var folder: Folder
    @ObservedObject var meeting: Meeting
    @AppStorage(AppSettings.done) private var done = false
    @AppStorage(AppSettings.folderOnlyKey) private var folderOnly = false

    var body: some View {
        Button("Choisir un fichier…") {
            let audios = Audio.choose()
            guard !audios.isEmpty else { return }
            if folderOnly { folder.keep(audios) } else { uploads.keep(audios) }
        }
        .keyboardShortcut("o")
        .disabled(!done || (folderOnly && folder.notes == nil))
        Button("Ouvrir la note") {
            if folderOnly {
                folder.selected.forEach { folder.open($0.file) }
            } else {
                uploads.selected.forEach(uploads.open)
            }
        }
        .keyboardShortcut(.downArrow)
        .disabled(folderOnly ? folder.selected.isEmpty : !uploads.selected.contains { $0.note != nil })
        if !folderOnly {
            Button("Envoyer maintenant") { uploads.retry() }
                .disabled(uploads.waiting == 0 || uploads.inProgress || session.ended)
        }
        // The keyboard has it too: one hand records, without the mouse.
        if meeting.state == .recording {
            Button("Arrêter l’enregistrement") { meeting.stop() }
                .keyboardShortcut("r")
        } else {
            Button("Enregistrer une réunion") { meeting.start(AppState.calls.call) }
                .keyboardShortcut("r")
                .disabled(!done || meeting.state == .opening)
        }
    }
}

/// The empty screen of both modes: an audio to drop.
struct ChooseFileView: View {
    let details: String
    /// One main action at a time: not when something else comes first.
    var isMainWindow = true
    let choose: () -> Void

    var body: some View {
        ContentUnavailableView {
            Label {
                // The system greys this title, as if nothing could be done.
                Text("Déposez un audio").foregroundStyle(.primary)
            } icon: {
                Image(systemName: "waveform")
            }
        } description: {
            Text(details)
            Text(Audio.formats)
                .font(.callout)
        } actions: {
            if isMainWindow {
                Button("Choisir un fichier…", action: choose)
                    .buttonStyle(.borderedProminent)
                    .controlSize(.large)
            } else {
                Button("Choisir un fichier…", action: choose)
                    .controlSize(.large)
            }
        }
    }
}
