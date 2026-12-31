import { useEffect, useMemo, useRef, useState } from 'react'
import * as Menu from '@radix-ui/react-dropdown-menu'
import {
  AlertTriangle, Box, Cable, ChevronDown, Clock3, Globe2, KeyRound, Play, Power, QrCode, RefreshCw, RotateCw,
  Square, Stethoscope,
} from 'lucide-react'
import { toast } from 'sonner'
import { post, useAction, useQuery, type Status } from '@/lib/api'
import { panelConnection } from '@/lib/connection'
import { uptime } from '@/lib/traffic'
import { Coast } from '@/components/coast'
import { Button } from '@/components/ui/button'
import { CopyButton, Loading, Notice, Spinner, type Confirmation } from '@/components/shared'
import { LiveMonitor } from '@/traffic'
import { sourceGroups } from '@/lib/sources'
import { ShareDialog } from '@/share'

export type Operations = {
  status: { data?: Status; error: string; pending: boolean; refresh: () => void }
  confirm: (value: Confirmation) => void
}

const controls = [
  { key: 'start', name: '启动', icon: Play, hint: '按当前配置启动 Hysteria 2 服务。' },
  { key: 'restart', name: '重启', icon: RotateCw, hint: '已有连接将短暂中断，客户端可能需要重新连接。' },
  { key: 'stop', name: '停止', icon: Square, hint: '所有客户端将断开连接，手动启动前无法使用节点。' },
] as const

function NodeHeader({ status: { data, error, refresh, pending }, confirm, interrupted }: Operations & { interrupted: boolean }) {
  const trigger = useRef<HTMLButtonElement>(null)
  const [sharing, setSharing] = useState(false)
  const elapsed = data?.active && uptime(data.since, data.serverTime)
  return <header className="node-header">
    <Coast lit={!!data?.active} />
    <div className="node-title">
      <h1><span className="status-lamp" data-running={data?.active} aria-hidden />
        节点<span role="status" className="state">{data ? data.active ? '运行中' : '已停止' : error ? '状态未知' : '连接中'}</span>
      </h1>
      {data?.active && interrupted ? <a className="uptime sampling-alert" href="#logs">
        <AlertTriangle />流量暂不可用，查看日志
      </a> : elapsed && <span className="uptime" title={data.since}><Clock3 />已运行 {elapsed}</span>}
    </div>
    {!data ? <div className="node-unavailable">
      {error ? <>
        <p role="alert">{error}</p>
        <Button className="glass-button" variant="outline" onClick={refresh} disabled={pending}><RefreshCw />重试</Button>
      </> : <span role="status" className="flex items-center gap-2"><Spinner />正在加载节点状态…</span>}
    </div> : <>
      <div className="node-address">
        <span><Globe2 /><span className="sr-only">SNI 域名</span><span className="domain" title={data.sni}>{data.sni || '—'}</span></span>
        <span><Cable />UDP {data.port || '—'}</span>
      </div>
      <div className="node-actions">
        <Button className="share-button" aria-haspopup="dialog" onClick={() => setSharing(true)}><QrCode />分享节点</Button>
        <a href="#devices" className="glass-button device-shortcut" aria-label="设备密码" title="设备密码"><KeyRound /><span>设备密码</span></a>
        <Menu.Root>
          <Menu.Trigger asChild><Button ref={trigger} variant="outline" className="glass-button">服务操作<ChevronDown aria-hidden /></Button></Menu.Trigger>
          <Menu.Portal>
            <Menu.Content align="start" sideOffset={6} collisionPadding={12} className="service-menu">
              {controls.map(({ key, name, icon: Icon, hint }) => <Menu.Item key={key}
                disabled={key === 'start' ? data.active : !data.active}
                onSelect={() => confirm({
                  returnFocus: trigger.current ?? undefined,
                  title: `${name}节点服务？`, description: hint, action: `${name}服务`, danger: key === 'stop',
                  submit: async () => {
                    await post('service', { action: key })
                    refresh()
                    toast.success(`已${name}节点服务`, { id: 'node-service' })
                  }
                })}>
                <Icon size={16} />{name}服务
              </Menu.Item>)}
            </Menu.Content>
          </Menu.Portal>
        </Menu.Root>
        <Button className="glass-button" variant="outline" size="icon" aria-label="刷新概览" title="刷新概览" onClick={refresh} disabled={pending}>
          <RefreshCw className={pending ? 'animate-spin' : ''} />
        </Button>
      </div>
    </>}
    {sharing && <ShareDialog close={() => setSharing(false)} />}
  </header>
}

function NodeDetails({ data }: { data?: Status }) {
  const { exposed, label, icon: ConnectionIcon } = panelConnection()
  const [report, setReport] = useState<string>()
  const { error, pending, run } = useAction()
  const diagnose = useRef<HTMLButtonElement>(null)
  const output = useRef<HTMLPreElement>(null)
  useEffect(() => {
    if (report !== undefined && (document.activeElement === document.body || document.activeElement === diagnose.current)) {
      output.current?.focus()
    }
  }, [report])
  return <section className="sheet diagnosis" aria-label="节点信息与诊断">
    <div className="node-details">
      <dl>
        <div><dt><Box />内核版本</dt><dd>{data?.version || '—'}</dd></div>
        <div><dt><ConnectionIcon />面板连接</dt><dd className={exposed ? 'text-(--warning)' : undefined}>{label}</dd></div>
        <div><dt><Power />开机启动</dt><dd>{!data ? '—' : data.enabled ? '已启用' : '已关闭'}</dd></div>
        <div><dt><Clock3 />启动时间</dt><dd>{data?.active && data.since ? data.since : '—'}</dd></div>
      </dl>
      <Button ref={diagnose} variant="secondary" disabled={pending} title="检查服务、端口和证书配置" onClick={() => run(async () => {
        setReport(undefined)
        setReport((await post('diagnose', {})).text)
      })}>{pending ? <><Spinner />诊断中…</> : <><Stethoscope />{report === undefined ? '运行诊断' : '重新诊断'}</>}</Button>
    </div>
    <Notice>{error}</Notice>
    {report !== undefined && <div className="space-y-3">
      <pre ref={output} className="terminal" aria-label="诊断报告" tabIndex={0}>{report || '未收到诊断输出。'}</pre>
      <div className="flex justify-end gap-2">
        <Button variant="ghost" onClick={() => { setReport(undefined); diagnose.current?.focus() }}>收起</Button>
        <CopyButton value={report} label="复制报告" />
      </div>
    </div>}
  </section>
}

export function Overview({ status, confirm }: Operations) {
  const traffic = useQuery('traffic', 3000)
  const sources = useQuery('sources', 60000)
  const unrecognized = useMemo(() => sources.data && sourceGroups(sources.data, 168)
    .filter(row => row.state === 'unknown').length, [sources.data])
  function refresh() {
    status.refresh()
    traffic.refresh()
    sources.refresh()
  }
  return <div className="overview">
    <NodeHeader status={{ ...status, refresh }} confirm={confirm}
      interrupted={!!traffic.error || traffic.data?.available === false} />
    {traffic.data ? <LiveMonitor data={traffic.data} stopped={status.data?.active === false} unrecognized={unrecognized} />
      : traffic.error && traffic.error === status.error ? null
        : <div className="sheet"><Loading error={traffic.error} refresh={traffic.refresh} /></div>}
    <NodeDetails data={status.data} />
  </div>
}
