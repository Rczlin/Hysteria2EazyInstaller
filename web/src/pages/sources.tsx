import { useMemo, useRef, useState } from 'react'
import { ChevronRight, KeyRound, Radar, RefreshCw, Search, Star } from 'lucide-react'
import { toast } from 'sonner'
import type { PageProps } from '@/app/routes'
import { post, useAction, useQuery, type Sources as SourceData } from '@/lib/api'
import { sourceGroups, type SourceGroup } from '@/lib/sources'
import { Callout, CopyButton, Loading, Spinner } from '@/components/shared'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardFooter } from '@/components/ui/card'
import { Dialog } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { EmptyState, PageHeader, Toolbar } from '@/components/ui/page'
import { Segmented } from '@/components/ui/segmented'

const week = 168
const sourcePageSize = 12
const eventPageSize = 20
const periods = [
  { value: 1, label: '1 小时' }, { value: 24, label: '24 小时' }, { value: week, label: '7 天' },
]
const states = {
  unknown: { label: '待核对', tone: 'warning' }, known: { label: '常用', tone: 'accent' }, local: { label: '本机', tone: 'neutral' },
} as const
const dateTime = new Intl.DateTimeFormat('zh-CN', {
  month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23',
})

function ConnectionTime({ time }: { time: number }) {
  const date = new Date(time)
  return <time className="min-[721px]:whitespace-nowrap" dateTime={date.toISOString()}>{dateTime.format(date)}</time>
}

function SourceAddress({ row }: { row: SourceGroup }) {
  const { label, tone } = states[row.state]
  const devices = useMemo(() => {
    const names = new Set<string>()
    for (const { device } of row.events) if (device) names.add(device)
    const first = names.values().next().value
    return names.size > 1 ? `${first} 等 ${names.size} 个密码` : first
  }, [row])
  return <div>
    <div className="flex flex-wrap items-center gap-1.5 max-[721px]:justify-end">
      <code className="min-w-0 font-semibold select-all">{row.ip}</code>
      <Badge tone={tone}>{label}</Badge>
    </div>
    {devices && <p className="mt-1 flex items-center gap-1.5 text-fg-muted max-[721px]:justify-end">
      <KeyRound aria-hidden /><span className="min-w-0">{devices}</span>
    </p>}
  </div>
}

function SourceDetails({ row, trigger, close }: { row: SourceGroup; trigger: HTMLButtonElement; close: () => void }) {
  const [limit, setLimit] = useState(eventPageSize)
  const named = row.events.some(event => event.device)
  const more = row.events.length > limit
  const events = more ? row.events.slice(0, limit) : row.events
  return <Dialog title="连接记录" description="时间按当前设备的时区显示。来源端口由客户端网络分配，重连时可能变化。"
    returnFocus={trigger} onClose={close}>
    <div className="mb-3 grid grid-cols-[minmax(0,1fr)_auto] items-center gap-3">
      <code className="font-semibold select-all">{row.ip}</code><CopyButton value={row.ip} label="复制 IP" />
    </div>
    <table className="data-table" aria-label={`${row.ip} 的连接记录`}>
      <thead><tr>
        <th scope="col">成功连接时间</th><th scope="col">来源端口</th>{named && <th scope="col">设备密码</th>}
      </tr></thead>
      <tbody>{events.map(({ time, port, device }, index) => <tr key={index}>
        <td data-label="成功连接时间"><ConnectionTime time={time} /></td>
        <td data-label="来源端口"><code>{port}</code></td>
        {named && <td data-label="设备密码"><span>{device || '未记录'}</span></td>}
      </tr>)}</tbody>
    </table>
    {more && <Button variant="secondary" className="mt-4 w-full" onClick={() => setLimit(limit + eventPageSize)}>更多记录</Button>}
  </Dialog>
}

type SourceDialog = { kind: 'records'; row: SourceGroup; trigger: HTMLButtonElement } | { kind: 'known'; trigger: HTMLButtonElement }

function SourceList({ data, busy, error, mark }: {
  data: SourceData; busy: boolean; error: string; mark: (ip: string, known: boolean) => void
}) {
  const [hours, setHours] = useState(week)
  const [query, setQuery] = useState('')
  const [review, setReview] = useState(false)
  const [limit, setLimit] = useState(sourcePageSize)
  const [dialog, setDialog] = useState<SourceDialog>()
  const input = useRef<HTMLInputElement>(null)
  const { rows, total, unknown } = useMemo(() => {
    const rows = sourceGroups(data, hours)
    let total = 0
    let unknown = 0
    for (const row of rows) {
      total += row.events.length
      if (row.state === 'unknown') unknown++
    }
    return { rows, total, unknown }
  }, [data, hours])
  const search = query.trim().toLowerCase()
  const matches = useMemo(() => {
    if (!review && !search) return rows
    return rows.filter(row => (!review || row.state === 'unknown') && (!search || row.ip.includes(search) ||
      row.events.some(event => event.device?.toLowerCase().includes(search))))
  }, [rows, review, search])
  const more = matches.length > limit
  const visible = more ? matches.slice(0, limit) : matches

  function clearFilters() {
    setHours(week)
    setReview(false)
    setQuery('')
    setLimit(sourcePageSize)
    input.current?.focus()
  }

  return <Card aria-label="成功连接">
    <Toolbar>
      <Segmented label="查看时间范围" options={periods} value={hours} className="self-center max-md:grow max-md:[&_button]:px-2"
        onChange={value => { setHours(value); setLimit(sourcePageSize) }} />
      <div className="relative min-w-0 grow basis-36">
        <Search aria-hidden className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-fg-subtle" />
        <Input ref={input} type="search" aria-label="搜索来源 IP 或设备名" placeholder="IP 或设备名" className="pr-2 pl-9"
          autoCapitalize="none" spellCheck={false} value={query} onChange={event => { setQuery(event.target.value); setLimit(sourcePageSize) }} />
      </div>
      <Segmented label="筛选来源" className="self-center max-md:grow" value={review} options={[
        { value: false, label: '全部来源' }, { value: true, label: '待核对', badge: `(${unknown})` },
      ]} onChange={value => { setReview(value); setLimit(sourcePageSize) }} />
      <Button variant="outline" className="gap-1.5 px-2.5 max-md:grow" aria-haspopup="dialog"
        onClick={event => setDialog({ kind: 'known', trigger: event.currentTarget })}>
        <Star aria-hidden />常用 IP ({data.known.length})
      </Button>
    </Toolbar>
    <dl aria-label="所选时间范围合计" aria-live="polite" className="flex flex-wrap gap-x-5 gap-y-1 text-fg-muted">
      <div className="flex items-baseline gap-1.5"><dt>来源 IP</dt><dd className="font-semibold text-fg">{rows.length}</dd></div>
      <div className="flex items-baseline gap-1.5"><dt>连接次数</dt><dd className="font-semibold text-fg">{total}</dd></div>
    </dl>
    {(data.truncated || data.skipped > 0) && <Callout tone="warning">
      {data.truncated && '仅取最近 2,000 条匹配日志。'}{data.skipped > 0 && `${data.skipped} 条日志无法识别。`}实际连接可能更多。
    </Callout>}
    {dialog?.kind !== 'known' && <Callout>{error}</Callout>}
    {!matches.length ? <EmptyState icon={Radar}
      title={!rows.length ? '日志中暂无可识别的连接记录。' : search ? '没有匹配的来源，请调整搜索条件。' : '这段时间没有待核对的 IP。'}
      description={!rows.length && '请检查节点日志是否保留了这段时间的连接事件。'}
      action={<Button variant="outline" disabled={hours === week && !review && !query} onClick={clearFilters}>清除筛选</Button>} /> : <>
      <table className="data-table" aria-label="成功连接来源">
        <thead><tr>
          <th scope="col">来源 IP</th><th scope="col">连接次数</th><th scope="col">最早连接</th><th scope="col">最近连接</th>
          <th scope="col" className="text-end">操作</th>
        </tr></thead>
        <tbody>{visible.map(row => <tr key={row.ip}>
          <td data-label="来源 IP"><SourceAddress row={row} /></td>
          <td data-label="连接次数"><span>{row.events.length} 次</span></td>
          <td data-label="最早连接"><ConnectionTime time={row.events[row.events.length - 1].time} /></td>
          <td data-label="最近连接"><ConnectionTime time={row.events[0].time} /></td>
          <td data-label="操作">
            <div className="flex flex-wrap items-center justify-end gap-1 whitespace-nowrap min-[721px]:flex-nowrap">
              <Button variant="secondary" size="sm" aria-label={`查看 ${row.ip} 的连接记录`} aria-haspopup="dialog"
                onClick={event => setDialog({ kind: 'records', row, trigger: event.currentTarget })}>记录</Button>
              {row.state !== 'local' && <Button variant="ghost" size="sm" disabled={busy} onClick={() => mark(row.ip, row.state !== 'known')}>
                {row.state === 'known' ? '取消常用' : '标为常用'}<span className="sr-only"> {row.ip}</span>
              </Button>}
            </div>
          </td>
        </tr>)}</tbody>
      </table>
      {more && <Button variant="outline" onClick={() => setLimit(limit + sourcePageSize)}>显示更多来源</Button>}
    </>}
    <CardFooter className="flex-col items-start gap-2 text-fg-muted">
      <p>只显示已通过节点认证的来源。按浏览器时区显示，最多回看 7 天，每分钟刷新。仅统计日志中保留的连接建立事件，不代表当前在线。本机连接可能来自节点诊断。</p>
      <p>首次使用时，请核对自己的出口 IP 并标为常用。切换网络可能出现新地址。设备名对应连接使用的密码。多台设备共用同一密码时，流量合并统计。确认密码泄露后，请立即更换或停用。</p>
      <a href="#devices" className="inline-flex items-center gap-1 text-accent underline-offset-4 hover:underline">
        <KeyRound aria-hidden />管理设备密码<ChevronRight aria-hidden />
      </a>
    </CardFooter>
    {dialog?.kind === 'records' && <SourceDetails row={dialog.row} trigger={dialog.trigger} close={() => setDialog(undefined)} />}
    {dialog?.kind === 'known' && <Dialog title="常用 IP" description="标记保存在本机服务器，只用于减少待核对提醒。地址变化后，可移除旧标记。"
      returnFocus={dialog.trigger} onClose={() => setDialog(undefined)}>
      <Callout>{error}</Callout>
      {!data.known.length ? <p className="text-fg-muted" role="status">还没有常用 IP。确认来源后，在列表中选择「标为常用」。</p>
        : <ul className="divide-y">{data.known.map(ip => <li key={ip} className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-3 py-2">
          <code className="font-semibold select-all">{ip}</code>
          <Button variant="outline" size="sm" disabled={busy} onClick={() => mark(ip, false)}>取消常用<span className="sr-only"> {ip}</span></Button>
        </li>)}</ul>}
    </Dialog>}
  </Card>
}

export default function Sources(_props: PageProps['sources']) {
  const { data, error, pending, refresh } = useQuery('sources', 60000)
  const action = useAction()
  const busy = pending || action.pending

  function mark(ip: string, known: boolean) {
    void action.run(async () => {
      await post('source', { ip, known })
      refresh()
      toast.success(known ? '已标为常用 IP' : '已取消常用标记')
    })
  }

  return <>
    <PageHeader title="来源" description="连接来源核对" actions={
      <Button variant="outline" size="icon" aria-label="刷新来源" title="刷新来源" disabled={busy} onClick={refresh}>
        {pending ? <Spinner /> : <RefreshCw />}
      </Button>
    } />
    {data ? <SourceList data={data} busy={busy} error={action.error} mark={mark} /> : <Loading error={error} refresh={refresh} />}
  </>
}
