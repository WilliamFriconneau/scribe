// SPDX-License-Identifier: AGPL-3.0-only
// The app without a server: a folder is chosen, an audio becomes a note in
// it, and the note is still listed at the next launch. `trial.sh` then checks
// the files themselves.

import XCTest

final class NoServer: Trial {
    func testFrenchLight() throws { try flow(upToServer: true) }
    func testFrenchDark() throws { try flow(dark: true) }
    func testEnglishLight() throws { try flow(english: true) }
    func testEnglishDark() throws { try flow(english: true, dark: true) }

    private func flow(english: Bool = false, dark: Bool = false, upToServer: Bool = false) throws {
        try launch(english: english, dark: dark)
        let folder = button("Choisir un dossier…", "Choose Folder…")
        waitFor(folder)
        click(folder)
        // One folder per trial: `trial.sh` looks into each.
        choosePath(try variable("SCRIBE_FOLDERS") + "/\(suffix)/My notes")

        // An empty folder says what to do.
        let choose = button("Choisir un fichier…", "Choose File…")
        waitFor(choose)
        capture("d1-empty-folder")
        click(choose)
        choosePath(try variable("SCRIBE_AUDIO"))
        waitFor(text("meeting"))
        capture("d2-folder-note")

        settings("Serveur", "Server")
        let chooseServer = button("Choisir un serveur…", "Choose Server…")
        waitFor(chooseServer)
        capture("d3-settings-no-server", chooseServer)
        click(chooseServer)
        let signIn = button("Se connecter", "Sign In")
        waitFor(signIn)
        capture("d4-settings-folder", signIn)

        // Nothing was remembered but the folder: the list comes back from it.
        app.terminate()
        app.launch()
        waitFor(text("meeting"))

        // A new install pointed at a folder that already holds notes lists them.
        app.terminate()
        try launch(english: english, dark: dark)
        waitFor(folder)
        click(folder)
        choosePath(try variable("SCRIBE_FOLDERS") + "/\(suffix)/My notes")
        let note = text("reunion")
        waitFor(note)
        // In the tree is not enough: the person must see it.
        XCTAssertTrue(note.isHittable, "the note is not on screen")
        capture("d5-folder-already-filled", note)

        guard upToServer else { return }
        // To a server, from the settings: the window follows, and the folder
        // is one button away.
        settings("Stockage", "Storage")
        try signInWithKey()
        waitFor(button("Choisir un dossier…", "Choose Folder…"))
    }
}
