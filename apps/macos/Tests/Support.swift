// SPDX-License-Identifier: AGPL-3.0-only
// What the trials share: the app in a language and an appearance, the words
// on its buttons, the system's panels, and the screens to keep.

import AppKit
import XCTest

@MainActor
class Trial: XCTestCase {
    private(set) var app: XCUIApplication!
    private var english = false
    private(set) var suffix = ""

    override func setUp() async throws {
        continueAfterFailure = false
    }

    func variable(_ name: String) throws -> String {
        try XCTUnwrap(ProcessInfo.processInfo.environment[name])
    }

    func launch(english: Bool = false, dark: Bool = false) throws {
        self.english = english
        suffix = (english ? "en" : "fr") + (dark ? "-dark" : "-light")
        app = XCUIApplication()
        if app.state != .notRunning { app.terminate() }
        // Each trial starts as a first launch, whatever the one before left:
        // including a window state saved while the window was closed.
        resetApplication()
        app.launchArguments = [
            "-AppleLanguages", english ? "(en)" : "(fr)",
            "-AppleLocale", english ? "en_US" : "fr_FR",
            "-appearance", dark ? "dark" : "light",
            "-serveur-par-defaut", try variable("SCRIBE_BASE"),
            "-ApplePersistenceIgnoreState", "YES",
        ]
        // The next launches of the same trial keep what this one leaves.
        let usualArguments = app.launchArguments
        app.launchArguments.append(contentsOf: ["-as-new", "YES"])
        app.launch()
        app.launchArguments = usualArguments
        denyMicrophone()
    }

    /// The app's saved state and preferences belong to the trials: the last
    /// one may have closed its window and left a state without one.
    private func resetApplication() {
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
    func openAnotherServer() throws -> XCUIElement {
        let other = button("Saisir l’adresse…", "Enter Address…")
        waitFor(other)
        click(other)
        let key = app.secureTextFields.firstMatch
        waitFor(key)
        write(app.sheets.textFields.firstMatch, try variable("SCRIBE_BASE"))
        return key
    }

    /// Signs in with the key, up to the main screen.
    func signInWithKey() throws {
        write(try openAnotherServer(), try variable("SCRIBE_KEY"))
        app.typeKey(.return, modifierFlags: [])
        waitFor(button("Choisir un fichier…", "Choose File…"))
    }

    /// The app again, with something added for this launch only; `service`
    /// when it must know its real address, not the trial's.
    func relaunch(_ arguments: [String] = [], showing files: String? = nil, service: Bool = false) {
        app.terminate()
        let usualArguments = app.launchArguments
        if service, let index = app.launchArguments.firstIndex(of: "-serveur-par-defaut") {
            app.launchArguments.removeSubrange(index...(index + 1))
        }
        app.launchArguments += arguments
        app.launchEnvironment["SCRIBE_SHOWN_FILES"] = files
        app.launch()
        app.launchArguments = usualArguments
        app.launchEnvironment["SCRIBE_SHOWN_FILES"] = nil
    }

    /// From now on, a voice in place of the microphone and of the call
    /// (`refused`: the microphone the person said no to).
    func fake(_ mode: String = "1", voice: String? = nil, model: String? = nil) {
        app.launchEnvironment["SCRIBE_FAKE_MIC"] = mode
        app.launchEnvironment["SCRIBE_FAKE_VOICE"] = voice
        app.launchEnvironment["SCRIBE_FAKE_MODEL"] = model
        app.launchEnvironment["SCRIBE_FAKE_CALL"] = Self.pasteboard
        holds(nil)
    }

    private static let pasteboard = "dev.scribe.trial.call"

    /// The app that holds the microphone, by its identifier.
    func holds(_ identifier: String?) {
        let pasteboard = NSPasteboard(name: .init(Self.pasteboard))
        pasteboard.clearContents()
        pasteboard.setString(identifier ?? "", forType: .string)
    }

    /// The whole screen: the menu bar's own menu is in no window.
    func captureScreen(_ name: String) {
        usleep(600_000)
        let image = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        image.name = "\(suffix)-\(name)"
        image.lifetime = .keepAlways
        add(image)
    }

    func word(_ french: String, _ englishWord: String) -> String {
        english ? englishWord : french
    }

    /// In a window or its sheets: the Touch Bar repeats some buttons, and those
    /// cannot be clicked.
    func button(_ french: String, _ englishWord: String) -> XCUIElement {
        app.windows.buttons[word(french, englishWord)].firstMatch
    }

    func waitFor(_ element: XCUIElement, _ seconds: TimeInterval = 20, _ line: UInt = #line) {
        if !element.waitForExistence(timeout: seconds),
           !(denyMicrophone() && element.waitForExistence(timeout: seconds))
        {
            capture("failure")
            XCTFail("missing: \(element)", line: line)
        }
    }

    private static let denialLabels = [
        "Don’t Allow", "Don't Allow", "Ne pas autoriser", "Refuser",
    ]

    /// macOS may ask for the microphone while the app only reads back its
    /// own recordings, and the question covers the app. It is refused, never
    /// granted: the trials use a pretend microphone. The question can come
    /// from the system process, or as an alert of the app itself.
    @discardableResult
    func denyMicrophone() -> Bool {
        let system = XCUIApplication(bundleIdentifier: "com.apple.UserNotificationCenter")
        let question = system.buttons.matching(
            NSPredicate(format: "label IN %@ OR title IN %@",
                        Self.denialLabels, Self.denialLabels)
        ).firstMatch
        if question.waitForExistence(timeout: 2) {
            close(question)
            return true
        }
        for label in Self.denialLabels {
            let inApp = app.alerts.buttons[label]
            if inApp.exists {
                inApp.click()
                return true
            }
        }
        return false
    }

    /// A click on the question fails when the desktop widgets are under it:
    /// trial.sh closes it, and the click stays for a run without that script.
    func close(_ question: XCUIElement) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString("scribe-trial:close-question", forType: .string)
        let limit = Date().addingTimeInterval(10)
        while question.exists, Date() < limit { usleep(500_000) }
        if question.exists { question.click() }
    }

    func text(_ piece: String) -> XCUIElement {
        app.staticTexts.matching(
            NSPredicate(format: "value CONTAINS %@ OR label CONTAINS %@", piece, piece)
        ).firstMatch
    }

    /// A sheet takes a moment to come down. Clicked before, its field sends the
    /// trial after whatever else is on the desk, widgets included; and the
    /// system may show its passwords over a field: the keys go to the app.
    func write(_ field: XCUIElement, _ value: String) {
        click(field)
        app.typeKey("a", modifierFlags: .command)
        app.typeText(value)
    }

    /// Once what holds it, a sheet or a window, has finished coming up.
    func click(_ element: XCUIElement) {
        waitFor(element)
        let limit = Date().addingTimeInterval(5)
        while !element.isHittable, Date() < limit { usleep(100_000) }
        if !element.isHittable { denyMicrophone() }
        usleep(400_000)
        element.click()
    }

    /// The settings, on one of their pages.
    func settings(_ french: String, _ englishWord: String) {
        app.typeKey(",", modifierFlags: .command)
        let page = button(french, englishWord)
        click(page)
    }

    /// The system's own panel, by the keyboard: go to a path, then accept.
    func choosePath(_ path: String) {
        waitFor(app.dialogs.firstMatch, 10)
        app.typeKey("g", modifierFlags: [.command, .shift])
        sleep(2)
        app.typeText(path)
        sleep(1)
        app.typeKey(.return, modifierFlags: [])
        sleep(2)
        app.typeKey(.return, modifierFlags: [])
        // The panel now and then loses that Return on the test machine.
        sleep(3)
        if app.dialogs["open-panel"].exists {
            app.typeKey(.return, modifierFlags: [])
        }
    }

    /// The window that shows `element`, or the front one; `only` for a sheet.
    /// larger than its window.
    func capture(_ name: String, _ element: XCUIElement? = nil, only: XCUIElement? = nil) {
        var window = app.windows.firstMatch
        if let element {
            for candidate in app.windows.allElementsBoundByIndex
            where candidate.frame.contains(CGPoint(x: element.frame.midX, y: element.frame.midY)) {
                window = candidate
                break
            }
        }
        if let only, only.exists { window = only }
        // A window that just came has not finished to appear.
        usleep(600_000)
        let image = XCTAttachment(screenshot: window.exists ? window.screenshot() : XCUIScreen.main.screenshot())
        image.name = "\(suffix)-\(name)"
        image.lifetime = .keepAlways
        add(image)
    }
}
