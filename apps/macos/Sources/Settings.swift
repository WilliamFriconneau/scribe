// SPDX-License-Identifier: AGPL-3.0-only
// The settings window: where the notes live, then the server, what it says
// and what can be done with it.

import SwiftUI
import AppKit

/// The settings' two pages.
enum Page: String {
    case storage = "stockage", server = "serveur", iCloud

    static let selectedKey = "page-des-réglages"
}

struct SettingsView: View {
    @EnvironmentObject private var uploads: UploadQueue
    @AppStorage(Page.selectedKey) private var page = Page.storage

    var body: some View {
        TabView(selection: $page) {
            Tab("Stockage", systemImage: "externaldrive", value: Page.storage) {
                Form {
                    PlacesView()
                    LocalTranscription()
                }
                    .modifier(SettingsPageStyle())
            }
            Tab("Serveur", systemImage: "server.rack", value: Page.server) {
                ServerPage()
                    .modifier(SettingsPageStyle())
            }
            Tab("iCloud", systemImage: "icloud", value: Page.iCloud) {
                ICloudPage()
                    .modifier(SettingsPageStyle())
            }
        }
        .frame(width: 600)
        .background(OnScreenKeeper())
        .onAppear { uploads.refresh() }
    }
}

/// Without a server, the audio and the model that reads it.
private struct LocalTranscription: View {
    @EnvironmentObject private var model: Model
    @AppStorage(Preferences.keepKey) private var keep = false
    @AppStorage(AppSettings.folderOnlyKey) private var folderOnly = false

    var body: some View {
        if folderOnly {
            Section {
                Toggle("Garder l’audio après la transcription", isOn: $keep)
                LabeledContent("Transcription sur ce Mac") { ModelStateView() }
            } footer: {
                if model.state != .ready {
                    Text("Pour transcrire sur ce Mac, Scribe télécharge une fois son modèle de reconnaissance de la parole : \(Model.size), depuis Hugging Face. Vos audios restent sur ce Mac.")
                }
            }
        }
    }
}

/// As tall as what it holds, never a scroll for a few lines; on a small screen,
/// no taller than the screen leaves, and then it scrolls.
private struct SettingsPageStyle: ViewModifier {
    func body(content: Content) -> some View {
        // The title bar and the tabs take their own height above the page.
        let available = NSScreen.main?.visibleFrame.height ?? 800
        HeightLimit(limit: available - 100) {
            content.formStyle(.grouped)
        }
        .fixedSize(horizontal: false, vertical: true)
    }
}

private struct HeightLimit: Layout {
    let limit: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let desired = subviews[0].sizeThatFits(ProposedViewSize(width: proposal.width, height: nil))
        return CGSize(width: desired.width, height: min(desired.height, limit))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews[0].place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
    }
}

/// The window grows downwards from one page to a taller one: it goes up when
/// it would end under the Dock.
private struct OnScreenKeeper: NSViewRepresentable {
    final class ScreenView: NSView {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            NotificationCenter.default.removeObserver(self)
            guard let window else { return }
            NotificationCenter.default.addObserver(
                self, selector: #selector(keepOnScreen), name: NSWindow.didResizeNotification, object: window)
            keepOnScreen()
        }

        @objc private func keepOnScreen() {
            // After the resize in hand, not inside it.
            DispatchQueue.main.async { [weak self] in
                guard let window = self?.window, let available = window.screen?.visibleFrame else { return }
                var frame = window.frame
                guard frame.minY < available.minY else { return }
                // Too tall for both: the title bar stays in reach.
                frame.origin.y = min(available.minY, available.maxY - frame.height)
                window.setFrame(frame, display: true)
            }
        }
    }

    func makeNSView(context: Context) -> ScreenView { ScreenView() }
    func updateNSView(_ view: ScreenView, context: Context) {}
}

/// The server at hand: who, in what state, what waits, and the way out.
private struct ServerPage: View {
    @EnvironmentObject private var session: Session
    @EnvironmentObject private var uploads: UploadQueue
    @Environment(\.openWindow) private var openWindow
    @AppStorage(Page.selectedKey) private var page = Page.storage
    @AppStorage(AppSettings.folderOnlyKey) private var folderOnly = false
    @State private var confirmSignOut = false
    @State private var withKey = false
    @State private var failure: ConnectionFailure?
    @State private var connectionTask: Task<Void, Never>?

    var body: some View {
        Form {
            if let access = session.access {
                identity(access)
                pendingUploads
                links(access)
                signOutSection(access)
            } else {
                Section {
                    LabeledContent("Aucun serveur connecté") {
                        Button("Choisir un serveur…") { page = .storage }
                    }
                } footer: {
                    if uploads.waiting > 0 {
                        Text("Fichiers qui attendent un serveur : \(uploads.waiting). Ils partiront à la prochaine connexion.")
                    }
                }
            }
        }
        .task(id: session.completedSignIns) { await session.check() }
        .sheet(isPresented: $withKey) { OtherServerSheet(address: session.access?.server ?? "") }
    }

    private func identity(_ access: Access) -> some View {
        Section {
            LabeledContent("Adresse") {
                Text(access.name).textSelection(.enabled)
            }
            if let account = session.account {
                LabeledContent("Compte") {
                    Text(account).textSelection(.enabled)
                }
            }
            LabeledContent("Accès") {
                access.byKey ? Text("Avec une clé") : Text("Par le navigateur")
            }
            LabeledContent("Connexion") {
                status
            }
            if let failureReason { FailureLabel(text: failureReason, side: .leading) }
        } footer: {
            if folderOnly {
                Text("Vos notes vont dans un dossier de ce Mac : ce serveur n’est pas utilisé en ce moment.")
            }
        }
    }

    /// What the server answered, never a guess; and the one thing to do.
    @ViewBuilder
    private var status: some View {
        if session.inProgress, !withKey {
            ProgressView().controlSize(.small)
            Text("Terminez la connexion dans le navigateur.")
            Button("Annuler", role: .cancel) {
                session.cancel()
                connectionTask?.cancel()
            }
        } else if session.ended {
            Label("Expirée", systemImage: "exclamationmark.triangle.fill")
                .symbolRenderingMode(.multicolor)
            Button("Se reconnecter") { reconnect() }
        } else {
            switch session.connectionState {
            case .unknown, .checking:
                ProgressView().controlSize(.small)
                Text("Vérification…")
            case .good:
                Label("Connecté", systemImage: "checkmark.circle.fill")
                    .symbolRenderingMode(.multicolor)
            case .failure:
                Label("Interrompue", systemImage: "exclamationmark.triangle.fill")
                    .symbolRenderingMode(.multicolor)
                Button("Réessayer") { Task { await session.check() } }
            }
        }
    }

    private var failureReason: String? {
        let address = session.access?.server ?? ""
        if let failure { return failure.text(address) }
        if !session.ended, case .failure(let failure) = session.connectionState { return failure.text(address) }
        return nil
    }

    private var pendingUploads: some View {
        Section {
            LabeledContent("Envois en attente") {
                Text(uploads.waiting, format: .number)
                if uploads.waiting > 0, !folderOnly {
                    Button("Envoyer maintenant") { uploads.retry() }
                        .disabled(uploads.inProgress || session.ended)
                }
            }
        }
    }

    private func links(_ access: Access) -> some View {
        Section {
            LabeledContent("Vos notes") {
                Button("Ouvrir Scribe dans le navigateur") { open(access.page("/app")) }
            }
            LabeledContent("Clés d’accès") {
                Button("Gérer les clés…") { open(access.page("/voice")) }
            }
        }
    }

    private func signOutSection(_ access: Access) -> some View {
        Section {
            HStack {
                Button("Changer de serveur…") { page = .storage }
                Spacer()
                Button("Se déconnecter…") { confirmSignOut = true }
                    .confirmationDialog("Se déconnecter de \(access.name) ?", isPresented: $confirmSignOut) {
                        Button("Se déconnecter") { signOut() }
                        Button("Annuler", role: .cancel) {}
                    } message: {
                        uploads.waiting == 0
                            ? Text("Vos notes restent sur le serveur.")
                            : Text("Vos notes restent sur le serveur. Les fichiers en attente (\(uploads.waiting)) restent sur ce Mac et partiront à la prochaine connexion.")
                    }
            }
        }
    }

    private func open(_ page: URL?) {
        if let page { NSWorkspace.shared.open(page) }
    }

    private func signOut() {
        failure = nil
        session.signOut()
        uploads.leave()
        // A folder in use stays in use.
        guard !folderOnly else { return }
        AppSettings.reset()
        openWindow(id: "principale")
    }

    private func reconnect() {
        failure = nil
        guard let access = session.access else { return }
        if access.byKey {
            withKey = true
        } else {
            connectionTask = Task { failure = await session.byBrowser(access.server) }
        }
    }
}
