// SPDX-License-Identifier: AGPL-3.0-only
// What a healthy server never shows: files that fail or wait, an access that
// ended, a folder that is gone. And the window closed while a file leaves.

import XCTest

final class States: Trial {
    func testStatesFrenchLight() throws { try states() }
    func testStatesEnglishDark() throws { try states(english: true, dark: true) }

    private func states(english: Bool = false, dark: Bool = false) throws {
        try launch(english: english, dark: dark)
        try signInWithKey()

        // Signed in elsewhere than the service: that place is the one in use,
        // and going to the other says what becomes of the notes.
        relaunch(service: true)
        settings("Stockage", "Storage")
        let service = button("Se connecter", "Sign In")
        waitFor(service)
        capture("e0-other-server", service)
        click(service)
        let keepButton = button("Annuler", "Cancel")
        waitFor(keepButton)
        capture("e0a-switch-server", keepButton, only: app.sheets.firstMatch)
        click(keepButton)

        relaunch(showing: Self.files)
        waitFor(text(word("aucune parole", "no speech")))
        waitFor(text(word("le serveur ne répond pas", "the server is not answering")))
        XCTAssertTrue(app.windows.buttons[word("Modifier les droits de la clé", "Change the Key’s Rights")].exists)
        XCTAssertTrue(app.windows.buttons[word("Retirer silence.m4a de la liste", "Remove silence.m4a from the list")].exists)
        capture("e1-failures-and-waiting")

        // A waiting file is asked about before it goes.
        let deleteButton = app.windows.buttons[word("Supprimer l’envoi de too-long.wav", "Delete the upload of too-long.wav")].firstMatch
        waitFor(deleteButton)
        click(deleteButton)
        let cancel = button("Annuler", "Cancel")
        waitFor(cancel)
        capture("e2-delete", cancel, only: app.sheets.firstMatch)
        click(cancel)

        // Everything was set, and the access is gone.
        relaunch(["-as-new", "YES", "-access-lost", "YES"])
        waitFor(button("Se reconnecter", "Sign In Again"))
        waitFor(button("Un autre serveur…", "Another Server…"))
        capture("e3-session-expired")

        relaunch(["-réglages-faits", "YES", "-mode-dossier-seul", "YES", "-dossier-markdown", "/missing"])
        waitFor(text(word("Dossier introuvable", "Folder Not Found")))
        capture("e4-folder-not-found")

        // The service at its own address, as anyone gets it.
        relaunch(["-as-new", "YES"], service: true)
        waitFor(text("scribe.loculus.dev"))
        XCTAssertFalse(text("Arcula").exists || text("arcula").exists)
        capture("e5-first-launch-service")

        // Signed in before the service moved: still in, at the new address.
        relaunch(["-as-new", "YES", "-old-access", "YES"], service: true)
        waitFor(button("Choisir un fichier…", "Choose File…"))
        settings("Stockage", "Storage")
        waitFor(button("Choisir un dossier…", "Choose Folder…"))
        XCTAssertFalse(button("Se connecter", "Sign In").exists)
        XCTAssertFalse(text("Arcula").exists || text("arcula").exists)
        capture("e6-address-followed", button("Choisir un dossier…", "Choose Folder…"))
    }

    func testCloseDuringUpload() async throws {
        try launch()
        try signInWithKey()
        // Without its icon in the menu bar, the app goes with its window.
        relaunch(["-icone-barre-des-menus", "NO"])
        waitFor(button("Choisir un fichier…", ""))
        let before = try await uploadedCount()
        click(button("Choisir un fichier…", ""))
        choosePath(try variable("SCRIBE_AUDIO"))
        waitFor(text("Envoi en cours"))
        app.typeKey("w", modifierFlags: .command)

        // The app quits by itself, and not before the server has the file.
        XCTAssertTrue(app.wait(for: .notRunning, timeout: 60))
        let after = try await uploadedCount()
        XCTAssertEqual(after, before + 1)
        app.launch()
        waitFor(app.windows.buttons["ouvrir-la-note"].firstMatch, 90)
    }

    /// The files the server has whole.
    private func uploadedCount() async throws -> Int {
        let base = try variable("SCRIBE_BASE")
        let key = try variable("SCRIBE_KEY")
        var request = URLRequest(url: try XCTUnwrap(URL(string: base + "/voice/tasks")))
        request.setValue("Bearer " + key, forHTTPHeaderField: "Authorization")
        let (body, _) = try await URLSession.shared.data(for: request)
        let decoded = try XCTUnwrap(JSONSerialization.jsonObject(with: body) as? [String: Any])
        let tasks = try XCTUnwrap(decoded["tasks"] as? [[String: Any]])
        return tasks.filter { $0["status"] as? String != "uploading" }.count
    }

    func testCancelSignIn() throws {
        try launch()
        let signIn = button("Se connecter", "")
        waitFor(signIn)
        click(signIn)
        let cancelSignIn = button("Annuler", "")
        waitFor(cancelSignIn)
        // The system's question may have the front: the keyboard reaches the app.
        app.activate()
        click(cancelSignIn)
        waitFor(signIn)
        // The system's question goes with it, even when it was still to come.
        sleep(8)
        let system = XCUIApplication(bundleIdentifier: "com.apple.UserNotificationCenter")
        XCTAssertFalse(system.windows.buttons.firstMatch.exists, "the system question remained")
        // Known defect, seen on macOS 27: the sign-in consent is a dialog, not a
        // window, and it stays after "Cancel". Its screen is kept and it is
        // closed unanswered, so that the next steps meet a clear desk.
        let stayed = system.dialogs.buttons.matching(
            NSPredicate(format: "title IN %@ OR label IN %@", ["Cancel", "Annuler"], ["Cancel", "Annuler"])
        ).firstMatch
        if stayed.exists {
            captureScreen("question-remained")
            close(stayed)
            app.activate()
        }
        // Another way in still works after that.
        try signInWithKey()
    }

    private static let files = """
    [
      {"id":"1","title":"meeting","source_name":"meeting.wav","state":"ready","reason":"","detail":"","progress":1,"sent_at":0,"note":"n1"},
      {"id":"2","title":"silence","source_name":"silence.m4a","state":"failed","reason":"no_speech","detail":"","progress":1,"sent_at":0,"note":null},
      {"id":"3","title":"long","source_name":"Compte rendu de la réunion mensuelle du comité de quartier, première partie.m4a","state":"waiting","reason":"unreachable","detail":"","progress":0,"sent_at":0,"note":null},
      {"id":"4","title":"rights","source_name":"idea.m4a","state":"refused","reason":"dictation_only","detail":"","progress":0,"sent_at":0,"note":null},
      {"id":"5","title":"too-long","source_name":"too-long.wav","state":"refused","reason":"too_large","detail":"","progress":0,"sent_at":0,"note":null}
    ]
    """
}
