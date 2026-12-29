// SPDX-License-Identifier: AGPL-3.0-only
// The shared settings, tried with two pretend Macs on one folder:
// swiftc Sources/Synchro.swift Regles/synchro/main.swift -o /tmp/synchro && /tmp/synchro

import Foundation

var échecs = 0
func vérifier(_ vrai: Bool, _ quoi: String, _ ligne: Int = #line) {
    if !vrai { échecs += 1 }
    print("\(vrai ? "ok   " : "ÉCHEC") \(quoi)\(vrai ? "" : " (ligne \(ligne))")")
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
    vérifier(b.valeurs[proposer] == false && b.valeurs[safari] == false, "un changement d'un côté se retrouve de l'autre")

    b.valeurs[proposer] = true
    try b.synchro(lieu, jour + 20)
    try a.synchro(lieu, jour + 30)
    vérifier(a.valeurs[proposer] == true, "et dans l'autre sens")

    var réinstallé = Mac()
    try réinstallé.synchro(lieu, jour + 40)
    vérifier(réinstallé.valeurs == a.valeurs, "après réinstallation, les réglages reviennent")
    try a.synchro(lieu, jour + 50)
    vérifier(a.valeurs[safari] == false, "une app remise sous surveillance ne revient pas à l'écart")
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
    vérifier(b.valeurs[teams] == true, "conflit : élément par élément, ce qui n'a pas changé ici vient de l'autre")
    b.valeurs[teams] = false
    try b.synchro(lieu, jour + 30)
    try a.synchro(lieu, jour + 40)
    vérifier(a.valeurs[teams] == false, "le plus récent gagne")
    vérifier(lieu.avant()?.réglages[teams]?.oui == true, "la copie précédente est gardée")

    let retour = Partage.restaurer(lieu.avant()!, connus: a.connus, à: jour + 50)
    a.connus = retour.connus
    a.valeurs.merge(retour.àAppliquer) { $1 }
    vérifier(a.valeurs[teams] == true, "restaurer reprend le choix d'avant")
    try a.synchro(lieu, jour + 60)
    try b.synchro(lieu, jour + 70)
    vérifier(b.valeurs[teams] == true, "et l'autre Mac le reçoit")
}
do {
    let lieu = neuf()
    var a = Mac(), b = Mac()
    try b.synchro(lieu, jour)
    a.valeurs[auto] = true
    a.valeurs[garder] = true
    try a.synchro(lieu, jour + 10)
    try b.synchro(lieu, jour + 20)
    vérifier(b.valeurs[auto] == false && b.valeurs[garder] == false, "rien de moins protecteur sans un oui ici")
    vérifier(b.attente.keys.sorted() == [auto, garder], "les deux sont à confirmer")
    try b.synchro(lieu, jour + 30)
    vérifier(b.attente.count == 2 && b.valeurs[auto] == false, "toujours à confirmer au passage suivant")
    // Yes to one, no to the other.
    b.connus[auto] = b.attente[auto]!
    b.valeurs[auto] = true
    b.connus = Partage.refuser(garder, b.attente[garder]!, connus: b.connus, à: jour + 40)
    try b.synchro(lieu, jour + 40)
    vérifier(b.attente.isEmpty && b.valeurs[auto] == true && b.valeurs[garder] == false, "oui puis non : chacun appliqué")
    try a.synchro(lieu, jour + 50)
    vérifier(a.valeurs[garder] == false && a.attente.isEmpty, "le refus, plus protecteur, s'applique ailleurs sans question")

    // With unasked recording on, watching one more app asks first.
    a.valeurs[safari] = false
    try a.synchro(lieu, jour + 60)
    try b.synchro(lieu, jour + 70)
    vérifier(b.valeurs[safari] == true && b.attente[safari] != nil, "une app de plus, en automatique : à confirmer")
}
do {
    let lieu = neuf()
    var a = Mac()
    a.valeurs[proposer] = false
    try a.synchro(lieu, jour)
    try Data("{ pas du json".utf8).write(to: lieu.fichier)
    let avant = a.valeurs
    try a.synchro(lieu, jour + 10)
    vérifier(a.valeurs == avant, "fichier abîmé : les réglages d'ici ne bougent pas")
    vérifier((try? String(contentsOf: lieu.abîmé, encoding: .utf8)) == "{ pas du json", "fichier abîmé : mis de côté")
    var b = Mac()
    try b.synchro(lieu, jour + 20)
    vérifier(b.valeurs[proposer] == false, "puis réécrit sain")

    let récent = #"{"version":2,"reglages":{}}"#
    try Data(récent.utf8).write(to: lieu.fichier)
    do {
        try a.synchro(lieu, jour + 30)
        vérifier(false, "version plus récente refusée")
    } catch {
        vérifier(error as? DossierPartagé.Panne == .plusRécent, "version plus récente refusée")
    }
    vérifier((try? String(contentsOf: lieu.fichier, encoding: .utf8)) == récent, "et laissée intacte")

    try FileManager.default.removeItem(at: lieu.fichier)
    try Data().write(to: lieu.dossier.appendingPathComponent(".reglages.json.icloud"))
    do {
        try a.synchro(lieu, jour + 40)
        vérifier(false, "fichier pas encore descendu")
    } catch {
        vérifier(error as? DossierPartagé.Panne == .pasArrivé, "fichier pas encore descendu : on attend, sans écrire")
    }
    vérifier(!FileManager.default.fileExists(atPath: lieu.fichier.path), "rien écrit par-dessus")
}
do {
    let lieu = neuf()
    var a = Mac()
    try a.synchro(lieu, jour)
    let écrit = try Data(contentsOf: lieu.fichier)
    try a.synchro(lieu, jour + 10)
    vérifier(try Data(contentsOf: lieu.fichier) == écrit, "rien de changé : rien de réécrit")
    let clefs = try JSONDecoder().decode(FichierDeRéglages.self, from: écrit).réglages.keys.sorted()
    vérifier(clefs == défauts.keys.sorted(), "le fichier ne porte que les réglages nommés")
    vérifier(DossierPartagé.iCloudDrive(chez: lieu.dossier)?.dossier == nil, "sans iCloud Drive : pas de dossier")
}
print(échecs == 0 ? "== Ok ==" : "== \(échecs) échec(s) ==")
exit(échecs == 0 ? 0 : 1)
