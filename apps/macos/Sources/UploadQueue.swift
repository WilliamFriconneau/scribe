// SPDX-License-Identifier: AGPL-3.0-only
// The audios on their way to the server, one line each: sent, transcribed,
// then a note to open. The Rust core keeps, sends and follows; this shows it
// and decides when to try again.

import SwiftUI
import AppKit
import AuthenticationServices

/// One audio, as the core tells it.
struct UploadItem: Decodable, Identifiable, Equatable {
    enum State: String, Decodable {
        case waiting, sending, refused, transcribing, ready, failed
    }

    let id: String
    let title: String
    let source_name: String
    let state: State
    let reason: String
    let detail: String
    let progress: Double
    let sent_at: Double
    let note: String?
    /// The app's own recording: it has no original elsewhere. Absent for
    /// what the person deposited.
    let recording: Bool?

    /// It has not left this Mac yet.
    var isWaiting: Bool { [.waiting, .sending, .refused].contains(state) }

    /// The line's name: the person's own file name, or the recording's
    /// readable title.
    var name: String { recording == true ? title : source_name }
}

/// Where it stands, in words: on its line, and said when it changes.
extension UploadItem {
    var explanation: String {
        switch state {
        case .sending:
            return String(localized: "Envoi en cours")
        case .waiting:
            switch reason {
            case "unreachable":
                return String(localized: "En attente : le serveur ne répond pas. L’envoi reprendra tout seul.")
            case "server":
                return String(localized: "En attente : le serveur a un problème. L’envoi reprendra tout seul.")
            default:
                return String(localized: "En attente d’envoi")
            }
        case .refused:
            switch reason {
            case "unauthorized":
                return String(localized: "En attente : la connexion a expiré.")
            case "dictation_only":
                return String(localized: "Refusé : votre clé ne permet que la dictée.")
            case "too_large":
                return String(localized: "Refusé : le fichier dépasse la taille acceptée par le serveur.")
            case "unreadable":
                return String(localized: "Illisible : la copie gardée sur ce Mac est abîmée. Supprimez-la, puis déposez le fichier de nouveau.")
            case "local":
                return String(localized: "En attente : ce Mac n’a plus la place d’écrire. Libérez de l’espace, puis réessayez.")
            default:
                return String(localized: "Le serveur n’a pas pu prendre ce fichier. L’envoi reprendra tout seul.")
            }
        case .transcribing:
            return Date().timeIntervalSince1970 - sent_at < 30 * 60
                ? String(localized: "Transcription en cours")
                : String(localized: "La transcription prend plus de temps que prévu. Elle continue sur le serveur.")
        case .ready:
            return String(localized: "Note prête")
        case .failed:
            switch reason {
            case "no_speech":
                return String(localized: "Pas de note : aucune parole dans cet enregistrement.")
            case "forgotten":
                return String(localized: "Le serveur ne retrouve plus cet envoi. Déposez le fichier de nouveau.")
            default:
                return String(localized: "Pas de note : le serveur n’a pas pu transcrire ce fichier. Vérifiez qu’il s’écoute bien, puis déposez-le de nouveau.")
            }
        }
    }
}

@MainActor
final class UploadQueue: ObservableObject {
    @Published private(set) var files: [UploadItem] = []
    @Published private(set) var inProgress = false
    @Published var error: String?
    /// The lines picked in the list: the menu bar acts on them too.
    @Published var selection = Set<UploadItem.ID>()

    var waiting: Int { files.filter(\.isWaiting).count }
    var selected: [UploadItem] { files.filter { selection.contains($0.id) } }
    /// A file is leaving: closing the window must not stop it.
    var isLeaving: Bool { inProgress && waiting > 0 }

    private static let initialDelay: TimeInterval = 60
    private static let maxDelay: TimeInterval = 30 * 60
    private let session: Session
    private var delay = UploadQueue.initialDelay
    private var nextSend = Date.distantPast
    private var followStart = Date.distantPast
    private var wakeup: Task<Void, Never>?
    /// What was last said of each file: once is enough.
    private var announced: [UploadItem.ID: String]?
    /// Something came in while a round was running: that round did not see it.
    private var again = false
    /// The outbox has one hand at a time.
    private let serialQueue = DispatchQueue(label: "dev.scribe.loculus-scribe.envoi", qos: .userInitiated)

    init(session: Session) {
        self.session = session
        session.onServerChange = { [weak self] in self?.serverChanged() }
        refresh()
    }

    /// Everything that waits tries now: something came in, the person asked,
    /// or signed in again.
    func retry() {
        delay = Self.initialDelay
        nextSend = .distantPast
        followStart = Date()
        guard !inProgress else {
            again = true
            return
        }
        wakeup?.cancel()
        Task { await poll() }
    }

    /// The audio is read and written whole: a long file must not freeze the
    /// screen.
    func keep(_ urls: [URL]) {
        let outbox = AppPaths.outbox
        Task {
            // Not the send's queue: an audio is safe even while another leaves.
            let errors = await Task.detached(priority: .userInitiated) {
                urls.compactMap { url -> String? in
                    if let refusal = Audio.refusal(url) { return refusal }
                    let title = url.deletingPathExtension().lastPathComponent
                    switch scribe_keep_audio(outbox, url.path, title) {
                    case 0: return nil
                    case 1: return String(localized: "« \(title) » est vide : ce n’est pas un audio.")
                    default: return String(localized: "« \(title) » n’a pas pu être lu ou copié. Vérifiez le fichier et la place sur le disque.")
                    }
                }
            }.value
            error = errors.isEmpty ? nil : errors.joined(separator: "\n")
            refresh()
            retry()
        }
    }

    func remove(_ file: UploadItem) {
        let outbox = AppPaths.outbox
        if scribe_outbox_remove(outbox, file.id) != 0 {
            error = String(localized: "« \(file.name) » n’a pas pu être retiré.")
        }
        refresh()
    }

    /// The server is left: only what waits stays, after the round under way.
    func leave() {
        wakeup?.cancel()
        let outbox = AppPaths.outbox
        Task {
            _ = await onQueue { scribe_outbox_leave(outbox) }
            refresh()
        }
    }

    /// Another server takes over: it knows nothing of what the first one took,
    /// and gets what still waits. Queued at once, ahead of any question to it.
    private func serverChanged() {
        wakeup?.cancel()
        let outbox = AppPaths.outbox
        serialQueue.async {
            _ = scribe_outbox_leave(outbox)
            Task { @MainActor in
                self.refresh()
                self.retry()
            }
        }
    }

    func open(_ file: UploadItem) {
        guard let note = file.note, let page = session.access?.page("/app/note/\(note)") else { return }
        NSWorkspace.shared.open(page)
    }

    func refresh() {
        let outbox = AppPaths.outbox
        let loadedItems = RustCore.readSync([UploadItem].self) { scribe_outbox_items(outbox) }
        #if DEBUG
        if let shownItems = Self.shownItems {
            files = shownItems
            return
        }
        #endif
        guard let loadedItems else { return }
        announce(loadedItems)
        if loadedItems != files {
            files = loadedItems
            selection.formIntersection(loadedItems.map(\.id))
        }
    }

    #if DEBUG
    /// The trial shows the states a healthy server never gives.
    private static let shownItems = ProcessInfo.processInfo.environment["SCRIBE_SHOWN_FILES"]
        .flatMap { try? JSONDecoder().decode([UploadItem].self, from: Data($0.utf8)) }
    #endif

    /// A note is ready, or a file needs the person: said once, never for what
    /// was already there at launch.
    private func announce(_ loadedItems: [UploadItem]) {
        let finishedItems = loadedItems.filter { [.ready, .failed, .refused].contains($0.state) }
        for file in finishedItems where announced != nil && announced?[file.id] != file.explanation {
            Announcer.say("\(file.name). \(file.explanation)")
        }
        var continuation = (announced ?? [:]).filter { old in loadedItems.contains { $0.id == old.key } }
        for file in finishedItems { continuation[file.id] = file.explanation }
        announced = continuation
    }

    /// One round: send what waits, then ask about what was sent.
    private func poll() async {
        guard !inProgress, !AppSettings.folderMode else { return }
        inProgress = true
        // The core says how much of a file went: read it while it goes.
        let watchTask = Task {
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(500))
                refresh()
            }
        }
        repeat {
            again = false
            refresh()
            if waiting > 0, Date() >= nextSend { await send() }
            if files.contains(where: { $0.state == .transcribing }) { await follow() }
        } while again
        watchTask.cancel()
        inProgress = false
        refresh()
        schedule()
        AppDelegate.leave()
    }

    private func send() async {
        if await session.ready() {
            await push()
            // Refused in spite of a good date: ask once for a new access.
            let denied = files.contains { $0.state == .refused && $0.reason == "unauthorized" }
            if denied, await session.ready(force: true) { await push() }
        }
        if waiting == 0 {
            delay = Self.initialDelay
        } else {
            nextSend = Date().addingTimeInterval(delay)
            delay = min(delay * 2, Self.maxDelay)
        }
    }

    private func push() async {
        guard let access = session.access else { return }
        let outbox = AppPaths.outbox
        _ = await onQueue { scribe_flush(outbox, access.server, access.bearer) }
        refresh()
    }

    private func follow() async {
        guard await session.ready(), let access = session.access else { return }
        let outbox = AppPaths.outbox
        _ = await onQueue { scribe_follow(outbox, access.server, access.bearer) }
        refresh()
    }

    /// Close looks while a note is about to come, wider ones after.
    private func schedule() {
        guard session.access != nil, !session.ended else { return }
        var delays: [TimeInterval] = []
        if waiting > 0 { delays.append(max(1, nextSend.timeIntervalSinceNow)) }
        if files.contains(where: { $0.state == .transcribing }) {
            delays.append(Date().timeIntervalSince(followStart) < 120 ? 3 : 20)
        }
        guard let seconds = delays.min() else { return }
        wakeup?.cancel()
        wakeup = Task { [weak self] in
            try? await Task.sleep(for: .seconds(seconds))
            guard !Task.isCancelled else { return }
            // A round of its own: the next one cancels this wait, not itself.
            Task { await self?.poll() }
        }
    }

    private func onQueue<T>(_ call: @escaping () -> T) async -> T {
        await withCheckedContinuation { continuation in
            serialQueue.async { continuation.resume(returning: call()) }
        }
    }
}

/// The main screen with a server.
struct ServerView: View {
    @EnvironmentObject private var session: Session
    @EnvironmentObject private var uploads: UploadQueue
    @State private var pendingDelete: [UploadItem] = []
    @State private var reconnectSheet = false
    @State private var failure: ConnectionFailure?
    @State private var connectionTask: Task<Void, Never>?

    var body: some View {
        Group {
            if audios.isEmpty {
                ChooseFileView(continuation: String(localized: "Scribe en fera une note écrite, que vous pourrez ouvrir ici dès qu’elle est prête."), isMainWindow: !session.ended) { choose() }
            } else {
                List(audios, selection: $uploads.selection) { file in
                    UploadRow(file: file, delete: { remove([file]) })
                }
                .contextMenu(forSelectionType: UploadItem.ID.self) { ids in
                    menu(uploads.files.filter { ids.contains($0.id) })
                } primaryAction: { ids in
                    uploads.files.filter { ids.contains($0.id) }.forEach(uploads.open)
                }
                .onDeleteCommand { remove(uploads.selected) }
            }
        }
        // The bar below the title, not above the words in the middle.
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .safeAreaInset(edge: .top, spacing: 0) {
            VStack(spacing: 0) {
                MeetingBanner()
                if session.ended { expired }
            }
        }
        .toolbar {
            if !audios.isEmpty {
                ToolbarItemGroup(placement: .primaryAction) {
                    Button("Choisir un fichier…", systemImage: "plus") { choose() }
                        .help("Choisir un fichier audio")
                }
            }
        }
        .modifier(DropTarget { uploads.keep($0) })
        .alert("Un fichier n’a pas été pris", isPresented: hasError) {
            Button("OK", role: .cancel) {}
        } message: {
            Text(uploads.error ?? "")
        }
        .confirmationDialog("Supprimer l’envoi ?", isPresented: deletePrompt, presenting: pendingDelete) { files in
            Button("Supprimer", role: .destructive) { files.forEach(uploads.remove) }
            Button("Annuler", role: .cancel) {}
        } message: { files in
            // A recording has no original elsewhere: removing it loses it,
            // and it must be said, not implied.
            if files.count == 1, files[0].recording == true {
                Text("« \(files[0].name) » n’existe pas ailleurs : il sera perdu. Le serveur ne l’a pas encore pris.")
            } else if files.count == 1 {
                Text("« \(files[0].name) » ne partira pas. Votre fichier d’origine n’est pas touché.")
            } else if files.contains(where: { $0.recording == true }) {
                Text("Ces envois ne partiront pas : \(files.count). Ceux enregistrés avec le micro n’existent pas ailleurs : ils seront perdus.")
            } else {
                Text("Ces fichiers ne partiront pas : \(files.count). Vos fichiers d’origine ne sont pas touchés.")
            }
        }
        .sheet(isPresented: $reconnectSheet) {
            OtherServerSheet(address: session.access?.server ?? "")
        }
        .onChange(of: session.ended) { _, ended in
            if !ended { uploads.retry() }
        }
        .onAppear { uploads.retry() }
    }

    /// The meetings have their own page.
    private var audios: [UploadItem] { uploads.files.filter { $0.recording != true } }

    /// The access ended: the only thing to do, above what waits.
    private var expired: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Label("La connexion a expiré. Vos fichiers sont conservés ici.", systemImage: "exclamationmark.triangle.fill")
                    .symbolRenderingMode(.multicolor)
                Spacer()
                if session.inProgress {
                    ProgressView().controlSize(.small)
                    Button("Annuler", role: .cancel) {
                        session.cancel()
                        connectionTask?.cancel()
                    }
                } else {
                    // Which server it was may be lost with the access.
                    if session.access == nil {
                        Button("Un autre serveur…") { reconnectSheet = true }
                    }
                    Button("Se reconnecter") { reconnect() }
                        .buttonStyle(.borderedProminent)
                }
            }
            if let failure { FailureLabel(text: failure.text(address)) }
        }
        .padding(12)
        .background(.bar)
    }

    private var address: String { session.access?.server ?? Session.defaultAddress }

    private func reconnect() {
        failure = nil
        if session.access?.byKey == true {
            reconnectSheet = true
        } else {
            connectionTask = Task { failure = await session.byBrowser(address) }
        }
    }

    @ViewBuilder
    private func menu(_ files: [UploadItem]) -> some View {
        if files.contains(where: { $0.note != nil }) {
            Button("Ouvrir la note") { files.forEach(uploads.open) }
        }
        if files.contains(where: \.isWaiting) {
            Button("Envoyer maintenant") { uploads.retry() }
                .disabled(uploads.inProgress)
            Button("Supprimer l’envoi…", role: .destructive) { remove(files) }
                .disabled(files.allSatisfy { $0.state == .sending })
        } else if !files.isEmpty {
            Button("Retirer de la liste") { remove(files) }
        }
    }

    /// What never left is asked about; the line of a sent one just goes.
    private func remove(_ files: [UploadItem]) {
        files.filter { !$0.isWaiting }.forEach(uploads.remove)
        pendingDelete = files.filter { $0.isWaiting && $0.state != .sending }
    }

    private func choose() {
        let audios = Audio.choose()
        if !audios.isEmpty { uploads.keep(audios) }
    }

    private var hasError: Binding<Bool> {
        Binding(get: { uploads.error != nil }, set: { if !$0 { uploads.error = nil } })
    }

    private var deletePrompt: Binding<Bool> {
        Binding(get: { !pendingDelete.isEmpty }, set: { if !$0 { pendingDelete = [] } })
    }
}

/// One audio: its name, where it stands, and what can be done about it.
struct UploadRow: View {
    let file: UploadItem
    let delete: () -> Void
    @EnvironmentObject private var session: Session
    @EnvironmentObject private var uploads: UploadQueue

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            icon
                .frame(width: 18)
            VStack(alignment: .leading, spacing: 3) {
                Text(file.name)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Text(file.explanation)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    // The server's own words, for who has to repair it.
                    .help(file.state == .failed ? file.detail : "")
                if file.state == .sending {
                    ProgressView(value: file.progress)
                        .accessibilityLabel("Envoi")
                }
            }
            Spacer(minLength: 8)
            action
        }
        .padding(.vertical, 4)
    }

    /// Words say the state; the symbol only helps the eye.
    @ViewBuilder
    private var icon: some View {
        switch file.state {
        case .sending, .transcribing:
            ProgressView().controlSize(.small).accessibilityHidden(true)
        case .waiting:
            Image(systemName: "clock").foregroundStyle(.secondary).accessibilityHidden(true)
        case .ready:
            Image(systemName: "checkmark.circle.fill").symbolRenderingMode(.multicolor).accessibilityHidden(true)
        case .refused, .failed:
            Image(systemName: "exclamationmark.triangle.fill").symbolRenderingMode(.multicolor).accessibilityHidden(true)
        }
    }

    @ViewBuilder
    private var action: some View {
        switch (file.state, file.reason) {
        case (.ready, _):
            Button("Ouvrir la note") { uploads.open(file) }
                .accessibilityLabel("Ouvrir la note de \(file.name)")
                .accessibilityIdentifier("ouvrir-la-note")
        case (.refused, "dictation_only"):
            if let page = session.access?.page("/voice") {
                Button("Modifier les droits de la clé") { NSWorkspace.shared.open(page) }
            }
        case (.refused, "too_large"), (.refused, "unreadable"):
            Button("Supprimer…", action: delete)
                .accessibilityLabel("Supprimer l’envoi de \(file.name)")
        case (.failed, _):
            Button("Retirer", action: delete)
                .accessibilityLabel("Retirer \(file.name) de la liste")
        case (.waiting, let reason) where !reason.isEmpty && !session.ended, (.refused, let reason) where !session.ended && reason != "unauthorized":
            Button("Réessayer") { uploads.retry() }
                .disabled(uploads.inProgress)
                .accessibilityLabel("Réessayer l’envoi de \(file.name)")
        default:
            EmptyView()
        }
    }
}
