// SPDX-License-Identifier: AGPL-3.0-only
// Another Mac chose for the meetings: this one follows, asks before it
// protects less, and can go back. The other Mac's file is written by trial.sh.

import XCTest

final class Sync: Trial {
    func testSyncFrenchLight() throws { try syncFlow() }
    func testSyncEnglishDark() throws { try syncFlow(english: true, dark: true) }

    private func syncFlow(english: Bool = false, dark: Bool = false) throws {
        try launch(english: english, dark: dark)
        app.launchEnvironment["SCRIBE_ICLOUD"] = try variable("SCRIBE_FOLDERS") + "/icloud-" + suffix
        try signInWithKey()
        relaunch()
        settings("iCloud", "iCloud")
        let keep = button("Laisser comme c’est", "Keep This Mac As Is")
        waitFor(keep)
        waitFor(text(word("enregistre les appels automatiquement", "records calls automatically")))
        // The settings window still draws its tab change for a moment.
        Thread.sleep(forTimeInterval: 1)
        capture("s1-to-confirm", keep)
        click(keep)
        let restore = button("Restaurer…", "Restore…")
        waitFor(restore)
        XCTAssertFalse(keep.exists)
        capture("s2-up-to-date", restore)
        click(restore)
        let cancel = button("Annuler", "Cancel")
        waitFor(cancel)
        capture("s3-restore", cancel, only: app.sheets.firstMatch)
        click(cancel)
    }
}
