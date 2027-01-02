"""Run with python3 -B panel/tests/cluster_proxy.py /absolute/path/to/hy2-panel -v."""

import json
import sys
import threading
import unittest
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from urllib.error import HTTPError

from cluster_host import eventually
from proxy_fixture import proxy_hosts


class ClusterProxyTest(unittest.TestCase):
    def setUp(self):
        stack = ExitStack()
        self.addCleanup(stack.close)
        self.proxy = stack.enter_context(proxy_hosts(self.binary))
        self.first = self.proxy.host('first', 'a.test', tunnel=True)
        self.second = self.proxy.host('second', 'b.test')
        self.first.start()
        eventually(self.first.web)

    def rejected(self, request, *args, codes=(400,), **kwargs):
        with self.assertRaises(HTTPError) as error:
            request(*args, **kwargs)
        self.assertIn(error.exception.code, codes)

    def unregistered(self, host):
        self.assertFalse(host.identity_path.exists())
        self.assertFalse(host.pending_path.exists())

    def test_access_denial_and_crossed_probes_leave_both_hosts_standalone(self):
        a, b = self.first, self.second
        b.start()
        eventually(b.web)
        probe = {'addr': a.addr}
        self.rejected(a.post, 'cluster-probe', probe, codes=(401,))
        a.login()
        b.login()
        self.rejected(a.post, 'cluster-probe', probe, node='1')
        self.assertFalse(self.proxy.streams)

        # Both clients still have the original per-origin credentials on disk.
        expected = self.proxy.access[a.addr]
        self.proxy.access[a.addr] = dict(expected, secret=self.proxy.access[b.addr]['secret'])
        self.rejected(a.post, 'cluster-probe', probe)
        self.rejected(a.post, 'cluster-setup', dict(probe, action='create', name=a.name))
        self.assertEqual(self.proxy.denied, [a.addr, a.addr])
        self.unregistered(a)
        self.proxy.access[a.addr] = expected

        # Make both genuine probe handlers active before forwarding. An echo or
        # a check that merely accepts a WS upgrade would admit the wrong host.
        self.proxy.barrier = threading.Barrier(2, timeout=3)
        with ThreadPoolExecutor(max_workers=2) as pool:
            left = pool.submit(self.rejected, a.post, 'cluster-probe', {'addr': b.addr})
            right = pool.submit(self.rejected, b.post, 'cluster-setup',
                                dict(probe, action='create', name=b.name))
            left.result()
            right.result()
        self.assertFalse(self.proxy.barrier.broken)
        self.proxy.barrier = None
        self.assertEqual({origin for origin, _, _ in self.proxy.streams}, {a.addr, b.addr})
        self.assertTrue(any(server for _, _, server in self.proxy.payloads()),
                        'neither client received a proof from the other panel')
        for host in (a, b):
            self.unregistered(host)
            self.assertFalse(host.get('cluster-setup')['pending'])
            self.assertEqual(host.post('cluster-probe', {'addr': host.addr}), {'ok': True})

    def controller(self, leader, *others, fresh=False):
        eventually(lambda: leader.web() and leader.cli('status')['leader'] == leader.id)
        if fresh:
            self.rejected(leader.get, 'session', codes=(401,))
        leader.login()
        self.assertTrue(leader.get('session')['cluster'])
        expected = {h.id: h.addr for h in (leader, *others)}

        def connected():
            status = leader.get('cluster')
            return (status['leader'] == leader.id
                    and {n['id']: n['addr'] for n in status['nodes']} == expected
                    and all(n['connected'] for n in status['nodes']))

        eventually(connected)
        for host in others:
            if host.addr is None:
                self.assertTrue(host.web_closed(), 'outbound agent opened a listener')
                continue
            if not host.addr.startswith('https://'):
                eventually(host.web_closed)
                continue
            self.assertFalse(host.web_closed(), 'proxy voter stopped its shared listener')
            self.rejected(host._request, '/', codes=(404, 503))
            self.rejected(host.get, 'session', codes=(404, 503))
            self.rejected(host.login, codes=(404, 503))

    def mark(self, leader, target, ip):
        leader.post('source', {'ip': ip, 'known': True}, target.id)
        # Distinguish a real remote job from a cached poll or local execution.
        self.assertIn(ip, json.loads((target.state / 'known-sources.json').read_text()))
        local = leader.state / 'known-sources.json'
        if local.exists():
            self.assertNotIn(ip, json.loads(local.read_text()))

    def create(self, host):
        body = {'action': 'create', 'name': host.name, 'addr': host.addr}
        host.id = host.post('cluster-setup', body)['id']
        self.controller(host, fresh=True)

    def test_inviter_needs_candidate_access_before_registration(self):
        a, b = self.first, self.second
        # Only the inviter lacks the credential for b. Neither b's self-probe
        # nor its authenticated connection to a should encounter a denial.
        self.proxy.credentials[a].write_text(json.dumps({a.addr: self.proxy.access[a.addr]}))
        a.login()
        self.create(a)
        b.start()
        eventually(b.web)
        b.login()
        self.assertEqual(b.post('cluster-probe', {'addr': b.addr}), {'ok': True})
        join = {'action': 'join', 'name': b.name, 'addr': b.addr, 'ticket': a.invite()}
        self.rejected(b.post, 'cluster-setup', join)
        self.assertTrue(any(origin == a.addr and client.startswith(b'\x16\x03')
                            and server.startswith(b'\x16\x03')
                            for origin, client, server in self.proxy.payloads()),
                        'candidate did not reach the inviter over inner TLS')
        self.assertIn(b.addr, self.proxy.denied)
        self.assertNotIn(b.addr, self.proxy.pending_at_denial)
        self.unregistered(b)
        self.assertFalse(b.get('cluster-setup')['pending'])
        self.assertFalse(b.get('session')['cluster'])
        status = a.get('cluster')
        self.assertEqual(status['leader'], a.id)
        self.assertEqual([node['id'] for node in status['nodes']], [a.id])

        # Rewrite the mounted inode while a is running; retry the exact ticket.
        self.proxy.credentials[a].write_text(json.dumps(self.proxy.access))
        b.id = b.post('cluster-setup', join)['id']
        self.controller(a, b)
        self.mark(a, b, '192.0.2.51')

    def test_mixed_voters_web_removal_and_session_after_quorum_loss(self):
        a, b = self.first, self.second
        direct = self.proxy.host('direct', direct=True)
        direct.init()
        direct.start()
        self.controller(direct)
        a.login()
        join = {'action': 'join', 'name': a.name, 'addr': a.addr, 'ticket': direct.invite()}
        a.id = a.post('cluster-setup', join)['id']
        self.controller(direct, a)
        self.mark(direct, a, '192.0.2.61')
        direct.cli('transfer', a.id)
        self.controller(a, direct, fresh=True)
        self.mark(a, direct, '192.0.2.62')

        b.join(a.invite())
        b.start()
        self.controller(a, direct, b)
        # The committed change invalidates the old electorate's lease. The
        # initiating Web request must still receive the successful response.
        self.assertEqual(a.post('cluster', {'action': 'remove', 'id': direct.id}), {})
        eventually(lambda: {n['id'] for n in b.cli('status')['nodes']} == {a.id, b.id})
        self.controller(a, b)

        # Keep the serving process and its shared listener alive throughout a
        # real loss of majority. Restoring the vote must not revive its cookie.
        b.stop()
        eventually(lambda: a.cli('status')['leader'] is None)
        self.assertFalse(a.web_closed())
        self.rejected(a._request, '/', codes=(404, 503))
        b.start()
        self.controller(a, b, fresh=True)

    def test_web_create_cli_join_remote_jobs_and_leadership_transfer(self):
        a, b = self.first, self.second
        edge = self.proxy.host('edge')
        a.login()
        defaults = a.get('cluster-setup')
        self.assertEqual(defaults['proxyAddr'], 'https://a.test')
        self.assertEqual(defaults['addr'], defaults['proxyAddr'])
        self.assertIsInstance(defaults['directAddr'], str)
        self.assertEqual(a.post('cluster-probe', {'addr': a.addr}), {'ok': True})
        self.unregistered(a)
        self.create(a)
        self.assertEqual(a.cli('port'), 0)
        self.rejected(a._request, '/cluster/v1/extra', codes=(404,))

        agent_ticket = a.post('cluster', {'action': 'invite'})['ticket']
        edge.join(agent_ticket, voter=False)
        edge.start()
        self.controller(a, edge)
        candidate_ticket = a.invite()
        self.proxy.blocked.add(b.addr)
        with self.assertRaisesRegex(RuntimeError, 'cluster join exited'):
            b.join(candidate_ticket)
        self.assertIn(b.addr, self.proxy.denied)
        self.unregistered(b)
        self.proxy.blocked.clear()
        b.join(candidate_ticket)
        self.assertEqual(b.cli('port'), 0)
        self.assertTrue(any(origin == b.addr for origin, _, _ in self.proxy.streams),
                        'CLI candidate did not probe its temporary origin')
        b.start()
        self.controller(a, b, edge)
        self.mark(a, b, '192.0.2.31')
        self.mark(a, edge, '192.0.2.32')
        a.cli('transfer', b.id)
        self.controller(b, a, edge, fresh=True)
        self.mark(b, a, '192.0.2.41')
        self.mark(b, edge, '192.0.2.42')
        b.cli('transfer', a.id)
        self.controller(a, b, edge, fresh=True)  # The old browser cookie must be dead.

        # Observe what the TLS-terminating proxy sees, after RFC 6455 unmasking.
        machine = [value.encode() for pair in self.proxy.access.values() for value in pair.values()]
        sensitive = machine + [b'"join"', b'"poll"', b'"raft"', b'"source"', b'192.0.2.']
        for ticket in (agent_ticket, candidate_ticket):
            raw = bytes.fromhex(ticket)
            self.assertFalse(any(value in raw for value in machine), 'Access credential in ticket')
            cluster, _, secret = json.loads(raw)
            sensitive.extend((cluster.encode(), secret.encode(), ticket.encode()))
        tls = set()
        for origin, client, server in self.proxy.payloads():
            if client.startswith(b'\x16\x03') and server.startswith(b'\x16\x03'):
                tls.add(origin)
            self.assertFalse(any(value in client or value in server for value in sensitive),
                             f'{origin}: exposed credential or job inside WebSocket')
        self.assertEqual(tls, {a.addr, b.addr})


if __name__ == '__main__':
    if len(sys.argv) < 2:
        sys.exit(f'usage: {sys.argv[0]} /absolute/path/to/hy2-panel [unittest options]')
    ClusterProxyTest.binary = sys.argv.pop(1)
    unittest.main()
