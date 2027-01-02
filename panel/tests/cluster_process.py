"""Run with python3 panel/tests/cluster_process.py /absolute/path/to/hy2-panel."""

import sys
import unittest
from urllib.error import HTTPError

from cluster_host import Host, eventually


class ClusterProcessTest(unittest.TestCase):
    def host(self, name):
        host = Host(self.binary, name)
        self.addCleanup(host.close)
        return host

    def converge(self, live, members, *, leader=None, auto=False, edited=None):
        """Wait for agreement on the roster and a single serving voter."""
        expected = {host.id for host in members}

        def check():
            dashboards = [host for host in live if host.web()]
            if len(dashboards) != 1 or (leader and dashboards != [leader]):
                names = [host.name for host in dashboards]
                wanted = leader.name if leader else 'one voter'
                raise RuntimeError(f'dashboards: {names}, expected {wanted}')
            serving = dashboards[0]
            for host in live:
                status = host.cli('status')
                if status['leader'] != serving.id or status['auto'] != auto:
                    raise RuntimeError(
                        f"{host.name}: leader={status['leader']} auto={status['auto']}, "
                        f'expected leader={serving.id} auto={auto}'
                    )
                nodes = {node['id']: node for node in status['nodes']}
                if nodes.keys() != expected:
                    raise RuntimeError(f'{host.name}: members={set(nodes)}, expected {expected}')
                if edited:
                    node = nodes[edited.id]
                    if (node['name'], node['group']) != ('edge-west', 'west'):
                        raise RuntimeError(f'{host.name}: agent edit not replicated')
            return serving

        return eventually(check)

    def dashboard(self, leader, agent):
        leader.login()

        def connected():
            status = leader.get('cluster')
            self.assertEqual(status['leader'], leader.id)
            for node in status['nodes']:
                if node['id'] == agent.id and node['connected']:
                    return node
            raise RuntimeError(f'{leader.name}: outbound agent not connected')

        node = eventually(connected)
        self.assertIsNone(node['addr'])
        self.assertFalse(agent.web(), 'outbound agent exposed a dashboard')
        traffic = eventually(lambda: leader.get('traffic', agent.id))
        self.assertIs(traffic['available'], False)

    def test_offline_voter_catches_up_from_new_leader(self):
        first, second, third, fourth = voters = [
            self.host(name) for name in ('one', 'two', 'three', 'four')
        ]
        first.init()
        first.start()
        live = [first]
        self.converge(live, live, leader=first)
        for voter in (second, third):
            voter.join(first.invite())
            voter.start()
            live.append(voter)
            self.converge(live, live, leader=first)

        third.stop()
        fourth.join(first.invite())
        fourth.start()
        live = [first, second, fourth]
        self.converge(live, voters, leader=first)
        first.cli('transfer', fourth.id)
        self.converge(live, voters, leader=fourth)

        # The returning voter has never seen the current leader's identity.
        third.start()
        self.converge(voters, voters, leader=fourth)
        fourth.cli('auto', 'on')
        self.converge(voters, voters, leader=fourth, auto=True)

    def test_membership_dashboard_and_quorum_failover(self):
        first, second, third = voters = [self.host(name) for name in ('one', 'two', 'three')]
        agent = self.host('edge')
        first.init()
        first.start()
        self.converge([first], [first], leader=first)

        # Crash after the founder commits the second vote, before the joiner
        # saves its receipt. With just these two voters the seed is identical.
        second.join(first.invite())
        second.identity_path.rename(second.pending_path)

        def awaiting_second_vote():
            status = first.cli('status')
            registered = {node['id'] for node in status['nodes']}
            return (registered == {first.id, second.id}
                    and status['leader'] is None and not first.web())

        eventually(awaiting_second_vote)
        stranger = self.host('stranger')
        stranger.init()
        for field in ('signing_key', 'tls_key'):
            with self.subTest(field=field), second.wrong_pending_key(stranger, field):
                pending = second.pending_path.read_bytes()
                with self.assertRaisesRegex(RuntimeError, 'cluster recover exited'):
                    second.cli('recover')
                self.assertFalse(second.identity_path.exists())
                self.assertTrue(second.pending_path.is_file())
                self.assertTrue(second.pending_path.read_bytes() == pending)

        second.cli('recover')
        self.assertTrue(second.identity_path.is_file())
        self.assertFalse(second.pending_path.exists())
        first.stop()
        first.start()
        eventually(awaiting_second_vote)
        second.start()
        self.converge([first, second], [first, second], leader=first)

        third.join(first.invite())
        third.start()
        self.converge(voters, voters, leader=first)

        ticket = first.invite()
        agent.join(ticket, voter=False)
        agent.start()
        members = voters + [agent]
        self.converge(voters, members, leader=first)
        self.dashboard(first, agent)
        replay = self.host('replay')
        with self.assertRaises(RuntimeError, msg='a consumed ticket admitted another agent'):
            replay.join(ticket, voter=False)

        first.cli('edit', agent.id, 'edge-west', 'west')
        self.converge(voters, members, leader=first, edited=agent)
        first.cli('transfer', second.id)
        self.converge(voters, members, leader=second, edited=agent)
        self.dashboard(second, agent)

        second.stop()
        # Promotion can be refused while the previous leader's lease is live.
        def promote():
            third.cli('promote')
            return True

        eventually(promote)
        self.converge([first, third], members, leader=third, edited=agent)
        self.dashboard(third, agent)
        second.start()
        self.converge(voters, members, leader=third, edited=agent)

        third.cli('auto', 'on')
        self.converge(voters, members, leader=third, auto=True, edited=agent)
        third.stop()
        majority = [first, second]
        elected = self.converge(majority, members, auto=True, edited=agent)
        self.dashboard(elected, agent)

        # Leave the elected process alive. Its outbound agent cannot supply a vote.
        peer = second if elected is first else first
        peer.stop()

        def isolated():
            status = elected.cli('status')
            if status['leader'] == elected.id or elected.web():
                raise RuntimeError(f'{elected.name}: still serving without a voting majority')
            return True

        eventually(isolated)
        self.assertFalse(agent.web())
        peer.start()
        self.converge(majority, members, auto=True, edited=agent)
        third.start()
        recovered = self.converge(voters, members, auto=True, edited=agent)
        self.dashboard(recovered, agent)

        recovered.cli('remove', agent.id)
        self.converge(voters, voters, leader=recovered, auto=True)
        cluster = recovered.get('cluster')
        self.assertNotIn(agent.id, {node['id'] for node in cluster['nodes']})
        # The same authenticated session can read local traffic only when scoped.
        self.assertIs(recovered.get('traffic', recovered.id)['available'], False)
        for target in (agent.id, None):
            with self.subTest(target=target):
                with self.assertRaises(HTTPError) as rejected:
                    recovered.get('traffic', target)
                self.assertEqual(rejected.exception.code, 400)


if __name__ == '__main__':
    if len(sys.argv) < 2:
        sys.exit(f'usage: {sys.argv[0]} /absolute/path/to/hy2-panel [unittest options]')
    ClusterProcessTest.binary = sys.argv.pop(1)
    unittest.main()
