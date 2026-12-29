// SPDX-License-Identifier: AGPL-3.0-only
// The mode without a server: each audio becomes a Markdown note, its audio
// beside it, in a folder the person chose. The folder is the only index: the
// list is read again from it, never remembered. Swift only shows; the Rust
// core names, writes and lists.

import SwiftUI
import AppKit

/// One note of the folder, as the core lists it.
struct FolderNote: Decodable, Identifiable {
    let title: String
    let created_at: Double
    let path: String
    let audio: String?
    /// Known once transcribed.
    let duration: String?
    /// Its audio is not transcribed yet.
    let waiting: Bool
    /// A meeting the app recorded.
    let recording: Bool

    var id: String { path }
    var file: URL { URL(fileURLWithPath: path) }
    var date: Date { Date(timeIntervalSince1970: created_at) }
}

@MainActor
final class Folder: ObservableObject {
    /// `nil`: the folder cannot be read.
    @Published private(set) var notes: [FolderNote]? = []
    @Published private(set) var inProgress = 0
    @Published var error: String?
    /// The notes picked in the list: the menu bar acts on them too.
    @Published var selection = Set<FolderNote.ID>()

    var selected: [FolderNote] { (notes ?? []).filter { selection.contains($0.id) } }

    /// The folder's path, from the panel: the person points at it, nothing is
    /// ever typed or guessed.
    static func choose() -> String? {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.canCreateDirectories = true
        panel.allowsMultipleSelection = false
        panel.message = String(localized: "Chaque audio y deviendra une note écrite, transcrite sur ce Mac.")
        panel.prompt = String(localized: "Choisir")
        guard panel.runModal() == .OK else { return nil }
        return panel.url?.path
    }

    /// The folder may sit on a slow disk or a synced one: it is read off the
    /// main thread.
    func refresh() {
        let folder = AppSettings.folder
        guard !folder.isEmpty else {
            notes = nil
            return
        }
        DispatchQueue.global(qos: .userInitiated).async {
            let loadedNotes = Self.read(folder)
            DispatchQueue.main.async {
                // Another folder was chosen meanwhile: its own answer comes.
                guard folder == AppSettings.folder else { return }
                self.notes = loadedNotes
                AppState.model.read()
            }
        }
    }

    /// The whole audio is copied: a long file must not freeze the screen.
    func keep(_ urls: [URL]) {
        let folder = AppSettings.folder
        inProgress += 1
        DispatchQueue.global(qos: .userInitiated).async {
            var errors: [String] = []
            for url in urls {
                if let refusal = Audio.refusal(url) {
                    errors.append(refusal)
                    continue
                }
                let title = url.deletingPathExtension().lastPathComponent
                if let reason = Self.reason(scribe_folder_keep(folder, url.path, title), title) { errors.append(reason) }
            }
            DispatchQueue.main.async {
                self.inProgress -= 1
                AppDelegate.leave()
                self.error = errors.isEmpty ? nil : errors.joined(separator: "\n")
                self.refresh()
            }
        }
    }

    func open(_ url: URL) {
        // No app opens this kind of file here: show where it is instead.
        if !NSWorkspace.shared.open(url) {
            NSWorkspace.shared.activateFileViewerSelecting([url])
        }
    }

    private nonisolated static func read(_ folder: String) -> [FolderNote]? {
        RustCore.readSync([FolderNote].self) { scribe_folder_notes(folder) }
    }

    nonisolated static func reason(_ code: Int32, _ title: String) -> String? {
        switch code {
        case 0: return nil
        case 1: return String(localized: "« \(title) » est vide : ce n’est pas un audio.")
        case 4: return String(localized: "« \(title) » n’a pas été gardé : le dossier est introuvable.")
        case 5: return String(localized: "« \(title) » n’a pas été gardé : le dossier est en lecture seule.")
        default: return String(localized: "« \(title) » n’a pas pu être lu ou copié. Vérifiez le fichier et la place sur le disque.")
        }
    }
}

/// The folder's notes, newest first: its button or a double click opens one,
/// a right click gives the rest.
struct FolderView: View {
    @EnvironmentObject private var folder: Folder
    @EnvironmentObject private var model: Model
    @AppStorage(AppSettings.folderMarkdownKey) private var path = ""

    var body: some View {
        content
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .safeAreaInset(edge: .top, spacing: 0) {
                VStack(spacing: 0) {
                    MeetingBanner()
                    if folder.notes?.contains(where: { $0.waiting && $0.audio != nil }) == true { ModelBanner() }
                }
            }
            .toolbar {
                ToolbarItemGroup(placement: .primaryAction) {
                    if folder.inProgress > 0 {
                        ProgressView().controlSize(.small)
                    }
                    Button("Ouvrir le dossier", systemImage: "folder") {
                        folder.open(URL(fileURLWithPath: path))
                    }
                    .help("Ouvrir le dossier dans le Finder")
                    .disabled(folder.notes == nil)
                    if audios?.isEmpty == false {
                        Button("Choisir un fichier…", systemImage: "plus") { drop() }
                            .help("Choisir un fichier audio")
                    }
                }
            }
            .modifier(DropTarget(isActive: folder.notes != nil) { folder.keep($0) })
            .alert("Un fichier n’a pas été pris", isPresented: hasError) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(folder.error ?? "")
            }
            .onAppear { folder.refresh() }
            .onChange(of: path) { folder.refresh() }
            // What was moved or renamed in the Finder meanwhile shows at once.
            .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
                folder.refresh()
            }
    }

    @ViewBuilder
    private var content: some View {
        if let notes = audios {
            if notes.isEmpty {
                ChooseFileView(details: String(localized: "Scribe en fera une note écrite dans « \(name) », sans rien envoyer hors de ce Mac.")) { drop() }
            } else {
                list(notes)
            }
        } else {
            ContentUnavailableView {
                Label {
                    Text("Dossier introuvable").foregroundStyle(.primary)
                } icon: {
                    Image(systemName: "questionmark.folder")
                }
            } description: {
                Text("« \(name) » a été déplacé, ou son disque n’est pas branché. Scribe n’y a rien supprimé.")
            } actions: {
                Button("Réessayer") { folder.refresh() }
                Button("Choisir un autre dossier…") {
                    if let chosen = Folder.choose() { path = chosen }
                }
            }
        }
    }

    /// The meetings have their own page.
    private var audios: [FolderNote]? { folder.notes?.filter { !$0.recording } }

    private func list(_ notes: [FolderNote]) -> some View {
        List(notes, selection: $folder.selection) { note in
            NoteRow(note: note)
        }
        .contextMenu(forSelectionType: FolderNote.ID.self) { ids in
            let targeted = notes.filter { ids.contains($0.id) }
            if !targeted.isEmpty {
                Button("Ouvrir la note") { targeted.forEach { folder.open($0.file) } }
                if targeted.count == 1, let audio = targeted[0].audio {
                    Button("Écouter l’audio") { folder.open(URL(fileURLWithPath: audio)) }
                }
                Divider()
                Button("Afficher dans le Finder") {
                    NSWorkspace.shared.activateFileViewerSelecting(targeted.map(\.file))
                }
            }
        } primaryAction: { ids in
            notes.filter { ids.contains($0.id) }.forEach { folder.open($0.file) }
        }
    }

    private var name: String {
        FileManager.default.displayName(atPath: path)
    }

    private var hasError: Binding<Bool> {
        Binding(get: { folder.error != nil }, set: { if !$0 { folder.error = nil } })
    }

    private func drop() {
        let audios = Audio.choose()
        if !audios.isEmpty { folder.keep(audios) }
    }
}

/// One note of the folder: its name, where it stands, and how to open it.
struct NoteRow: View {
    let note: FolderNote
    @EnvironmentObject private var folder: Folder
    @EnvironmentObject private var model: Model

    var body: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(note.title).lineLimit(1).truncationMode(.middle)
                HStack(spacing: 8) {
                    Text(note.date, format: .dateTime.day().month().year().hour().minute())
                    if let duration = note.duration { Text(duration) }
                    state(for: note)
                }
                .font(.callout)
                .foregroundStyle(.secondary)
            }
            Spacer(minLength: 8)
            if model.failedNotes.contains(note.id) {
                Button("Réessayer") { model.retry(note.id) }
            }
            Button("Ouvrir la note") { folder.open(note.file) }
                .accessibilityLabel("Ouvrir la note de \(note.title)")
        }
        .padding(.vertical, 2)
    }

    @ViewBuilder
    private func state(for note: FolderNote) -> some View {
        if note.waiting {
            if note.audio == nil {
                Label("Audio absent", systemImage: "speaker.slash")
            } else if model.loaded == note.id {
                Text("Transcription : \(model.progress) %")
            } else if model.failedNotes.contains(note.id) {
                Label("Transcription impossible", systemImage: "exclamationmark.triangle.fill")
                    .symbolRenderingMode(.multicolor)
            } else {
                Text("En attente de transcription")
            }
        }
    }
}
