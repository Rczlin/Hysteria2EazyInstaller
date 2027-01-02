"""Run with python3 -B panel/tests/cluster_web.py /absolute/path/to/hy2-panel -v."""

import sys
import time
import unittest
from ipaddress import IPv4Address
from urllib.error import HTTPError

from cluster_host import Host, eventually


SETUP = 'cluster-setup'


class ClusterWebTest(unittest.TestCase):
    def host(self, name):
        host = Host(self.binary, name)
        self.addCleanup(host.close)
        return host

    def standalone(self, name):
        host = self.host(name)
        host.start()
        eventually(host.web)
        host.login()
        self.assert_standalone(host)
        return host

    def assert_standalone(self, host):
        self.assertIs(host.get('session')['cluster'], False)
        self.assertIs(host.get(SETUP)['pending'], False)
        self.assertIs(host.get('traffic')['available'], False)
        self.assertFalse(host.identity_path.exists())
        self.assertFalse(host.pending_path.exists())

    def rejected(self, request, *args, codes=(400, 409), **kwargs):
        with self.assertRaises(HTTPError) as error:
            request(*args, **kwargs)
        self.assertIn(error.exception.code, codes)

    def assert_roster(self, controller, *followers):
        members = ((controller, controller.addr), *followers)
        expected = [(host.id, host.name, addr) for host, addr in members]

        # Adding a second voter can briefly cost the founder its lease and
        # sessions. Only retry reads and login, never a membership change.
        def connected():
            try:
                if not controller.get('session')['cluster']:
                    return False
                status = controller.get('cluster')
            except HTTPError as error:
                if error.code != 401:
                    raise
                controller.login()
                return False
            self.assertEqual(status['id'], controller.id)
            if status['leader'] != controller.id:
                return False
            self.assertCountEqual([(n['id'], n['name'], n['addr']) for n in status['nodes']], expected)
            return all(n['connected'] for n in status['nodes'])

        eventually(connected)
        for host, _ in followers:
            eventually(host.web_closed)
            traffic = eventually(lambda: controller.get('traffic', host.id))
            self.assertIs(traffic['available'], False)

    def create(self, host):
        body = {'action': 'create', 'name': host.name, 'addr': host.addr}
        host.id = host.post(SETUP, body)['id']
        self.assertIsInstance(host.id, str)

        def session_expired():
            try:
                session = host.get('session')
            except HTTPError as error:
                if error.code != 401:
                    raise
                return True
            self.assertIs(session['cluster'], False, 'standalone session admitted to cluster')
            return False

        eventually(session_expired)
        self.assert_roster(host)
        self.rejected(host.get, SETUP)
        self.rejected(host.post, SETUP, body)
        self.assert_roster(host)

    def invite(self, controller):
        invitation = controller.post('cluster', {'action': 'invite'})
        self.assertGreater(invitation['expires'], time.time())
        return invitation['ticket']

    def test_setup_requires_an_unscoped_authenticated_request(self):
        host = self.host('first')
        host.start()
        eventually(host.web)
        create = {'action': 'create', 'name': host.name, 'addr': host.addr}
        self.rejected(host.get, SETUP, codes=(401,))
        self.rejected(host.post, SETUP, create, codes=(401,))
        host.login()
        self.rejected(host.post, SETUP, create, marker=False, codes=(401,))
        self.rejected(host.get, SETUP, node='1', codes=(400,))
        self.rejected(host.post, SETUP, create, node='1', codes=(400,))

        defaults = host.get(SETUP)
        self.assertTrue(defaults['name'].strip())
        self.assertLessEqual(len(defaults['name'].encode()), 64)
        # The sandbox shares the runner's routes, which may be loopback-only.
        self.assertIsInstance(defaults['addr'], str)
        if defaults['addr']:
            ip, port = defaults['addr'].split(':')
            self.assertFalse(IPv4Address(ip).is_loopback)
            self.assertIn(port, ('9443', '9444'))
            self.assertNotEqual(port, host.listen.rsplit(':', 1)[1])
        self.assertIs(defaults['pending'], False)
        for body in (
            dict(create, name=' '), dict(create, addr='0.0.0.0:9443'),
            dict(create, addr=host.listen), {'action': 'recover'},
            {'action': 'join', 'name': host.name, 'addr': host.addr, 'ticket': 'not-a-ticket'},
        ):
            self.rejected(host.post, SETUP, body)
            self.assert_standalone(host)
        self.create(host)

    def test_web_join_replay_preflight_and_restart(self):
        controller = self.standalone('first')
        self.create(controller)
        agent = self.standalone('edge')
        ticket = self.invite(controller)
        join = {'action': 'join', 'name': agent.name, 'addr': None, 'ticket': ticket}
        agent.id = agent.post(SETUP, join)['id']
        self.assert_roster(controller, (agent, None))

        voter = self.standalone('second')
        # A spent ticket must not strand a candidate in recovery mode.
        for addr in (None, voter.addr):
            self.rejected(voter.post, SETUP, dict(join, name=voter.name, addr=addr))
            self.assert_standalone(voter)
        self.assert_roster(controller, (agent, None))

        join = dict(join, name=voter.name, addr=voter.addr, ticket=self.invite(controller))
        self.rejected(voter.post, SETUP, dict(join, addr=voter.listen))
        self.assert_standalone(voter)
        # The failed bind must leave this same invitation usable.
        voter.id = voter.post(SETUP, join)['id']
        self.assert_roster(controller, (agent, None), (voter, voter.addr))

        for host in (controller, voter, agent):
            host.stop()
        for host in (voter, agent, controller):
            host.start()
        self.assert_roster(controller, (agent, None), (voter, voter.addr))
        self.rejected(controller.get, SETUP)

    def test_recover_interrupted_second_vote_from_standalone_web(self):
        controller = self.standalone('first')
        self.create(controller)
        voter = self.host('second')
        # As in cluster_process, the second voter's two-member receipt is
        # also a valid pending seed. Stage it outside the cluster directory:
        # recovery belongs to a running standalone panel, not a cold start.
        voter.join(self.invite(controller))
        staged = voter.identity_path.rename(voter.identity_path.parent.parent / 'receipt')
        voter.start()
        eventually(voter.web)
        voter.login()
        self.assert_standalone(voter)
        staged.rename(voter.pending_path)
        self.assertIs(voter.get(SETUP)['pending'], True)
        self.rejected(voter.post, SETUP, {'action': 'create', 'name': 'other', 'addr': voter.addr})
        receipt = voter.post(SETUP, {'action': 'recover'})
        self.assertEqual(receipt['id'], voter.id)
        self.assertFalse(voter.pending_path.exists())
        self.assert_roster(controller, (voter, voter.addr))


if __name__ == '__main__':
    if len(sys.argv) < 2:
        sys.exit(f'usage: {sys.argv[0]} /absolute/path/to/hy2-panel [unittest options]')
    ClusterWebTest.binary = sys.argv.pop(1)
    unittest.main()
