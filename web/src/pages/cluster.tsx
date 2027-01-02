import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ComponentProps, type ReactNode } from 'react'
import {
  Activity, ArrowRightLeft, ChevronDown, ChevronRight, Ellipsis, MonitorSmartphone, Network,
  Pencil, Plus, RefreshCw, Server, Trash2,
} from 'lucide-react'
import { toast } from 'sonner'
import { directions } from '@/components/rate-chart'
import { Callout, CopyButton, Loading, Spinner, type Confirmation } from '@/components/shared'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardFooter, CardHeader } from '@/components/ui/card'
import { Dialog } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Menu, MenuContent, MenuItem, MenuTrigger } from '@/components/ui/menu'
import { Metric } from '@/components/ui/metric'
import { PageHeader, Toolbar } from '@/components/ui/page'
import { Segmented } from '@/components/ui/segmented'
import { Switch } from '@/components/ui/switch'
import { clusterAction, message, nodeService, useAction, useQuery, type QueryState } from '@/lib/api'
import { candidateAddress, joinCommand, memberLabels, summarizeCluster, type ClusterStatus, type ClusterSummary, type MemberReport } from '@/lib/cluster'
import { format, quantity } from '@/lib/traffic'
import '@/styles/cluster.css'

type ClusterProps = { onSelect: (id: string, name: string) => void; confirm: (value: Confirmation) => void }
type Edit = { node: MemberReport; trigger?: HTMLElement }
type Invitation = { value: string; expires: number }
const totals = [['today', '今日'], ['month', '本月'], ['total', '累计']] as const
const batchActions = [
  ['start', '启动', '将按各节点的当前配置启动 Hysteria 2。'],
  ['restart', '重启', '已有连接将短暂中断，客户端可能需要重新连接。'],
  ['stop', '停止', '所有客户端将断开，手动启动前无法使用这些节点。'],
  ['update-core', '更新内核', '将下载并安装最新的 Hysteria 2 内核，已有连接可能短暂中断。'],
] as const
type BatchResult = { action: string; results: { id: string; name: string; error?: string }[] }
const twoVoters = '只有两台投票节点时，任一台离线都会使面板失去多数票，无法管理或切换主控。建议部署三台。'
const relogin = '切换后请使用新主控已确认的管理网址和该机的面板密码登录。地址不明时，在新主控运行 hy2 panel info 查询。集群通信地址不一定提供管理网页，原域名和 Cloudflare Tunnel 不会自动切换。'
const clock = new Intl.DateTimeFormat('zh-CN', { dateStyle: 'short', timeStyle: 'medium', hourCycle: 'h23' })

function InviteCopy({ value, command }: { value: string; command: boolean }) {
  const [reveal, setReveal] = useState(false)
  useEffect(() => {
    if (!reveal) return
    function hide() {
      if (document.hidden) setReveal(false)
    }
    document.addEventListener('visibilitychange', hide)
    return () => document.removeEventListener('visibilitychange', hide)
  }, [reveal])
  return <>
    <Toolbar>
      <CopyButton primary value={value} label={command ? '复制加入命令' : '复制邀请码'} />
      <Button variant="outline" aria-expanded={reveal} onClick={() => setReveal(!reveal)}>
        {reveal ? '隐藏' : '展开'}{command ? '命令' : '邀请码'}
      </Button>
    </Toolbar>
    {reveal && <pre className="terminal select-all" tabIndex={0} dir="ltr">{value}</pre>}
  </>
}

function InviteDialog({ summary, close, warning }: { summary: ClusterSummary; close: () => void; warning: ReactNode }) {
  const { voters, now, nodes } = summary
  const [command, setCommand] = useState(false)
  const [candidate, setCandidate] = useState(false)
  const [invitation, setInvitation] = useState<Invitation>()
  const webAction = useAction()
  const commandAction = useAction()
  const { run, pending, error } = command ? commandAction : webAction
  const disabled = pending || !!warning
  const expires = invitation?.expires
  useEffect(() => {
    if (!expires) return
    const timer = window.setTimeout(() => setInvitation(undefined), Math.max(0, expires - now) * 1000)
    return () => window.clearTimeout(timer)
  }, [expires, now])

  const generate: ComponentProps<'form'>['onSubmit'] = event => {
    event.preventDefault()
    if (disabled) return
    const fields = command ? new FormData(event.currentTarget) : null
    void run(async () => {
      const name = fields && memberLabels(String(fields.get('name')), '').name
      const addr = fields && candidate ? candidateAddress(String(fields.get('addr'))) : null
      if (addr && nodes.some(node => node.addr === addr)) throw new Error('该地址已被集群使用，请填写目标机自己的地址。')
      const { ticket, expires } = await clusterAction({ action: 'invite' })
      if (!ticket || !expires || expires <= now) throw new Error('没有收到有效邀请，请重新生成。')
      setInvitation({ value: name === null ? ticket : joinCommand(name, addr, ticket), expires })
    })
  }

  const webSteps = <p>登录目标服务器的独立面板，打开<strong>集群 → 加入集群</strong>，粘贴邀请码，填写名称并选择角色。候选主控可用自己的 Cloudflare Tunnel 或 HTTPS 反向代理域名，无需额外开放端口。尚未安装 HY2 也可加入。</p>
  return <Dialog title="邀请节点" description="每台服务器使用一个邀请码，10 分钟内有效，仅可使用一次。原有 HY2 配置、设备密码和流量记录保留在本机。"
    onClose={close} busy={pending}>
    {warning}
    {command && <Callout tone="warning">若主控或候选机的集群入口受 Cloudflare Access 保护，请勿使用一键命令。请先在目标机安装面板，在所有调用方（含普通节点）配置对应的服务令牌，再选择「网页加入」。</Callout>}
    {invitation ? <div className="cluster-form">
      <Callout tone="warning">{command ? '命令中的邀请码' : '邀请码'}将于 {clock.format(invitation.expires * 1000)} 到期。仅交给可信管理员，关闭窗口不会撤销邀请。</Callout>
      {command ? <p>在目标机上以 root 身份打开 Bash，先运行 <code>set +o history</code>，再粘贴命令。完成后清空剪贴板，并用 <code>set -o history</code> 恢复历史记录。</p> : webSteps}
      {!warning && invitation.expires > now && <InviteCopy value={invitation.value} command={command} />}
    </div> : <form className="cluster-form" onSubmit={generate}>
      <Segmented label="加入方式" value={command} onChange={setCommand} options={[
        { value: false, label: '网页加入', disabled }, { value: true, label: '未安装面板', disabled },
      ]} />
      {command ? <>
        <p>在目标服务器上以 root 身份运行生成的命令，安装面板并加入集群。</p>
        <label>节点名称<Input name="name" required autoComplete="off" placeholder="例如 上海 01" disabled={disabled} /></label>
        <Segmented label="节点角色" value={candidate} onChange={setCandidate} options={[
          { value: false, label: '普通节点', disabled }, { value: true, label: '候选主控', disabled },
        ]} />
        {candidate ? <>
          <label>目标机的集群通信地址<Input name="addr" required placeholder="https://hk.example.com 或 10.0.0.2:9443" autoComplete="off" autoCapitalize="none" spellCheck={false} disabled={disabled} /></label>
          <p><strong>HTTPS 代理：</strong>每台候选机用自己的独立域名，勿填当前主控的地址。先让 Cloudflare Tunnel 或反向代理将 <code>/cluster/v1</code> 的 WebSocket 请求转到该机面板。只填 HTTPS 地址，不带路径或凭据。加入前候选机会自检，邀请主控也会回连验证。</p>
          <p><strong>IP 直连：</strong>填写固定内网或 VPN 地址，投票节点间须双向放通该 TCP 端口。请另行配置面板入口和密码。</p>
        </> : <p>普通节点只需能主动连接各投票节点的地址，无需开放入站管理端口，不参与投票。加入后可从此处安装或管理 HY2。</p>}
      </> : webSteps}
      {(!command || candidate) && <Callout tone="warning">候选主控可接管面板。若加入一台候选主控，多数票需 {Math.floor((voters + 1) / 2) + 1} 票。{voters === 1 ? twoVoters : '请先确认所有投票节点可双向互通，以免加入后失去多数票。'}</Callout>}
      <p className="text-fg-muted">邀请码可用于加入候选主控。请只在可信服务器上使用，切勿公开{command ? '命令' : '邀请码'}。</p>
      <Callout>{error}</Callout>
      <Toolbar className="justify-end">
        <Button variant="outline" disabled={pending} onClick={close}>取消</Button>
        <Button type="submit" disabled={disabled}>{pending && <Spinner />}{command ? '生成一次性命令' : '生成邀请码'}</Button>
      </Toolbar>
    </form>}
  </Dialog>
}

function EditDialog({ edit, close, refresh, warning }: { edit: Edit; close: () => void; refresh: () => void; warning: ReactNode }) {
  const { pending, error, run } = useAction()
  const disabled = pending || !!warning
  const { node } = edit
  const save: ComponentProps<'form'>['onSubmit'] = event => {
    event.preventDefault()
    if (warning) return
    const values = new FormData(event.currentTarget)
    void run(async () => {
      const labels = memberLabels(String(values.get('name')), String(values.get('group')))
      await clusterAction({ action: 'edit', id: node.id, ...labels })
      refresh()
      close()
      toast.success('节点信息已保存')
    })
  }
  return <Dialog title="编辑节点" description={`节点 ID：${node.id}。名称和分组各限 64 字节，中文通常每字占 3 字节。`}
    onClose={close} busy={pending} returnFocus={edit.trigger}>
    <form className="cluster-form" onSubmit={save}>
      {warning}
      <label>节点名称<Input required name="name" defaultValue={node.name} disabled={disabled} /></label>
      <label>分组<Input name="group" defaultValue={node.group} placeholder="留空表示未分组" disabled={disabled} /></label>
      <Callout>{error}</Callout>
      <Toolbar className="justify-end">
        <Button variant="outline" disabled={pending} onClick={close}>取消</Button>
        <Button type="submit" disabled={disabled}>{pending && <Spinner />}保存</Button>
      </Toolbar>
    </form>
  </Dialog>
}

function TrafficSummary({ summary }: { summary: ClusterSummary }) {
  const { nodes, live, usage } = summary
  return <Card className="cluster-traffic">
    <CardHeader icon={Activity} title="集群流量" description="每 5 秒刷新，仅汇总已连接节点的新报告。用量按 UTC 统计，包含已保存的记录。" />
    <div className="cluster-readings">
      <span>实时覆盖 <b>{live.count} / {nodes.length}</b></span>
      {directions.map(({ key, label, icon: Icon }) => {
        const [value, unit] = live.count ? quantity(live[key], true) : ['—']
        return <Metric key={key} tone={key} size="lg" label={<><Icon aria-hidden />{label}速率</>} value={value} unit={unit} />
      })}
      <Metric label={<><MonitorSmartphone aria-hidden />在线连接</>} value={live.count ? live.online : '—'} />
    </div>
    <div className="cluster-readings">
      <span>用量覆盖 <b>{usage.count} / {nodes.length}</b></span>
      {totals.map(([key, label]) => {
        const [value, unit] = usage.count ? quantity(usage[key]) : ['—']
        return <Metric key={key} label={label} value={value} unit={unit} />
      })}
    </div>
  </Card>
}

function canOperate(node: MemberReport) {
  return node.connected && node.status !== null && node.status.installed !== false && !node.status.installing && !node.status.installBlocked
}

function MemberRow({ node, leader, stale, checked, toggle, onSelect, manage }: Pick<ClusterProps, 'onSelect'> & {
  node: MemberReport; leader: boolean; stale: boolean; checked: boolean; toggle: () => void
  manage: (action: 'edit' | 'remove' | 'transfer', target: Edit) => void
}) {
  const trigger = useRef<HTMLButtonElement>(null)
  const { id, name, status, live, usage, connected, lastSeen } = node
  const state = !connected || !status ? '未知' : status.installing ? '安装中' : status.installBlocked ? '安装受阻'
    : status.installed === false ? '未安装' : status.active ? '运行中' : '已停止'
  const previous = node.traffic && (node.traffic.total > 0 || node.traffic.days.length > 0)
  function choose(action: 'edit' | 'remove' | 'transfer') {
    manage(action, { node, trigger: trigger.current ?? undefined })
  }
  return <tr data-selected={checked}>
    <th scope="row">
      <div className="cluster-identity">
        <label className="cluster-check">
          <input type="checkbox" disabled={stale || !canOperate(node)} checked={checked} onChange={toggle} aria-label={`选择「${name}」(${id})`} />
        </label>
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-1.5"><bdi>{name}</bdi>
            {node.addr && <Badge tone={leader ? 'accent' : 'neutral'}>{leader ? '当前主控' : '候选主控'}</Badge>}
          </div>
          <p className="cluster-sub"><bdi>{node.group || '未分组'}</bdi> · ID {id}</p>
          {node.addr && <p className="cluster-sub">{node.addr.startsWith('https://') ? 'HTTPS 代理' : 'IP 直连'}
            <code className="cluster-address" dir="ltr">{node.addr}</code>
          </p>}
        </div>
      </div>
    </th>
    <td data-label="管理连接">
      <div><Badge dot tone={connected ? 'success' : 'warning'}>{connected ? '已连接' : '离线'}</Badge>
        {!connected && <p className="cluster-sub">{lastSeen ? `上次在线 ${clock.format(lastSeen * 1000)}` : '尚未上报'}</p>}
      </div>
    </td>
    <td data-label="HY2 服务">
      <div>{state}{connected && status?.version && <p className="cluster-sub">{status.version}</p>}</div>
    </td>
    <td data-label="在线连接" className="text-end">{live?.online ?? '—'}</td>
    <td data-label="下载 / 上传" className="text-end">
      {live ? <div><div className="down">{format(live.down, true)}</div><div className="up">{format(live.up, true)}</div></div> : '—'}
    </td>
    <td data-label="累计用量" className="text-end">{usage ? format(usage.total) : previous && node.traffic
      ? <span className="text-fg-muted">上次 {format(node.traffic.total)}</span> : '—'}</td>
    <td data-label="操作">
      <Toolbar className="justify-end">
        <Button size="sm" variant="secondary" aria-label={`管理「${name}」`} onClick={() => onSelect(id, name)} disabled={stale || !connected}>
          {status?.installed === false && !status.installing ? '安装' : '管理'}<ChevronRight aria-hidden />
        </Button>
        <Menu>
          <MenuTrigger asChild disabled={stale}><Button variant="outline" size="icon" ref={trigger} aria-label={`「${name}」的更多操作`}><Ellipsis /></Button></MenuTrigger>
          <MenuContent aria-label={`「${name}」的操作`}>
            <MenuItem disabled={stale} aria-haspopup="dialog" onSelect={() => choose('edit')}><Pencil />改名与分组</MenuItem>
            {!leader && node.addr && <MenuItem disabled={stale || !connected} aria-haspopup="dialog" onSelect={() => choose('transfer')}><ArrowRightLeft />转移主控</MenuItem>}
            {!leader && <MenuItem disabled={stale} variant="danger" aria-haspopup="dialog" onSelect={() => choose('remove')}><Trash2 />移出集群</MenuItem>}
          </MenuContent>
        </Menu>
      </Toolbar>
    </td>
  </tr>
}

export function ClusterPage(props: ClusterProps) {
  const query = useQuery('cluster', 5000)
  // Discard invitations and pending edits only on a confirmed change of leadership.
  return <ClusterDashboard key={query.data?.leader} {...props} query={query} />
}

function ClusterDashboard({ onSelect, confirm, query }: ClusterProps & { query: QueryState<ClusterStatus> }) {
  const { data, pending, error, refresh } = query
  const summary = useMemo(() => data && summarizeCluster(data), [data])
  const stale = !!error
  const verified = useRef<ClusterSummary | undefined>(undefined)
  useLayoutEffect(() => {
    if (!stale && data && data.leader === data.id) verified.current = summary
    return () => { verified.current = undefined }
  }, [data, summary, stale])
  // AppShell owns confirmations, so they can outlive this dashboard or its snapshot.
  function currentSummary() {
    if (!verified.current) throw new Error(`无法核实集群状态，请取消后刷新重试。${relogin}`)
    return verified.current
  }
  const [inviting, setInviting] = useState(false)
  const [edit, setEdit] = useState<Edit>()
  const [group, setGroup] = useState<string | null>(null)
  const [selected, setSelected] = useState<Set<string>>(() => new Set())
  const [batch, setBatch] = useState<BatchResult>()
  const batchButton = useRef<HTMLButtonElement>(null)
  const header = <PageHeader title="集群管理" description="集中管理节点，各机独立保存 HY2 配置、密码和流量。" actions={<>
    <Button variant="outline" disabled={pending} onClick={refresh} aria-busy={pending}>{pending ? <Spinner /> : <RefreshCw />}刷新</Button>
    <Button onClick={() => setInviting(true)} disabled={stale || !data || data.id !== data.leader} aria-haspopup="dialog"><Plus />邀请节点</Button>
  </>} />
  if (!data || !summary) return <>{header}<Loading error={error} refresh={refresh} />
    {error && <p className="text-fg-muted">若发生主控切换，可在候选机上运行 <code>hy2 cluster status</code> 确认当前主控。{relogin}</p>}
  </>
  if (data.leader !== data.id) return <>{header}<Callout tone="warning" retry={refresh} pending={pending}>当前面板已失去主控权。请运行 <code>hy2 cluster status</code> 确认当前主控。{relogin}</Callout></>

  const warning = stale && <Callout tone="warning" retry={refresh} pending={pending}>
    {error} 显示上次刷新结果，已暂停操作。若发生主控切换，请运行 <code>hy2 cluster status</code> 确认当前主控。{relogin}
  </Callout>
  const { nodes, voters, onlineVoters, connected } = summary
  const leader = nodes.find(node => node.id === data.leader)
  const groups = new Set(nodes.map(node => node.group))
  const current = group !== null && groups.has(group) ? group : null
  const visible = current === null ? nodes : nodes.filter(node => node.group === current)
  const eligible = visible.filter(canOperate)
  const targets = eligible.filter(node => selected.has(node.id))
  const all = targets.length > 0 && targets.length === eligible.length
  const quorum = Math.floor(voters / 2) + 1

  function auto(enabled: boolean) {
    const action = enabled ? '开启自动选举' : '关闭自动选举'
    confirm({
      title: `${action}？`, action,
      description: (enabled ? `主控不可用时，获得至少 ${quorum} 票的候选主控可自动接管面板。请先确认每台候选机的面板入口和密码。`
        : '关闭后，其他候选机不会自动接管。主控故障时，需在可获得多数票的候选机上运行 hy2 cluster promote。') + relogin,
      submit: async () => {
        if (currentSummary().voters !== voters) throw new Error('投票节点已变化，请取消后重新确认。')
        await clusterAction({ action: 'auto', enabled })
        refresh()
        toast.success(`已${action}`)
      },
    })
  }

  function manage(action: 'edit' | 'remove' | 'transfer', target: Edit) {
    if (action === 'edit') return setEdit(target)
    const { node, trigger } = target
    const transfer = action === 'transfer'
    const title = transfer ? '转移主控' : '移出集群'
    const warning = node.addr && voters === 3 ? twoVoters : ''
    confirm({
      title: `${title}？`, action: title, returnFocus: trigger, danger: true,
      description: transfer ? `将面板转移到「${node.name}」（ID ${node.id}）。当前会话将中断，HY2 服务继续独立运行。${relogin}`
        : `「${node.name}」（ID ${node.id}）将失去集群访问权限。该机的 HY2 配置和数据保留，移出后请在该机运行 hy2 cluster leave。${warning}`,
      submit: async () => {
        const member = currentSummary().nodes.find(item => item.id === node.id)
        if (!member || (transfer && (!member.addr || !member.connected))) throw new Error('节点已移出或无法接管，请取消后重新选择。')
        try {
          await clusterAction({ action, id: node.id })
        } catch (cause) {
          if (!transfer) throw cause
          throw new Error(`${message(cause)} 若面板已断开，请先在目标机确认主控状态。${relogin}`)
        }
        refresh()
        toast.success(transfer ? `已向「${node.name}」转移主控。${relogin}` : '节点已移出集群')
      },
    })
  }

  function perform([action, label, warning]: typeof batchActions[number]) {
    const names = targets.map(node => `「${node.name}」（${node.id}）`).join('、')
    confirm({
      title: `批量${label}（${targets.length} 台）？`, action: `批量${label}`, danger: action !== 'start',
      description: `${warning} 目标：${names}。各机独立执行，部分失败不会回滚已完成的操作。`, returnFocus: batchButton.current ?? undefined,
      submit: async () => {
        const available = new Set<string>()
        for (const node of currentSummary().nodes) if (canOperate(node)) available.add(node.id)
        if (targets.some(node => !available.has(node.id))) throw new Error('部分节点已不可操作，请取消后重新选择。')
        const results = await Promise.all(targets.map(async ({ id, name }) => {
          try {
            await nodeService(id, action)
            return { id, name }
          } catch (cause) {
            return { id, name, error: message(cause) }
          }
        }))
        setBatch({ action: label, results })
        setSelected(new Set())
        refresh()
      },
    })
  }

  return <>
    {header}
    {warning}
    <Card className="cluster-control">
      <CardHeader icon={Network} title={<>当前主控 <bdi>{leader?.name}</bdi></>}
        description={`投票节点已连接 ${onlineVoters} / ${voters}，多数票需 ${quorum} 票。${data.auto ? '主控故障时可自动接管。' : '当前为手动切换。'}`}
        actions={<Switch checked={data.auto} label="自动选举" disabled={stale || (!data.auto && voters < 3)} onChange={auto} />} />
      {voters === 2 ? <Callout tone="warning">{twoVoters}</Callout> : <p className="text-fg-muted">
        {voters < 3 ? '至少需要三台投票节点才能开启自动选举。邀请候选主控可增加投票节点。' : '失去多数票时面板暂停管理，HY2 服务继续运行。'}
        {data.auto && relogin}
      </p>}
    </Card>
    <TrafficSummary summary={summary} />
    <Card className="cluster-members">
      <CardHeader icon={Server} title={<>节点列表 <Badge>{connected} / {nodes.length} 已连接</Badge></>} actions={<>
        <select className="cluster-filter" aria-label="按分组筛选" disabled={stale} value={current === null ? '' : `g${current}`}
          onChange={event => { setGroup(event.target.value ? event.target.value.slice(1) : null); setSelected(new Set()) }}>
          <option value="">全部分组</option>
          {Array.from(groups, value => <option key={value} value={`g${value}`}>{value || '未分组'}</option>)}
        </select>
        <label className="cluster-check">
          <input type="checkbox" disabled={stale || !eligible.length} checked={all}
            ref={input => { if (input) input.indeterminate = !all && targets.length > 0 }}
            onChange={() => setSelected(new Set(all ? [] : eligible.map(node => node.id)))} />全选可操作节点
        </label>
        <Menu>
          <MenuTrigger asChild disabled={stale || !targets.length}>
            <Button ref={batchButton} variant="outline">批量操作（{targets.length}）<ChevronDown /></Button>
          </MenuTrigger>
          <MenuContent aria-label="批量操作">
            {batchActions.map(item => <MenuItem key={item[0]} disabled={stale} variant={item[0] === 'stop' ? 'danger' : 'default'}
              aria-haspopup="dialog" onSelect={() => perform(item)}>{item[1]}</MenuItem>)}
          </MenuContent>
        </Menu>
      </>} />
      {batch && <div className="cluster-results" role="status">
        <div className="flex flex-wrap items-center justify-between">
          <strong>批量{batch.action}结果</strong>
          <Button size="sm" variant="ghost" onClick={() => setBatch(undefined)}>关闭结果</Button>
        </div>
        <ul>{batch.results.map(result => <li key={result.id}>
          <span><bdi>{result.name}</bdi>（{result.id}）</span>
          <span data-tone={result.error ? 'danger' : 'success'}>{result.error ? `失败：${result.error}` : '成功'}</span>
        </li>)}</ul>
      </div>}
      <table className="data-table" aria-label="集群节点">
        <thead><tr>
          <th scope="col">节点 / 分组</th><th scope="col">管理连接</th><th scope="col">HY2 服务</th>
          <th scope="col" className="text-end">在线连接</th><th scope="col" className="text-end">下载 / 上传</th>
          <th scope="col" className="text-end">累计用量</th><th scope="col" className="text-end">操作</th>
        </tr></thead>
        <tbody>{visible.map(node => <MemberRow key={node.id} node={node} stale={stale} leader={node.id === data.leader} manage={manage} onSelect={onSelect}
          checked={canOperate(node) && selected.has(node.id)} toggle={() => {
            const next = new Set(selected)
            if (next.has(node.id)) next.delete(node.id)
            else next.add(node.id)
            setSelected(next)
          }} />)}</tbody>
      </table>
      <CardFooter className="text-xs text-fg-muted">批量操作仅限已连接、已安装且服务状态已知的节点。分组筛选不影响集群流量汇总。</CardFooter>
    </Card>
    {inviting && <InviteDialog summary={summary} warning={warning} close={() => setInviting(false)} />}
    {edit && <EditDialog edit={edit} close={() => setEdit(undefined)} refresh={refresh}
      warning={warning || (!nodes.some(node => node.id === edit.node.id) && <Callout>节点已移出集群，无法保存。</Callout>)} />}
  </>
}
