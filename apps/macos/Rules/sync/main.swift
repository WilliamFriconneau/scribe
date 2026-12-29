// SPDX-License-Identifier: AGPL-3.0-only
// The shared settings, tried with two pretend Macs on one folder:
// swiftc Sources/SharedSettings.swift Rules/sync/main.swift -o /tmp/sync && /tmp/sync

import Foundation

var failures = 0
func check(_ ok: Bool, _ what: String, _ line: Int = #line) {
    if !ok { failures += 1 }
    print("\(ok ? "ok   " : "FAIL ") \(what)\(ok ? "" : " (line \(line))")")
}

let safari = Sharing.ignoredApp + "Safari", teams = Sharing.ignoredApp + "Teams"
let propose = "proposer-les-appels", auto = Sharing.automatic, keep = Sharing.keep
let defaults = [propose: true, auto: false, keep: false, safari: true, teams: false]

struct Mac {
    var values = defaults
    var known: [String: Choice] = [:]
    var waiting: [String: Choice] = [:]

    mutating func cloudSync(_ location: SharedFolder, _ when: Double) throws {
        let summary = try location.synchronize(values, known: known, defaults: defaults, at: when)
        known = summary.known
        waiting = summary.toConfirm
        values.merge(summary.toApply) { $1 }
    }
}

func fresh() -> SharedFolder {
    SharedFolder(folder: FileManager.default.temporaryDirectory.appendingPathComponent("sync-\(UUID().uuidString)"))
}
let day = 1_800_000_000.0

do {
    let location = fresh()
    var a = Mac(), b = Mac()
    a.values[propose] = false
    a.values[safari] = false
    try a.cloudSync(location, day)
    try b.cloudSync(location, day + 10)
    check(b.values[propose] == false && b.values[safari] == false, "a change on one side shows up on the other")

    b.values[propose] = true
    try b.cloudSync(location, day + 20)
    try a.cloudSync(location, day + 30)
    check(a.values[propose] == true, "and the other way round")

    var reinstalled = Mac()
    try reinstalled.cloudSync(location, day + 40)
    check(reinstalled.values == a.values, "after a reinstall, the settings come back")
    try a.cloudSync(location, day + 50)
    check(a.values[safari] == false, "an app watched again is not ignored again")
}
do {
    let location = fresh()
    var a = Mac(), b = Mac()
    try a.cloudSync(location, day)
    try b.cloudSync(location, day)
    a.values[propose] = false
    a.values[teams] = true
    try a.cloudSync(location, day + 10)
    // Both changed the same choice before hearing of each other: the latest wins.
    b.values[propose] = false
    b.values[propose] = true
    b.values[teams] = false
    try b.cloudSync(location, day + 20)
    check(b.values[teams] == true, "conflict: item by item, what did not change here comes from the other")
    b.values[teams] = false
    try b.cloudSync(location, day + 30)
    try a.cloudSync(location, day + 40)
    check(a.values[teams] == false, "the latest wins")
    check(location.before()?.settings[teams]?.yes == true, "the previous copy is kept")

    let outcome = Sharing.restore(location.before()!, known: a.known, at: day + 50)
    a.known = outcome.known
    a.values.merge(outcome.toApply) { $1 }
    check(a.values[teams] == true, "restore brings back the earlier choice")
    try a.cloudSync(location, day + 60)
    try b.cloudSync(location, day + 70)
    check(b.values[teams] == true, "and the other Mac receives it")
}
do {
    let location = fresh()
    var a = Mac(), b = Mac()
    try b.cloudSync(location, day)
    a.values[auto] = true
    a.values[keep] = true
    try a.cloudSync(location, day + 10)
    try b.cloudSync(location, day + 20)
    check(b.values[auto] == false && b.values[keep] == false, "nothing less protective without a yes here")
    check(b.waiting.keys.sorted() == [auto, keep], "both wait for confirmation")
    try b.cloudSync(location, day + 30)
    check(b.waiting.count == 2 && b.values[auto] == false, "still waiting at the next pass")
    // Yes to one, no to the other.
    b.known[auto] = b.waiting[auto]!
    b.values[auto] = true
    b.known = Sharing.reject(keep, b.waiting[keep]!, known: b.known, at: day + 40)
    try b.cloudSync(location, day + 40)
    check(b.waiting.isEmpty && b.values[auto] == true && b.values[keep] == false, "one yes, one no: each applied")
    try a.cloudSync(location, day + 50)
    check(a.values[keep] == false && a.waiting.isEmpty, "the refusal, more protective, applies elsewhere without asking")

    // With unasked recording on, watching one more app asks first.
    a.values[safari] = false
    try a.cloudSync(location, day + 60)
    try b.cloudSync(location, day + 70)
    check(b.values[safari] == true && b.waiting[safari] != nil, "one more app under automatic recording: to confirm")
}
do {
    let location = fresh()
    var a = Mac()
    a.values[propose] = false
    try a.cloudSync(location, day)
    try Data("{ not json".utf8).write(to: location.file)
    let before = a.values
    try a.cloudSync(location, day + 10)
    check(a.values == before, "damaged file: the settings here do not move")
    check((try? String(contentsOf: location.damaged, encoding: .utf8)) == "{ not json", "damaged file: set aside")
    var b = Mac()
    try b.cloudSync(location, day + 20)
    check(b.values[propose] == false, "then rewritten clean")

    let recent = #"{"version":2,"settings":{}}"#
    try Data(recent.utf8).write(to: location.file)
    do {
        try a.cloudSync(location, day + 30)
        check(false, "newer version refused")
    } catch {
        check(error as? SharedFolder.ConnectionFailure == .newer, "newer version refused")
    }
    check((try? String(contentsOf: location.file, encoding: .utf8)) == recent, "and left untouched")

    try FileManager.default.removeItem(at: location.file)
    try Data().write(to: location.folder.appendingPathComponent(".settings.json.icloud"))
    do {
        try a.cloudSync(location, day + 40)
        check(false, "file not downloaded yet")
    } catch {
        check(error as? SharedFolder.ConnectionFailure == .notDownloaded, "file not downloaded yet: wait, write nothing")
    }
    check(!FileManager.default.fileExists(atPath: location.file.path), "nothing written over it")
}
do {
    let location = fresh()
    var a = Mac()
    try a.cloudSync(location, day)
    let written = try Data(contentsOf: location.file)
    try a.cloudSync(location, day + 10)
    check(try Data(contentsOf: location.file) == written, "nothing changed: nothing rewritten")
    let sortedKeys = try JSONDecoder().decode(SettingsFile.self, from: written).settings.keys.sorted()
    check(sortedKeys == defaults.keys.sorted(), "the file only carries the named settings")
    check(SharedFolder.iCloudDrive(home: location.folder)?.folder == nil, "without iCloud Drive: no folder")
}
print(failures == 0 ? "== Ok ==" : "== \(failures) failure(s) ==")
exit(failures == 0 ? 0 : 1)
