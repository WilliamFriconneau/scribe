// SPDX-License-Identifier: AGPL-3.0-only
// The rules of a call, tried without a Mac's sound:
// swiftc Sources/Detection.swift Rules/main.swift -o /tmp/rules && /tmp/rules

import Foundation

var failures = 0
func check(_ ok: Bool, _ what: String, _ line: Int = #line) {
    if !ok { failures += 1 }
    print("\(ok ? "ok   " : "FAIL") \(what)\(ok ? "" : " (line \(line))")")
}

let zero = Date(timeIntervalSince1970: 1_800_000_000)
func t(_ s: TimeInterval) -> Date { zero.addingTimeInterval(s) }
let teams = CallApp.named("Teams")!, chrome = CallApp.named("Chrome")!
let facetime = CallApp.named("FaceTime")!
let msTeams = "com.microsoft.teams2", chromeHelper = "com.google.Chrome.helper"

do {
    var d = Detection()
    check(d.poll(["com.apple.VoiceMemos"], at: t(0)).isEmpty, "a dictation is not a call")
    check(d.poll([msTeams], at: t(2)) == [.start(teams)], "Teams takes the microphone: a call")
    check(d.poll([msTeams], at: t(4)).isEmpty, "announced only once")
    check(d.poll([], at: t(6)).isEmpty, "microphone released for a moment ends nothing")
    check(d.poll([msTeams], at: t(12)).isEmpty, "headset changed, the call continues")
    check(d.poll([], at: t(20)).isEmpty, "released again")
    check(d.poll([], at: t(36)) == [.end(teams)], "15 s without microphone: ended")
    check(d.poll([msTeams], at: t(38)) == [.start(teams)], "the next call")
}
do {
    var d = Detection()
    _ = d.poll([chromeHelper], at: t(0))
    check(d.call == chrome, "a browser helper counts for the browser")
    d.dismiss()
    check(d.poll([chromeHelper], at: t(2)).isEmpty, "stopped by hand: does not restart while it holds the microphone")
    check(d.poll([chromeHelper, msTeams], at: t(4)) == [.start(teams)], "another call still starts")
    var e = Detection()
    _ = e.poll([chromeHelper], at: t(0)); e.dismiss()
    _ = e.poll([], at: t(2))
    check(e.poll([chromeHelper], at: t(4)) == [.start(chrome)], "microphone released then taken again: a new call")
}
do {
    var d = Detection()
    check(d.poll(["com.apple.avconferenced"], at: t(0)) == [.start(facetime)], "FaceTime through the system service")
    check(d.poll(["com.apple.avconferenced", msTeams], at: t(2)) == [.end(facetime), .start(teams)], "Teams comes before the system service")
    var e = Detection()
    check(e.poll([chromeHelper, msTeams], at: t(0)) == [.start(teams)], "the calls app before the browser")
    var s = Detection()
    check(s.poll(["com.apple.WebKit.GPU"], ignoredApps: ["Safari"], at: t(0)).isEmpty, "an unwatched app is nothing")
    _ = s.poll(["com.apple.WebKit.GPU"], at: t(2))
    check(s.poll(["com.apple.WebKit.GPU"], ignoredApps: ["Safari"], at: t(4)) == [.end(CallApp.named("Safari")!)], "unchecked during a call: ends at once")
}
do {
    check(!MeetingRules.ended(mine: t(0), others: t(100), at: t(270)), "only one side speaks: it continues")
    check(MeetingRules.ended(mine: t(0), others: t(100), at: t(280)), "3 minutes with nobody: ended")
    check(Segment("appel-61500.caf") == Segment(side: .call, offset: 61500), "a segment is read back by its name")
    check(Segment(Segment(side: .mine, offset: -3).name)?.offset == 0, "never before the start")
    check(Segment("reunion.json") == nil && Segment("moi-x.caf") == nil && Segment("moi-1.m4a") == nil, "nothing else is a segment")
}
print(failures == 0 ? "== Ok ==" : "== \(failures) failure(s) ==")
exit(failures == 0 ? 0 : 1)
