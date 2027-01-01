#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""The tools offered to assistants, now and with the command list, and their size.

    python3 scripts/tool-list.py <scribe binary>

Runs two throwaway servers on synthetic data and reads `tools/list`. The size is the compact
JSON of the list. Tokens are counted with tiktoken (o200k_base) when it is installed; it is not
the tokenizer of any particular assistant, so compare the figures, do not read them as a bill.
"""
import json
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "tests", "contract"))
from server import Server  # noqa: E402

try:
    import tiktoken

    ENCODING = tiktoken.get_encoding("o200k_base")
except ImportError:
    ENCODING = None


def size(tools):
    text = json.dumps(tools, ensure_ascii=False, separators=(",", ":"))
    tokens = f"{len(ENCODING.encode(text))} tokens (o200k_base)" if ENCODING else f"about {len(text) // 4} tokens (characters / 4)"
    return f"{len(tools)} tools, {len(text)} characters, {tokens}"


def listed(server, key):
    status, answer = server.rpc(key, "tools/list")
    assert status == 200, status
    return answer["result"]["tools"]


def measure(binary, env):
    server = Server(binary, env)
    try:
        admin = server.key("--scope", "admin", "--label", "admin")
        server.start()
        for name in ("inside", "vitals"):
            failed, content = server.call(admin, "space_create", {"name": name, "label": name})
            assert not failed, content
        memory = server.key("--spaces", "inside", "--label", "memory")
        health = server.key("--scope", "health", "--spaces", "vitals", "--label", "health")
        found = {
            "memory key, one folder": listed(server, memory),
            "admin key, no health data": listed(server, admin),
        }
        records = [{"kind": "vitals_day", "id": "2026-01-01", "data": {"date": "2026-01-01", "steps": 10}}]
        failed, content = server.call(health, "health_ingest", {"space": "vitals", "source": "app", "records": records})
        assert not failed, content
        found["admin key, with health data"] = listed(server, admin)
        found["health key"] = listed(server, health)
        return found
    finally:
        server.stop()


def main():
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    current = measure(sys.argv[1], None)
    next_list = measure(sys.argv[1], {"ARCULA_COMMAND_API": "1"})
    for who in current:
        print(f"{who}\n  current: {size(current[who])}\n  command list: {size(next_list[who])}")
    for label, found in (("current", current), ("command list", next_list)):
        names = sorted(tool["name"] for tool in found["admin key, with health data"])
        print(f"\n{label}, admin key: {' '.join(names)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
