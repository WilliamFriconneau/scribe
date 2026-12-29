// SPDX-License-Identifier: AGPL-3.0-only
// Who the app is on the server: signed in by the browser, or with a key. The
// access lives in the Keychain, and the Rust core decides everything about
// it; Swift opens the browser and keeps what comes back.

import SwiftUI
import AuthenticationServices

/// What lets the app in, as the core gave it: kept whole, only the address
/// and what is said to the server are read.
struct Access {
    let text: String
    let server: String
    let bearer: String
    /// A key, not a sign-in by the browser.
    let byKey: Bool

    init?(text: String) {
        struct StoredAccess: Decodable {
            let server: String
            let bearer: String
            let refresh: String?
        }
        guard let parsed = try? JSONDecoder().decode(StoredAccess.self, from: Data(text.utf8)) else { return nil }
        self.text = text
        server = parsed.server
        bearer = parsed.bearer
        byKey = parsed.refresh == nil
    }

    /// The server as a person names it: without `https://`.
    var name: String {
        guard let url = URL(string: server), let host = url.host() else { return server }
        return url.port.map { "\(host):\($0)" } ?? host
    }

    func page(_ path: String) -> URL? {
        URL(string: server + path)
    }
}

/// Why it did not work, and what to do about it.
enum ConnectionFailure: Equatable {
    case code(String)
    case keychain
    case browser

    func text(_ server: String) -> String {
        let name = server.replacing(#/^https?:///#, with: "")
        switch self {
        case .keychain:
            return String(localized: "Le trousseau du Mac n’a pas pu garder la connexion. Déverrouillez-le, puis réessayez.")
        case .browser:
            return String(localized: "La page de connexion n’a pas pu s’ouvrir. Vérifiez votre navigateur par défaut, puis réessayez.")
        case .code(let code):
            switch code {
            case "address":
                return String(localized: "Cette adresse n’est pas valable : elle doit commencer par https://.")
            case "unreachable":
                return String(localized: "\(name) ne répond pas. Vérifiez votre connexion à Internet, puis réessayez.")
            case "not_scribe":
                return String(localized: "\(name) répond, mais ce n’est pas un serveur Scribe. Vérifiez l’adresse.")
            case "denied":
                return String(localized: "L’accès a été refusé dans le navigateur. Réessayez et choisissez « Autoriser ».")
            case "no_deposit":
                return String(localized: "Il manque le droit d’ajouter des notes. Réessayez et laissez cette case cochée.")
            case "key":
                return String(localized: "Cette clé n’est pas reconnue. Copiez-la de nouveau, ou créez-en une autre.")
            case "dictation_only":
                return String(localized: "Cette clé ne permet que la dictée. Donnez-lui aussi le droit de déposer des notes, ou créez-en une autre.")
            case "server":
                return String(localized: "\(name) a un problème. Réessayez dans quelques minutes.")
            default:
                return String(localized: "La connexion n’a pas abouti. Réessayez.")
            }
        }
    }
}

@MainActor
final class Session: ObservableObject {
    /// Where signing in goes: the service, unless another way is chosen.
    static let defaultAddress: String = {
        let service = "https://scribe.loculus.dev"
        guard let saved = UserDefaults.standard.string(forKey: "serveur-par-defaut") else { return service }
        let withoutSlash = saved.hasSuffix("/") ? String(saved.dropLast()) : saved
        return withoutSlash == "https://arcula.loculus.dev" ? service : saved
    }()
    private static let scheme = "dev.scribe.loculus-scribe"
    private static let callback = "dev.scribe.loculus-scribe:/connexion"

    /// What the server said when it was last asked: only an answer makes it
    /// good, never the mere fact of holding an access.
    enum ConnectionStatus: Equatable {
        case unknown, checking, good
        case failure(ConnectionFailure)
    }

    /// An address as a person says it: without `https://`.
    static func name(_ address: String) -> String {
        address.replacing(#/^https?:///#, with: "")
    }

    @Published private(set) var access: Access?
    /// The server ended the access: the person has to sign in again. What
    /// waits stays.
    @Published private(set) var ended = false
    @Published private(set) var inProgress = false
    @Published private(set) var connectionState = ConnectionStatus.unknown
    /// The account the access is for, once the server said it.
    @Published private(set) var account: String?
    /// How many sign-ins came to their end: closing the page is not one.
    private(set) var completedSignIns = 0
    /// Another server takes the place of the one at hand: what was sent there
    /// is no longer followed.
    var onServerChange: (() -> Void)?
    /// Which sign-in is under way: the answer to one given up is not kept.
    private var attempt = 0
    private var browser: BrowserSession?
    private var renewal: Task<Bool, Never>?
    private var attemptCount = 0

    init() {
        access = Keychain.read().map(Self.movedAccess).flatMap(Access.init)
        // Everything was set, and the Keychain lost it: say so, do not start over.
        ended = access == nil && UserDefaults.standard.bool(forKey: AppSettings.done) && !AppSettings.folderMode
    }

    /// The service changed its address: the access goes with it, and nobody
    /// signs in again. It works even when the Keychain does not take it now:
    /// the next launch tries once more.
    private static func movedAccess(_ text: String) -> String {
        guard let fresh = RustCore.readSync(ResponsePayload.self, { scribe_access_moved(text) })?.access else { return text }
        _ = Keychain.store(fresh)
        return fresh
    }

    /// Signs in on the server's own page. `nil` when it worked, or when the
    /// person closed the page: that is an answer too.
    func byBrowser(_ server: String) async -> ConnectionFailure? {
        struct StartPayload: Decodable {
            let url: String?
            let pending: String?
            let error: String?
        }
        let myAttempt = begin()
        defer { finish(myAttempt) }
        let callback = Self.callback
        guard let start = await RustCore.read(StartPayload.self, { scribe_sign_in_start(server, callback) }) else {
            return .code("")
        }
        guard let page = start.url.flatMap({ URL(string: $0) }), let request = start.pending else {
            return .code(start.error ?? "")
        }
        guard myAttempt == attempt else { return nil }
        let response: URL
        do {
            let opened = BrowserSession()
            browser = opened
            response = try await opened.open(page, Self.scheme)
        } catch let err as ASWebAuthenticationSessionError where err.code == .canceledLogin {
            return nil
        } catch {
            return myAttempt == attempt ? .browser : nil
        }
        guard myAttempt == attempt else { return nil }
        let address = response.absoluteString
        return keep(await RustCore.read(ResponsePayload.self) { scribe_sign_in_finish(request, address) }, myAttempt)
    }

    func byKey(_ server: String, _ key: String) async -> ConnectionFailure? {
        let myAttempt = begin()
        defer { finish(myAttempt) }
        return keep(await RustCore.read(ResponsePayload.self) { scribe_key_access(server, key) }, myAttempt)
    }

    /// The person gives up: whatever still comes back is not kept.
    func cancel() {
        attempt += 1
        inProgress = false
        browser?.close()
        browser = nil
    }

    private func begin() -> Int {
        attempt += 1
        inProgress = true
        return attempt
    }

    private func finish(_ myAttempt: Int) {
        if myAttempt == attempt { inProgress = false }
    }

    /// Before anything is sent: an access about to end is renewed. False when
    /// nothing can be sent now; `finie` says whether it is for good.
    /// One at a time: a renewal ends the access before it, so two at once would
    /// sign the person out.
    func ready(force: Bool = false) async -> Bool {
        let before = access?.text
        while let other = renewal { _ = await other.value }
        // The one just waited for brought the new access.
        if force, access?.text != before { return access != nil && !ended }
        let task = Task {
            defer { renewal = nil }
            return await renew(force)
        }
        renewal = task
        return await task.value
    }

    private func renew(_ force: Bool) async -> Bool {
        guard let old = access, !ended else { return false }
        let text = old.text
        guard let response = await RustCore.read(ResponsePayload.self, { scribe_access_renew(text, force ? 1 : 0) }) else {
            return false
        }
        // The person left, or came back, meanwhile: this answer is not theirs.
        guard access?.text == text else { return false }
        if response.access != nil {
            // The Keychain may refuse: the new access still works until the
            // app closes, and the old one is already over.
            _ = keep(response)
            return true
        }
        if response.error == "ended" { ended = true }
        return response.error == nil
    }

    /// Asks the server whether it still lets the app in, and for whom.
    func check() async {
        guard access != nil, !ended else { return }
        attemptCount += 1
        let thisAttempt = attemptCount
        connectionState = .checking
        _ = await ready()
        var parsed = await fetchAccount()
        // Refused in spite of a good date: ask once for a new access.
        if parsed?.error == "key", await ready(force: true) { parsed = await fetchAccount() }
        guard thisAttempt == attemptCount else { return }
        if let name = parsed?.account {
            account = name
            connectionState = .good
        } else {
            connectionState = .failure(.code(parsed?.error ?? ""))
        }
    }

    private struct AccountPayload: Decodable {
        let account: String?
        let error: String?
    }

    private func fetchAccount() async -> AccountPayload? {
        guard let text = access?.text else { return nil }
        return await RustCore.read(AccountPayload.self) { scribe_account(text) }
    }

    private func forgetResponse() {
        attemptCount += 1
        connectionState = .unknown
        account = nil
    }

    func signOut() {
        guard let text = access?.text else { return }
        Keychain.clear()
        access = nil
        ended = false
        forgetResponse()
        Task.detached { scribe_sign_out(text) }
    }

    private struct ResponsePayload: Decodable {
        let access: String?
        let error: String?
    }

    /// What a sign-in brought, unless it was given up meanwhile.
    private func keep(_ response: ResponsePayload?, _ myAttempt: Int) -> ConnectionFailure? {
        guard myAttempt == attempt else {
            if let text = response?.access { Task.detached { scribe_sign_out(text) } }
            return nil
        }
        let old = access
        let failure = keep(response)
        // Nothing new came: the access at hand stays as it was.
        guard let fresh = access, fresh.text == response?.access else { return failure }
        completedSignIns += 1
        forgetResponse()
        if let old, old.text != fresh.text {
            // Its own server ends it: nothing is left open behind. A key is
            // the person's, and stays.
            if !old.byKey { Task.detached { scribe_sign_out(old.text) } }
            if old.server != fresh.server { onServerChange?() }
        }
        return failure
    }

    private func keep(_ response: ResponsePayload?) -> ConnectionFailure? {
        guard let text = response?.access, let fresh = Access(text: text) else {
            return .code(response?.error ?? "")
        }
        let saved = Keychain.store(text)
        // A first access that the Keychain refuses is not one; a renewed one
        // replaces an access the server just ended.
        guard saved || access != nil else {
            Task.detached { scribe_sign_out(text) }
            return .keychain
        }
        access = fresh
        ended = false
        return saved ? nil : .keychain
    }
}

/// The system's sign-in window. SwiftUI's own way opens it too, but leaves it
/// there when the person gives up in the app.
@MainActor
private final class BrowserSession: NSObject, ASWebAuthenticationPresentationContextProviding {
    private var window: ASWebAuthenticationSession?
    private var continuation: CheckedContinuation<URL, Error>?

    func open(_ page: URL, _ scheme: String) async throws -> URL {
        try await withCheckedThrowingContinuation { continuation in
            self.continuation = continuation
            let window = ASWebAuthenticationSession(url: page, callback: .customScheme(scheme)) { @Sendable url, err in
                Task { @MainActor in self.answer(url, err) }
            }
            window.presentationContextProvider = self
            self.window = window
            if !window.start() { answer(nil, nil) }
        }
    }

    func close() {
        window?.cancel()
        answer(nil, ASWebAuthenticationSessionError(.canceledLogin))
    }

    /// Once only: the system may answer too after `fermer`.
    private func answer(_ url: URL?, _ err: Error?) {
        if let url {
            continuation?.resume(returning: url)
        } else {
            continuation?.resume(throwing: err ?? ASWebAuthenticationSessionError(.presentationContextInvalid))
        }
        continuation = nil
        window = nil
    }

    func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        NSApp.keyWindow ?? NSApp.mainWindow ?? NSApp.windows.first ?? ASPresentationAnchor()
    }
}

/// The core's calls that answer a text: off the main thread, read, and given
/// back.
enum RustCore {
    static func read<T: Decodable>(_ type: T.Type, _ call: @escaping () -> UnsafeMutablePointer<CChar>?) async -> T? {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async { continuation.resume(returning: readSync(type, call)) }
        }
    }

    static func readSync<T: Decodable>(_ type: T.Type, _ call: () -> UnsafeMutablePointer<CChar>?) -> T? {
        guard let text = call() else { return nil }
        defer { scribe_text_free(text) }
        return try? JSONDecoder().decode(type, from: Data(String(cString: text).utf8))
    }
}

/// The access, in the Keychain: never in a file. Every status the Keychain
/// reports is checked: what did not land is not kept.
enum Keychain {
    private static let query: [String: Any] = [
        kSecClass as String: kSecClassGenericPassword,
        kSecAttrService as String: "Loculus Scribe",
        kSecAttrAccount as String: "connexion",
    ]

    static func store(_ access: String) -> Bool {
        let value = [kSecValueData as String: Data(access.utf8)]
        let status = SecItemUpdate(query as CFDictionary, value as CFDictionary)
        guard status == errSecItemNotFound else { return status == errSecSuccess }
        return SecItemAdd(query.merging(value) { $1 } as CFDictionary, nil) == errSecSuccess
    }

    static func read() -> String? {
        var result: AnyObject?
        let lookup = query.merging([kSecReturnData as String: true]) { $1 }
        guard SecItemCopyMatching(lookup as CFDictionary, &result) == errSecSuccess,
              let data = result as? Data else { return nil }
        return String(data: data, encoding: .utf8)
    }

    static func clear() {
        SecItemDelete(query as CFDictionary)
    }
}
