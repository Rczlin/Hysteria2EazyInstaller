"""Loopback-only TLS edge for real panel processes. Requires openssl and bwrap."""

import json
import secrets
import select
import socket
import ssl
import subprocess
import tempfile
import threading
from contextlib import ExitStack, contextmanager
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from socketserver import ThreadingTCPServer

from cluster_host import Host


DOMAINS = ('a.test', 'b.test')


def _tls(directory):
    def openssl(*args):
        subprocess.run(['openssl', *args], cwd=directory, check=True, timeout=10)

    key = ('-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1', '-nodes')
    openssl('req', '-x509', *key, '-subj', '/CN=Test Root', '-days', '1',
            '-addext', 'basicConstraints=critical,CA:TRUE', '-keyout', 'ca.key', '-out', 'ca.pem')
    openssl('req', '-new', *key, '-subj', '/CN=Loopback Edge', '-keyout', 'server.key',
            '-out', 'server.csr')
    names = ','.join('DNS:' + domain for domain in DOMAINS)
    (directory / 'extensions').write_text(f'subjectAltName={names}\nextendedKeyUsage=serverAuth\n')
    openssl('x509', '-req', '-in', 'server.csr', '-CA', 'ca.pem', '-CAkey', 'ca.key',
            '-CAcreateserial', '-days', '1', '-extfile', 'extensions', '-out', 'server.pem')
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(directory / 'server.pem', directory / 'server.key')
    return context


def _payload(data):
    """Reassemble WS data across frames, including masked client frames."""
    result = bytearray()
    pos = 0
    while pos + 2 <= len(data):
        opcode, flags = data[pos:pos + 2]
        pos += 2
        size = flags & 127
        if size >= 126:
            width = 2 if size == 126 else 8
            size = int.from_bytes(data[pos:pos + width], 'big')
            pos += width
        mask = data[pos:pos + 4] if flags & 128 else b''
        pos += len(mask)
        if pos + size > len(data):
            break  # A live connection can have a trailing incomplete frame.
        if (opcode & 15) in (0, 1, 2):
            frame = data[pos:pos + size]
            if mask:
                frame = bytes(value ^ mask[i % 4] for i, value in enumerate(frame))
            result.extend(frame)
        pos += size
    return result


class _Upgrade(BaseHTTPRequestHandler):
    rbufsize = 0  # Never read ahead into the first frame during the handshake.

    def do_GET(self):
        edge = self.server
        origin = 'https://' + self.headers.get('Host', '')
        if (self.path != '/cluster/v1' or self.headers.get('Upgrade', '').lower() != 'websocket'
                or origin not in edge.routes):
            self.send_error(404)
            return
        host = edge.routes[origin]
        pair = edge.access[origin]
        if (origin in edge.blocked or self.headers.get_all('CF-Access-Client-Id') != [pair['id']]
                or self.headers.get_all('CF-Access-Client-Secret') != [pair['secret']]):
            if host.pending_path.exists():
                edge.pending_at_denial.add(origin)
            edge.denied.append(origin)
            self.send_error(403)
            return
        del self.headers['CF-Access-Client-Id']
        del self.headers['CF-Access-Client-Secret']
        if edge.barrier:
            edge.barrier.wait()
        address, port = host.listen.split(':')
        with socket.create_connection((address, int(port)), timeout=10) as backend:
            backend.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            headers = ''.join(f'{k}: {v}\r\n' for k, v in self.headers.items())
            backend.sendall(self.raw_requestline + headers.encode('latin1') + b'\r\n')
            client, server = bytearray(), bytearray()
            edge.streams.append((origin, client, server))
            peers = {self.connection: (backend, client), backend: (self.connection, server)}
            while True:
                if self.connection.pending():
                    ready = [self.connection]
                else:
                    ready, _, _ = select.select(list(peers), [], [], 10)
                    if not ready:
                        return
                for peer in ready:
                    chunk = peer.recv(65536)
                    if not chunk:
                        return
                    destination, capture = peers[peer]
                    capture.extend(chunk)
                    destination.sendall(chunk)

    def log_message(self, *args):
        # Do not log request lines or credentials on rejection.
        pass


class _Proxy(ThreadingTCPServer):
    daemon_threads = True
    barrier = None

    def __init__(self, binary, stack, directory):
        self.binary = binary
        self.stack = stack
        self.directory = directory
        self.context = _tls(directory)
        self.routes = {}
        self.credentials = {}
        self.streams = []
        self.blocked = set()
        self.denied = []
        self.pending_at_denial = set()
        super().__init__(('127.0.0.1', 0), _Upgrade)
        self.stack.callback(self.server_close)
        self.access = {self.origin(name): {'id': secrets.token_hex(16), 'secret': secrets.token_hex(32)}
                       for name in DOMAINS}
        hosts = directory / 'hosts'
        hosts.write_text('127.0.0.1 localhost ' + ' '.join(DOMAINS) + '\n')
        self.mounts = [(hosts, '/etc/hosts'), (directory / 'ca.pem', '/etc/ssl/certs/ca-certificates.crt')]

    def finish_request(self, request, address):
        request.settimeout(10)
        request.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        try:
            with self.context.wrap_socket(request, server_side=True) as tls:
                super().finish_request(tls, address)
        except (ConnectionError, TimeoutError, ssl.SSLError):
            # Polls can be cancelled when the leader changes or a host stops.
            return

    def origin(self, domain):
        return f'https://{domain}:{self.server_address[1]}'

    def host(self, name, domain=None, *, tunnel=False, direct=False):
        """A stopped proxy voter, direct voter, or outbound-only agent by default."""
        with tempfile.NamedTemporaryFile(mode='w', dir=self.directory, delete=False) as access:
            json.dump(self.access, access)
        mounts = [*self.mounts, (access.name, '/etc/hy2-panel/cluster-access.json')]
        host = Host(self.binary, name, mounts=mounts, tunnel_host=domain if tunnel else '')
        self.stack.callback(host.close)
        self.credentials[host] = Path(access.name)
        if domain:
            host.addr = self.origin(domain)
            self.routes[host.addr] = host
        elif not direct:
            host.addr = None
        return host

    def payloads(self):
        for origin, client, server in list(self.streams):
            headers, _, frames = bytes(server).partition(b'\r\n\r\n')
            if headers.startswith(b'HTTP/1.1 101 '):
                yield origin, _payload(bytes(client)), _payload(frames)


@contextmanager
def proxy_hosts(binary):
    """With proxy_hosts(binary) as edge: host = edge.host('one', 'a.test')."""
    with ExitStack() as stack:
        directory = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix='hy2-proxy-')))
        edge = _Proxy(binary, stack, directory)
        thread = threading.Thread(target=edge.serve_forever, args=(0.05,), daemon=True)
        thread.start()
        stack.callback(thread.join)
        stack.callback(edge.shutdown)
        yield edge
