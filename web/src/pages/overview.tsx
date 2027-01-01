import { useEffect, useMemo, useRef, useState } from 'react'
import {
  Activity, AlertTriangle, ChartColumn, ChevronDown, ChevronRight, Globe2, Info, MonitorSmartphone,
  Play, QrCode, RefreshCw, RotateCw, Square, Stethoscope,
} from 'lucide-react'
import { toast } from 'sonner'
import type { PageProps } from '@/app/routes'
import { post, useAction, useQuery, type Status, type Traffic } from '@/lib/api'
import { panelConnection } from '@/lib/connection'
import { sourceGroups } from '@/lib/sources'
import { format, quantity, recentSamples, recentUsage } from '@/lib/traffic'
import { directions, RateChart, sampleClock, type Direction } from '@/components/rate-chart'
import { ShareDialog } from '@/components/share'
import { Callout, CopyButton, Loading, NodeStatus, Spinner } from '@/components/shared'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardBody, CardFooter, CardHeader } from '@/components/ui/card'
import { Menu, MenuContent, MenuItem, MenuTrigger } from '@/components/ui/menu'
import { DataList, Metric } from '@/components/ui/metric'
import { PageHeader, Toolbar } from '@/components/ui/page'
import { Segmented } from '@/components/ui/segmented'
import { Skeleton } from '@/components/ui/skeleton'

const controls = [
  { key: 'start', name: '启动', icon: Play, hint: '按当前配置启动 Hysteria 2 服务。' },
  { key: 'restart', name: '重启', icon: RotateCw, hint: '已有连接将短暂中断，客户端可能需要重新连接。' },
  { key: 'stop', name: '停止', icon: Square, hint: '所有客户端将断开连接，手动启动前无法使用节点。' },
] as const
const durations = [1, 3, 6].map(value => ({ value, label: `${value} 分钟` }))
const totals = [['today', '今日'], ['month', '本月'], ['total', '累计']] as const

type OverviewProps = PageProps['overview']

function NodeHeader({ status: { data, error, refresh, pending }, confirm, interrupted }: OverviewProps & { interrupted: boolean }) {
  const trigger = useRef<HTMLButtonElement>(null)
  const [sharing, setSharing] = useState(false)
  return <Card className="node-strip" aria-label="节点状态">
    <NodeStatus data={data} error={error} />
    {!data ? error ? <Callout retry={refresh} pending={pending}>{error}</Callout>
      : <Skeleton className="h-6 w-1/2" /> : <>
      <div className="node-endpoint">
        <div className="node-address">
          <span><Globe2 /><span className="sr-only">SNI 域名</span><code>{data.sni || '—'}</code></span>
          <code>UDP {data.port || '—'}</code>
        </div>
        {data.active && interrupted && <a href="#logs" className="inline-flex items-center gap-1 text-warning underline underline-offset-4">
          <AlertTriangle />流量暂不可用，查看日志
        </a>}
      </div>
      <Toolbar className="node-actions">
        <Button aria-haspopup="dialog" onClick={() => setSharing(true)}><QrCode />分享节点</Button>
        <Menu>
          <MenuTrigger asChild><Button ref={trigger} variant="outline">服务操作<ChevronDown /></Button></MenuTrigger>
          <MenuContent>
            {controls.map(({ key, name, icon: Icon, hint }) => <MenuItem key={key} variant={key === 'stop' ? 'danger' : 'default'}
              disabled={key === 'start' ? data.active : !data.active}
              onSelect={() => confirm({
                returnFocus: trigger.current ?? undefined,
                title: `${name}节点服务？`, description: hint, action: `${name}服务`, danger: key === 'stop',
                submit: async () => {
                  await post('service', { action: key })
                  refresh()
                  toast.success(`已${name}节点服务`, { id: 'node-service' })
                },
              })}>
              <Icon />{name}服务
            </MenuItem>)}
          </MenuContent>
        </Menu>
        <Button variant="outline" size="icon" aria-label="刷新概览" title="刷新概览" onClick={refresh} disabled={pending}>
          {pending ? <Spinner /> : <RefreshCw />}
        </Button>
      </Toolbar>
    </>}
    {sharing && <ShareDialog close={() => setSharing(false)} />}
  </Card>
}

function LiveMonitor({ data, stopped, unrecognized }: { data: Traffic; stopped: boolean; unrecognized?: number }) {
  const [minutes, setMinutes] = useState(6)
  const [hidden, setHidden] = useState<Direction>()
  const points = useMemo(() => recentSamples(data.live, minutes), [data.live, minutes])
  const latest = points.at(-1)
  // The last sample can arrive after systemd has stopped the node.
  const available = !stopped && data.available
  const hasTotals = available || data.days.length > 0
  return <Card className="live-monitor" aria-label="实时流量">
    <CardHeader title="实时速率" icon={Activity} actions={<>
      <div className="plot-legend" role="group" aria-label="显示速率曲线">
        {directions.map(({ key, label }) => <button key={key} type="button" aria-pressed={hidden !== key}
          title={(hidden === key ? '显示' : '隐藏') + label + '曲线'} onClick={() => setHidden(hidden === key ? undefined : key)}>
          <i className={key} />{label}
        </button>)}
      </div>
      <Segmented label="实时图表时长" options={durations} value={minutes} onChange={setMinutes} />
    </>} />
    <CardBody className="live-readings">
      {directions.map(({ key, label, icon: Icon }) => {
        const [value, unit] = available ? quantity(data[key], true) : ['—']
        return <Metric key={key} size="lg" label={<><Icon />{label}速率</>} value={value} unit={unit} tone={key} />
      })}
      <Metric label={<><MonitorSmartphone />在线连接</>} value={available ? data.online : '—'} hint={
        <a href="#sources" className="source-link" title={unrecognized ? '近 7 天有未标记的来源 IP，点击核对' : '查看近 7 天成功连接的来源 IP'}>
          {unrecognized ? <Badge tone="warning"><span className="sr-only">近 7 天来源 </span>{unrecognized} 待核对</Badge> : '查看来源'}
          <ChevronRight />
        </a>
      } />
    </CardBody>
    <RateChart points={points} hidden={hidden} available={available} stopped={stopped} />
    <CardFooter className="usage-totals">
      {totals.map(([key, label]) => {
        const [value, unit] = hasTotals ? quantity(data[key]) : ['—']
        return <Metric key={key} label={label} value={value} unit={unit} />
      })}
      <p className="sample-time">
        {available ? '每 3 秒刷新' : stopped ? '采样已暂停' : '等待采样'}
        {available && latest && <> · 最近采样 <time>{sampleClock.format(latest.time * 1000)}</time></>}
      </p>
    </CardFooter>
  </Card>
}

function WeekUsage({ data }: { data: Traffic }) {
  const [date, setDate] = useState<string>()
  const week = useMemo(() => recentUsage(data).map(day => ({
    ...day, parts: data.days.find(entry => entry.date === day.date),
  })), [data])
  const peak = Math.max(1, ...week.map(day => day.bytes ?? 0))
  const selected = week.find(day => day.date === date)
  return <Card className="week-usage">
    <CardHeader title={<>近 7 天用量 <small className="text-xs font-medium text-fg-muted">UTC</small></>} icon={ChartColumn}
      actions={<a className="inline-flex items-center gap-1 text-accent hover:underline" href="#traffic">查看明细<ChevronRight /></a>} />
    <div className="week-bars" role="group" aria-label="近 7 天流量，按 UTC 日期统计"
      onPointerLeave={event => { if (event.pointerType === 'mouse') setDate(undefined) }}
      onBlur={() => setDate(undefined)} onKeyDown={event => { if (event.key === 'Escape') setDate(undefined) }}>
      {week.map(({ date, bytes, parts }) => <button type="button" key={date} aria-pressed={selected?.date === date}
        aria-label={`${date}，${bytes === undefined ? '暂无记录' : format(bytes)}`}
        onPointerEnter={event => { if (event.pointerType === 'mouse') setDate(date) }}
        onFocus={() => setDate(date)} onClick={() => setDate(date)}>
        <span className="bar-track" aria-hidden data-empty={bytes === undefined}>
          {parts ? directions.map(({ key }) => <i key={key} className={key} style={{ height: `${100 * parts[key] / peak}%` }} />)
            : !!bytes && <i style={{ height: `${100 * bytes / peak}%` }} />}
        </span>
        <span>{date.slice(5).replace('-', '/')}</span>
      </button>)}
    </div>
    <div className="week-reading" aria-live="polite" aria-atomic="true">
      {selected && <time>{selected.date}</time>}
      {selected && !selected.parts ? <span>{selected.bytes === undefined ? '暂无记录' : format(selected.bytes)}</span>
        : directions.map(({ key, label }) => <span key={key}><i className={key} />{label}{selected?.parts && ` ${format(selected.parts[key])}`}</span>)}
    </div>
  </Card>
}

function NodeDetails({ data }: { data?: Status }) {
  const { exposed, label } = panelConnection()
  const [report, setReport] = useState<string>()
  const { error, pending, run } = useAction()
  const diagnose = useRef<HTMLButtonElement>(null)
  const output = useRef<HTMLPreElement>(null)
  useEffect(() => {
    if (report !== undefined && (document.activeElement === document.body || document.activeElement === diagnose.current)) {
      output.current?.focus()
    }
  }, [report])
  return <Card className="node-details" aria-label="节点信息与诊断">
    <CardHeader title="节点信息" icon={Info} actions={
      <Button ref={diagnose} variant="outline" size="sm" disabled={pending} title="检查服务、端口和证书配置" onClick={() => run(async () => {
        setReport(undefined)
        setReport((await post('diagnose', {})).text)
      })}>{pending ? <><Spinner />诊断中…</> : <><Stethoscope />{report === undefined ? '运行诊断' : '重新诊断'}</>}</Button>
    } />
    <DataList items={[
      { label: '内核版本', value: data?.version || '—', mono: true },
      { label: '面板连接', value: label, tone: exposed ? 'warning' : 'neutral' },
      { label: '开机启动', value: !data ? '—' : data.enabled ? '已启用' : '已关闭' },
      { label: '启动时间', value: data?.active && data.since ? data.since : '—', mono: true },
    ]} />
    <Callout>{error}</Callout>
    {report !== undefined && <div className="min-w-0 space-y-3">
      <pre ref={output} className="terminal" aria-label="诊断报告" tabIndex={0}>{report || '未收到诊断输出。'}</pre>
      <Toolbar className="justify-end">
        <Button variant="ghost" onClick={() => { setReport(undefined); diagnose.current?.focus() }}>收起</Button>
        <CopyButton value={report} label="复制报告" />
      </Toolbar>
    </div>}
  </Card>
}

export default function Overview({ status, confirm }: OverviewProps) {
  const traffic = useQuery('traffic', 3000)
  const sources = useQuery('sources', 60000)
  const unrecognized = useMemo(() => sources.data && sourceGroups(sources.data, 168)
    .reduce((count, row) => row.state === 'unknown' ? count + 1 : count, 0), [sources.data])
  function refresh() {
    status.refresh()
    traffic.refresh()
    sources.refresh()
  }
  return <>
    <PageHeader title="概览" description="节点状态与实时流量" className="overview-title" />
    {panelConnection().exposed && <Callout tone="warning">当前使用明文 HTTP，节点密码和分享链接可能被截获。建议改用 HTTPS。</Callout>}
    <NodeHeader status={{ ...status, refresh }} confirm={confirm} interrupted={!!traffic.error || traffic.data?.available === false} />
    {traffic.data ? <LiveMonitor data={traffic.data} stopped={status.data?.active === false} unrecognized={unrecognized} />
      : traffic.error && traffic.error === status.error ? null : <Loading error={traffic.error} refresh={traffic.refresh} />}
    <div className="overview-details">
      {traffic.data && <WeekUsage data={traffic.data} />}
      <NodeDetails data={status.data} />
    </div>
  </>
}
