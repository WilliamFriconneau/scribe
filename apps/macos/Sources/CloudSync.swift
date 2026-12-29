// SPDX-License-Identifier: AGPL-3.0-only
// The choices about the meetings, the same on each of the person's Macs: when
// to sync them, and the settings page that says how it went.

import SwiftUI
import AppKit

@MainActor
final class CloudSync: ObservableObject {
    enum State: Equatable { case noICloud, waiting, upToDate, newer, denied, failed }

    private static let knownKey = "synchro-connus"
    private static let dateKey = "synchro-date"

    @Published private(set) var state = State.waiting
    @Published private(set) var lastSyncDate = UserDefaults.standard.object(forKey: CloudSync.dateKey) as? Date
    @Published private(set) var toConfirm: [String: Choice] = [:]
    /// The choices before the last change, when they differ from those here.
    @Published private(set) var before: SettingsFile?
    /// Moves when a choice from elsewhere was set here.
    @Published private(set) var revision = 0

    private var inProgress = false
    private var again = false
    /// The choices as last synced: what changes them asks for a new sync.
    private var seen: [String: Bool]?
    private var timer: Timer?
    private var soon: Task<Void, Never>?

    private nonisolated static var location: SharedFolder? {
        #if DEBUG
        // The trials bring their own folder, and never touch a real iCloud Drive.
        return ProcessInfo.processInfo.environment["SCRIBE_ICLOUD"]
            .map { SharedFolder(folder: URL(fileURLWithPath: $0, isDirectory: true)) }
        #else
        return SharedFolder.iCloudDrive(home: FileManager.default.homeDirectoryForCurrentUser)
        #endif
    }

    private static var defaults: [String: Bool] {
        var defaults = [
            Preferences.proposeKey: true, Preferences.automaticKey: false,
            Preferences.keepKey: false, Preferences.menuBarKey: true,
        ]
        for app in CallApp.all { defaults[Sharing.ignoredApp + app.name] = app.name == "Safari" }
        return defaults
    }

    private static var values: [String: Bool] {
        var values = [
            Preferences.proposeKey: Preferences.propose, Preferences.automaticKey: Preferences.automatic,
            Preferences.keepKey: Preferences.keepAudio, Preferences.menuBarKey: Preferences.menuBar,
        ]
        let ignoredApps = Preferences.ignoredApps
        for app in CallApp.all { values[Sharing.ignoredApp + app.name] = ignoredApps.contains(app.name) }
        return values
    }

    private var known: [String: Choice] {
        get {
            UserDefaults.standard.data(forKey: Self.knownKey)
                .flatMap { try? JSONDecoder().decode([String: Choice].self, from: $0) } ?? [:]
        }
        set { UserDefaults.standard.set(try? JSONEncoder().encode(newValue), forKey: Self.knownKey) }
    }

    #if DEBUG
    static func reset() {
        UserDefaults.standard.removeObject(forKey: knownKey)
        UserDefaults.standard.removeObject(forKey: dateKey)
    }
    #endif

    /// At launch, then on each change here, each return to the app, and every
    /// minute for what the other Macs did.
    func start() {
        guard timer == nil else { return }
        timer = Timer.scheduledTimer(withTimeInterval: 60, repeats: true) { _ in
            Task { @MainActor in AppState.cloudSync.synchronize() }
        }
        NotificationCenter.default.addObserver(forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main) { _ in
            Task { @MainActor in AppState.cloudSync.synchronize() }
        }
        NotificationCenter.default.addObserver(forName: UserDefaults.didChangeNotification, object: nil, queue: .main) { _ in
            Task { @MainActor in AppState.cloudSync.changed() }
        }
        synchronize()
    }

    private func changed() {
        guard Self.values != seen else { return }
        soon?.cancel()
        soon = Task {
            try? await Task.sleep(for: .seconds(1))
            if !Task.isCancelled { synchronize() }
        }
    }

    /// Off the main thread: iCloud Drive can be slow to answer. Nothing before
    /// the first screen is done.
    func synchronize() {
        guard UserDefaults.standard.bool(forKey: AppSettings.done) else { return }
        guard !inProgress else { again = true; return }
        let values = Self.values
        seen = values
        guard let location = Self.location else { state = .noICloud; return }
        inProgress = true
        let known = self.known
        let defaults = Self.defaults
        Task {
            let (outcome, before) = await Task.detached(priority: .utility) {
                let outcome = Result {
                    try location.synchronize(values, known: known, defaults: defaults, at: Date().timeIntervalSince1970)
                }
                if case .failure(SharedFolder.ConnectionFailure.notDownloaded) = outcome {
                    try? FileManager.default.startDownloadingUbiquitousItem(at: location.file)
                }
                return (outcome, location.before())
            }.value
            inProgress = false
            // Changed while iCloud was answering: again, from the new choices.
            if Self.values != values || self.known != known { again = true } else { finish(outcome, before) }
            if again {
                again = false
                synchronize()
            }
        }
    }

    private func finish(_ outcome: Result<SyncSummary, any Error>, _ before: SettingsFile?) {
        switch outcome {
        case .success(let summary):
            known = summary.known
            apply(summary.toApply)
            toConfirm = summary.toConfirm
            self.before = before.flatMap { file in
                file.settings.contains { summary.known[$0.key] != nil && Self.values[$0.key] != $0.value.yes } ? file : nil
            }
            state = .upToDate
            lastSyncDate = Date()
            UserDefaults.standard.set(lastSyncDate, forKey: Self.dateKey)
        case .failure(let err):
            switch err {
            case SharedFolder.ConnectionFailure.newer: state = .newer
            case SharedFolder.ConnectionFailure.notDownloaded: state = .waiting
            case let err as CocoaError where err.code == .fileReadNoPermission || err.code == .fileWriteNoPermission:
                state = .denied
            default: state = .failed
            }
        }
    }

    private func apply(_ selection: [String: Bool]) {
        guard !selection.isEmpty else { return }
        var ignoredApps = Preferences.ignoredApps
        for (key, yes) in selection {
            if key.hasPrefix(Sharing.ignoredApp) {
                let app = String(key.dropFirst(Sharing.ignoredApp.count))
                if yes { ignoredApps.insert(app) } else { ignoredApps.remove(app) }
            } else {
                UserDefaults.standard.set(yes, forKey: key)
            }
        }
        if ignoredApps != Preferences.ignoredApps { Preferences.ignoredApps = ignoredApps }
        seen = Self.values
        revision += 1
    }

    /// The person's answer to a choice that would protect less.
    func answer(_ key: String, same: Bool) {
        guard let theirs = toConfirm.removeValue(forKey: key) else { return }
        if same {
            known[key] = theirs
            apply([key: theirs.yes])
        } else {
            known = Sharing.reject(key, theirs, known: known, at: Date().timeIntervalSince1970)
        }
        synchronize()
    }

    /// Restoring can bring back a choice that protects less: the page says so.
    var restoreProtectsLess: Bool {
        guard let before else { return false }
        let here = known
        return before.settings.contains {
            here[$0.key]?.yes != $0.value.yes && Sharing.protectsLess($0.key, $0.value.yes, here: here)
        }
    }

    func restore() {
        guard let before else { return }
        let summary = Sharing.restore(before, known: known, at: Date().timeIntervalSince1970)
        known = summary.known
        apply(summary.toApply)
        self.before = nil
        synchronize()
    }
}

/// The settings page of the shared choices.
struct ICloudPage: View {
    @EnvironmentObject private var cloudSync: CloudSync
    @State private var restore = false

    var body: some View {
        Form {
            Section {
                LabeledContent("Réglages sur vos Mac") { state }
                LabeledContent("Dernière synchro") {
                    if let date = cloudSync.lastSyncDate {
                        Text(date, format: .dateTime.day().month().hour().minute()).foregroundStyle(.primary)
                    } else {
                        Text("Jamais").foregroundStyle(.primary)
                    }
                }
            } footer: {
                Text("Vos choix sur les réunions passent d’un Mac à l’autre par un fichier dans iCloud Drive. Ni vos notes ni vos accès n’y vont.")
                    .foregroundStyle(.primary.opacity(0.75))
            }
            if !cloudSync.toConfirm.isEmpty {
                Section("À confirmer sur ce Mac") {
                    ForEach(cloudSync.toConfirm.keys.sorted(), id: \.self) { key in
                        VStack(alignment: .leading, spacing: 6) {
                            request(key)
                            HStack {
                                Button("Faire pareil ici") { cloudSync.answer(key, same: true) }
                                Button("Laisser comme c’est") { cloudSync.answer(key, same: false) }
                            }
                        }
                    }
                }
            }
            if cloudSync.before != nil {
                Section {
                    LabeledContent("Réglages d’avant le dernier changement") {
                        Button("Restaurer…") { restore = true }
                    }
                }
            }
        }
        .confirmationDialog("Restaurer les réglages d’avant le dernier changement ?", isPresented: $restore) {
            Button("Restaurer") { cloudSync.restore() }
            Button("Annuler", role: .cancel) {}
        } message: {
            if cloudSync.restoreProtectsLess {
                Text("L’enregistrement automatique, la conservation de l’audio ou une app surveillée peuvent redevenir actifs. Sur vos autres Mac, ce qui protège moins sera à confirmer.")
            } else {
                Text("Le changement vaut aussi pour vos autres Mac.")
            }
        }
        .onAppear { cloudSync.synchronize() }
    }

    @ViewBuilder
    private var state: some View {
        switch cloudSync.state {
        case .noICloud: Text("iCloud Drive n’est pas activé sur ce Mac : ils restent ici.")
        case .waiting: Text("En attente d’iCloud")
        case .upToDate where !cloudSync.toConfirm.isEmpty:
            Label("\(cloudSync.toConfirm.count) choix à confirmer", systemImage: "exclamationmark.circle")
        case .upToDate:
            Label("À jour", systemImage: "checkmark.circle.fill").symbolRenderingMode(.multicolor)
        case .newer: Text("Écrits par une version plus récente de Scribe : mettez ce Mac à jour.")
        case .denied:
            Text("macOS refuse l’accès à iCloud Drive.")
            Button("Ouvrir les Réglages Système") {
                if let address = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders") {
                    NSWorkspace.shared.open(address)
                }
            }
        case .failed: Text("La synchro a échoué.")
        }
    }

    private func request(_ key: String) -> Text {
        switch key {
        case Sharing.automatic: Text("Un autre Mac enregistre les appels automatiquement.")
        case Sharing.keep: Text("Un autre Mac garde l’audio après la transcription.")
        default: Text("Un autre Mac surveille aussi \(String(key.dropFirst(Sharing.ignoredApp.count))).")
        }
    }
}
