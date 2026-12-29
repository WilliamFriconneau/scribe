// SPDX-License-Identifier: AGPL-3.0-only
// The choices about the meetings, the same on each of the person's Macs: when
// to sync them, and the settings page that says how it went.

import SwiftUI
import AppKit

@MainActor
final class Synchro: ObservableObject {
    enum État: Equatable { case sansICloud, enAttente, àJour, plusRécent, refusée, ratée }

    private static let clefConnus = "synchro-connus"
    private static let clefDate = "synchro-date"

    @Published private(set) var état = État.enAttente
    @Published private(set) var dernière = UserDefaults.standard.object(forKey: Synchro.clefDate) as? Date
    @Published private(set) var àConfirmer: [String: Choix] = [:]
    /// The choices before the last change, when they differ from those here.
    @Published private(set) var avant: FichierDeRéglages?
    /// Moves when a choice from elsewhere was set here.
    @Published private(set) var révision = 0

    private var enCours = false
    private var àRefaire = false
    /// The choices as last synced: what changes them asks for a new sync.
    private var vues: [String: Bool]?
    private var minuterie: Timer?
    private var bientôt: Task<Void, Never>?

    private nonisolated static var lieu: DossierPartagé? {
        #if DEBUG
        // The trials bring their own folder, and never touch a real iCloud Drive.
        return ProcessInfo.processInfo.environment["SCRIBE_ICLOUD"]
            .map { DossierPartagé(dossier: URL(fileURLWithPath: $0, isDirectory: true)) }
        #else
        return DossierPartagé.iCloudDrive(chez: FileManager.default.homeDirectoryForCurrentUser)
        #endif
    }

    private static var défauts: [String: Bool] {
        var défauts = [
            Préférences.clefProposer: true, Préférences.clefAutomatique: false,
            Préférences.clefGarder: false, Préférences.clefBarre: true,
        ]
        for app in AppDAppel.toutes { défauts[Partage.appIgnorée + app.nom] = app.nom == "Safari" }
        return défauts
    }

    private static var valeurs: [String: Bool] {
        var valeurs = [
            Préférences.clefProposer: Préférences.proposer, Préférences.clefAutomatique: Préférences.automatique,
            Préférences.clefGarder: Préférences.garderAudio, Préférences.clefBarre: Préférences.barre,
        ]
        let ignorées = Préférences.ignorées
        for app in AppDAppel.toutes { valeurs[Partage.appIgnorée + app.nom] = ignorées.contains(app.nom) }
        return valeurs
    }

    private var connus: [String: Choix] {
        get {
            UserDefaults.standard.data(forKey: Self.clefConnus)
                .flatMap { try? JSONDecoder().decode([String: Choix].self, from: $0) } ?? [:]
        }
        set { UserDefaults.standard.set(try? JSONEncoder().encode(newValue), forKey: Self.clefConnus) }
    }

    #if DEBUG
    static func recommencer() {
        UserDefaults.standard.removeObject(forKey: clefConnus)
        UserDefaults.standard.removeObject(forKey: clefDate)
    }
    #endif

    /// At launch, then on each change here, each return to the app, and every
    /// minute for what the other Macs did.
    func démarrer() {
        guard minuterie == nil else { return }
        minuterie = Timer.scheduledTimer(withTimeInterval: 60, repeats: true) { _ in
            Task { @MainActor in Vie.synchro.synchroniser() }
        }
        NotificationCenter.default.addObserver(forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main) { _ in
            Task { @MainActor in Vie.synchro.synchroniser() }
        }
        NotificationCenter.default.addObserver(forName: UserDefaults.didChangeNotification, object: nil, queue: .main) { _ in
            Task { @MainActor in Vie.synchro.changé() }
        }
        synchroniser()
    }

    private func changé() {
        guard Self.valeurs != vues else { return }
        bientôt?.cancel()
        bientôt = Task {
            try? await Task.sleep(for: .seconds(1))
            if !Task.isCancelled { synchroniser() }
        }
    }

    /// Off the main thread: iCloud Drive can be slow to answer. Nothing before
    /// the first screen is done.
    func synchroniser() {
        guard UserDefaults.standard.bool(forKey: Réglages.faits) else { return }
        guard !enCours else { àRefaire = true; return }
        let valeurs = Self.valeurs
        vues = valeurs
        guard let lieu = Self.lieu else { état = .sansICloud; return }
        enCours = true
        let connus = self.connus
        let défauts = Self.défauts
        Task {
            let (issue, avant) = await Task.detached(priority: .utility) {
                let issue = Result {
                    try lieu.synchroniser(valeurs, connus: connus, défauts: défauts, à: Date().timeIntervalSince1970)
                }
                if case .failure(DossierPartagé.Panne.pasArrivé) = issue {
                    try? FileManager.default.startDownloadingUbiquitousItem(at: lieu.fichier)
                }
                return (issue, lieu.avant())
            }.value
            enCours = false
            // Changed while iCloud was answering: again, from the new choices.
            if Self.valeurs != valeurs || self.connus != connus { àRefaire = true } else { finir(issue, avant) }
            if àRefaire {
                àRefaire = false
                synchroniser()
            }
        }
    }

    private func finir(_ issue: Result<Bilan, any Error>, _ avant: FichierDeRéglages?) {
        switch issue {
        case .success(let bilan):
            connus = bilan.connus
            appliquer(bilan.àAppliquer)
            àConfirmer = bilan.àConfirmer
            self.avant = avant.flatMap { fichier in
                fichier.réglages.contains { bilan.connus[$0.key] != nil && Self.valeurs[$0.key] != $0.value.oui } ? fichier : nil
            }
            état = .àJour
            dernière = Date()
            UserDefaults.standard.set(dernière, forKey: Self.clefDate)
        case .failure(let erreur):
            switch erreur {
            case DossierPartagé.Panne.plusRécent: état = .plusRécent
            case DossierPartagé.Panne.pasArrivé: état = .enAttente
            case let erreur as CocoaError where erreur.code == .fileReadNoPermission || erreur.code == .fileWriteNoPermission:
                état = .refusée
            default: état = .ratée
            }
        }
    }

    private func appliquer(_ choix: [String: Bool]) {
        guard !choix.isEmpty else { return }
        var ignorées = Préférences.ignorées
        for (clef, oui) in choix {
            if clef.hasPrefix(Partage.appIgnorée) {
                let app = String(clef.dropFirst(Partage.appIgnorée.count))
                if oui { ignorées.insert(app) } else { ignorées.remove(app) }
            } else {
                UserDefaults.standard.set(oui, forKey: clef)
            }
        }
        if ignorées != Préférences.ignorées { Préférences.ignorées = ignorées }
        vues = Self.valeurs
        révision += 1
    }

    /// The person's answer to a choice that would protect less.
    func répondre(_ clef: String, pareil: Bool) {
        guard let sien = àConfirmer.removeValue(forKey: clef) else { return }
        if pareil {
            connus[clef] = sien
            appliquer([clef: sien.oui])
        } else {
            connus = Partage.refuser(clef, sien, connus: connus, à: Date().timeIntervalSince1970)
        }
        synchroniser()
    }

    /// Restoring can bring back a choice that protects less: the page says so.
    var restaurationProtègeMoins: Bool {
        guard let avant else { return false }
        let ici = connus
        return avant.réglages.contains {
            ici[$0.key]?.oui != $0.value.oui && Partage.protègeMoins($0.key, $0.value.oui, ici: ici)
        }
    }

    func restaurer() {
        guard let avant else { return }
        let bilan = Partage.restaurer(avant, connus: connus, à: Date().timeIntervalSince1970)
        connus = bilan.connus
        appliquer(bilan.àAppliquer)
        self.avant = nil
        synchroniser()
    }
}

/// The settings page of the shared choices.
struct PageICloud: View {
    @EnvironmentObject private var synchro: Synchro
    @State private var restaurer = false

    var body: some View {
        Form {
            Section {
                LabeledContent("Réglages sur vos Mac") { état }
                LabeledContent("Dernière synchro") {
                    if let date = synchro.dernière {
                        Text(date, format: .dateTime.day().month().hour().minute()).foregroundStyle(.primary)
                    } else {
                        Text("Jamais").foregroundStyle(.primary)
                    }
                }
            } footer: {
                Text("Vos choix sur les réunions passent d’un Mac à l’autre par un fichier dans iCloud Drive. Ni vos notes ni vos accès n’y vont.")
                    .foregroundStyle(.primary.opacity(0.75))
            }
            if !synchro.àConfirmer.isEmpty {
                Section("À confirmer sur ce Mac") {
                    ForEach(synchro.àConfirmer.keys.sorted(), id: \.self) { clef in
                        VStack(alignment: .leading, spacing: 6) {
                            demande(clef)
                            HStack {
                                Button("Faire pareil ici") { synchro.répondre(clef, pareil: true) }
                                Button("Laisser comme c’est") { synchro.répondre(clef, pareil: false) }
                            }
                        }
                    }
                }
            }
            if synchro.avant != nil {
                Section {
                    LabeledContent("Réglages d’avant le dernier changement") {
                        Button("Restaurer…") { restaurer = true }
                    }
                }
            }
        }
        .confirmationDialog("Restaurer les réglages d’avant le dernier changement ?", isPresented: $restaurer) {
            Button("Restaurer") { synchro.restaurer() }
            Button("Annuler", role: .cancel) {}
        } message: {
            if synchro.restaurationProtègeMoins {
                Text("L’enregistrement automatique, la conservation de l’audio ou une app surveillée peuvent redevenir actifs. Sur vos autres Mac, ce qui protège moins sera à confirmer.")
            } else {
                Text("Le changement vaut aussi pour vos autres Mac.")
            }
        }
        .onAppear { synchro.synchroniser() }
    }

    @ViewBuilder
    private var état: some View {
        switch synchro.état {
        case .sansICloud: Text("iCloud Drive n’est pas activé sur ce Mac : ils restent ici.")
        case .enAttente: Text("En attente d’iCloud")
        case .àJour where !synchro.àConfirmer.isEmpty:
            Label("\(synchro.àConfirmer.count) choix à confirmer", systemImage: "exclamationmark.circle")
        case .àJour:
            Label("À jour", systemImage: "checkmark.circle.fill").symbolRenderingMode(.multicolor)
        case .plusRécent: Text("Écrits par une version plus récente de Scribe : mettez ce Mac à jour.")
        case .refusée:
            Text("macOS refuse l’accès à iCloud Drive.")
            Button("Ouvrir les Réglages Système") {
                if let adresse = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders") {
                    NSWorkspace.shared.open(adresse)
                }
            }
        case .ratée: Text("La synchro a échoué.")
        }
    }

    private func demande(_ clef: String) -> Text {
        switch clef {
        case Partage.automatique: Text("Un autre Mac enregistre les appels automatiquement.")
        case Partage.garder: Text("Un autre Mac garde l’audio après la transcription.")
        default: Text("Un autre Mac surveille aussi \(String(clef.dropFirst(Partage.appIgnorée.count))).")
        }
    }
}
