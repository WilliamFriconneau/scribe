// SPDX-License-Identifier: AGPL-3.0-only
// The main window once in: the audios the person brought on one side, the
// meetings on the other, with all that is chosen about them.

import SwiftUI
import AppKit
import ServiceManagement

/// The two sides of the main window.
enum Pane: String, CaseIterable {
    case audios, meetings = "réunions"

    static let chosenKey = "volet-de-la-fenêtre"
}

struct MainWindow: View {
    @AppStorage(Pane.chosenKey) private var pane = Pane.audios
    @AppStorage(AppSettings.folderOnlyKey) private var folderOnly = false

    var body: some View {
        NavigationSplitView {
            List(selection: selection) {
                Label("Fichiers audio", systemImage: "waveform").tag(Pane.audios)
                Label("Réunions", systemImage: "person.2.wave.2").tag(Pane.meetings)
            }
            .navigationSplitViewColumnWidth(min: 150, ideal: 170, max: 220)
        } detail: {
            if pane == .meetings {
                MeetingsPage()
            } else if folderOnly {
                FolderView()
            } else {
                ServerView()
            }
        }
    }

    private var selection: Binding<Pane?> {
        Binding(get: { pane }, set: { if let v = $0 { pane = v } })
    }
}

/// The meetings: record one, the call at hand, those past, and what the person
/// chose about them. Nowhere else.
struct MeetingsPage: View {
    @EnvironmentObject private var session: Session
    @EnvironmentObject private var uploads: UploadQueue
    @EnvironmentObject private var folder: Folder
    @EnvironmentObject private var model: Model
    @EnvironmentObject private var meeting: Meeting
    @EnvironmentObject private var cloudSync: CloudSync
    @AppStorage(Preferences.proposeKey) private var propose = true
    @AppStorage(Preferences.automaticKey) private var automatic = false
    @AppStorage(Preferences.menuBarKey) private var menuBar = true
    @AppStorage(AppSettings.folderOnlyKey) private var folderOnly = false
    @State private var ignoredApps = Preferences.ignoredApps
    @State private var launchAtLogin = SMAppService.mainApp.status == .enabled
    @State private var showAll = false
    @State private var pendingDelete: UploadItem?

    /// Enough to find the last ones without pushing the options away.
    private static let initialLimit = 5

    var body: some View {
        Form {
            Section {
                LabeledContent("Micro et son de l’appel") { MeetingButton() }
            }
            Section("Réunions passées") {
                past
            }
            Section("Options") {
                Toggle("Proposer d’enregistrer quand un appel commence", isOn: $propose)
                Toggle("Enregistrer les appels automatiquement", isOn: $automatic)
                Toggle("Ouvrir Scribe à l’ouverture de session", isOn: $launchAtLogin)
                    .onChange(of: launchAtLogin) { setLaunchAtLogin(launchAtLogin) }
                Toggle("Afficher Scribe dans la barre des menus", isOn: $menuBar)
                LabeledContent("Apps surveillées") {
                    Menu(watchedLabel) {
                        ForEach(CallApp.showAll) { app in
                            Toggle(app.name, isOn: watchedBinding(app))
                        }
                    }
                    .fixedSize()
                }
            }
            Section {
            } footer: {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Scribe regarde quelle app utilise le micro, sans rien écouter. L’enregistrement s’arrête à la fin de l’appel, ou après 3 minutes de silence.")
                    Text("Avec l’icône, Scribe reste ouvert quand vous fermez sa fenêtre et remarque vos appels.")
                }
            }
        }
        .formStyle(.grouped)
        .onChange(of: cloudSync.revision) { ignoredApps = Preferences.ignoredApps }
        .safeAreaInset(edge: .top, spacing: 0) {
            VStack(spacing: 0) {
                MeetingBanner()
                if folderOnly, folder.notes?.contains(where: { $0.recording && $0.waiting }) == true { ModelBanner() }
            }
        }
        .onAppear {
            if folderOnly { folder.refresh() } else { uploads.retry() }
        }
        .confirmationDialog("Supprimer l’envoi ?", isPresented: deletePrompt, presenting: pendingDelete) { file in
            Button("Supprimer", role: .destructive) { uploads.remove(file) }
            Button("Annuler", role: .cancel) {}
        } message: { file in
            Text("« \(file.name) » n’existe pas ailleurs : il sera perdu. Le serveur ne l’a pas encore pris.")
        }
    }

    @ViewBuilder
    private var past: some View {
        if folderOnly {
            let notes = (folder.notes ?? []).filter(\.recording)
            if notes.isEmpty { emptyMessage }
            ForEach(showAll ? notes : Array(notes.prefix(Self.initialLimit))) { note in
                NoteRow(note: note)
            }
            showAllButton(notes.count)
        } else {
            let files = uploads.files.filter { $0.recording == true }
            if files.isEmpty { emptyMessage }
            ForEach(showAll ? files : Array(files.prefix(Self.initialLimit))) { file in
                UploadRow(file: file, delete: { remove(file) })
                    .contextMenu {
                        if file.note != nil { Button("Ouvrir la note") { uploads.open(file) } }
                        Button(file.isWaiting ? "Supprimer l’envoi…" : "Retirer de la liste") { remove(file) }
                            .disabled(file.state == .sending)
                    }
            }
            showAllButton(files.count)
        }
    }

    private var emptyMessage: some View {
        Text("Aucune réunion enregistrée.").foregroundStyle(.secondary)
    }

    @ViewBuilder
    private func showAllButton(_ count: Int) -> some View {
        if count > Self.initialLimit, !showAll {
            Button("Tout afficher (\(count))") { showAll = true }
        }
    }

    /// What never left is asked about; the line of a sent one just goes.
    private func remove(_ file: UploadItem) {
        if file.isWaiting { pendingDelete = file } else { uploads.remove(file) }
    }

    private var deletePrompt: Binding<Bool> {
        Binding(get: { pendingDelete != nil }, set: { if !$0 { pendingDelete = nil } })
    }

    private var watchedLabel: String {
        let n = CallApp.showAll.count - ignoredApps.count
        return n == CallApp.showAll.count
            ? String(localized: "Toutes") : String(localized: "\(n) sur \(CallApp.showAll.count)")
    }

    private func watchedBinding(_ app: CallApp) -> Binding<Bool> {
        Binding {
            !ignoredApps.contains(app.name)
        } set: { yes in
            if yes { ignoredApps.remove(app.name) } else { ignoredApps.insert(app.name) }
            Preferences.ignoredApps = ignoredApps
        }
    }

    /// What the system answers is what shows, not what was asked.
    private func setLaunchAtLogin(_ yes: Bool) {
        let service = SMAppService.mainApp
        guard yes != (service.status == .enabled) else { return }
        if yes { try? service.register() } else { try? service.unregister() }
        launchAtLogin = service.status == .enabled
    }
}
