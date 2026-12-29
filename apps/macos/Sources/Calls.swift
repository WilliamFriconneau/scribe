// SPDX-License-Identifier: AGPL-3.0-only
// Calls on this Mac: which app holds the microphone, asked every two seconds.
// Nothing is listened to, only who listens. A call is offered, or recorded by
// itself when the person asked for it.

import SwiftUI
import AppKit
import UserNotifications

@MainActor
final class Calls: NSObject, ObservableObject {
    /// The call that runs, whether recorded or not.
    @Published private(set) var call: CallApp?
    /// The call to offer: not recorded, not set aside.
    @Published private(set) var offered: CallApp?

    private let meeting: Meeting
    private var detection = Detection()
    private var roundTimer: Timer?

    init(meeting: Meeting) {
        self.meeting = meeting
        super.init()
        meeting.ended = { [weak self] _ in self?.callFinished() }
    }

    func watch() {
        guard roundTimer == nil else { return }
        UNUserNotificationCenter.current().delegate = self
        UNUserNotificationCenter.current().setNotificationCategories([
            UNNotificationCategory(
                identifier: Notice.category,
                actions: [UNNotificationAction(identifier: Notice.record, title: String(localized: "Enregistrer"))],
                intentIdentifiers: []
            ),
            UNNotificationCategory(
                identifier: Notice.autoCategory,
                actions: [UNNotificationAction(
                    identifier: Notice.cancel, title: String(localized: "Annuler l’enregistrement"), options: [.destructive]
                )],
                intentIdentifiers: []
            ),
        ])
        roundTimer = Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.poll() }
        }
    }

    private func poll() {
        guard UserDefaults.standard.bool(forKey: AppSettings.done) else { return }
        for onServerChange in detection.poll(Self.holders(), ignoredApps: Preferences.ignoredApps) {
            switch onServerChange {
            case .start(let app): callStarted(app)
            case .end(let app): callEnded(app)
            }
        }
    }

    private static func holders() -> [String] {
        #if DEBUG
        // The trials say on this pasteboard who holds the microphone: they
        // run in a sandbox, and share no file with the app.
        if let pasteboard = ProcessInfo.processInfo.environment["SCRIBE_FAKE_CALL"] {
            return (NSPasteboard(name: .init(pasteboard)).string(forType: .string) ?? "")
                .split(whereSeparator: \.isNewline).map(String.init)
        }
        #endif
        return MacSound.holders()
    }

    private func callStarted(_ app: CallApp) {
        call = app
        if meeting.state != .idle {
            meeting.attach(app)
        } else if Preferences.automatic {
            // Its one notification comes once the recording really runs.
            meeting.start(app, standalone: true)
        } else if Preferences.propose {
            offered = app
            Notice.propose(app)
        }
    }

    private func callEnded(_ app: CallApp) {
        call = nil
        offered = nil
        Notice.remove()
        if meeting.app == app { meeting.stop() }
    }

    /// Stopped by hand, or by the silence: the app may keep the microphone,
    /// this call is over.
    private func callFinished() {
        detection.dismiss()
        call = nil
        offered = nil
        Notice.remove()
    }

    func ignore() {
        offered = nil
        Notice.remove()
    }
}

extension Calls: UNUserNotificationCenterDelegate {
    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse
    ) async {
        let action = response.actionIdentifier
        await MainActor.run {
            if action == Notice.record {
                // The call may be over since.
                if let call { meeting.start(call) }
            } else if action == Notice.cancel {
                meeting.cancel()
            } else if action == UNNotificationDefaultActionIdentifier {
                NSApp.activate()
            }
        }
    }

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        [.banner]
    }
}

/// The system's notifications: macOS asks once, at the first call.
@MainActor
enum Notice {
    nonisolated static let category = "appel"
    nonisolated static let record = "enregistrer"
    nonisolated static let autoCategory = "appel-enregistre"
    nonisolated static let cancel = "annuler"

    static func propose(_ app: CallApp) {
        send(
            String(localized: "Appel \(app.name) en cours"),
            String(localized: "Enregistrer cette réunion pour en faire une note ?"), category
        )
    }

    static func recordingStarted(_ app: CallApp) {
        send(
            String(localized: "Réunion \(app.name) en cours d’enregistrement"),
            String(localized: "Prévenez les personnes présentes."), autoCategory
        )
    }

    static func remove() {
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [category])
    }

    private static func send(_ title: String, _ text: String, _ kind: String) {
        #if DEBUG
        // No question from the system in the middle of a trial.
        if ProcessInfo.processInfo.environment["SCRIBE_FAKE_CALL"] != nil { return }
        #endif
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = text
        content.categoryIdentifier = kind
        Task {
            let center = UNUserNotificationCenter.current()
            guard (try? await center.requestAuthorization(options: [.alert])) == true else { return }
            try? await center.add(UNNotificationRequest(identifier: category, content: content, trigger: nil))
        }
    }
}

/// What the person chose for the meetings.
enum Preferences {
    static let proposeKey = "proposer-les-appels"
    static let automaticKey = "enregistrer-tout-seul"
    static let ignoredAppsKey = "apps-ignorées"
    static let keepKey = "garder-l-audio"
    static let menuBarKey = "icone-barre-des-menus"

    static var propose: Bool { parsed(proposeKey, true) }
    static var automatic: Bool { parsed(automaticKey, false) }
    static var keepAudio: Bool { parsed(keepKey, false) }
    static var menuBar: Bool { parsed(menuBarKey, true) }

    /// Safari at first: a page there takes the microphone to dictate more
    /// often than to call.
    static var ignoredApps: Set<String> {
        get { Set(UserDefaults.standard.stringArray(forKey: ignoredAppsKey) ?? ["Safari"]) }
        set { UserDefaults.standard.set(newValue.sorted(), forKey: ignoredAppsKey) }
    }

    private static func parsed(_ key: String, _ fallback: Bool) -> Bool {
        // Not a cast: what a launch argument says is a text.
        UserDefaults.standard.object(forKey: key) == nil ? fallback : UserDefaults.standard.bool(forKey: key)
    }

    #if DEBUG
    static func reset() {
        for key in [proposeKey, automaticKey, ignoredAppsKey, keepKey, menuBarKey] {
            UserDefaults.standard.removeObject(forKey: key)
        }
    }
    #endif
}

/// The menu bar's icon: record and stop without the window.
struct MenuBarView: View {
    @ObservedObject var meeting: Meeting
    @ObservedObject var calls: Calls
    @AppStorage(AppSettings.done) private var done = false
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        if meeting.state == .recording {
            if let app = meeting.app { Text("Réunion \(app.name)") }
            Button("Arrêter l’enregistrement") { meeting.stop() }
            if meeting.standalone {
                Button("Annuler l’enregistrement") { meeting.cancel() }
            }
        } else {
            if let app = calls.call { Text("Appel \(app.name) en cours") }
            Button("Enregistrer une réunion") { meeting.start(calls.call) }
                .disabled(!done || meeting.state == .opening)
        }
        Divider()
        Button("Ouvrir Loculus Scribe") {
            openWindow(id: "principale")
            NSApp.activate()
        }
        SettingsLink { Text("Réglages…") }
        Divider()
        Button("Quitter Loculus Scribe") { NSApp.terminate(nil) }
    }
}
