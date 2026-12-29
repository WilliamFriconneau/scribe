// SPDX-License-Identifier: AGPL-3.0-only
// The settings shared by the person's Macs: one file in iCloud Drive, merged
// choice by choice, the latest one winning. Only the choices the app names go
// there: no note, no address, no access. Nothing of the screen here:
// Rules/sync tries it without a Mac.

import Foundation

struct Choice: Codable, Equatable {
    var yes: Bool
    /// When it was chosen, in seconds since 1970. 0: never chosen, the app's
    /// own default; 1: chosen before dates were kept.
    var when: Double

    enum CodingKeys: String, CodingKey {
        case yes = "oui"
        case when = "quand"
    }
}

struct SettingsFile: Codable, Equatable {
    static let current = 1
    var version = SettingsFile.current
    var settings: [String: Choice]

    enum CodingKeys: String, CodingKey {
        case version
        case settings = "settings"
    }
}

/// What a sync leaves to do on this Mac.
struct SyncSummary: Equatable {
    /// What this Mac now knows, to keep for the next sync.
    var known: [String: Choice]
    var toApply: [String: Bool] = [:]
    /// Those that wait for a yes here, as another Mac chose them.
    var toConfirm: [String: Choice] = [:]
}

enum Sharing {
    static let ignoredApp = "ignored-app/"
    static let automatic = "enregistrer-tout-seul"
    static let keep = "garder-l-audio"

    /// A choice that would protect less than what this Mac does: never taken
    /// from elsewhere without a yes here.
    static func protectsLess(_ key: String, _ yes: Bool, here: [String: Choice]) -> Bool {
        if key == automatic || key == keep { return yes }
        // One more app watched matters when its calls are recorded unasked.
        if key.hasPrefix(ignoredApp) { return !yes && here[automatic]?.yes == true }
        return false
    }

    /// Dates what was changed on this Mac since it last looked.
    static func record(_ values: [String: Bool], known: [String: Choice], defaults: [String: Bool], at now: Double) -> [String: Choice] {
        var recorded = known
        for (key, yes) in values {
            if let existing = known[key] {
                // Later than what it replaces, whatever the two clocks say.
                if existing.yes != yes { recorded[key] = Choice(yes: yes, when: max(now, existing.when + 1)) }
            } else {
                recorded[key] = Choice(yes: yes, when: yes == defaults[key] ? 0 : 1)
            }
        }
        return recorded
    }

    /// The person keeps this Mac's way: it becomes the latest choice.
    static func reject(_ key: String, _ theirs: Choice, known: [String: Choice], at now: Double) -> [String: Choice] {
        var recorded = known
        if let myAttempt = known[key] { recorded[key] = Choice(yes: myAttempt.yes, when: max(now, theirs.when + 1)) }
        return recorded
    }

    /// The choices as they were before the last change, asked for here.
    static func restore(_ before: SettingsFile, known: [String: Choice], at now: Double) -> SyncSummary {
        var summary = SyncSummary(known: known)
        for (key, old) in before.settings {
            guard let myAttempt = known[key], myAttempt.yes != old.yes else { continue }
            summary.known[key] = Choice(yes: old.yes, when: max(now, myAttempt.when + 1))
            summary.toApply[key] = old.yes
        }
        return summary
    }
}

/// The folder the Macs share: iCloud Drive for the app, a plain folder in the
/// trials.
struct SharedFolder {
    var folder: URL

    var file: URL { folder.appendingPathComponent("settings.json") }
    var previous: URL { folder.appendingPathComponent("settings.previous.json") }
    var damaged: URL { folder.appendingPathComponent("settings.damaged.json") }

    enum ConnectionFailure: Error, Equatable {
        /// Written by a newer version: left untouched.
        case newer
        /// iCloud has the file but has not brought it to this Mac yet.
        case notDownloaded
    }

    /// `nil` when iCloud Drive is not set up on this Mac.
    static func iCloudDrive(home homeFolder: URL) -> SharedFolder? {
        let drive = homeFolder.appendingPathComponent("Library/Mobile Documents/com~apple~CloudDocs")
        var isFolder: ObjCBool = false
        guard FileManager.default.fileExists(atPath: drive.path, isDirectory: &isFolder), isFolder.boolValue
        else { return nil }
        return SharedFolder(folder: drive.appendingPathComponent("Loculus Scribe"))
    }

    /// Reads, merges and writes back. A damaged file is set aside and never
    /// replaces what this Mac has.
    func synchronize(_ values: [String: Bool], known: [String: Choice], defaults: [String: Bool], at now: Double) throws -> SyncSummary {
        let files = FileManager.default
        try files.createDirectory(at: folder, withIntermediateDirectories: true)
        let expected = folder.appendingPathComponent("." + file.lastPathComponent + ".icloud")
        if files.fileExists(atPath: expected.path) { throw ConnectionFailure.notDownloaded }

        var parsed: SettingsFile?
        var raw: Data?
        if files.fileExists(atPath: file.path) {
            let data = try Data(contentsOf: file)
            struct Header: Decodable { var version: Int }
            if let header = try? JSONDecoder().decode(Header.self, from: data), header.version > SettingsFile.current {
                throw ConnectionFailure.newer
            }
            if let file = try? JSONDecoder().decode(SettingsFile.self, from: data) {
                parsed = file
                raw = data
            } else {
                try data.write(to: damaged, options: .atomic)
            }
        }

        let localChoices = Sharing.record(values, known: known, defaults: defaults, at: now)
        var summary = SyncSummary(known: localChoices)
        // What this version does not know stays in the file.
        var written = parsed?.settings ?? [:]
        for (key, myAttempt) in localChoices {
            guard let theirs = parsed?.settings[key], theirs.when >= myAttempt.when else {
                written[key] = myAttempt
                continue
            }
            if theirs.yes == myAttempt.yes {
                summary.known[key] = theirs
            } else if Sharing.protectsLess(key, theirs.yes, here: localChoices) {
                summary.toConfirm[key] = theirs
            } else {
                summary.known[key] = theirs
                summary.toApply[key] = theirs.yes
            }
        }

        let fresh = SettingsFile(settings: written)
        if fresh != parsed {
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.sortedKeys, .prettyPrinted]
            let data = try encoder.encode(fresh)
            // The copy moves only when a choice changes, not its date alone.
            if let raw, let parsed, parsed.settings.contains(where: { written[$0.key]?.yes != $0.value.yes }) {
                try raw.write(to: previous, options: .atomic)
            }
            try data.write(to: file, options: .atomic)
        }
        return summary
    }

    /// The copy kept before the last change, for "Restore".
    func before() -> SettingsFile? {
        (try? Data(contentsOf: previous)).flatMap { try? JSONDecoder().decode(SettingsFile.self, from: $0) }
    }
}
