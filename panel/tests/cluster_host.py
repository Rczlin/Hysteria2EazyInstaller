"""Real panel processes with private filesystems and a shared loopback network."""

from __future__ import annotations

import json
import os
import re
import secrets
import signal
import socket
import subprocess
import tempfile
import time
from contextlib import contextmanager
from http.client import IncompleteRead
from http.cookiejar import CookieJar
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import HTTPCookieProcessor, ProxyHandler, Request, build_opener


def eventually(predicate, timeout=25):
    deadline = time.monotonic() + timeout
    while True:
        try:
            result = predicate()
            if result:
                return result
            reason = "condition remained false"
        except HTTPError as error:
            if error.code < 500 and error.code not in (408, 429):
                raise
            reason = f"HTTP {error.code}"
        except (OSError, IncompleteRead, RuntimeError) as error:
            reason = str(error)
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            name = getattr(predicate, "__qualname__", type(predicate).__name__)
            raise AssertionError(f"{name} timed out after {timeout}s: {reason}")
        time.sleep(min(0.2, remaining))


# Hosts may be created before any server binds, and must keep their addresses
# across restarts. Don't let the kernel give two fixtures the same port.
_addresses = set()


def _address():
    while True:
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            addr = "%s:%d" % sock.getsockname()
            if addr not in _addresses:
                _addresses.add(addr)
                return addr


class Host:
    def __init__(self, binary: str, name: str, *, mounts=(), tunnel_host=''):
        self.name = name
        self.addr = _address()
        self.listen = _address()
        self.url = f"http://{self.listen}"
        self._env = dict(os.environ, HY2_LISTEN=self.listen, HY2_TLS="0", HY2_TUNNEL_HOST=tunnel_host)
        self._http = build_opener(ProxyHandler({}), HTTPCookieProcessor(CookieJar()))
        self._password = secrets.token_urlsafe(24)
        self._server = None
        self._state = tempfile.TemporaryDirectory(prefix="hy2-panel-")
        self.state = Path(self._state.name)
        cluster = self.state / "cluster"
        self.identity_path = cluster / "identity.json"
        self.pending_path = cluster / "pending.json"
        self._command = [
            "bwrap", "--die-with-parent",
            "--ro-bind", "/usr", "/usr",
            "--symlink", "usr/bin", "/bin",
            "--symlink", "usr/lib", "/lib",
            "--symlink", "usr/lib64", "/lib64",
            "--dev", "/dev", "--proc", "/proc",
            "--tmpfs", "/etc", "--tmpfs", "/var",
            "--dir", "/etc/hy2-panel",
            "--bind", self._state.name, "/var/lib/hy2-panel",
            "--dir", "/tmp",
        ]
        for source, destination in mounts:
            self._command.extend(("--ro-bind", str(source), destination))
        self._command.extend(("--ro-bind", binary, "/hy2", "--", "/hy2"))
        self._run("password", stdin=self._password)

    def _run(self, *args, stdin=""):
        # Keep credentials out of argv, tracebacks and test output.
        action = " ".join(args[:2])
        try:
            result = subprocess.run(
                [*self._command, *args], env=self._env, text=True, capture_output=True,
                input=stdin + "\n" if stdin else "", timeout=15,
            )
        except subprocess.TimeoutExpired:
            raise RuntimeError(f"{self.name}: {action} timed out") from None
        if result.returncode:
            detail = result.stderr.replace(self._password, "[redacted]")
            if stdin:
                detail = detail.replace(stdin, "[redacted]")
            # Redact opaque key and ticket material before truncating the message.
            detail = re.sub(r"[A-Za-z0-9_+/=-]{24,}", "[redacted]", detail)
            detail = " ".join(detail.split())[:400]
            raise RuntimeError(f"{self.name}: {action} exited {result.returncode}: {detail}")
        return result.stdout.strip()

    def _identity(self) -> str:
        with self.identity_path.open() as file:
            return str(json.load(file)["me"]["id"])

    @contextmanager
    def wrong_pending_key(self, stranger: Host, field: str):
        original = self.pending_path.read_bytes()
        pending = json.loads(original)
        other = json.loads(stranger.identity_path.read_bytes())
        pending[field] = other[field]
        if field == "signing_key":
            # Substitute a valid signing pair; for TLS keep the registered certificate.
            pending["me"]["key"] = other["me"]["key"]
            pending["seed"]["members"][self.id] = pending["me"]
        self.pending_path.write_text(json.dumps(pending))
        try:
            yield
        finally:
            self.pending_path.write_bytes(original)

    def init(self):
        self._run("cluster", "init", self.name, self.addr)
        self.id = self._identity()

    def join(self, ticket: str, voter: bool = True):
        addresses = [self.addr] if voter else []
        self._run("cluster", "join", self.name, *addresses, stdin=ticket)
        self.id = self._identity()

    def invite(self) -> str:
        return self._run("cluster", "invite")

    def cli(self, *args: str) -> dict:
        return json.loads(self._run("cluster", *args))

    def start(self):
        if self._server is not None and self._server.poll() is None:
            raise RuntimeError(f"{self.name}: already running")
        self._server = subprocess.Popen(
            [*self._command, "serve"], env=self._env, start_new_session=True,
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )

    def stop(self):
        server = self._server
        if server is None:
            return
        if server.poll() is None:
            # Signal the panel as well as the bubblewrap supervisor.
            os.killpg(server.pid, signal.SIGTERM)
            try:
                server.wait(timeout=3)
            except subprocess.TimeoutExpired:
                os.killpg(server.pid, signal.SIGKILL)
                server.wait()
        self._server = None

    def close(self):
        self.stop()
        self._state.cleanup()

    def _request(self, path, node=None, body=None, *, marker=True):
        headers = {"X-HY2": "1"} if marker else {}
        if node is not None:
            headers["X-HY2-Node"] = node
        data = None
        if body is not None:
            headers["Content-Type"] = "application/json"
            data = json.dumps(body).encode()
        request = Request(self.url + path, data=data, headers=headers)
        try:
            timeout = 15 if path in ("/api/cluster-probe", "/api/cluster-setup", "/api/source") else 4
            return self._http.open(request, timeout=timeout)
        except HTTPError as error:
            with error:
                if path == "/api/cluster-setup":
                    message = error.read(1025)
                    if len(message) > 1024:
                        raise AssertionError("unbounded enrollment error") from None
                    if body and body.get("ticket") and body["ticket"].encode() in message:
                        raise AssertionError("enrollment error disclosed an invitation") from None
            raise

    def web(self) -> bool:
        try:
            with self._request("/") as response:
                return response.status == 200 and bool(response.read(1))
        except (OSError, IncompleteRead):
            return False

    def web_closed(self) -> bool:
        # An HTTP error or timeout is not evidence that the listener closed.
        host, port = self.listen.split(":")
        try:
            with socket.create_connection((host, int(port)), timeout=1):
                return False
        except ConnectionRefusedError:
            return True

    def login(self) -> None:
        with self._request("/api/login", body={"password": self._password}) as response:
            response.read()

    def get(self, op: str, node: str | None = None) -> dict:
        with self._request(f"/api/{op}", node=node) as response:
            return json.load(response)

    def post(self, op: str, body: dict, node: str | None = None, *, marker=True) -> dict:
        with self._request(f"/api/{op}", node=node, body=body, marker=marker) as response:
            return json.load(response)
