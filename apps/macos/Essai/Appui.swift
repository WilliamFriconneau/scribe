// SPDX-License-Identifier: AGPL-3.0-only
// What the trials share: the app in a language and an appearance, the words
// on its buttons, the system's panels, and the screens to keep.

import AppKit
import ApplicationServices
import CoreGraphics
import XCTest

@MainActor
class Essai: XCTestCase {
    private(set) var app: XCUIApplication!
    private var anglais = false
    private(set) var suffixe = ""

    override func setUp() async throws {
        continueAfterFailure = false
    }

    func variable(_ nom: String) throws -> String {
        try XCTUnwrap(ProcessInfo.processInfo.environment[nom])
    }

    func lancer(anglais: Bool = false, sombre: Bool = false) throws {
        self.anglais = anglais
        suffixe = (anglais ? "en" : "fr") + (sombre ? "-sombre" : "-clair")
        app = XCUIApplication()
        if app.state != .notRunning { app.terminate() }
        // Each trial starts as a first launch, whatever the one before left:
        // including a window state saved while the window was closed.
        remettreLApplicationANeuf()
        app.launchArguments = [
            "-AppleLanguages", anglais ? "(en)" : "(fr)",
            "-AppleLocale", anglais ? "en_US" : "fr_FR",
            "-apparence", sombre ? "sombre" : "clair",
            "-serveur-par-defaut", try variable("SCRIBE_BASE"),
            "-ApplePersistenceIgnoreState", "YES",
        ]
        // The next launches of the same trial keep what this one leaves.
        let habituels = app.launchArguments
        app.launchArguments.append(contentsOf: ["-comme-neuve", "YES"])
        app.launch()
        app.launchArguments = habituels
        refuserLeMicro()
    }

    /// The app's saved state and preferences belong to the trials: the last
    /// one may have closed its window and left a state without one.
    private func remettreLApplicationANeuf() {
        let home = FileManager.default.homeDirectoryForCurrentUser
        let savedState = home.appendingPathComponent(
            "Library/Saved Application State/dev.scribe.loculus-scribe.savedState",
            isDirectory: true
        )
        try? FileManager.default.removeItem(at: savedState)
        let defaults = Process()
        defaults.executableURL = URL(fileURLWithPath: "/usr/bin/defaults")
        defaults.arguments = ["delete", "dev.scribe.loculus-scribe"]
        defaults.standardOutput = FileHandle.nullDevice
        defaults.standardError = FileHandle.nullDevice
        do {
            try defaults.run()
            defaults.waitUntilExit()
        } catch {}
    }

    /// The sheet for another server, with the trial's address in it; its key
    /// is still to type.
    func ouvrirUnAutreServeur() throws -> XCUIElement {
        let autre = bouton("Saisir l’adresse…", "Enter Address…")
        attendre(autre)
        cliquer(autre)
        let clé = app.secureTextFields.firstMatch
        attendre(clé)
        écrire(app.sheets.textFields.firstMatch, try variable("SCRIBE_BASE"))
        return clé
    }

    /// Signs in with the key, up to the main screen.
    func entrerAvecLaClé() throws {
        écrire(try ouvrirUnAutreServeur(), try variable("SCRIBE_KEY"))
        app.typeKey(.return, modifierFlags: [])
        attendre(bouton("Choisir un fichier…", "Choose File…"))
    }

    /// The app again, with something added for this launch only; `service`
    /// when it must know its real address, not the trial's.
    func relancer(_ arguments: [String] = [], montrer fichiers: String? = nil, service: Bool = false) {
        app.terminate()
        let habituels = app.launchArguments
        if service, let rang = app.launchArguments.firstIndex(of: "-serveur-par-defaut") {
            app.launchArguments.removeSubrange(rang...(rang + 1))
        }
        app.launchArguments += arguments
        app.launchEnvironment["SCRIBE_FICHIERS_MONTRES"] = fichiers
        app.launch()
        app.launchArguments = habituels
        app.launchEnvironment["SCRIBE_FICHIERS_MONTRES"] = nil
    }

    /// From now on, `voix` in place of the microphone and of the call
    /// (`refus`: the microphone the person said no to).
    func factice(_ mode: String = "1", voix: String? = nil, modèle: String? = nil) {
        app.launchEnvironment["SCRIBE_FAKE_MIC"] = mode
        app.launchEnvironment["SCRIBE_FAKE_VOICE"] = voix
        app.launchEnvironment["SCRIBE_FAKE_MODEL"] = modèle
        app.launchEnvironment["SCRIBE_FAKE_CALL"] = Self.tableau
        tient(nil)
    }

    private static let tableau = "dev.scribe.essai.appel"

    /// The app that holds the microphone, by its identifier.
    func tient(_ identifiant: String?) {
        let tableau = NSPasteboard(name: .init(Self.tableau))
        tableau.clearContents()
        tableau.setString(identifiant ?? "", forType: .string)
    }

    /// The whole screen: the menu bar's own menu is in no window.
    func captureÉcran(_ nom: String) {
        usleep(600_000)
        let image = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        image.name = "\(suffixe)-\(nom)"
        image.lifetime = .keepAlways
        add(image)
    }

    func mot(_ français: String, _ anglaisMot: String) -> String {
        anglais ? anglaisMot : français
    }

    /// In a window or its sheets: the Touch Bar repeats some buttons, and those
    /// cannot be clicked.
    func bouton(_ français: String, _ anglaisMot: String) -> XCUIElement {
        app.windows.buttons[mot(français, anglaisMot)].firstMatch
    }

    func attendre(_ élément: XCUIElement, _ secondes: TimeInterval = 20, _ ligne: UInt = #line) {
        if !élément.waitForExistence(timeout: secondes),
           !(refuserLeMicro() && élément.waitForExistence(timeout: secondes))
        {
            journaliserLesFenetres()
            capture("echec")
            XCTFail("absent : \(élément)", line: ligne)
        }
    }

    private static let refusDeLaDemande = [
        "Don’t Allow", "Don't Allow", "Ne pas autoriser", "Refuser",
    ]

    /// Every window on screen with its owner, to name the process that
    /// shows a question the trial did not recognise.
    private func journaliserLesFenetres() {
        var lignes: [String] = []
        if let liste = CGWindowListCopyWindowInfo(
            [.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID
        ) as? [[String: Any]] {
            for fenetre in liste {
                let nom = fenetre[kCGWindowOwnerName as String] as? String ?? "?"
                let pid = fenetre[kCGWindowOwnerPID as String] as? pid_t ?? 0
                let couche = fenetre[kCGWindowLayer as String] as? Int ?? 0
                let titre = fenetre[kCGWindowName as String] as? String ?? ""
                let paquet = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier ?? "?"
                lignes.append("\(nom) | \(paquet) | pid \(pid) | couche \(couche) | \(titre)")
            }
        } else {
            lignes.append("aucune fenêtre visible lisible")
        }
        let pièce = XCTAttachment(string: lignes.joined(separator: "\n"))
        pièce.name = "fenetres-visibles"
        pièce.lifetime = .keepAlways
        add(pièce)
    }

    /// The button of a permission alert that refuses, found through the
    /// accessibility tree of the process that owns the alert window. XCUITest
    /// can attach its application lookup to the notification widgets instead.
    private func refuserParAccessibilite() -> Bool {
        guard let liste = CGWindowListCopyWindowInfo(
            [.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID
        ) as? [[String: Any]] else { return false }
        var pids = Set<pid_t>()
        for fenetre in liste {
            let nom = fenetre[kCGWindowOwnerName as String] as? String ?? ""
            let pid = fenetre[kCGWindowOwnerPID as String] as? pid_t ?? 0
            let paquet = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier ?? ""
            let noms = (nom + " " + paquet).lowercased()
            if noms.contains("usernotification") || noms.contains("tccd") || noms.contains("securityagent") {
                pids.insert(pid)
            }
        }
        for pid in pids {
            let application = AXUIElementCreateApplication(pid)
            if let bouton = boutonDeRefus(application, profondeur: 0) {
                if AXUIElementPerformAction(bouton, kAXPressAction as CFString) == .success {
                    return true
                }
            }
        }
        return false
    }

    private func attribut(_ element: AXUIElement, _ nom: String) -> CFTypeRef? {
        var valeur: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, nom as CFString, &valeur) == .success else { return nil }
        return valeur
    }

    private func boutonDeRefus(_ element: AXUIElement, profondeur: Int) -> AXUIElement? {
        if profondeur > 14 { return nil }
        let role = attribut(element, kAXRoleAttribute as String) as? String ?? ""
        if role == (kAXButtonRole as String) {
            let titres = [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute].compactMap {
                attribut(element, $0 as String) as? String
            }
            if titres.contains(where: { Self.refusDeLaDemande.contains($0) }) {
                return element
            }
        }
        let enfants = attribut(element, kAXChildrenAttribute as String) as? [AXUIElement] ?? []
        for enfant in enfants {
            if let trouvé = boutonDeRefus(enfant, profondeur: profondeur + 1) { return trouvé }
        }
        return nil
    }

    /// macOS may ask for the microphone while the app only reads back its
    /// own recordings, and the question covers the app. It is refused, never
    /// granted: the trials use a pretend microphone. The question can come
    /// from the system process, or as an alert of the app itself.
    @discardableResult
    func refuserLeMicro() -> Bool {
        if refuserParAccessibilite() { return true }
        for libellé in Self.refusDeLaDemande {
            let dansApplication = app.alerts.buttons[libellé]
            if dansApplication.exists {
                dansApplication.click()
                return true
            }
        }
        return false
    }

    func texte(_ morceau: String) -> XCUIElement {
        app.staticTexts.matching(
            NSPredicate(format: "value CONTAINS %@ OR label CONTAINS %@", morceau, morceau)
        ).firstMatch
    }

    /// A sheet takes a moment to come down. Clicked before, its field sends the
    /// trial after whatever else is on the desk, widgets included; and the
    /// system may show its passwords over a field: the keys go to the app.
    func écrire(_ champ: XCUIElement, _ valeur: String) {
        cliquer(champ)
        app.typeKey("a", modifierFlags: .command)
        app.typeText(valeur)
    }

    /// Once what holds it, a sheet or a window, has finished coming up.
    func cliquer(_ élément: XCUIElement) {
        attendre(élément)
        let limite = Date().addingTimeInterval(5)
        while !élément.isHittable, Date() < limite { usleep(100_000) }
        if !élément.isHittable { refuserLeMicro() }
        usleep(400_000)
        élément.click()
    }

    /// The settings, on one of their pages.
    func réglages(_ français: String, _ anglaisMot: String) {
        app.typeKey(",", modifierFlags: .command)
        let page = bouton(français, anglaisMot)
        cliquer(page)
    }

    /// The system's own panel, by the keyboard: go to a path, then accept.
    func désigner(_ chemin: String) {
        attendre(app.dialogs.firstMatch, 10)
        app.typeKey("g", modifierFlags: [.command, .shift])
        sleep(2)
        app.typeText(chemin)
        sleep(1)
        app.typeKey(.return, modifierFlags: [])
        sleep(2)
        app.typeKey(.return, modifierFlags: [])
    }

    /// The window that shows `élément`, or the front one; `seul` for a sheet
    /// larger than its window.
    func capture(_ nom: String, _ élément: XCUIElement? = nil, seul: XCUIElement? = nil) {
        var fenêtre = app.windows.firstMatch
        if let élément {
            for candidate in app.windows.allElementsBoundByIndex
            where candidate.frame.contains(CGPoint(x: élément.frame.midX, y: élément.frame.midY)) {
                fenêtre = candidate
                break
            }
        }
        if let seul, seul.exists { fenêtre = seul }
        // A window that just came has not finished to appear.
        usleep(600_000)
        let image = XCTAttachment(screenshot: fenêtre.exists ? fenêtre.screenshot() : XCUIScreen.main.screenshot())
        image.name = "\(suffixe)-\(nom)"
        image.lifetime = .keepAlways
        add(image)
    }
}
