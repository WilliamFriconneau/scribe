// SPDX-License-Identifier: AGPL-3.0-only
// The settings shared by the person's Macs: one file in iCloud Drive, merged
// choice by choice, the latest one winning. Only the choices the app names go
// there: no note, no address, no access. Nothing of the screen here:
// Regles/synchro tries it without a Mac.

import Foundation

struct Choix: Codable, Equatable {
    var oui: Bool
    /// When it was chosen, in seconds since 1970. 0: never chosen, the app's
    /// own default; 1: chosen before dates were kept.
    var quand: Double
}

struct FichierDeRéglages: Codable, Equatable {
    static let actuelle = 1
    var version = FichierDeRéglages.actuelle
    var réglages: [String: Choix]

    enum CodingKeys: String, CodingKey {
        case version
        case réglages = "settings"
    }
}

/// What a sync leaves to do on this Mac.
struct Bilan: Equatable {
    /// What this Mac now knows, to keep for the next sync.
    var connus: [String: Choix]
    var àAppliquer: [String: Bool] = [:]
    /// Those that wait for a yes here, as another Mac chose them.
    var àConfirmer: [String: Choix] = [:]
}

enum Partage {
    static let appIgnorée = "ignored-app/"
    static let automatique = "enregistrer-tout-seul"
    static let garder = "garder-l-audio"

    /// A choice that would protect less than what this Mac does: never taken
    /// from elsewhere without a yes here.
    static func protègeMoins(_ clef: String, _ oui: Bool, ici: [String: Choix]) -> Bool {
        if clef == automatique || clef == garder { return oui }
        // One more app watched matters when its calls are recorded unasked.
        if clef.hasPrefix(appIgnorée) { return !oui && ici[automatique]?.oui == true }
        return false
    }

    /// Dates what was changed on this Mac since it last looked.
    static func noter(_ valeurs: [String: Bool], connus: [String: Choix], défauts: [String: Bool], à maintenant: Double) -> [String: Choix] {
        var notés = connus
        for (clef, oui) in valeurs {
            if let connu = connus[clef] {
                // Later than what it replaces, whatever the two clocks say.
                if connu.oui != oui { notés[clef] = Choix(oui: oui, quand: max(maintenant, connu.quand + 1)) }
            } else {
                notés[clef] = Choix(oui: oui, quand: oui == défauts[clef] ? 0 : 1)
            }
        }
        return notés
    }

    /// The person keeps this Mac's way: it becomes the latest choice.
    static func refuser(_ clef: String, _ sien: Choix, connus: [String: Choix], à maintenant: Double) -> [String: Choix] {
        var notés = connus
        if let mien = connus[clef] { notés[clef] = Choix(oui: mien.oui, quand: max(maintenant, sien.quand + 1)) }
        return notés
    }

    /// The choices as they were before the last change, asked for here.
    static func restaurer(_ avant: FichierDeRéglages, connus: [String: Choix], à maintenant: Double) -> Bilan {
        var bilan = Bilan(connus: connus)
        for (clef, ancien) in avant.réglages {
            guard let mien = connus[clef], mien.oui != ancien.oui else { continue }
            bilan.connus[clef] = Choix(oui: ancien.oui, quand: max(maintenant, mien.quand + 1))
            bilan.àAppliquer[clef] = ancien.oui
        }
        return bilan
    }
}

/// The folder the Macs share: iCloud Drive for the app, a plain folder in the
/// trials.
struct DossierPartagé {
    var dossier: URL

    var fichier: URL { dossier.appendingPathComponent("settings.json") }
    var précédent: URL { dossier.appendingPathComponent("settings.previous.json") }
    var abîmé: URL { dossier.appendingPathComponent("settings.damaged.json") }

    enum Panne: Error, Equatable {
        /// Written by a newer version: left untouched.
        case plusRécent
        /// iCloud has the file but has not brought it to this Mac yet.
        case pasArrivé
    }

    /// `nil` when iCloud Drive is not set up on this Mac.
    static func iCloudDrive(chez maison: URL) -> DossierPartagé? {
        let drive = maison.appendingPathComponent("Library/Mobile Documents/com~apple~CloudDocs")
        var estUnDossier: ObjCBool = false
        guard FileManager.default.fileExists(atPath: drive.path, isDirectory: &estUnDossier), estUnDossier.boolValue
        else { return nil }
        return DossierPartagé(dossier: drive.appendingPathComponent("Loculus Scribe"))
    }

    /// Reads, merges and writes back. A damaged file is set aside and never
    /// replaces what this Mac has.
    func synchroniser(_ valeurs: [String: Bool], connus: [String: Choix], défauts: [String: Bool], à maintenant: Double) throws -> Bilan {
        let fichiers = FileManager.default
        try fichiers.createDirectory(at: dossier, withIntermediateDirectories: true)
        let attendu = dossier.appendingPathComponent("." + fichier.lastPathComponent + ".icloud")
        if fichiers.fileExists(atPath: attendu.path) { throw Panne.pasArrivé }

        var lu: FichierDeRéglages?
        var brut: Data?
        if fichiers.fileExists(atPath: fichier.path) {
            let données = try Data(contentsOf: fichier)
            struct Tête: Decodable { var version: Int }
            if let tête = try? JSONDecoder().decode(Tête.self, from: données), tête.version > FichierDeRéglages.actuelle {
                throw Panne.plusRécent
            }
            if let fichier = try? JSONDecoder().decode(FichierDeRéglages.self, from: données) {
                lu = fichier
                brut = données
            } else {
                try données.write(to: abîmé, options: .atomic)
            }
        }

        let miens = Partage.noter(valeurs, connus: connus, défauts: défauts, à: maintenant)
        var bilan = Bilan(connus: miens)
        // What this version does not know stays in the file.
        var écrit = lu?.réglages ?? [:]
        for (clef, mien) in miens {
            guard let sien = lu?.réglages[clef], sien.quand >= mien.quand else {
                écrit[clef] = mien
                continue
            }
            if sien.oui == mien.oui {
                bilan.connus[clef] = sien
            } else if Partage.protègeMoins(clef, sien.oui, ici: miens) {
                bilan.àConfirmer[clef] = sien
            } else {
                bilan.connus[clef] = sien
                bilan.àAppliquer[clef] = sien.oui
            }
        }

        let neuf = FichierDeRéglages(réglages: écrit)
        if neuf != lu {
            let encodeur = JSONEncoder()
            encodeur.outputFormatting = [.sortedKeys, .prettyPrinted]
            let données = try encodeur.encode(neuf)
            // The copy moves only when a choice changes, not its date alone.
            if let brut, let lu, lu.réglages.contains(where: { écrit[$0.key]?.oui != $0.value.oui }) {
                try brut.write(to: précédent, options: .atomic)
            }
            try données.write(to: fichier, options: .atomic)
        }
        return bilan
    }

    /// The copy kept before the last change, for "Restore".
    func avant() -> FichierDeRéglages? {
        (try? Data(contentsOf: précédent)).flatMap { try? JSONDecoder().decode(FichierDeRéglages.self, from: $0) }
    }
}
