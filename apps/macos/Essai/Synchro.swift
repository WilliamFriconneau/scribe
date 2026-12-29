// SPDX-License-Identifier: AGPL-3.0-only
// Another Mac chose for the meetings: this one follows, asks before it
// protects less, and can go back. The other Mac's file is written by essai.sh.

import XCTest

final class Synchronisation: Essai {
    func testSynchroFrançaisClair() throws { try synchro() }
    func testSynchroAnglaisSombre() throws { try synchro(anglais: true, sombre: true) }

    private func synchro(anglais: Bool = false, sombre: Bool = false) throws {
        try lancer(anglais: anglais, sombre: sombre)
        app.launchEnvironment["SCRIBE_ICLOUD"] = try variable("SCRIBE_FOLDERS") + "/icloud-" + suffixe
        try entrerAvecLaClé()
        relancer()
        réglages("iCloud", "iCloud")
        let garder = bouton("Laisser comme c’est", "Keep This Mac As Is")
        attendre(garder)
        attendre(texte(mot("enregistre les appels automatiquement", "records calls automatically")))
        // The settings window still draws its tab change for a moment.
        Thread.sleep(forTimeInterval: 1)
        capture("s1-a-confirmer", garder)
        cliquer(garder)
        let restaurer = bouton("Restaurer…", "Restore…")
        attendre(restaurer)
        XCTAssertFalse(garder.exists)
        capture("s2-a-jour", restaurer)
        cliquer(restaurer)
        let annuler = bouton("Annuler", "Cancel")
        attendre(annuler)
        capture("s3-restaurer", annuler, seul: app.sheets.firstMatch)
        cliquer(annuler)
    }
}
