// SPDX-License-Identifier: AGPL-3.0-only
// The first screen: where the notes will live. Three places, side by side,
// each saying where the notes and the audio go and who transcribes. The
// settings show the same three (Settings.swift).

import SwiftUI
import AppKit

struct Home: View {
    var body: some View {
        VStack(spacing: 0) {
            VStack(spacing: 6) {
                Image(nsImage: NSApplication.shared.applicationIconImage)
                    .resizable()
                    .frame(width: 72, height: 72)
                    .accessibilityHidden(true)
                Text("Loculus Scribe")
                    .font(.largeTitle.bold())
                Text("Transforme vos enregistrements audio en notes écrites.")
                    .font(.title3)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }
            .padding(.top, 20)
            .padding(.horizontal, 32)
            Form { PlacesView() }
                .formStyle(.grouped)
        }
        .frame(maxWidth: 640, maxHeight: .infinity)
    }
}

/// Where the notes live: a folder of this Mac, the person's Scribe server, or
/// another one. The place in use is marked; the others are one button away.
struct PlacesView: View {
    private enum Place { case mac, scribe, other }

    @EnvironmentObject private var session: Session
    @EnvironmentObject private var uploads: UploadQueue
    @AppStorage(AppSettings.done) private var done = false
    @AppStorage(AppSettings.folderOnlyKey) private var folderOnly = false
    @AppStorage(AppSettings.folderMarkdownKey) private var folder = ""
    @State private var error: ConnectionFailure?
    @State private var otherMethod = false
    @State private var replace = false
    @State private var connection: Task<Void, Never>?

    var body: some View {
        Section {
            line(.mac, "Sur ce Mac", "laptopcomputer") {
                Text("Vos notes et vos audios vont dans un dossier de votre choix. Ce Mac transcrit, rien n’est envoyé.")
                if used == .mac {
                    Text("Dossier : \(FileManager.default.displayName(atPath: folder))")
                        .help(folder)
                }
            } actions: {
                used == .mac
                    ? Button("Changer…") { chooseFolder() }
                    : Button("Choisir un dossier…") { chooseFolder() }
            }
            line(.scribe, "Mon serveur Scribe", "server.rack") {
                Text("L’audio part sur \(Session.name(Session.defaultAddress)), qui le transcrit. Vos notes y sont gardées.")
                if online {
                    Text("Terminez la connexion dans le navigateur.")
                }
                if let error {
                    FailureLabel(text: error.text(Session.defaultAddress), side: .leading)
                        .foregroundStyle(.primary)
                }
            } actions: {
                if online {
                    ProgressView().controlSize(.small)
                    Button("Annuler", role: .cancel) {
                        session.cancel()
                        connection?.cancel()
                    }
                } else if used != .scribe {
                    if signedIn == .scribe, !session.ended {
                        Button("Utiliser") { AppSettings.useServer() }
                    } else {
                        Button("Se connecter") {
                            if signedIn == .other { replace = true } else { signIn() }
                        }
                        .confirmationDialog("Changer de serveur ?", isPresented: $replace) {
                            Button("Se connecter") { signIn() }
                            Button("Annuler", role: .cancel) {}
                        } message: {
                            Text(ServerSwitch.details(session.access?.name ?? "", uploads.waiting))
                        }
                    }
                }
            }
            line(.other, "Un autre serveur", "network") {
                Text("L’audio part à l’adresse que vous indiquez. Ce serveur le transcrit et garde vos notes.")
                if signedIn == .other, let access = session.access {
                    Text("Adresse : \(access.name)")
                }
            } actions: {
                if signedIn == .other, used != .other, !session.ended {
                    Button("Utiliser") { AppSettings.useServer() }
                }
                signedIn == .other
                    ? Button("Changer…") { enterAddress() }
                    : Button("Saisir l’adresse…") { enterAddress() }
            }
        } header: {
            Text("Où garder vos notes ?")
        } footer: {
            if used != .scribe, used != .other, uploads.waiting > 0 {
                Text("Fichiers qui attendent un serveur : \(uploads.waiting). Ils partiront à la prochaine connexion.")
            }
        }
        .sheet(isPresented: $otherMethod) { OtherServerSheet(address: "") }
    }

    /// Where the audios go now; `nil` until the person has chosen.
    private var used: Place? {
        guard done else { return nil }
        return folderOnly ? .mac : signedIn
    }

    private var signedIn: Place? {
        session.access.map { $0.server == Session.defaultAddress ? .scribe : .other }
    }

    /// The browser is open for the first server, not for the sheet's.
    private var online: Bool { session.inProgress && !otherMethod }

    private func line(
        _ place: Place, _ title: LocalizedStringKey, _ icon: String,
        @ViewBuilder details: () -> some View, @ViewBuilder actions: () -> some View
    ) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: icon)
                .font(.title2)
                .foregroundStyle(.tint)
                .frame(width: 32)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    Text(title).font(.headline)
                    if used == place {
                        Label("Utilisé", systemImage: "checkmark.circle.fill")
                            .symbolRenderingMode(.multicolor)
                            .font(.callout)
                    }
                }
                VStack(alignment: .leading, spacing: 4, content: details)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 8)
            HStack(spacing: 8, content: actions)
                .fixedSize()
                .disabled(online && place != .scribe)
        }
        .padding(.vertical, 6)
    }

    private func chooseFolder() {
        error = nil
        if let chosen = Folder.choose() { AppSettings.useFolder(chosen) }
    }

    private func enterAddress() {
        error = nil
        otherMethod = true
    }

    private func signIn() {
        error = nil
        connection = Task {
            let before = session.completedSignIns
            error = await session.byBrowser(Session.defaultAddress)
            if session.completedSignIns != before { AppSettings.useServer() }
        }
    }
}

/// What becomes of the notes and of the waiting files with another server.
enum ServerSwitch {
    static func details(_ old: String, _ waiting: Int) -> String {
        waiting == 0
            ? String(localized: "Vos notes restent sur \(old). Les prochains fichiers iront sur le nouveau serveur.")
            : String(localized: "Vos notes restent sur \(old). Les fichiers en attente (\(waiting)) et les prochains iront sur le nouveau serveur.")
    }
}

/// A failure, in words and with a symbol: never by colour alone, and said to
/// who does not see it come.
struct FailureLabel: View {
    let text: String
    var side = Alignment.center

    var body: some View {
        Label(text, systemImage: "exclamationmark.triangle.fill")
            .symbolRenderingMode(.multicolor)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: 420, alignment: side)
            .onAppear { Announcer.say(text) }
    }
}

/// What changes on its own is said by VoiceOver too.
enum Announcer {
    static func say(_ text: String) {
        AccessibilityNotification.Announcement(text).post()
    }
}

/// Another server, or a key instead of the browser. An empty address asks for
/// one; a given one is signed in to again.
struct OtherServerSheet: View {
    private enum Field { case address, key }

    @EnvironmentObject private var session: Session
    @EnvironmentObject private var uploads: UploadQueue
    @Environment(\.dismiss) private var close
    @State private var address: String
    @State private var key = ""
    @FocusState private var field: Field?
    @State private var error: ConnectionFailure?
    @State private var connection: Task<Void, Never>?
    private let isNew: Bool

    init(address: String) {
        _adresse = State(initialValue: address)
        isNew = address.isEmpty
    }

    var body: some View {
        VStack(spacing: 0) {
            Form {
                Section {
                    TextField("Adresse du serveur", text: $address, prompt: Text(verbatim: "https://scribe.example.net"))
                        .textFieldStyle(.roundedBorder)
                        .focused($field, equals: .address)
                    // Bordered: an empty field must show where to type.
                    SecureField("Clé (facultative)", text: $key)
                        .textFieldStyle(.roundedBorder)
                        .focused($field, equals: .key)
                    if let error { FailureLabel(text: error.text(entry), side: .leading) }
                } header: {
                    isNew ? Text("Un autre serveur") : Text("Se reconnecter")
                } footer: {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Sans clé, la connexion se fait dans le navigateur. Avec une clé, choisissez « dictée et dépôt de notes » en la créant.")
                        if let old = session.access, isNew {
                            Text(ServerSwitch.details(old.name, uploads.waiting))
                        }
                        if let page = keysPage {
                            Link("Créer une clé sur \(page.host() ?? "")", destination: page)
                        }
                    }
                }
            }
            .formStyle(.grouped)
            .defaultFocus($field, isNew ? .address : .key)
            .disabled(session.inProgress)
            HStack {
                if session.inProgress {
                    ProgressView().controlSize(.small)
                    if key.isEmpty { Text("Terminez la connexion dans le navigateur.").foregroundStyle(.secondary) }
                }
                Spacer()
                Button("Annuler", role: .cancel) {
                    session.cancel()
                    connection?.cancel()
                    close()
                }
                    .keyboardShortcut(.cancelAction)
                Button("Se connecter") { signIn() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(entry.isEmpty || session.inProgress)
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 14)
        }
        .frame(width: 480)
        .fixedSize(horizontal: false, vertical: true)
    }

    private var entry: String {
        address.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var keysPage: URL? {
        let base = entry.contains("://") ? entry : "https://" + entry
        guard let url = URL(string: base), url.host()?.isEmpty == false else { return nil }
        return url.appending(path: "voice")
    }

    private func signIn() {
        error = nil
        connection = Task {
            let before = session.completedSignIns
            let trimmedKey = key.trimmingCharacters(in: .whitespacesAndNewlines)
            error = trimmedKey.isEmpty
                ? await session.byBrowser(entry)
                : await session.byKey(entry, trimmedKey)
            guard session.completedSignIns != before else { return }
            AppSettings.useServer()
            if error == nil { close() }
        }
    }
}
