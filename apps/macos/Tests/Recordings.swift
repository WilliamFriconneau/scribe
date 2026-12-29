// SPDX-License-Identifier: AGPL-3.0-only
// The meetings, without a microphone nor a call: a written source plays both,
// and the trial says which app holds the microphone. What it cannot show is
// the real microphone, the real sound of a call, and the system's questions.

import XCTest

final class Recordings: Trial {
    private static let zoom = "us.zoom.xos"

    private func record() -> XCUIElement { button("Enregistrer une réunion", "Record Meeting") }
    private func stop() -> XCUIElement { button("Arrêter l’enregistrement", "Stop Recording") }

    /// The page of the meetings, kept from one launch to the next.
    private func openMeetings() {
        click(app.windows.outlines.staticTexts[word("Réunions", "Meetings")].firstMatch)
    }

    func testMeetingFrenchLight() throws { try meetingFlow() }
    func testMeetingEnglishDark() throws { try meetingFlow(english: true, dark: true) }

    /// By hand from the window, then with a call; to a server.
    private func meetingFlow(english: Bool = false, dark: Bool = false) throws {
        try launch(english: english, dark: dark)
        try signInWithKey()
        openMeetings()
        fake()
        relaunch()
        waitFor(record())
        capture("m1-ready")
        click(record())
        waitFor(stop())
        sleep(4)
        XCTAssertEqual(app.windows.buttons.matching(NSPredicate(format: "label == %@", word("Arrêter l’enregistrement", "Stop Recording"))).count, 1)
        capture("m2-recording")
        click(stop())
        waitFor(text(word("Réunion du", "Meeting,")))
        capture("m3-captured")
        waitFor(app.windows.buttons["ouvrir-la-note"].firstMatch, 90)
        capture("m4-note-ready")

        // A call starts: offered, never recorded by itself.
        holds(Self.zoom)
        waitFor(text(word("Appel Zoom en cours", "Zoom call in progress")))
        XCTAssertFalse(stop().exists)
        capture("m5-call-offered")
        click(button("Enregistrer", "Record"))
        waitFor(text(word("Réunion Zoom", "Zoom meeting")))
        sleep(3)
        capture("m6-call-recorded")
        // The call ends, and the recording with it.
        holds(nil)
        waitFor(text(word("Réunion Zoom du", "Zoom meeting,")), 40)
        XCTAssertFalse(stop().exists)

        // All that is chosen about meetings sits on their page.
        waitFor(app.windows.staticTexts[word("Apps surveillées", "Watched apps")].firstMatch)
        capture("m7-meetings-page")
    }

    func testFromMenuBar() throws {
        try launch()
        try signInWithKey()
        openMeetings()
        fake()
        relaunch()
        waitFor(record())
        // Its window closed, the app stays: the icon records and stops.
        app.typeKey("w", modifierFlags: .command)
        let icon = app.statusItems.firstMatch
        waitFor(icon)
        XCTAssertFalse(app.wait(for: .notRunning, timeout: 3))
        icon.click()
        let startItem = icon.menuItems["Enregistrer une réunion"]
        waitFor(startItem)
        captureScreen("m8-menu-bar")
        startItem.click()
        sleep(4)
        icon.click()
        let finish = icon.menuItems["Arrêter l’enregistrement"]
        waitFor(finish)
        captureScreen("m9-menu-bar-recording")
        finish.click()
        icon.click()
        icon.menuItems["Ouvrir Loculus Scribe"].click()
        app.activate()
        // The status menu can still be closing when its item is hit.
        if !text("Réunion du").waitForExistence(timeout: 10) {
            app.activate()
            icon.click()
            icon.menuItems["Ouvrir Loculus Scribe"].click()
        }
        waitFor(text("Réunion du"))
    }

    func testRecordAloneThenIgnore() throws {
        try launch()
        try signInWithKey()
        openMeetings()
        fake()
        // Only once the person asked for it.
        relaunch(["-enregistrer-tout-seul", "YES"])
        waitFor(record())
        holds(Self.zoom)
        waitFor(text("Réunion Zoom"))
        waitFor(stop())
        // Stopped by hand while the call goes on: not taken again.
        click(stop())
        waitFor(record())
        sleep(6)
        XCTAssertFalse(stop().exists)

        holds(nil)
        relaunch()
        waitFor(record())
        holds(Self.zoom)
        let ignore = button("Ignorer", "")
        click(ignore)
        sleep(5)
        XCTAssertFalse(ignore.exists)
        XCTAssertFalse(stop().exists)
        holds(nil)
    }

    func testCancelKeepsNothingFrenchLight() throws { try cancel() }
    func testCancelKeepsNothingFrenchDark() throws { try cancel(dark: true) }
    func testCancelKeepsNothingEnglishLight() throws { try cancel(english: true) }
    func testCancelKeepsNothingEnglishDark() throws { try cancel(english: true, dark: true) }

    /// A call recorded by itself is called off: no file, no note.
    private func cancel(english: Bool = false, dark: Bool = false) throws {
        try launch(english: english, dark: dark)
        try signInWithKey()
        openMeetings()
        fake()
        relaunch(["-enregistrer-tout-seul", "YES"])
        let none = app.windows.staticTexts[word("Aucune réunion enregistrée.", "No recorded meeting yet.")].firstMatch
        waitFor(none)
        holds(Self.zoom)
        let cancel = button("Annuler l’enregistrement", "Cancel Recording")
        waitFor(cancel)
        sleep(3)
        capture("m18-recorded-alone")
        click(cancel)
        waitFor(record())
        waitUntil("no recording folder remains") { captures().isEmpty }
        // The call goes on: not taken again, and nothing came of it.
        sleep(6)
        XCTAssertFalse(stop().exists)
        XCTAssertTrue(none.exists)
        capture("m19-cancelled")
        holds(nil)
    }

    /// The Mac stopped in the middle: the next launch makes the note.
    func testCutMeetingReturns() throws {
        try launch()
        try signInWithKey()
        openMeetings()
        relaunch(["-cut-meeting", "YES"])
        waitFor(text("Réunion du"))
        capture("m10-meeting-resumed")
        waitFor(app.windows.buttons["ouvrir-la-note"].firstMatch, 90)
    }

    /// The app is killed while it records, and nothing is planted.
    func testAppKilledDuringMeeting() throws {
        try launch()
        try signInWithKey()
        openMeetings()
        fake()
        // Not a quit: the app has no moment to put anything away.
        relaunch(["-killed-in-meeting", "YES"])
        click(record())
        waitFor(stop())
        XCTAssertTrue(app.wait(for: .notRunning, timeout: 30))
        app.launch()
        waitFor(text("Réunion du"))
        waitFor(app.windows.buttons["ouvrir-la-note"].firstMatch, 90)
    }

    /// The folders of the meetings not yet handed over.
    private func captures() -> [URL] {
        let home = String(cString: getpwuid(getuid()).pointee.pw_dir)
        let here = URL(fileURLWithPath: home).appendingPathComponent("Library/Application Support/Loculus Scribe/enregistrements")
        let all = (try? FileManager.default.contentsOfDirectory(at: here, includingPropertiesForKeys: nil)) ?? []
        return all.filter { !$0.lastPathComponent.hasPrefix(".") }
    }

    private func waitUntil(_ what: String, _ condition: () -> Bool, _ line: UInt = #line) {
        let limit = Date().addingTimeInterval(90)
        while !condition(), Date() < limit { usleep(500_000) }
        XCTAssertTrue(condition(), what, line: line)
    }

    /// A leftover is made into a note while another meeting is recorded: the
    /// one being recorded stays, and nothing is left once both are handed over.
    func testOngoingRecordingStaysAndNothingAccumulates() throws {
        try launch()
        try signInWithKey()
        openMeetings()
        fake()
        relaunch(["-cut-meeting", "YES"])
        click(record())
        waitFor(stop())
        waitUntil("the leftover from a crash is filed during recording") {
            !captures().contains { $0.lastPathComponent.hasSuffix("-0000abcd") }
        }
        XCTAssertEqual(captures().count, 1, "the folder of the ongoing meeting")
        let folder = try XCTUnwrap(captures().first)
        XCTAssertTrue(FileManager.default.fileExists(atPath: folder.appendingPathComponent("moi-0.caf").path))
        sleep(3)
        click(stop())
        waitUntil("no recording folder remains") { captures().isEmpty }
    }

    func testRefusedMicrophoneIsReportedInFrench() throws { try denied() }
    func testRefusedMicrophoneIsReportedInEnglish() throws { try denied(english: true, dark: true) }

    private func denied(english: Bool = false, dark: Bool = false) throws {
        try launch(english: english, dark: dark)
        try signInWithKey()
        openMeetings()
        fake("refused")
        relaunch()
        click(record())
        waitFor(text(word("Le micro est refusé", "Microphone Access Denied")), 10)
        capture("m11-microphone-denied")
        XCTAssertFalse(stop().exists)
    }

    /// macOS gives silence when the sound of the Mac was refused: said during
    /// the call, with the way to allow it, and the microphone goes on.
    func testRefusedMacSoundIsReportedInFrench() throws { try soundDenied() }
    func testRefusedMacSoundIsReportedInEnglish() throws { try soundDenied(english: true, dark: true) }

    private func soundDenied(english: Bool = false, dark: Bool = false) throws {
        try launch(english: english, dark: dark)
        try signInWithKey()
        openMeetings()
        fake("sound-refused")
        relaunch()
        waitFor(record())
        holds(Self.zoom)
        click(button("Enregistrer", "Record"))
        waitFor(text(word("Aucun son de l’appel", "No sound from the call")), 50)
        XCTAssertTrue(stop().exists)
        capture("m15-mac-sound-denied")
        click(stop())
        waitFor(text(word("Réunion Zoom du", "Zoom meeting,")))
        holds(nil)
    }

    /// Too little room to start, then none left on the way: what was said
    /// before still becomes a note.
    func testDiskFullIsReportedInFrench() throws { try diskFull() }
    func testDiskFullIsReportedInEnglish() throws { try diskFull(english: true, dark: true) }

    private func diskFull(english: Bool = false, dark: Bool = false) throws {
        try launch(english: english, dark: dark)
        try signInWithKey()
        openMeetings()
        fake("disk-full")
        relaunch()
        click(record())
        waitFor(text(word("moins de 3 Go", "Less than 3 GB")))
        capture("m16-disk-full")
        XCTAssertFalse(stop().exists)

        fake("disk-filling")
        relaunch()
        click(record())
        waitFor(text(word("Le disque de ce Mac est plein", "disk is full")), 30)
        capture("m17-disk-full-during")
        click(button("OK", "OK"))
        XCTAssertFalse(stop().exists)
        waitFor(text(word("Réunion du", "Meeting,")))
        waitFor(app.windows.buttons["ouvrir-la-note"].firstMatch, 90)
    }

    /// Without a server: the words are written on this Mac. `trial.sh` then
    /// checks them in the note, and that the audio is gone.
    func testOnThisMacFrenchLight() throws { try onThisMac() }
    func testOnThisMacEnglishDark() throws { try onThisMac(english: true, dark: true) }

    private func onThisMac(english: Bool = false, dark: Bool = false) throws {
        try launch(english: english, dark: dark)
        let folder = button("Choisir un dossier…", "Choose Folder…")
        click(folder)
        choosePath(try variable("SCRIBE_FOLDER_MEETINGS"))
        waitFor(button("Choisir un fichier…", "Choose File…"))
        openMeetings()

        // No model yet: the meeting is kept, and what is missing is said.
        fake(voice: try variable("SCRIBE_VOICE"))
        relaunch()
        click(record())
        waitFor(stop())
        sleep(12)
        click(stop())
        waitFor(text(word("En attente de transcription", "Waiting for transcription")))
        capture("m12-without-model")
        settings("Stockage", "Storage")
        let page = app.windows.staticTexts[word("Transcription sur ce Mac", "Transcription on this Mac")].firstMatch
        waitFor(page)
        capture("m13-settings-this-mac", page)

        fake(voice: try variable("SCRIBE_VOICE"), model: try variable("SCRIBE_MODEL"))
        relaunch()
        waitFor(text(word("Réunion du", "Meeting,")))
        let waiting = text(word("En attente de transcription", "Waiting for transcription"))
        let limit = Date().addingTimeInterval(120)
        while waiting.exists || text(word("Transcription :", "Transcribing:")).exists, Date() < limit { sleep(1) }
        XCTAssertFalse(waiting.exists, "the note still waits for its text")
        XCTAssertFalse(text(word("Transcription impossible", "Transcription failed")).exists)
        capture("m14-text-written")
    }
}
