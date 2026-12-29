// SPDX-License-Identifier: AGPL-3.0-only
// What counts as a call, and when it starts and ends: rules only, over the
// apps that hold the microphone. Calls.swift asks macOS which ones do.

import Foundation

/// An app one can be called in. All its processes count, the helper that
/// plays the sound too.
struct CallApp: Equatable, Identifiable {
    enum Rank: Int { case call, browser, system }

    let name: String
    let prefixes: [String]
    var rank = Rank.call

    var id: String { name }

    func matches(_ identifier: String) -> Bool {
        prefixes.contains { identifier.lowercased().hasPrefix($0.lowercased()) }
    }

    static let all: [CallApp] = [
        .init(name: "Teams", prefixes: ["com.microsoft.teams"]),
        .init(name: "Zoom", prefixes: ["us.zoom"]),
        .init(name: "Webex", prefixes: ["com.cisco.webexmeetingsapp", "Cisco-Systems.Spark"]),
        .init(name: "Slack", prefixes: ["com.tinyspeck.slackmacgap"]),
        .init(name: "WhatsApp", prefixes: ["net.whatsapp.WhatsApp"]),
        .init(name: "Signal", prefixes: ["org.whispersystems.signal-desktop"]),
        .init(name: "Discord", prefixes: ["com.hnc.Discord"]),
        .init(name: "Chrome", prefixes: ["com.google.Chrome"], rank: .browser),
        .init(name: "Edge", prefixes: ["com.microsoft.edgemac"], rank: .browser),
        .init(name: "Arc", prefixes: ["company.thebrowser.Browser"], rank: .browser),
        .init(name: "Firefox", prefixes: ["org.mozilla.firefox"], rank: .browser),
        .init(name: "Safari", prefixes: ["com.apple.Safari", "com.apple.WebKit"], rank: .browser),
        // The system's own service holds the microphone for FaceTime and for
        // the calls of an iPhone; another app's call goes before it.
        .init(
            name: "FaceTime",
            prefixes: ["com.apple.FaceTime", "com.apple.avconferenced", "com.apple.TelephonyUtilities"],
            rank: .system
        ),
    ]

    static func named(_ name: String) -> CallApp? {
        all.first { $0.name == name }
    }
}

/// Follows one call at a time.
struct Detection {
    enum ServerSwitch: Equatable { case start(CallApp), end(CallApp) }

    /// An app lets the microphone go for a moment, when a headset changes:
    /// the call only ends after this.
    static let grace: TimeInterval = 15

    private(set) var call: CallApp?
    private var silentSince: Date?
    /// Apps whose hold on the microphone is no call any more: they start
    /// nothing until they let it go. A service can keep it for hours.
    private var setAside: Set<String> = []

    /// `tenants`: the bundle identifiers that hold the microphone now.
    mutating func poll(_ holders: [String], ignoredApps: Set<String> = [], at now: Date = Date()) -> [ServerSwitch] {
        let held = CallApp.all.filter { app in holders.contains(where: app.matches) }
        setAside.formIntersection(held.map(\.name))
        let calls = held
            .filter { !setAside.contains($0.name) && !ignoredApps.contains($0.name) }
            .sorted { $0.rank.rawValue < $1.rank.rawValue }

        guard let current = call else {
            guard let first = calls.first else { return [] }
            return begin(first)
        }
        if calls.contains(current) {
            silentSince = nil
            // A real app of calls takes over from the system's service.
            if current.rank == .system, let first = calls.first, first.rank != .system {
                return [.end(current)] + begin(first)
            }
            return []
        }
        // Turned off in the settings, or set aside: nothing to wait for.
        let since = silentSince ?? now
        silentSince = since
        guard now.timeIntervalSince(since) >= Self.grace || ignoredApps.contains(current.name) else { return [] }
        call = nil
        silentSince = nil
        return [.end(current)] + (calls.first.map { begin($0) } ?? [])
    }

    /// The call is over for the person, even if its app keeps the microphone.
    mutating func dismiss() {
        if let call { setAside.insert(call.name) }
        call = nil
        silentSince = nil
    }

    private mutating func begin(_ app: CallApp) -> [ServerSwitch] {
        call = app
        silentSince = nil
        return [.start(app)]
    }
}

/// The rules of a recording that runs.
enum MeetingRules {
    /// Both sides silent this long: the meeting is over.
    static let silence: TimeInterval = 3 * 60
    /// The call's side silent this long from the start: its sound may not
    /// come in, and it is said.
    static let noCall: TimeInterval = 30
    /// A recording started by hand joins the call that begins within this.
    static let attachWindow: TimeInterval = 5 * 60
    /// About three hours of both sides, and room to mix them.
    static let startSpace: Int64 = 3_000_000_000
    static let continueSpace: Int64 = 500_000_000

    static func ended(mine: Date, others: Date, at now: Date) -> Bool {
        now.timeIntervalSince(max(mine, others)) >= silence
    }
}

/// The files of a recording: one side, and when it starts in milliseconds.
/// A side has several when a headset came or went.
struct Segment: Equatable {
    enum Side: String { case mine = "moi", call = "appel" }

    let side: Side
    let offset: Int

    init(side: Side, offset: Int) {
        self.side = side
        self.offset = max(0, offset)
    }

    init?(_ name: String) {
        let parts = name.split(separator: ".")
        guard parts.count == 2, parts[1] == "caf" else { return nil }
        let words = parts[0].split(separator: "-")
        guard words.count == 2, let side = Side(rawValue: String(words[0])), let ms = Int(words[1]), ms >= 0
        else { return nil }
        self.init(side: side, offset: ms)
    }

    var name: String { "\(side.rawValue)-\(offset).caf" }
}
