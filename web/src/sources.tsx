import { useMemo, useState } from 'react'
import { ChevronRight, Clock3, Globe2, KeyRound, Monitor, Radar, RefreshCw, Search, Star } from 'lucide-react'
import { toast } from 'sonner'
import { post, useAction, useQuery, type Sources } from '@/lib/api'
import { sourceGroups, type SourceGroup } from '@/lib/sources'
import { CopyButton, Loading, Notice, Spinner } from '@/components/shared'
import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'

const periods = [[1, '1 小时'], [24, '24 小时'], [168, '7 天']] as const
const labels = { unknown: '待核对', known: '常用', local: '本机' }
const dateTime = new Intl.DateTimeFormat('zh-CN', {
  month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23',
})

function SourceDetails({ row, close }: { row: SourceGroup; close: () => void }) {
  const [limit, setLimit] = useState(20)
  const named = row.events.some(event => event.device)
  return <Dialog title="连接记录" description="时间按当前设备的时区显示。来源端口由客户端网络分配，重连时可能变化。" onClose={close}>
    <div className="source-address"><strong>{row.ip}</strong><CopyButton value={row.ip} label="复制 IP" /></div>
    <div className="source-events" data-devices={named}>
      <div><strong>成功连接时间</strong><strong>来源端口</strong>{named && <strong>设备密码</strong>}</div>
      {row.events.slice(0, limit).map(({ time, port, device }, i) => <div key={i}>
        <time dateTime={new Date(time).toISOString()}>{dateTime.format(time)}</time><span>{port}</span>
        {named && <span className="source-credential">{device || '未记录'}</span>}
      </div>)}
    </div>
    {row.events.length > limit && <Button variant="secondary" className="mt-4 w-full" onClick={() => setLimit(limit + 20)}>更多记录</Button>}
  </Dialog>
}

function SourceList({ data, refresh, pending }: { data: Sources; refresh: () => void; pending: boolean }) {
  const [hours, setHours] = useState(168)
  const [query, setQuery] = useState('')
  const [review, setReview] = useState(false)
  const [limit, setLimit] = useState(12)
  const [details, setDetails] = useState<SourceGroup>()
  const [managing, setManaging] = useState(false)
  const action = useAction()
  const rows = useMemo(() => sourceGroups(data, hours), [data, hours])
  const unknown = rows.filter(row => row.state === 'unknown')
  const search = query.trim().toLowerCase()
  const shown = (review ? unknown : rows).filter(row => row.ip.includes(search) ||
    row.events.some(event => event.device?.toLowerCase().includes(search)))
  const total = rows.reduce((sum, row) => sum + row.events.length, 0)

  function mark(ip: string, known: boolean) {
    void action.run(async () => {
      await post('source', { ip, known })
      refresh()
      toast.success(known ? '已标为常用 IP' : '已取消常用标记')
    })
  }
  const busy = pending || action.pending
  return <>
    <div className="source-tools">
      <h2><Radar />成功连接</h2>
      <div className="flex items-center gap-2">
        <div className="segments" role="group" aria-label="查看时间范围">
          {periods.map(([n, text]) => <button key={n} aria-pressed={n === hours}
            onClick={() => { setHours(n); setLimit(12) }}>{text}</button>)}
        </div>
        <Button variant="outline" size="icon" aria-label="刷新来源" title="刷新来源" disabled={busy} onClick={refresh}>
          {pending ? <Spinner /> : <RefreshCw />}
        </Button>
      </div>
    </div>
    <p className="hint">只显示已通过节点认证的来源。首次使用时，请核对自己的出口 IP 并标为常用。切换网络可能出现新地址。</p>
    <dl className="source-counts">
      <div><dt><Globe2 />来源 IP</dt><dd>{rows.length}</dd></div>
      <div><dt><Clock3 />连接次数</dt><dd>{total}</dd></div>
      <div data-alert={!!unknown.length}><dt><Radar />待核对 IP</dt><dd>{unknown.length}</dd></div>
    </dl>
    {(data.truncated || data.skipped > 0) && <div className="notice">
      {data.truncated && '仅取最近 2,000 条匹配日志。'}{data.skipped > 0 && data.skipped + ' 条日志无法识别。'}实际连接可能更多。
    </div>}
    <div className="source-filters">
      <div className="relative grow basis-48">
        <Search className="absolute top-3.5 left-3 size-4 text-muted-foreground" />
        <Input className="pl-10" type="search" aria-label="搜索来源 IP 或设备名" placeholder="搜索来源 IP 或设备名" value={query}
          onChange={e => { setQuery(e.target.value); setLimit(12) }} />
      </div>
      <div className="segments" role="group" aria-label="筛选来源">
        <button aria-pressed={!review} onClick={() => { setReview(false); setLimit(12) }}>全部来源</button>
        <button aria-pressed={review} onClick={() => { setReview(true); setLimit(12) }}>待核对 {unknown.length}</button>
      </div>
      <Button variant="outline" onClick={() => setManaging(true)}><Star />常用 IP ({data.known.length})</Button>
    </div>
    {!managing && <Notice>{action.error}</Notice>}
    {!shown.length ? <p className="source-empty" role="status">{!rows.length ? '日志中暂无可识别的连接记录。请检查节点日志是否保留了这段时间的连接事件。'
      : search ? '没有匹配的来源，请调整搜索条件。' : '这段时间没有待核对的 IP。'}</p> : <>
      <div className="source-row source-head" aria-hidden>
        <span>来源 IP</span><span>连接次数</span><span>最早连接</span><span>最近连接</span><span>操作</span>
      </div>
      <ul>{shown.slice(0, limit).map(row => <li className="source-row" key={row.ip}>
        <div>
          <div className="source-ip">
            {row.state === 'local' ? <Monitor /> : <Globe2 />}
            <strong>{row.ip}</strong><span data-kind={row.state}>{labels[row.state]}</span>
          </div>
          <SourceDevices events={row.events} />
        </div>
        <span className="source-hits">{row.events.length} 次</span>
        <span className="source-first"><small>最早连接</small>{dateTime.format(row.events[row.events.length - 1].time)}</span>
        <span className="source-last"><small>最近连接</small>{dateTime.format(row.events[0].time)}</span>
        <div className="source-actions">
          {row.state !== 'local' && <Button size="sm" variant="ghost" disabled={busy}
            onClick={() => mark(row.ip, row.state !== 'known')}>{row.state === 'known' ? '取消常用' : '标为常用'}</Button>}
          <Button size="sm" variant="secondary" onClick={() => setDetails(row)}>记录<ChevronRight /></Button>
        </div>
      </li>)}</ul>
      {limit < shown.length && <Button variant="outline" className="mt-4 w-full" onClick={() => setLimit(limit + 12)}>显示更多来源</Button>}
    </>}
    <div className="source-note">
      <p className="hint">按浏览器时区显示，最多回看 7 天，每分钟刷新。仅统计日志中保留的连接建立事件，不代表当前在线。本机连接可能来自节点诊断。</p>
      <p className="hint">设备名对应连接使用的密码。多台设备共用同一密码时，流量合并统计。确认密码泄露后，请立即更换或停用。</p>
      <a className="sub-link" href="#devices"><KeyRound size={16} />管理设备密码<ChevronRight size={15} /></a>
    </div>
    {details && <SourceDetails row={details} close={() => setDetails(undefined)} />}
    {managing && <Dialog title="常用 IP" description="标记保存在本机服务器，只用于减少待核对提醒。地址变化后，可移除旧标记。" onClose={() => setManaging(false)}>
      <Notice>{action.error}</Notice>
      {!data.known.length && <p className="hint">还没有常用 IP。确认来源后，在列表中选择「标为常用」。</p>}
      {data.known.map(ip => <div key={ip} className="source-address">
        <strong>{ip}</strong><Button size="sm" variant="outline" disabled={busy} onClick={() => mark(ip, false)}>取消常用</Button>
      </div>)}
    </Dialog>}
  </>
}

function SourceDevices({ events }: Pick<SourceGroup, 'events'>) {
  const names = [...new Set(events.map(event => event.device).filter(Boolean))]
  if (!names.length) return null
  return <p className="source-device-label"><KeyRound aria-hidden />{names[0]}{names.length > 1 && ' 等 ' + names.length + ' 个密码'}</p>
}

export function SourceHistory() {
  const { data, error, pending, refresh } = useQuery('sources', 60000)
  if (!data) return <Loading error={error} refresh={refresh} />
  return <SourceList data={data} refresh={refresh} pending={pending} />
}
