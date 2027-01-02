#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Black box contract of the write calls that clients depend on, on synthetic data.

    python3 -I tests/contract/contract.py <scribe binary>            compare with golden.json
    python3 -I tests/contract/contract.py <scribe binary> --record   write golden.json
    python3 -I tests/contract/contract.py <scribe binary> --command-api
                                                     the same calls through the command list

`golden.json` holds, from the release it was recorded on, the arguments of each tool and the
shape of each answer. A later build may add arguments and answer fields; it may not remove or
retype one, require a new argument, or change an outcome or an error code.
"""
import base64
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from server import Server  # noqa: E402

GOLDEN = os.path.join(HERE, "golden.json")
# Answer fields whose value is part of the contract, not only its type.
LITERAL = ("outcome", "code", "protocolVersion")

TOOLS = (
    "space_create space_move space_retire alias_set alias_remove remember remember_many supersede "
    "retire restore pin tags_set move confirm daily_append file_put file_retire base_create "
    "base_list base_rows base_add base_update base_retire base_drop health_ingest health_targets "
    "health_status health_raw_put health_symptoms health_statuses health_status_set health_status_end "
    "card_add card_claim card_renew card_release card_move card_block card_unblock card_assign "
    "card_comment card_retire"
).split()


def shape(value, name=None):
    if isinstance(value, dict):
        return {key: shape(item, key) for key, item in value.items()}
    if isinstance(value, list):
        merged = None
        for item in value:
            found = shape(item)
            if isinstance(merged, dict) and isinstance(found, dict):
                merged = {**found, **merged}
            elif merged is None:
                merged = found
        return [] if merged is None else [merged]
    if name in LITERAL:
        return {"is": value}
    if value is None:
        return "null"
    if isinstance(value, bool):
        return "boolean"
    if isinstance(value, (int, float)):
        return "number"
    return "string"


def breaks(expected, found, where):
    """Where `found` no longer honours `expected`."""
    if isinstance(expected, dict):
        if not isinstance(found, dict):
            return [f"{where}: {found!r} instead of an object"]
        out = []
        for key, item in expected.items():
            if key not in found:
                out.append(f"{where}.{key}: gone")
            else:
                out += breaks(item, found[key], f"{where}.{key}")
        return out
    if isinstance(expected, list):
        if not isinstance(found, list) or (expected and not found):
            return [f"{where}: {found!r} instead of a filled list"]
        return breaks(expected[0], found[0], f"{where}[]") if expected else []
    return [] if expected == found else [f"{where}: {found!r} instead of {expected!r}"]


def schema_breaks(name, expected, found):
    out = []
    for argument, kind in expected["arguments"].items():
        if argument not in found["arguments"]:
            out.append(f"tool {name}: argument {argument} gone")
        elif found["arguments"][argument] != kind:
            out.append(f"tool {name}: argument {argument} is {found['arguments'][argument]}, was {kind}")
    added = set(found["required"]) - set(expected["required"])
    if added:
        out.append(f"tool {name}: now requires {sorted(added)}")
    return out


class Scenario:
    def __init__(self, server):
        self.server = server
        self.tools = {}
        self.steps = {}
        self.called = set()
        self.listed = set()

    def offered(self, key):
        status, answer = self.server.rpc(key, "tools/list")
        assert status == 200, status
        for tool in answer["result"]["tools"]:
            self.listed.add(tool["name"])
            if tool["name"] in TOOLS:
                schema = tool["inputSchema"]
                self.tools.setdefault(tool["name"], {
                    "arguments": {k: v.get("type") for k, v in schema.get("properties", {}).items()},
                    "required": sorted(schema.get("required", [])),
                })

    def step(self, name, key, tool, arguments, error=None, headers=None):
        """One call, recorded under `name`. `error` is the expected error code, if any."""
        failed, content = self.server.call(key, tool, arguments, headers)
        self.called.add(tool)
        if os.environ.get("CONTRACT_DEBUG"):
            print(name, "ERR" if failed else "ok", json.dumps(content)[:230])
        if error is None:
            assert not failed, f"{name}: {content}"
        else:
            assert failed, f"{name}: accepted, expected {error}: {content}"
            assert content["error"]["code"] == error, f"{name}: {content}"
        assert name not in self.steps, name
        self.steps[name] = shape(content)
        return content


def scenario(server, admin, health, limited):
    run = Scenario(server)
    step = run.step

    status, answer = server.rpc(admin, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "contract", "version": "1"}})
    assert status == 200
    result = answer["result"]
    assert result["serverInfo"]["name"] == "arcula", result["serverInfo"]
    run.steps["initialize"] = shape(result)
    assert server.post(admin, {"jsonrpc": "2.0", "method": "notifications/initialized"})[0] == 202
    for key in (None, "not-a-key"):
        assert server.rpc(key, "tools/list")[0] == 401, "a call without a valid key"
    run.offered(admin)
    run.offered(health)

    # Folders and notes.
    step("space_create", admin, "space_create", {"name": "garden", "label": "Garden"})
    step("space_create child", admin, "space_create", {"name": "shed", "label": "Shed", "parent": "garden"})
    step("space_create vitals", admin, "space_create", {"name": "vitals", "label": "Vitals"})
    step("space_move", admin, "space_move", {"name": "shed", "label": "Tool shed"})

    note = {"space": "garden", "text": "Contract note\nFirst body."}
    created = step("remember", admin, "remember", note)
    assert created["outcome"] == "created", created
    note_id = created["fact"]["id"]
    again = step("remember duplicate", admin, "remember", note)
    assert again["outcome"] == "duplicate" and again["existing_id"] == note_id, again
    step("alias_set", admin, "alias_set", {"name": "contract-note", "id": note_id})
    through = step("read through alias", admin, "read", {"id": "@contract-note"})
    assert json.dumps(through).count(note_id) >= 1, through
    step("remember unknown space", admin, "remember", {"space": "nowhere", "text": "x"}, error="space_not_found")
    step("remember without text", admin, "remember", {"space": "garden"}, error="invalid_argument")
    step("remember_many", admin, "remember_many", {"space": "garden", "notes": [{"text": "Many one\nalpha"}, {"text": "Many two\nbeta"}]})

    replaced = step("supersede", admin, "supersede", {"id": note_id, "text": "Contract note\nSecond version.", "reason": "newer"})
    assert replaced["outcome"] == "superseded", replaced
    current = replaced["fact"]["id"]
    step("supersede replaced note", admin, "supersede", {"id": note_id, "text": "x\ny", "reason": "late"}, error="note_not_active")
    stale = step("supersede stale version", admin, "supersede", {"id": current, "text": "x\ny", "reason": "late", "expected_version": 99})
    assert stale["outcome"] == "conflict", stale
    step("pin", admin, "pin", {"id": current})
    step("tags_set", admin, "tags_set", {"id": current, "tags": ["contract", "etat"]})
    step("confirm", admin, "confirm", {"id": current})
    moved = step("move", admin, "move", {"ids": [current], "to_space": "shed"})
    assert moved["moved"] == [current] and moved["to_space"] == "shed", moved
    moved_read = step("move read", admin, "read", {"id": current})
    assert moved_read["id"] == current and moved_read["space"] == "shed", moved_read
    step("retire", admin, "retire", {"id": current, "reason": "done"})
    step("restore", admin, "restore", {"id": current})
    step("retire unknown", admin, "retire", {"id": "0" * 32, "reason": "none"}, error="note_not_found")
    step("daily_append", admin, "daily_append", {"text": "Daily line", "date": "2026-01-02"})

    # Older names, answered but no longer listed.
    step("old memory_write", admin, "memory_write", {"space": "garden", "title": "Old name", "body": "kept"})
    step("old memory_search", admin, "memory_search", {"query": "kept"})
    step("old spaces_list", admin, "spaces_list", {})
    spare = step("old memory_write spare", admin, "remember", {"space": "garden", "text": "Spare note\nunused"})["fact"]["id"]
    step("old memory_retract unknown", admin, "memory_retract", {"space": "garden", "note_id": "0" * 32}, error="note_not_found")
    step("old memory_retract other folder", admin, "memory_retract", {"space": "shed", "note_id": spare}, error="note_not_found")
    step("old memory_retract", admin, "memory_retract", {"space": "garden", "note_id": spare})
    step("old memory_search after refusals", admin, "memory_search", {"query": "kept"})

    # Note state commands where they answer something else than "ok".
    kept = step("state remember", admin, "remember", {"space": "garden", "text": "State note\nFirst."})["fact"]["id"]
    newer = step("state supersede", admin, "supersede", {"id": kept, "text": "State note\nSecond.", "reason": "newer"})["fact"]["id"]
    step("pin replaced", admin, "pin", {"id": kept}, error="note_not_active")
    step("unpin replaced", admin, "pin", {"id": kept, "pinned": False}, error="note_not_active")
    step("tags_set replaced", admin, "tags_set", {"id": kept, "tags": ["late"]}, error="note_replaced")
    step("confirm replaced", admin, "confirm", {"id": kept}, error="not_a_state_note")
    step("restore not retired", admin, "restore", {"id": newer}, error="note_not_retired")
    step("confirm without etat", admin, "confirm", {"id": newer}, error="not_a_state_note")
    step("pin by prefix", admin, "pin", {"id": newer[:12]})
    step("unpin", admin, "pin", {"id": newer, "pinned": False})
    step("tags_set to etat", admin, "tags_set", {"id": newer, "tags": ["etat"]})
    step("confirm again", admin, "confirm", {"id": newer})
    step("retire replaced", admin, "retire", {"id": kept, "reason": "old"})
    step("restore replaced", admin, "restore", {"id": kept}, error="note_replaced")
    step("retire state note", admin, "retire", {"id": newer, "reason": "done"})
    twice = step("retire twice", admin, "retire", {"id": newer, "reason": "done"})
    assert twice["outcome"] == "unchanged", twice
    step("pin retired", admin, "pin", {"id": newer}, error="note_not_active")
    step("tags_set retired", admin, "tags_set", {"id": newer, "tags": ["late"]}, error="note_not_active")
    step("confirm retired", admin, "confirm", {"id": newer}, error="note_not_active")
    step("restore after retire twice", admin, "restore", {"id": newer})
    step("limited key pin outside", limited, "pin", {"id": newer}, error="note_not_found")
    step("limited key retire outside", limited, "retire", {"id": newer, "reason": "x"}, error="note_not_found")

    # Moves of active, same-folder, retired, replaced and unknown notes.
    same = step("move same folder remember", admin, "remember", {"space": "garden", "text": "Move same\nbody"})["fact"]["id"]
    step("move same folder", admin, "move", {"ids": [same], "to_space": "garden"})
    retired_note = step("move retired remember", admin, "remember", {"space": "garden", "text": "Move retired\nbody"})["fact"]["id"]
    step("move retired retire", admin, "retire", {"id": retired_note, "reason": "done"})
    step("move retired note", admin, "move", {"ids": [retired_note], "to_space": "shed"}, error="note_not_active")
    replaced_note = step("move replaced remember", admin, "remember", {"space": "garden", "text": "Move replaced\nfirst"})["fact"]["id"]
    step("move replaced supersede", admin, "supersede", {"id": replaced_note, "text": "Move replaced\nsecond", "reason": "newer"})
    step("move replaced note", admin, "move", {"ids": [replaced_note], "to_space": "shed"}, error="note_replaced")
    step("move unknown note", admin, "move", {"ids": ["0" * 32], "to_space": "shed"}, error="note_not_found")
    step("move unknown space", admin, "move", {"ids": [same], "to_space": "nowhere"}, error="space_not_found")

    # New notes and new versions, with rows written beside them.
    log = step("writes base_create", admin, "base_create", {"space": "garden", "name": "Log", "columns": [
        {"name": "day", "kind": "date", "required": True}, {"name": "count", "kind": "integer"}, {"name": "what", "kind": "text"}]})
    log_id = (log.get("base") or log)["id"]
    entry = {"base": "Log", "values": {"day": "2026-01-03", "count": 2, "what": "sown"}}
    first = step("remember with row", admin, "remember", {"space": "garden", "text": "Sowing\nbeans", "row": entry, "at": 1700000000})
    step("remember with rows and origin", admin, "remember", {"space": "garden", "text": "Watering\ntwice", "origin": ["contract", "n-1"],
        "rows": [{"base": log_id, "values": {"day": "2026-01-04"}, "origin": ["contract", "w-1"]}, {"base": log_id, "values": {"day": "2026-01-05", "count": 7}}]})
    step("remember replayed origin", admin, "remember", {"space": "garden", "text": "Watering\nagain", "origin": ["contract", "n-1"]})
    step("remember replayed row", admin, "remember", {"space": "garden", "text": "Weeding\nsaturday",
        "row": {"base": "Log", "values": {"day": "2026-01-06"}, "origin": ["contract", "w-1"]}})
    step("remember row unknown base", admin, "remember", {"space": "garden", "text": "Pruning\napples", "row": {"base": "Nothing", "values": {}}}, error="base_not_found")
    step("remember row bad value", admin, "remember", {"space": "garden", "text": "Pruning\npears", "row": {"base": "Log", "values": {"day": "soon"}}}, error="invalid_argument")
    step("remember in two folders", admin, "remember", {"space": "garden", "text": "Compost\nturned", "also_in": ["shed"], "tags": ["Soil"]})
    step("remember_many with rows", admin, "remember_many", {"space": "garden", "notes": [
        {"text": "Harvest one\ncarrots", "row": {"base": "Log", "values": {"day": "2026-01-07", "count": 1}}},
        {"text": "Harvest two\nleeks", "tags": ["etat"]}, {"text": "Sowing\nbeans"}]})
    step("remember forced", admin, "remember", {"space": "garden", "text": "Sowing\nbeans", "force": True})
    step("writes base_rows", admin, "base_rows", {"base": log_id})
    same = {"base": "Log", "values": {"day": "2026-01-09"}, "origin": ["contract", "w-2"]}
    pair = step("remember_many same row twice", admin, "remember_many", {"space": "garden", "notes": [
        {"text": "Mulch\nfront bed", "row": same}, {"text": "Netting\nover the berries", "row": same}]})
    assert [note["rows"][0]["outcome"] for note in pair] == ["created", "replayed"], pair

    chain = first["fact"]["id"]
    step("writes pin", admin, "pin", {"id": chain})
    kept_tags = step("supersede pinned note", admin, "supersede", {"id": chain, "text": "Sowing\nbeans, row two", "reason": "more"})["fact"]["id"]
    step("writes read old version", admin, "read", {"id": chain})
    step("supersede twice", admin, "supersede", {"id": chain, "text": "x\ny", "reason": "late"}, error="note_not_active")
    tagged = step("supersede with tags", admin, "supersede", {"id": kept_tags, "text": "Sowing\nbeans, row three", "reason": "tags", "tags": ["Soil"], "expected_version": 1})["fact"]["id"]
    step("writes history", admin, "history", {"id": tagged})
    step("writes retire", admin, "retire", {"id": tagged, "reason": "done"})
    step("supersede retired", admin, "supersede", {"id": tagged, "text": "x\ny", "reason": "late"}, error="note_not_active")
    step("supersede unknown", admin, "supersede", {"id": "0" * 32, "text": "x\ny", "reason": "late"}, error="note_not_found")
    step("limited key supersede outside", limited, "supersede", {"id": kept_tags, "text": "x\ny", "reason": "late"}, error="note_not_found")

    # Data tables.
    columns = [{"name": "day", "kind": "date", "required": True}, {"name": "count", "kind": "integer"}]
    table = step("base_create", admin, "base_create", {"space": "garden", "name": "Harvest", "columns": columns})
    base = (table.get("base") or table)["id"]
    row = {"values": {"day": "2026-01-01", "count": 3}, "origin": ["contract", "row-1"]}
    added = step("base_add", admin, "base_add", {"base": base, "rows": [row]})
    replay = step("base_add same origin", admin, "base_add", {"base": base, "rows": [row]})
    assert json.dumps(replay).count("replayed") >= 1, replay

    # A write replayed by the front buffer is applied once and answered the same.
    queued = {"base": base, "rows": [{"values": {"day": "2026-01-02", "count": 4}}]}
    header = {"X-Arcula-Queue-Id": "contract-queue-1"}
    first = step("base_add queued", admin, "base_add", queued, headers=header)
    second = step("base_add queued again", admin, "base_add", queued, headers=header)
    assert first == second, (first, second)
    rows = step("base_rows", admin, "base_rows", {"base": base})
    listed = rows["items"]
    assert len(listed) == 2, ("the queued write must be applied once", rows)
    updated = step("base_update", admin, "base_update", {"row": listed[0]["id"], "values": {"day": "2026-01-02", "count": 5}, "reason": "recount"})
    step("base_retire", admin, "base_retire", {"row": listed[1]["id"], "reason": "gone"})
    step("base_list", admin, "base_list", {"space": "garden"})
    step("base_drop with active rows", admin, "base_drop", {"base": base, "reason": "end"}, error="invalid_argument")
    step("base_retire last", admin, "base_retire", {"row": updated["id"], "reason": "gone"})
    step("base_drop", admin, "base_drop", {"base": base, "reason": "end"})

    # Files.
    content = base64.b64encode(b"synthetic contract file").decode()
    put = step("file_put", admin, "file_put", {"space": "garden", "name": "contract.txt", "base64": content, "mime": "text/plain"})
    step("file_put same if_absent", admin, "file_put", {"space": "garden", "name": "contract.txt", "base64": content, "if_absent": True})
    step("file_retire", admin, "file_retire", {"id": (put.get("file") or put)["id"], "reason": "end"})

    # Task cards.
    card = step("card_add", admin, "card_add", {"space": "garden", "title": "Contract task", "body": "text"})
    card_id = card["ids"][0]
    held = step("card_claim", admin, "card_claim", {"id": card_id, "agent": "contract"})
    hold = {"id": card_id, "token": held["token"], "agent": "contract"}
    step("card_renew", admin, "card_renew", hold)
    step("card_comment", admin, "card_comment", {"id": card_id, "text": "note", "agent": "contract"})
    step("card_assign", admin, "card_assign", {**hold, "assignee": "someone"})
    step("card_block", admin, "card_block", {**hold, "reason": "waiting"})
    step("card_unblock", admin, "card_unblock", hold)
    step("card_claim held", admin, "card_claim", {"id": card_id, "agent": "other"}, error="card_held")
    step("card_move", admin, "card_move", {**hold, "to": "fait", "result": "done"})
    other = step("card_add second", admin, "card_add", {"space": "garden", "title": "Second task"})
    other_id = other["ids"][0]
    taken = step("card_claim second", admin, "card_claim", {"id": other_id, "agent": "contract"})
    step("card_release", admin, "card_release", {"id": other_id, "token": taken["token"], "agent": "contract"})
    step("card_retire", admin, "card_retire", {"id": other_id, "reason": "not needed"})

    # Health writers: a health key, limited to one folder.
    records = [
        {"kind": "vitals_day", "id": "2026-01-01", "data": {"date": "2026-01-01", "steps": 1200}},
        {"kind": "symptom", "id": "symptom-1", "data": {"at": "2026-01-01T08:00:00+01:00", "category": "headache", "intensity": "leger"}},
        {"kind": "status_period", "id": "00000000-0000-4000-8000-000000000001", "data": {"type": "malade", "debut": "2026-01-01", "modifie_le": "2026-01-01T09:00:00+01:00"}},
    ]
    batch = {"space": "vitals", "source": "app", "records": records}
    step("health_ingest", health, "health_ingest", batch)
    step("health_ingest replay", health, "health_ingest", batch)
    step("health_targets", health, "health_targets", {})
    step("health_status", health, "health_status", {"space": "vitals"})
    step("health_symptoms", health, "health_symptoms", {"space": "vitals"})
    step("health_statuses", health, "health_statuses", {"space": "vitals"})
    raw = {"space": "vitals", "name": "raw__export.json", "base64": base64.b64encode(b"{}").decode(), "mime": "application/json", "if_absent": True}
    step("health_raw_put", health, "health_raw_put", raw)
    step("health_raw_put again", health, "health_raw_put", raw)
    step("health key refused note", health, "remember", {"space": "vitals", "text": "x"}, error="unknown_tool")

    period = {"space": "vitals", "id": "00000000-0000-4000-8000-000000000002", "type": "malade", "debut": "2026-01-05"}
    step("health_status_set", admin, "health_status_set", period)
    step("health_status_end", admin, "health_status_end", {"space": "vitals", "id": period["id"], "fin": "2026-01-06T08:00:00+01:00"})

    # A key limited to one folder.
    step("limited key writes inside", limited, "remember", {"space": "shed", "text": "Inside\nallowed"})
    step("limited key refused outside", limited, "remember", {"space": "vitals", "text": "Outside\nrefused"}, error="space_not_allowed")
    step("unknown tool", admin, "no_such_tool", {}, error="unknown_tool")

    step("alias_remove", admin, "alias_remove", {"name": "contract-note"})
    step("space_retire not empty", admin, "space_retire", {"space": "shed"}, error="space_not_empty")
    step("space_create empty", admin, "space_create", {"name": "cellar", "label": "Cellar"})
    step("space_retire", admin, "space_retire", {"space": "cellar"})
    # Health tools may be listed only once health data exists.
    run.offered(admin)
    return run


def main():
    if len(sys.argv) < 2:
        print(__doc__)
        return 2
    record = "--record" in sys.argv[2:]
    command_api = "--command-api" in sys.argv[2:]
    if record and command_api:
        print("the contract is recorded from the current list only")
        return 2
    server = Server(sys.argv[1], {"ARCULA_COMMAND_API": "1"} if command_api else None)
    try:
        admin = server.key("--scope", "admin", "--label", "admin")
        server.start()
        failed, content = server.call(admin, "space_create", {"name": "keys", "label": "Keys"})
        assert not failed, content
        health = server.key("--scope", "health", "--spaces", "vitals", "--label", "health")
        limited = server.key("--spaces", "shed", "--label", "limited")
        run = scenario(server, admin, health, limited)
    finally:
        server.stop()

    found = {"tools": run.tools, "steps": run.steps}
    if record:
        with open(GOLDEN, "w") as out:
            json.dump(found, out, indent=1, sort_keys=True)
            out.write("\n")
        print(f"recorded {len(run.tools)} tools and {len(run.steps)} calls")
        return 0
    with open(GOLDEN) as source:
        golden = json.load(source)
    problems = []
    if command_api and ("folders" not in run.listed or "supersede" in run.listed):
        problems.append("the command list is not the one served")
    for name, expected in golden["tools"].items():
        if name not in run.tools:
            # An older name is answered without being listed: its calls below prove it.
            if not command_api:
                problems.append(f"tool {name}: no longer offered")
            elif name not in run.called:
                problems.append(f"tool {name}: not offered and not called")
        else:
            problems += schema_breaks(name, expected, run.tools[name])
    for name, expected in golden["steps"].items():
        if name not in run.steps:
            problems.append(f"call {name}: not run")
        else:
            problems += breaks(expected, run.steps[name], name)
    for problem in problems:
        print(problem)
    print(f"contract: {len(golden['tools'])} tools, {len(golden['steps'])} calls, {len(problems)} break(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
