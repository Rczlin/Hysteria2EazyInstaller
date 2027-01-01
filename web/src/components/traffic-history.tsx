import { useState, type FormEvent } from 'react'
import { CalendarRange, ChevronLeft, ChevronRight, Globe2, Minus, Plus, RotateCcw } from 'lucide-react'
import { useHistory, type TrafficRange } from '@/lib/api'
import { HISTORY_SECONDS, MIN_SPAN, localTime, selectedRange, zoomRange } from '@/lib/plot-window'
import { RateChart, type Direction } from './rate-chart'
import { Callout, Spinner } from './shared'
import { Button } from './ui/button'
import { Input } from './ui/input'
import { Segmented } from './ui/segmented'

const presets = [
  { value: 60, label: '1 分钟' }, { value: 180, label: '3 分钟' }, { value: 360, label: '6 分钟' },
  { value: 3600, label: '1 小时' }, { value: 86400, label: '24 小时' }, { value: 7 * 86400, label: '7 天' },
  { value: 30 * 86400, label: '30 天' }, { value: HISTORY_SECONDS, label: '180 天' },
]

function RangeFilter({ range, now, apply, cancel }: {
  range: TrafficRange; now: number; apply: (range: TrafficRange) => void; cancel: () => void
}) {
  const [error, setError] = useState(false)
  const [initial] = useState(range)
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const data = new FormData(event.currentTarget)
    const from = String(data.get('start'))
    const chosen = selectedRange(Date.parse(from) === initial.start * 1000
      ? localTime(Math.max(initial.start, now - HISTORY_SECONDS)) : from, String(data.get('end')), now)
    if (chosen) apply(chosen)
    else setError(true)
  }
  return <form className="range-filter" onSubmit={submit} onInput={() => setError(false)}>
    {(['start', 'end'] as const).map(key => <label key={key}>
      {key === 'start' ? '开始时间' : '结束时间'}（本地）
      <Input name={key} type="datetime-local" step="1" required defaultValue={localTime(initial[key])} />
    </label>)}
    <Button type="submit">应用时段</Button>
    <Button variant="ghost" onClick={cancel}>取消</Button>
    {error && <p role="alert">请在最近 180 天内选择时段，结束时间须比开始时间晚至少 5 秒。</p>}
  </form>
}

function intervalLabel(seconds: number) {
  if (seconds % 3600 === 0) return `${seconds / 3600} 小时`
  if (seconds % 60 === 0) return `${seconds / 60} 分钟`
  return `${seconds} 秒`
}

export function TrafficHistory({ now, hidden }: { now: number; hidden?: Direction }) {
  const [span, setSpan] = useState(360)
  const [fixed, setFixed] = useState<TrafficRange>()
  const [editing, setEditing] = useState(false)
  const [cursors, setCursors] = useState<string[]>([])
  const selection = fixed ?? { start: now - span, end: now }
  const { data: result, current, error, refresh, pending } = useHistory(selection, !fixed, cursors.at(-1) ?? '')
  const range = current && result ? { start: result.start, end: result.end } : selection
  const { start, end } = range
  const page = current ? result?.page : undefined
  // Project the previous series while zooming; never associate old domains with a new selection.
  const points = page?.points ?? result?.page?.points.filter(p => p.time >= start && p.time < end) ?? []
  function select(next?: TrafficRange, preset = 0) {
    setFixed(next)
    setSpan(preset)
    setEditing(false)
    setCursors([])
  }
  function preset(seconds: number) {
    select(seconds <= 360 ? undefined : { start: now - seconds, end: now }, seconds)
  }
  const short = localTime(start).slice(0, 10) === localTime(end).slice(0, 10)
  return <>
    <div className="range-toolbar">
      <Segmented label="速率图时间范围" options={presets} value={span} onChange={preset} />
      <div className="toolbar">
        <Button variant="ghost" size="sm" aria-label="缩小时间轴" title="缩小时间轴" disabled={end - start >= HISTORY_SECONDS}
          onClick={() => select(zoomRange(range, 2, .5, now))}><Minus /></Button>
        <Button variant="ghost" size="sm" aria-label="放大时间轴" title="放大时间轴" disabled={end - start <= MIN_SPAN}
          onClick={() => select(zoomRange(range, .5, .5, now))}><Plus /></Button>
        <Button variant="outline" size="sm" onClick={() => preset(360)} disabled={!fixed && span === 360 && !editing}>
          <RotateCcw />回到实时
        </Button>
      </div>
    </div>
    <RateChart points={points} hidden={hidden} start={start} end={end} now={Math.max(now, end)} sampledAt={result?.page.now ?? now}
      status={error ? '历史数据暂不可用' : !current ? '正在加载时段数据…' : undefined} step={result?.page.step ?? 5} onRange={select} />
    {error && <Callout retry={refresh} pending={pending}>{error}</Callout>}
    <div className="range-caption">
      <Button variant="ghost" size="sm" aria-expanded={editing} onClick={() => setEditing(!editing)}>
        <CalendarRange />筛选时段
      </Button>
      <span>{!fixed && <b>实时 · </b>}{localTime(start).replace('T', ' ')} – {localTime(end).slice(short ? 11 : 0).replace('T', ' ')}</span>
      <span className="range-hint">{page && <>图表间隔 {intervalLabel(page.step)} · </>}滚轮缩放，拖动回看</span>
    </div>
    {editing && <RangeFilter range={range} now={Math.max(now, end)} apply={select} cancel={() => setEditing(false)} />}
    <section className="traffic-targets" aria-label="流量目标" aria-busy={!current && pending}>
      <div className="target-heading">
        <h3><Globe2 />流量目标{!current && pending && <Spinner />}</h3>
        <span>所选时段内采样到的 TCP 域名</span>
        {(cursors.length > 0 || page?.more) && <div className="toolbar">
          <Button size="sm" variant="ghost" disabled={!current || !cursors.length} onClick={() => setCursors(cursors.slice(0, -1))}>
            <ChevronLeft />上一页
          </Button>
          <Button size="sm" variant="ghost" disabled={!page?.more} onClick={() => {
            if (!page?.more) return
            setFixed(range)
            setCursors([...cursors, page.domains[page.domains.length - 1]])
          }}>下一页<ChevronRight /></Button>
        </div>}
      </div>
      {page && (page.domains.length ? <ul>{page.domains.map(domain => <li key={domain}>{domain}</li>)}</ul>
        : <p>{page.domainsAvailable ? '这段时间没有采样到可识别的域名。' : '这段时间没有目标采样记录。'}</p>)}
      <p>速率与域名保留 180 天。近 7 天每 5 秒采样，更早的记录按分钟合并。短连接、纯 IP 和 UDP 流量可能没有对应域名。</p>
    </section>
  </>
}
