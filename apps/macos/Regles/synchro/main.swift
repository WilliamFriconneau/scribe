// SPDX-License-Identifier: AGPL-3.0-only
// The shared settings, tried with two pretend Macs on one folder:
// swiftc Sources/Synchro.swift Regles/synchro/main.swift -o /tmp/synchro && /tmp/synchro

import Foundation

var échecs = 0
func vérifier(_ vrai: Bool, _ quoi: String, _ ligne: Int = #line) {
    if !vrai { échecs += 1 }
    print("\(vrai ? "ok   " : "FAIL ") \(quoi)\(vrai ? "" : " (line \(ligne))")")
}

let safari = Partage.appIgnorée + "Safari", teams = Partage.appIgnorée + "Teams"
let proposer = "proposer-les-appels", auto = Partage.automatique, garder = Partage.garder
let défauts = [proposer: true, auto: false, garder: false, safari: true, teams: false]

struct Mac {
    var valeurs = défauts
    var connus: [String: Choix] = [:]
    var attente: [String: Choix] = [:]

    mutating func synchro(_ lieu: DossierPartagé, _ quand: Double) throws {
        let bilan = try lieu.synchroniser(valeurs, connus: connus, défauts: défauts, à: quand)
        connus = bilan.connus
        attente = bilan.àConfirmer
        valeurs.merge(bilan.àAppliquer) { $1 }
    }
}

func neuf() -> DossierPartagé {
    DossierPartagé(dossier: FileManager.default.temporaryDirectory.appendingPathComponent("synchro-\(UUID().uuidString)"))
}
let jour = 1_800_000_000.0

do {
    let lieu = neuf()
    var a = Mac(), b = Mac()
    a.valeurs[proposer] = false
    a.valeurs[safari] = false
    try a.synchro(lieu, jour)
    try b.synchro(lieu, jour + 10)
    vérifier(b.valeurs[proposer] == false && b.valeurs[safari] == false, "a change on one side shows up on the other")

    b.valeurs[proposer] = true
    try b.synchro(lieu, jour + 20)
    try a.synchro(lieu, jour + 30)
    vérifier(a.valeurs[proposer] == true, "and the other way round")

    var réinstallé = Mac()
    try réinstallé.synchro(lieu, jour + 40)
    vérifier(réinstallé.valeurs == a.valeurs, "after a reinstall, the settings come back")
    try a.synchro(lieu, jour + 50)
    vérifier(a.valeurs[safari] == false, "an app watched again is not ignored again")
}
do {
    let lieu = neuf()
    var a = Mac(), b = Mac()
    try a.synchro(lieu, jour)
    try b.synchro(lieu, jour)
    a.valeurs[proposer] = false
    a.valeurs[teams] = true
    try a.synchro(lieu, jour + 10)
    // Both changed the same choice before hearing of each other: the latest wins.
    b.valeurs[proposer] = false
    b.valeurs[proposer] = true
    b.valeurs[teams] = false
    try b.synchro(lieu, jour + 20)
    vérifier(b.valeurs[teams] == true, "conflict: item by item, what did not change here comes from the other")
    b.valeurs[teams] = false
    try b.synchro(lieu, jour + 30)
    try a.synchro(lieu, jour + 40)
    vérifier(a.valeurs[teams] == false, "the latest wins")
    vérifier(lieu.avant()?.réglages[teams]?.oui == true, "the previous copy is kept")

    let retour = Partage.restaurer(lieu.avant()!, connus: a.connus, à: jour + 50)
    a.connus = retour.connus
    a.valeurs.merge(retour.àAppliquer) { $1 }
    vérifier(a.valeurs[teams] == true, "restore brings back the earlier choice")
    try a.synchro(lieu, jour + 60)
    try b.synchro(lieu, jour + 70)
    vérifier(b.valeurs[teams] == true, "and the other Mac receives it")
}
do {
    let lieu = neuf()
    var a = Mac(), b = Mac()
    try b.synchro(lieu, jour)
    a.valeurs[auto] = true
    a.valeurs[garder] = true
    try a.synchro(lieu, jour + 10)
    try b.synchro(lieu, jour + 20)
    vérifier(b.valeurs[auto] == false && b.valeurs[garder] == false, "nothing less protective without a yes here")
    vérifier(b.attente.keys.sorted() == [auto, garder], "both wait for confirmation")
    try b.synchro(lieu, jour + 30)
    vérifier(b.attente.count == 2 && b.valeurs[auto] == false, "still waiting at the next pass")
    // Yes to one, no to the other.
    b.connus[auto] = b.attente[auto]!
    b.valeurs[auto] = true
    b.connus = Partage.refuser(garder, b.attente[garder]!, connus: b.connus, à: jour + 40)
    try b.synchro(lieu, jour + 40)
    vérifier(b.attente.isEmpty && b.valeurs[auto] == true && b.valeurs[garder] == false, "one yes, one no: each applied")
    try a.synchro(lieu, jour + 50)
    vérifier(a.valeurs[garder] == false && a.attente.isEmpty, "the refusal, more protective, applies elsewhere without asking")

    // With unasked recording on, watching one more app asks first.
    a.valeurs[safari] = false
    try a.synchro(lieu, jour + 60)
    try b.synchro(lieu, jour + 70)
    vérifier(b.valeurs[safari] == true && b.attente[safari] != nil, "one more app under automatic recording: to confirm")
}
do {
    let lieu = neuf()
    var a = Mac()
    a.valeurs[proposer] = false
    try a.synchro(lieu, jour)
    try Data("{ not json".utf8).write(to: lieu.fichier)
    let avant = a.valeurs
    try a.synchro(lieu, jour + 10)
    vérifier(a.valeurs == avant, "damaged file: the settings here do not move")
    vérifier((try? String(contentsOf: lieu.abîmé, encoding: .utf8)) == "{ not json", "damaged file: set aside")
    var b = Mac()
    try b.synchro(lieu, jour + 20)
    vérifier(b.valeurs[proposer] == false, "then rewritten clean")

    let récent = #"{"version":2,"settings":{}}"#
    try Data(récent.utf8).write(to: lieu.fichier)
    do {
        try a.synchro(lieu, jour + 30)
        vérifier(false, "newer version refused")
    } catch {
        vérifier(error as? DossierPartagé.Panne == .plusRécent, "newer version refused")
    }
    vérifier((try? String(contentsOf: lieu.fichier, encoding: .utf8)) == récent, "and left untouched")

    try FileManager.default.removeItem(at: lieu.fichier)
    try Data().write(to: lieu.dossier.appendingPathComponent(".settings.json.icloud"))
    do {
        try a.synchro(lieu, jour + 40)
        vérifier(false, "file not downloaded yet")
    } catch {
        vérifier(error as? DossierPartagé.Panne == .pasArrivé, "file not downloaded yet: wait, write nothing")
    }
    vérifier(!FileManager.default.fileExists(atPath: lieu.fichier.path), "nothing written over it")
}
do {
    let lieu = neuf()
    var a = Mac()
    try a.synchro(lieu, jour)
    let écrit = try Data(contentsOf: lieu.fichier)
    try a.synchro(lieu, jour + 10)
    vérifier(try Data(contentsOf: lieu.fichier) == écrit, "nothing changed: nothing rewritten")
    let clefs = try JSONDecoder().decode(FichierDeRéglages.self, from: écrit).réglages.keys.sorted()
    vérifier(clefs == défauts.keys.sorted(), "the file only carries the named settings")
    vérifier(DossierPartagé.iCloudDrive(chez: lieu.dossier)?.dossier == nil, "without iCloud Drive: no folder")
}
print(échecs == 0 ? "== Ok ==" : "== \(échecs) failure(s) ==")
exit(échecs == 0 ? 0 : 1)
