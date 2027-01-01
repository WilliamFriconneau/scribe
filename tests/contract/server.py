# SPDX-License-Identifier: AGPL-3.0-only
"""A throwaway Scribe server on synthetic data, for the contract tests."""
import json
import os
import re
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request


class Server:
    def __init__(self, binary, env=None):
        self.binary = os.path.abspath(binary)
        self.tmp = tempfile.TemporaryDirectory(prefix="scribe-contract-")
        self.env = {
            "PATH": os.environ.get("PATH", ""),
            "HOME": self.tmp.name,
            "ARCULA_DB": os.path.join(self.tmp.name, "arcula.db"),
            "ARCULA_DATA_DIR": self.tmp.name,
            **(env or {}),
        }
        self.run("init")
        self.run("account", "create", "contract")
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            self.port = probe.getsockname()[1]
        self.url = f"http://127.0.0.1:{self.port}"
        self.process = None
        self.ids = 0

    def run(self, *args):
        done = subprocess.run([self.binary, *args], env=self.env, check=True, capture_output=True, text=True)
        return done.stdout

    def key(self, *options):
        out = self.run("key", "create", "contract", *options)
        found = re.findall(r"\b[a-z]{2,4}_[A-Za-z0-9_-]{20,}", out)
        if not found:
            raise RuntimeError("no key in the output of `key create`")
        return found[0]

    def start(self):
        self.process = subprocess.Popen(
            [self.binary, "serve", "--bind", f"127.0.0.1:{self.port}"],
            env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        for _ in range(100):
            try:
                urllib.request.urlopen(self.url + "/healthz", timeout=1).read()
                return
            except (urllib.error.URLError, ConnectionError):
                time.sleep(0.1)
        raise RuntimeError("the server did not start")

    def stop(self):
        if self.process:
            self.process.terminate()
            self.process.wait(timeout=10)
        self.tmp.cleanup()

    def post(self, key, body, headers=None):
        """One POST on /mcp: (HTTP status, decoded answer or None)."""
        request = urllib.request.Request(
            self.url + "/mcp", data=json.dumps(body).encode(), method="POST",
            headers={
                "Content-Type": "application/json",
                "Accept": "application/json, text/event-stream",
                **({"Authorization": f"Bearer {key}"} if key else {}),
                **(headers or {}),
            },
        )
        try:
            with urllib.request.urlopen(request, timeout=20) as answer:
                raw = answer.read()
                return answer.status, json.loads(raw) if raw else None
        except urllib.error.HTTPError as error:
            raw = error.read()
            try:
                return error.code, json.loads(raw)
            except ValueError:
                return error.code, None

    def rpc(self, key, method, params=None, headers=None):
        self.ids += 1
        body = {"jsonrpc": "2.0", "id": self.ids, "method": method, "params": params or {}}
        return self.post(key, body, headers)

    def call(self, key, tool, arguments, headers=None):
        """A tool call: (is error, decoded content)."""
        status, answer = self.rpc(key, "tools/call", {"name": tool, "arguments": arguments}, headers)
        if status != 200 or "result" not in answer:
            raise AssertionError(f"{tool}: HTTP {status}, {answer}")
        result = answer["result"]
        text = result["content"][0]["text"]
        try:
            content = json.loads(text)
        except ValueError:
            content = text
        return bool(result.get("isError")), content
