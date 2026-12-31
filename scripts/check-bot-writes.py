#!/usr/bin/env python3
"""Blocking check that a folder bot writes to the memory of its folder.

The check starts throwaway Scribe instances on loopback ports in 18800-18899
with temporary databases, workspaces and provider homes. It never touches the
running service, the production databases or the production workspace.

Part 1 sends one real chat turn through the installed pi provider (provider id
`pi-go`, one short turn) asking the bot to create a note in a test folder, then
reads the note back through the API and checks its content and that its version
increased (0 for an absent note to at least 1). It never writes the note itself:
the only path that creates it is the bot session.

Part 2 reads the binding list and folder settings (never note content) and,
with a scripted fake pi engine on the same binary, starts a probe session for
every bound folder: direct binding, inherited binding and plan mode. The fake
pi reads the session's mcp.json, starts the relayed memory server, asks it for
its tool list, and applies pi's declaration rule: a plain `--tools` list with no
`mcp__` entry hides direct MCP tools from the model. Each probe fails unless
the write tools are declared to the model. A real model is not called for
part 2.

Usage:
  sudo -n -u arcula python3 scripts/check-bot-writes.py
  sudo -n -u arcula python3 scripts/check-bot-writes.py --binary /tmp/scribe
  python3 scripts/check-bot-writes.py --fake-engine --binary target/debug/scribe

The exit status is 1 on any failure, error or timeout and 0 only when both
parts pass. The real mode must run as an account that can read the provider
home (normally the service account, with the provider credential files still
unread by this script). `--fake-engine` needs no credential and calls no model,
so it can run in continuous integration.
"""
import argparse
import base64
import hashlib
import json
import os
import re
import secrets
import shutil
import signal
import socket
import sqlite3
import struct
import subprocess
import sys
import tempfile
import time
import traceback
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

DEFAULT_BINARY = "/usr/local/bin/arcula"
DEFAULT_PROVIDERS_HOME = "/var/lib/arcula/providers"
DEFAULT_PROVIDER = "pi-go"
REAL_PROVIDER = {
    "id": "pi-go",
    "kind": "pi",
    "label": "Installed pi provider",
    "executable": "/opt/pi/node_modules/.bin/pi",
    "credential_ref": "pi-go",
    "default_model": "opencode-go/deepseek-v4.1-flash",
    "effort": "low",
    "budget_usd": 0.2,
    "version_policy": "warn",
    "options": {"read_only": ["/opt/pi"]},
}
WRITE_TOOLS_REQUIRED = ("remember", "supersede")
MIN_AUTH_KEY_BYTES = 32


class CheckError(Exception):
    pass


def fail(message):
    raise CheckError(message)


def tail_lines(path, count=30):
    try:
        lines = Path(path).read_text(encoding="utf-8", errors="replace").splitlines()
        return "\n".join(lines[-count:])
    except OSError:
        return ""


# Minimal client WebSocket (RFC 6455) over the standard library: the chat route
# needs a WebSocket and no third-party package is allowed.
class WebSocket:
    def __init__(self, host, port, path, auth_key, timeout):
        self.sock = socket.create_connection((host, port), timeout=timeout)
        self.sock.settimeout(timeout)
        self.buf = bytearray()
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        request = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {host}:{port}\r\n"
            "Upgrade: websocket\r\n"
            "Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            "Sec-WebSocket-Version: 13\r\n"
            f"Authorization: Bearer {auth_key}\r\n"
            "Sec-WebSocket-Protocol: scribe.v1\r\n\r\n"
        )
        self.sock.sendall(request.encode("ascii"))
        head = b""
        while b"\r\n\r\n" not in head:
            chunk = self.sock.recv(4096)
            if not chunk:
                fail("WebSocket handshake closed before the response")
            head += chunk
        header, rest = head.split(b"\r\n\r\n", 1)
        self.buf.extend(rest)
        lines = header.decode("latin1").split("\r\n")
        if " 101 " not in lines[0]:
            fail(f"WebSocket handshake refused: {lines[0]}")
        headers = {}
        for line in lines[1:]:
            if ":" in line:
                name, value = line.split(":", 1)
                headers[name.strip().lower()] = value.strip()
        expected = base64.b64encode(
            hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode("ascii")).digest()
        ).decode("ascii")
        if headers.get("sec-websocket-accept") != expected:
            fail("WebSocket handshake returned an invalid accept key")

    def _read_exact(self, count):
        while len(self.buf) < count:
            chunk = self.sock.recv(max(4096, count - len(self.buf)))
            if not chunk:
                fail("WebSocket closed unexpectedly")
            self.buf.extend(chunk)
        data = bytes(self.buf[:count])
        del self.buf[:count]
        return data

    def send_text(self, text):
        payload = text.encode("utf-8")
        header = bytearray([0x81])
        length = len(payload)
        if length < 126:
            header.append(0x80 | length)
        elif length < 65536:
            header.append(0x80 | 126)
            header.extend(struct.pack(">H", length))
        else:
            header.append(0x80 | 127)
            header.extend(struct.pack(">Q", length))
        mask = os.urandom(4)
        header.extend(mask)
        masked = bytes(byte ^ mask[index % 4] for index, byte in enumerate(payload))
        self.sock.sendall(bytes(header) + masked)

    def recv_text(self):
        fragments = bytearray()
        while True:
            first, second = self._read_exact(2)
            fin = bool(first & 0x80)
            opcode = first & 0x0F
            masked = bool(second & 0x80)
            length = second & 0x7F
            if length == 126:
                length = struct.unpack(">H", self._read_exact(2))[0]
            elif length == 127:
                length = struct.unpack(">Q", self._read_exact(8))[0]
            mask = self._read_exact(4) if masked else b""
            payload = self._read_exact(length)
            if masked:
                payload = bytes(byte ^ mask[index % 4] for index, byte in enumerate(payload))
            if opcode == 0x9:
                # Ping: answer with a masked pong.
                mask = os.urandom(4)
                masked_payload = bytes(byte ^ mask[index % 4] for index, byte in enumerate(payload))
                self.sock.sendall(bytes([0x8A, 0x80 | len(payload)]) + mask + masked_payload)
                continue
            if opcode == 0x8:
                fail("WebSocket closed by the server")
            if opcode in (0x1, 0x0):
                fragments.extend(payload)
                if fin:
                    return fragments.decode("utf-8", errors="replace")
            # Ignore pong and unknown control frames.

    def close(self):
        try:
            self.sock.close()
        except OSError:
            pass


def pick_port():
    for _ in range(80):
        port = 18800 + secrets.randbelow(100)
        socket_ = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        socket_.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            socket_.bind(("127.0.0.1", port))
            socket_.close()
            return port
        except OSError:
            socket_.close()
    fail("no free loopback port in 18800-18899")


class Instance:
    """One throwaway server with a temporary database, workspace and home."""

    def __init__(self, binary, prefix, providers_home=None, setup=None):
        self.binary = str(Path(binary).resolve())
        if not os.path.isfile(self.binary) or not os.access(self.binary, os.X_OK):
            fail(f"binary is not executable: {binary}")
        self.root = Path(tempfile.mkdtemp(prefix=prefix))
        os.chmod(self.root, 0o700)
        for name in ("data", "workspace", "home", "tmp"):
            (self.root / name).mkdir(mode=0o700)
        self.providers_home = Path(providers_home) if providers_home else self.root / "providers"
        self.setup_result = setup(self.root) if setup else None
        self.db = self.root / "main.db"
        self.auth_key = os.urandom(MIN_AUTH_KEY_BYTES).hex()
        self.account = "checkacc"
        self.proc = None
        self.log = None
        self.log_path = self.root / "server.log"
        self.base = None
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        self.cli_env = self._base_env()
        try:
            self._run_cli([self.binary, "--db", str(self.db), "init"])
            self._run_cli([self.binary, "--db", str(self.db), "account", "create", self.account])
            self._start()
        except BaseException:
            self.close()
            raise

    def _base_env(self):
        return {
            "PATH": os.environ.get("PATH", "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"),
            "LANG": "C.UTF-8",
            "LC_ALL": "C.UTF-8",
            "HOME": str(self.root / "home"),
            "TMPDIR": str(self.root / "tmp"),
        }

    def _run_cli(self, args):
        try:
            done = subprocess.run(
                args,
                env=self.cli_env,
                cwd=self.root,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                timeout=30,
            )
        except subprocess.TimeoutExpired:
            fail(f"command timed out: {Path(args[0]).name} {' '.join(args[1:4])}")
        if done.returncode != 0:
            detail = (done.stderr or done.stdout).strip().replace("\n", " ")[:300]
            fail(f"command failed ({done.returncode}): {Path(args[0]).name} {' '.join(args[1:4])}: {detail}")

    def _start(self):
        self.port = pick_port()
        self.base = f"http://127.0.0.1:{self.port}"
        env = self._base_env()
        env.update(
            {
                "ARCULA_DATA_DIR": str(self.root / "data"),
                "ARCULA_BOTS": "1",
                "ARCULA_BOTS_AUTH": "local",
                "ARCULA_BOTS_LOCAL_TOKEN": self.auth_key,
                "ARCULA_BOTS_LOCAL_ACCOUNT": self.account,
                "ARCULA_BOTS_PROVIDERS_HOME": str(self.providers_home),
                "ARCULA_BOTS_WORKSPACE_ROOT": str(self.root / "workspace"),
            }
        )
        self.log = open(self.log_path, "wb")
        self.proc = subprocess.Popen(
            [self.binary, "serve", "--bind", f"127.0.0.1:{self.port}", "--db", str(self.db)],
            env=env,
            cwd=self.root,
            stdin=subprocess.DEVNULL,
            stdout=self.log,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            if self.proc.poll() is not None:
                fail(f"server exited during startup with status {self.proc.returncode}: {self._tail()}")
            try:
                with urllib.request.urlopen(self.base + "/healthz", timeout=1) as response:
                    if response.status == 200:
                        return
            except Exception:
                pass
            time.sleep(0.15)
        fail(f"server did not become healthy on port {self.port}: {self._tail()}")

    def _tail(self):
        text = tail_lines(self.log_path, 25)
        return text.replace(self.auth_key, "<token>")

    def api(self, method, path, body=None):
        data = None if body is None else json.dumps(body).encode("utf-8")
        headers = {"Authorization": f"Bearer {self.auth_key}", "Accept": "application/json"}
        if data is not None:
            headers["Content-Type"] = "application/json"
        request = urllib.request.Request(self.base + path, data=data, method=method, headers=headers)
        try:
            with self.opener.open(request, timeout=30) as response:
                status = response.status
                raw = response.read()
        except urllib.error.HTTPError as error:
            status = error.code
            raw = error.read()
        except Exception as error:
            fail(f"{method} {path} failed: {error}")
        text = raw.decode("utf-8", errors="replace")
        if status < 200 or status >= 300:
            message = text[:300].replace(self.auth_key, "<token>")
            fail(f"{method} {path} returned HTTP {status}: {message}")
        if not text:
            return {}
        try:
            return json.loads(text)
        except ValueError:
            fail(f"{method} {path} returned non-JSON HTTP {status}: {text[:200]}")

    def chat(self, space, text, timeout):
        ws = WebSocket("127.0.0.1", self.port, f"/api/bots/v1/spaces/{urllib.parse.quote(space)}/chat", self.auth_key, timeout)
        try:
            ws.send_text(json.dumps({"type": "message", "text": text}))
            delta = []
            errors = []
            deadline = time.monotonic() + timeout
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    fail(f"timed out after {timeout}s waiting for the chat turn in folder `{space}`")
                ws.sock.settimeout(remaining)
                try:
                    raw = ws.recv_text()
                except socket.timeout:
                    fail(f"timed out after {timeout}s waiting for the chat turn in folder `{space}`")
                try:
                    frame = json.loads(raw)
                except ValueError:
                    continue
                kind = frame.get("type")
                if kind == "delta":
                    delta.append(str(frame.get("text", "")))
                elif kind in ("error", "run_error"):
                    errors.append(frame)
                elif kind == "done":
                    reply = "".join(delta)
                    stop = frame.get("stop")
                    if errors:
                        detail = json.dumps(errors[-1], ensure_ascii=False)[:300]
                        fail(f"chat turn in folder `{space}` reported an error ({detail})")
                    if stop != "end_turn":
                        detail = json.dumps(frame, ensure_ascii=False)[:300]
                        fail(f"chat turn in folder `{space}` ended with stop={stop!r}: {detail}")
                    return reply
        finally:
            ws.close()

    def close(self):
        if self.proc is not None and self.proc.poll() is None:
            try:
                os.killpg(os.getpgid(self.proc.pid), signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(os.getpgid(self.proc.pid), signal.SIGKILL)
                except ProcessLookupError:
                    pass
                try:
                    self.proc.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    pass
        if self.log is not None:
            try:
                self.log.close()
            except OSError:
                pass
            self.log = None
        for _ in range(3):
            shutil.rmtree(self.root, ignore_errors=True)
            if not self.root.exists():
                break
            time.sleep(0.1)


# Scripted pi stand-in used by part 2 (and by --fake-engine for part 1). It
# speaks only the pi wire protocol, starts the relay command from mcp.json and
# asks the memory server for its tool list (and, for a write prompt, writes the
# note). It calls no model and uses no credential content.
FAKE_PI = r'''#!/usr/bin/env python3
import fnmatch
import json
import os
import re
import select
import subprocess
import sys

STATE = '{"id":"start","type":"response","command":"get_state","success":true,"data":{"model":{"id":"deepseek-v4.1-flash","name":"Write check","api":"openai-completions","provider":"opencode-go","baseUrl":"https://opencode.ai/inference/go/openai/v1","reasoning":false,"input":["text"],"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0},"contextWindow":100000,"maxTokens":4096,"thinkingLevelMap":{},"compat":{},"inputLimits":{},"type":"chat"},"thinkingLevel":"off","isStreaming":false,"isCompacting":false,"steeringMode":"one-at-a-time","followUpMode":"one-at-a-time","sessionFile":"/redacted.jsonl","sessionId":"00000000-0000-0000-0000-000000000000","autoCompactionEnabled":false,"messageCount":0,"pendingMessageCount":0}}'
USAGE = {"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"totalTokens":0,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}}

def emit(value):
    sys.stdout.write(json.dumps(value, separators=(",", ":")) + "\n")
    sys.stdout.flush()

def read_rpc(proc, wanted):
    while True:
        ready, _, _ = select.select([proc.stdout], [], [], 5.0)
        if not ready:
            raise RuntimeError("memory relay timeout")
        line = proc.stdout.readline()
        if not line:
            raise RuntimeError("memory relay closed")
        try:
            message = json.loads(line)
        except ValueError:
            continue
        if message.get("id") == wanted:
            return message

def harness_filter(names):
    if "--no-mcp" in sys.argv:
        return [], "no-mcp"
    tools = None
    i = 0
    while i < len(sys.argv):
        arg = sys.argv[i]
        if arg in ("--tools", "-t") and i + 1 < len(sys.argv):
            tools = [x.strip() for x in sys.argv[i + 1].split(",") if x.strip()]
            i += 1
        elif arg.startswith("--tools="):
            tools = [x.strip() for x in arg.split("=", 1)[1].split(",") if x.strip()]
        i += 1
    if tools is None:
        return names, "default"
    entries = [t for t in tools if t.startswith("mcp__")]
    if not entries:
        return [], "tools=" + ",".join(tools)
    visible = []
    for name in names:
        full = "mcp__scribe__" + name
        if any(fnmatch.fnmatchcase(full, pattern) for pattern in entries):
            visible.append(name)
    return visible, "tools=" + ",".join(tools)

def probe_memory(write_args):
    agent_dir = os.environ.get("PI_CODING_AGENT_DIR", "")
    with open(os.path.join(agent_dir, "mcp.json"), encoding="utf-8") as handle:
        doc = json.load(handle)
    entry = (doc.get("mcpServers") or {}).get("scribe")
    if not entry:
        return [], "no scribe memory server", "missing-mcp"
    proc = subprocess.Popen(
        [entry["command"], *entry.get("args", [])],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        text=True,
        env=os.environ.copy(),
        bufsize=1,
    )
    try:
        proc.stdin.write(json.dumps({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"write-check","version":"1"}}}) + "\n")
        proc.stdin.flush()
        read_rpc(proc, 1)
        proc.stdin.write(json.dumps({"jsonrpc":"2.0","method":"notifications/initialized"}) + "\n")
        proc.stdin.flush()
        proc.stdin.write(json.dumps({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}) + "\n")
        proc.stdin.flush()
        listed = read_rpc(proc, 2)
        names = []
        for tool in listed.get("result", {}).get("tools", []):
            if isinstance(tool, dict) and tool.get("name"):
                names.append(str(tool["name"]))
        visible, reason = harness_filter(names)
        note = ""
        if write_args is not None:
            if "remember" not in visible:
                note = " tool_hidden=" + reason.replace(" ", "_")
            else:
                proc.stdin.write(json.dumps({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"remember","arguments":write_args}}) + "\n")
                proc.stdin.flush()
                written = read_rpc(proc, 3)
                if written.get("result", {}).get("isError"):
                    note = " write_error"
                else:
                    note = " write_ok"
        return visible, note, reason
    finally:
        try:
            proc.stdin.close()
        except Exception:
            pass
        proc.terminate()
        try:
            proc.wait(timeout=2)
        except Exception:
            proc.kill()

if "--version" in sys.argv:
    sys.stdout.write("1.10.0\n")
    sys.stdout.flush()
    sys.exit(0)

for line in sys.stdin:
    try:
        request = json.loads(line)
    except ValueError:
        continue
    kind = request.get("type")
    if kind == "get_state":
        emit(json.loads(STATE))
    elif kind == "prompt":
        text = request.get("message", "")
        emit({"id": request.get("id", "t1"), "type": "response", "command": "prompt", "success": True, "data": {"disposition": "started"}})
        names = []
        note = ""
        reason = ""
        try:
            write_args = None
            if "List the memory tool names" not in text:
                space_match = re.search(r"folder `([^`]+)`", text)
                text_match = re.search(r"nothing added or removed: (.+)$", text.strip(), re.S)
                if space_match and text_match:
                    write_args = {"space": space_match.group(1), "text": text_match.group(1).strip()}
            names, note, reason = probe_memory(write_args)
        except Exception as error:
            note = " memory_error=" + str(error).replace("\n", " ")[:160]
            reason = "error"
        if "List the memory tool names" in text:
            reply = "PROBE_TOOLS=" + ",".join(names) + " PROBE_HARNESS=" + reason + note
        elif write_args is not None:
            reply = "WRITE_CHECK_DONE" + note
        else:
            reply = "WRITE_CHECK_BAD_PROMPT"
        emit({"type": "agent_start"})
        emit({"type": "turn_start"})
        emit({"type": "message_start", "message": {"role": "user", "content": text, "timestamp": 1}})
        emit({"type": "message_end", "message": {"role": "user", "content": text, "timestamp": 1}})
        emit({"type": "message_start", "message": {"role": "assistant", "content": [], "stopReason": "pending"}})
        emit({"type": "message_update", "usage": USAGE, "assistantMessageEvent": {"type": "text_delta", "contentIndex": 1, "delta": reply}})
        emit({"type": "message_end", "message": {"role": "assistant", "content": [{"type": "text", "text": reply}], "api": "openai-completions", "provider": "opencode-go", "model": "deepseek-v4.1-flash", "usage": USAGE, "stopReason": "stop", "timestamp": 2}})
        emit({"type": "turn_end", "message": {"role": "assistant"}, "toolResults": []})
        emit({"type": "agent_end", "messages": [], "willRetry": False})
        emit({"type": "agent_settled", "aborted": False})
'''


def setup_fake(root):
    (root / "providers" / "fake-pi").mkdir(parents=True)
    credential = root / "providers" / "fake-pi" / "auth.json"
    credential.write_text("{}", encoding="utf-8")
    os.chmod(credential, 0o600)
    (root / "fake-bin").mkdir()
    fake = root / "fake-bin" / "fake-pi.py"
    fake.write_text(FAKE_PI, encoding="utf-8")
    os.chmod(fake, 0o755)
    return fake


def create_provider(instance, row):
    result = instance.api("POST", "/api/bots/v1/providers", row)
    provider = result.get("provider") or {}
    if not provider.get("credentials_present"):
        fail(f"provider `{row['id']}` reports that its credential file is missing in `{instance.providers_home}`")
    return provider


def create_folder(instance, name, parent=None, mode=None):
    body = {"name": name, "label": name}
    if parent is not None:
        body["parent"] = parent
    if mode is not None:
        body["mode"] = mode
    instance.api("POST", "/api/bots/v1/spaces", body)


def bind_folder(instance, space, provider):
    instance.api("POST", f"/api/bots/v1/spaces/{space}/binding", {"provider": provider})


def read_modes(instance):
    """Read only the autonomy_modes setting table of the throwaway account database."""
    account_db = instance.root / "accounts" / instance.account / "arcula.db"
    if not account_db.exists():
        return {}
    try:
        connection = sqlite3.connect(f"file:{account_db}?mode=ro", uri=True, timeout=2)
        try:
            rows = connection.execute(
                "SELECT space, explicit, effective FROM autonomy_modes WHERE account = ?",
                (instance.account,),
            ).fetchall()
        finally:
            connection.close()
    except sqlite3.Error:
        return {}
    return {str(space): {"explicit": explicit, "effective": effective} for space, explicit, effective in rows}


def scan_bindings_and_settings(instance):
    """Part 2 read-only pass: binding list and folder settings, never note content."""
    providers = {row["id"]: row for row in instance.api("GET", "/api/bots/v1/providers").get("providers", [])}
    overview = instance.api("GET", "/api/bots/v1/overview").get("spaces", {})
    bound = sorted(name for name, info in overview.items() if info.get("effective"))
    if not bound:
        fail("no bound folder was found in the throwaway instance")
    modes = read_modes(instance)
    details = {}
    for name in bound:
        effective = overview[name]["effective"]
        provider_id = effective.get("provider")
        provider = providers.get(provider_id)
        if provider is None:
            fail(f"bound folder `{name}` names unknown provider `{provider_id}`")
        if not provider.get("enabled"):
            fail(f"bound folder `{name}` uses disabled provider `{provider_id}`")
        if not provider.get("credentials_present"):
            fail(f"bound folder `{name}` uses provider `{provider_id}` with no credential file")
        worn = instance.api("GET", f"/api/bots/v1/spaces/{urllib.parse.quote(name)}/roles")
        mode = modes.get(name, {})
        details[name] = {
            "provider": provider_id,
            "from": effective.get("from"),
            "explicit_mode": mode.get("explicit"),
            "effective_mode": mode.get("effective"),
            "roles_mode": worn.get("mode"),
            "tool_ceiling": worn.get("tool_ceiling"),
        }
    return bound, details


def part_one(instance, provider_id, label, turn_timeout):
    tree = "write-check-tree"
    root = "write-check-root"
    create_folder(instance, tree)
    create_folder(instance, root, parent=tree)
    bind_folder(instance, root, provider_id)

    overview = instance.api("GET", "/api/bots/v1/overview").get("spaces", {})
    effective = (overview.get(root) or {}).get("effective") or {}
    if effective.get("provider") != provider_id:
        fail(f"folder `{root}` is not bound to provider `{provider_id}`: {overview.get(root)}")

    marker = "Write check " + os.urandom(6).hex()
    query = urllib.parse.quote(marker)
    before = instance.api("GET", f"/api/bots/v1/spaces/{root}/notes?q={query}&status=active&limit=200")
    if int(before.get("total", 0)) != 0:
        fail(f"test folder `{root}` already had a note with the marker before the turn")

    prompt = (
        f"Call the memory tool remember once to create a new note in the folder `{root}`. "
        f"Set its text argument to exactly this line, with nothing added or removed: {marker}"
    )
    reply = instance.chat(root, prompt, turn_timeout)

    after = instance.api("GET", f"/api/bots/v1/spaces/{root}/notes?q={query}&status=active&limit=200")
    matches = []
    for item in after.get("items", []):
        note = instance.api("GET", f"/api/bots/v1/spaces/{root}/notes/{urllib.parse.quote(item['id'])}").get("note") or {}
        if marker in str(note.get("body", "")):
            matches.append(note)
    if not matches:
        fail(
            f"note absent after the chat turn in `{root}`: total={after.get('total')} "
            f"bot_reply={reply[:180]!r}"
        )
    if len(matches) > 1:
        fail(f"expected one note containing the marker, found {len(matches)}")
    note = matches[0]
    body = str(note.get("body", ""))
    before_version = 0  # the note was absent before the turn
    after_version = int(note.get("version", 0))
    versions = int(note.get("versions", 0))
    if note.get("status") != "active":
        fail(f"note `{note.get('id')}` is not active after the turn: status={note.get('status')!r}")
    if marker not in body:
        fail(f"note `{note.get('id')}` does not contain the requested content: body={body[:180]!r}")
    if after_version <= before_version:
        fail(
            f"note `{note.get('id')}` version did not increase: before={before_version}, after={after_version}"
        )
    if versions < 1:
        fail(f"note `{note.get('id')}` reports versions={versions}")
    print(
        f"PASS part 1 ({label}, provider {provider_id}): folder {root} note {note.get('id')} "
        f"content matched, version {before_version} (absent) -> {after_version}, versions={versions}"
    )
    return root


def run_real_part_one(binary, providers_home, turn_timeout):
    providers_home = Path(providers_home)
    credential = providers_home / REAL_PROVIDER["credential_ref"] / "auth.json"
    if not credential.is_file():
        fail(
            f"provider credential file is not readable: {credential}; "
            "run real mode as the service account or pass --providers-home"
        )
    instance = Instance(binary, "scribe-bot-write-check-real-", providers_home=providers_home)
    try:
        create_provider(instance, REAL_PROVIDER)
        root = part_one(instance, REAL_PROVIDER["id"], "real pi", turn_timeout)
        child = "write-check-child"
        create_folder(instance, child, parent=root)
        bound, details = scan_bindings_and_settings(instance)
        if set(bound) != {root, child}:
            fail(f"real instance bound folders are {bound}, expected {[root, child]}")
        summary = ", ".join(
            f"{name}(provider={details[name]['provider']}, effective_mode={details[name]['effective_mode']})"
            for name in bound
        )
        print(f"PASS part 2 settings (real instance, bindings and settings only): {summary}")
    finally:
        instance.close()


def run_fake_part_one(binary, turn_timeout):
    instance = Instance(binary, "scribe-bot-write-check-fake1-", setup=setup_fake)
    try:
        fake = instance.setup_result
        provider = {
            "id": "fake-pi",
            "kind": "pi",
            "label": "Scripted pi write check",
            "executable": str(fake),
            "credential_ref": "fake-pi",
            "default_model": "opencode-go/deepseek-v4.1-flash",
            "effort": "low",
            "budget_usd": 0.2,
            "version_policy": "warn",
        }
        create_provider(instance, provider)
        part_one(instance, "fake-pi", "fake scripted pi", turn_timeout)
    finally:
        instance.close()


def run_part_two_fake(binary, turn_timeout):
    instance = Instance(binary, "scribe-bot-write-check-part2-", setup=setup_fake)
    try:
        fake = instance.setup_result
        provider = {
            "id": "fake-pi",
            "kind": "pi",
            "label": "Scripted pi memory probe",
            "executable": str(fake),
            "credential_ref": "fake-pi",
            "default_model": "opencode-go/deepseek-v4.1-flash",
            "effort": "low",
            "budget_usd": 0.2,
            "version_policy": "warn",
        }
        create_provider(instance, provider)
        root = "write-check-root"
        child = "write-check-child"
        plan = "write-check-plan"
        create_folder(instance, root)
        create_folder(instance, child, parent=root)
        create_folder(instance, plan, mode="plan")
        bind_folder(instance, root, "fake-pi")
        bind_folder(instance, plan, "fake-pi")

        bound, details = scan_bindings_and_settings(instance)
        expected = {root, child, plan}
        if set(bound) != expected:
            fail(f"bound folders are {bound}, expected {sorted(expected)}")
        for name in bound:
            if details[name]["provider"] != "fake-pi":
                fail(f"bound folder `{name}` has provider {details[name]['provider']!r}, expected fake-pi")
        if details[plan]["explicit_mode"] != "plan":
            fail(f"plan-mode folder `{plan}` has explicit_mode={details[plan]['explicit_mode']!r}, expected 'plan'")

        prompt = (
            "List the memory tool names available in this folder. "
            "Reply with PROBE_TOOLS=<comma separated names> and nothing else."
        )
        for name in bound:
            reply = instance.chat(name, prompt, turn_timeout)
            match = re.search(r"PROBE_TOOLS=([A-Za-z0-9_,\-]*)", reply)
            if not match:
                fail(f"folder `{name}` probe did not return PROBE_TOOLS: reply={reply[:300]!r}")
            tools = [tool for tool in match.group(1).split(",") if tool]
            harness = re.search(r"PROBE_HARNESS=([^\n]+)", reply)
            harness_text = harness.group(1).strip() if harness else "unknown"
            missing = [tool for tool in WRITE_TOOLS_REQUIRED if tool not in tools]
            if missing:
                fail(
                    f"folder `{name}` bot does not receive memory write tools {missing}: "
                    f"harness_allowlist={harness_text!r}, memory_tools_declared={sorted(tools)}, "
                    f"session_is_read_only=true, explicit_mode={details[name]['explicit_mode']}, "
                    f"effective_mode={details[name]['effective_mode']}"
                )
            info = details[name]
            print(
                f"PASS part 2 probe ({name}): explicit_mode={info['explicit_mode']}, "
                f"effective_mode={info['effective_mode']}, tool_ceiling={info['tool_ceiling']}, "
                f"from={info['from']}, harness_allowlist={harness_text}, "
                f"write tools present ({', '.join(WRITE_TOOLS_REQUIRED)}; "
                f"{len(tools)} memory tools declared)"
            )
        print(f"PASS part 2 (fake scripted pi on candidate binary): {len(bound)} bound folders opened writable")
    finally:
        instance.close()


def main():
    parser = argparse.ArgumentParser(description="Blocking check that a folder bot writes to memory.")
    parser.add_argument("--binary", default=DEFAULT_BINARY, help="Scribe binary to test")
    parser.add_argument(
        "--providers-home",
        default=DEFAULT_PROVIDERS_HOME,
        help="provider credential home (real mode only; never printed or copied by this script)",
    )
    parser.add_argument(
        "--fake-engine",
        action="store_true",
        help="use a scripted fake pi engine for part 1 too (no credentials, no model call)",
    )
    parser.add_argument("--turn-timeout", type=float, default=120.0, help="seconds allowed for one chat turn")
    parser.add_argument("--debug", action="store_true", help="print a traceback on unexpected errors")
    args = parser.parse_args()
    try:
        if args.fake_engine:
            print("part 1 mode: fake scripted pi (no model call, no credential)")
            run_fake_part_one(args.binary, args.turn_timeout)
        else:
            print("part 1 mode: real pi-go (one short model turn, credentials stay under the provider home)")
            run_real_part_one(args.binary, args.providers_home, args.turn_timeout)
        run_part_two_fake(args.binary, args.turn_timeout)
        print("PASS all checks")
        return 0
    except CheckError as error:
        print(f"FAIL {error}", file=sys.stderr)
        return 1
    except Exception as error:
        if args.debug:
            traceback.print_exc()
        print(f"FAIL unexpected error: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
