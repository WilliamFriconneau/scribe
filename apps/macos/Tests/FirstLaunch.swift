// SPDX-License-Identifier: AGPL-3.0-only
// The app as anyone meets it: first launch, signing in, one audio followed
// to its note, the settings, and out again. It talks to a Scribe server that
// runs on the same machine (crates/bridge/examples/trial_server.rs); `trial.sh`
// starts it, then checks that the note is there.

import XCTest

final class FirstLaunch: Trial {
    func testFrenchLight() throws { try flow(byBrowser: true) }
    func testFrenchDark() throws { try flow(dark: true) }
    func testEnglishLight() throws { try flow(english: true) }
    func testEnglishDark() throws { try flow(english: true, dark: true) }

    private func flow(english: Bool = false, dark: Bool = false, byBrowser: Bool = false) throws {
        try launch(english: english, dark: dark)

        // First launch: what it is for, and one thing to do.
        let signIn = button("Se connecter", "Sign In")
        waitFor(signIn)
        capture("1-first-launch")

        // A wrong key is said, and does not open the app.
        let key = try openAnotherServer()
        capture("1a-another-server", key, only: app.sheets.firstMatch)
        write(key, "wrong-key")
        app.typeKey(.return, modifierFlags: [])
        waitFor(text(word("n’est pas reconnue", "is not recognized")))
        capture("2-sign-in-refused")

        if byBrowser {
            click(button("Annuler", "Cancel"))
            waitFor(signIn)
            click(signIn)
            let cancel = button("Annuler", "Cancel")
            waitFor(cancel)
            capture("2a-sign-in-pending")
            try allowInSafari()
        } else {
            write(key, try variable("SCRIBE_KEY"))
            app.typeKey(.return, modifierFlags: [])
        }
        // The main screen takes its place at once, without a restart.
        let choose = button("Choisir un fichier…", "Choose File…")
        if byBrowser, !choose.waitForExistence(timeout: 30) {
            keepScreen("browser-return", XCUIApplication(bundleIdentifier: "com.apple.Safari"))
        }
        waitFor(choose)
        capture("4-main-screen")

        // The audio leaves on its own, and is followed to its note.
        click(choose)
        choosePath(try variable("SCRIBE_AUDIO"))
        waitFor(text(word("Envoi en cours", "Sending")))
        capture("5-upload-in-progress")
        waitFor(text(word("Transcription en cours", "Transcribing")), 60)
        capture("6-transcribing")
        waitFor(app.windows.buttons["ouvrir-la-note"].firstMatch, 60)
        XCTAssertTrue(text("meeting.wav").exists)
        capture("7-note-ready")

        // The settings show the same three places, then what the server says.
        settings("Stockage", "Storage")
        let elsewhere = button("Choisir un dossier…", "Choose Folder…")
        waitFor(elsewhere)
        XCTAssertTrue(text(word("Utilisé", "In Use")).exists)
        capture("8-settings-storage", elsewhere)
        settings("Serveur", "Server")
        let quitApp = button("Se déconnecter…", "Sign Out…")
        waitFor(quitApp)
        waitFor(text(try variable("SCRIBE_LOGIN")))
        XCTAssertTrue(app.windows.buttons[word("Ouvrir Scribe dans le navigateur", "Open Scribe in Browser")].exists)
        capture("8a-settings-server", quitApp)

        // The next launch opens on the main screen, with its list.
        app.terminate()
        app.launch()
        waitFor(text("meeting.wav"))

        // Out: the first screen comes back.
        settings("Serveur", "Server")
        waitFor(quitApp)
        click(quitApp)
        let confirm = button("Se déconnecter", "Sign Out")
        waitFor(confirm)
        capture("9-sign-out", confirm, only: app.sheets.firstMatch)
        click(confirm)
        waitFor(signIn)
    }

    /// The server's own page, in the window the system opens for it.
    private func allowInSafari() throws {
        // The system asks first, in its own process and its own language.
        let system = XCUIApplication(bundleIdentifier: "com.apple.UserNotificationCenter")
        let accept = system.buttons.matching(NSPredicate(format: "title IN %@ OR label IN %@", ["Continuer", "Continue"], ["Continuer", "Continue"])).firstMatch
        if !accept.waitForExistence(timeout: 30) {
            keepScreen("system-request", system)
            XCTFail("the system did not ask for consent")
        }
        accept.click()

        let Safari = XCUIApplication(bundleIdentifier: "com.apple.Safari")
        let page = Safari.webViews.firstMatch
        let passwordField = page.secureTextFields.firstMatch
        if !passwordField.waitForExistence(timeout: 60) {
            keepScreen("safari-sign-in", Safari)
            XCTFail("the sign-in page did not open")
        }
        // The field is known before the page is drawn.
        sleep(2)
        let connection = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        connection.name = "2b-browser"
        connection.lifetime = .keepAlways
        add(connection)
        let account = page.textFields.firstMatch
        account.click()
        account.typeText(try variable("SCRIBE_LOGIN"))
        passwordField.click()
        passwordField.typeText(try variable("SCRIBE_PASSWORD"))
        passwordField.typeKey(.return, modifierFlags: [])
        // Safari may offer to keep the password.
        let decline = Safari.windows.buttons.matching(NSPredicate(format: "title IN %@", ["Not Now", "Never for This Website", "Plus tard"])).firstMatch
        if decline.waitForExistence(timeout: 5) { decline.click() }
        let allow = page.buttons.matching(NSPredicate(format: "label IN %@ OR title IN %@", ["Autoriser", "Allow"], ["Autoriser", "Allow"])).firstMatch
        if !allow.waitForExistence(timeout: 30) {
            keepScreen("safari-authorization", Safari)
            XCTFail("the authorization page did not open")
        }
        keepScreen("safari-authorization-open", Safari)
        allow.click()
    }

    private func keepScreen(_ name: String, _ app: XCUIApplication) {
        let image = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        image.name = name
        image.lifetime = .keepAlways
        add(image)
        let tree = XCTAttachment(string: app.debugDescription)
        tree.name = name + "-tree"
        tree.lifetime = .keepAlways
        add(tree)
    }
}
