import { useState, type KeyboardEvent, type PointerEvent } from 'react'
import {
  Activity, ArrowDownToLine, ArrowUpFromLine, CalendarDays, ChartColumn, ChartPie, ChevronRight, Database, MonitorSmartphone,
  RadioTower, RefreshCw, RotateCcw,
} from 'lucide-react'
import { useQuery, type Point, type Traffic } from '@/lib/api'
import { format, quantity, rateScale, recentSamples, recentUsage, splitSamples, summarizeDays } from '@/lib/traffic'
import { Loading } from '@/components/shared'
import { Button } from '@/components/ui/button'

const clock = new Intl.DateTimeFormat('zh-CN', { hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' })
const directions = [
  { key: 'down', label: '下载', icon: ArrowDownToLine },
  { key: 'up', label: '上传', icon: ArrowUpFromLine },
] as const

type Cursor = { time: number; source: 'mouse' | 'touch' | 'keyboard' }

function Amount({ bytes, rate = false }: { bytes?: number; rate?: boolean }) {
  if (bytes === undefined) return <>—</>
  const [value, unit] = quantity(bytes, rate)
  return <>{value} <small>{unit}</small></>
}

function Readings({ data, unrecognized }: { data: Traffic; unrecognized?: number }) {
  return <dl className="sheet rate-line" aria-label="当前流量与连接">
    {directions.map(({ key, label, icon: Icon }) => <div key={key} className={`reading ${key}`}>
      <dt><Icon aria-hidden />{label}速率</dt>
      <dd><Amount bytes={data.available ? data[key] : undefined} rate /></dd>
    </div>)}
    <div className="reading connections">
      <dt><MonitorSmartphone aria-hidden />在线连接</dt>
      <dd>{data.available ? data.online : '—'}
        <a href="#sources" className="source-link" data-review={!!unrecognized}
          title={unrecognized ? '近 7 天有未标记的来源 IP，点击核对' : '查看近 7 天成功连接的来源 IP'}>
          {unrecognized ? <><span className="sr-only">近 7 天来源 </span>{unrecognized} 待核对</> : '查看来源'}<ChevronRight />
        </a>
      </dd>
    </div>
    <div className="reading today">
      <dt><ChartPie aria-hidden />今日流量</dt>
      <dd><Amount bytes={data.available || data.days.length ? data.today : undefined} /></dd>
    </div>
  </dl>
}

type Direction = typeof directions[number]['key']

function Plot({ points, hidden }: { points: Point[]; hidden?: Direction }) {
  const [cursor, setCursor] = useState<Cursor>()
  const start = points[0].time
  const latest = points[points.length - 1]
  const duration = latest.time - start
  // Follow a sample across refreshes until it falls out of the live window.
  const index = points.findIndex(p => p.time === cursor?.time)
  const selected = points[index]
  const active = selected ?? latest
  const series = directions.filter(({ key }) => key !== hidden)
  const peak = points.reduce((max, p) => Math.max(max, ...series.map(({ key }) => p[key])), 0)
  const scale = rateScale(peak)
  const x = (point: Point) => 1000 * (point.time - start) / duration
  const y = (rate: number) => 200 * (1 - rate / scale.max)
  const groups = splitSamples(points)

  function reset() { setCursor(undefined) }
  function scrub(event: PointerEvent<HTMLDivElement>) {
    const mouse = event.pointerType === 'mouse'
    if (!event.isPrimary || (!mouse && !event.buttons)) return
    const surface = event.currentTarget
    if (event.type === 'pointerdown') {
      surface.focus({ preventScroll: true })
      if (!mouse) surface.setPointerCapture(event.pointerId)
    }
    const { left, width } = surface.getBoundingClientRect()
    const time = start + duration * (event.clientX - left) / width
    const nearest = points.reduce((a, b) => Math.abs(b.time - time) < Math.abs(a.time - time) ? b : a)
    const source = mouse ? 'mouse' : 'touch'
    if (cursor?.time !== nearest.time || cursor?.source !== source) setCursor({ time: nearest.time, source })
  }
  function keyboard(event: KeyboardEvent) {
    const position = selected ? index : points.length - 1
    const keys: Record<string, number> = {
      Home: 0, End: points.length - 1, ArrowLeft: position - 1, ArrowRight: position + 1,
      ArrowDown: position - 1, ArrowUp: position + 1,
    }
    if (event.key === 'Escape') return reset()
    if (!(event.key in keys)) return
    event.preventDefault()
    const next = Math.max(0, Math.min(points.length - 1, keys[event.key]))
    setCursor({ time: points[next].time, source: 'keyboard' })
  }
  const detail = [clock.format(active.time * 1000), ...series.map(({ key, label }) => label + ' ' + format(active[key], true))].join('，')
  return <div onBlur={event => { if (!event.currentTarget.contains(event.relatedTarget)) reset() }}>
    {selected && cursor?.source === 'touch' && <button className="plot-reset" type="button" onClick={reset}>
      <RotateCcw size={14} />回到实时
    </button>}
    <p className="sr-only" id="plot-instructions">用方向键逐点查看，Home 跳到最早采样，End 跳到最新采样，Esc 回到实时。</p>
    <div className="plot">
      <div className="plot-scale" aria-hidden>
        {scale.labels.map((label, i) => <span key={i} style={{ top: `${i * 25}%` }}>{label}</span>)}
      </div>
      <div className="plot-surface" tabIndex={0} role="slider" aria-label="实时速率采样" aria-describedby="plot-instructions"
        aria-valuemin={1} aria-valuemax={points.length} aria-valuenow={selected ? index + 1 : points.length} aria-valuetext={detail}
        onKeyDown={keyboard} onPointerMove={scrub} onPointerDown={scrub} onPointerCancel={reset}
        onPointerLeave={event => { if (event.pointerType === 'mouse' && cursor?.source === 'mouse') reset() }}>
        <svg viewBox="0 0 1000 200" preserveAspectRatio="none" aria-hidden>
          {[0, 50, 100, 150, 200].map(tick => <line key={tick} x1="0" x2="1000" y1={tick} y2={tick}
            stroke="var(--border)" strokeDasharray={tick === 200 ? undefined : '4 4'} vectorEffect="non-scaling-stroke" />)}
          {series.map(({ key }) => <g key={key} className={key}>
            <defs><linearGradient id={`fill-${key}`} x1="0" x2="0" y1="0" y2="1">
              <stop stopColor="currentColor" stopOpacity=".27" />
              <stop offset="1" stopColor="currentColor" stopOpacity=".025" />
            </linearGradient></defs>
            {groups.map(group => {
              const path = group.map(p => `${x(p)},${y(p[key])}`).join(' ')
              const first = x(group[0])
              const last = x(group[group.length - 1])
              if (group.length === 1) return <line key={group[0].time} x1={first} x2={first} y1={y(group[0][key])} y2={y(group[0][key])}
                stroke="currentColor" strokeWidth="5" strokeLinecap="round" vectorEffect="non-scaling-stroke" />
              return <g key={group[0].time}>
                <polygon points={`${first},200 ${path} ${last},200`} fill={`url(#fill-${key})`} />
                <polyline points={path} fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinejoin="round" strokeLinecap="round"
                  vectorEffect="non-scaling-stroke" />
              </g>
            })}
          </g>)}
        </svg>
        <div className="plot-cursor" aria-hidden data-selected={!!selected} data-equal={!hidden && active.down === active.up}
          style={{ left: `${x(active) / 10}%` }}>
          {series.map(({ key }) => <i key={key} className={key} style={{ top: `${y(active[key]) / 2}%` }} />)}
        </div>
        {!selected && !peak && <span className="idle-label">这段时间没有{hidden ? series[0].label : ''}流量</span>}
        {selected && <div className="plot-bubble" aria-hidden
          style={x(selected) > 500 ? { right: `calc(${100 - x(selected) / 10}% + 12px)` } : { left: `calc(${x(selected) / 10}% + 12px)` }}>
          <strong>{clock.format(selected.time * 1000)}</strong>
          {series.map(({ key, label }) => <span key={key}>
            <i className={key} />{label}<b>{format(selected[key], true)}</b>
          </span>)}
        </div>}
        <div className="plot-times" aria-hidden>{(duration < 4 ? [0, 4] : [0, 1, 2, 3, 4]).map(i =>
          <span key={i} style={{ left: `${i * 25}%` }}>{clock.format((start + i * duration / 4) * 1000)}</span>)}</div>
      </div>
    </div>
  </div>
}

function Totals({ data }: { data: Traffic }) {
  const totals = [['今日流量', data.today], ['本月流量', data.month], ['累计流量', data.total]] as const
  return <dl className="totals">
    <div><dt><MonitorSmartphone className="size-4" />在线连接</dt><dd>{data.available ? data.online : '—'}</dd></div>
    {totals.map(([name, bytes]) => <div key={name}>
      <dt>{name}</dt><dd><Amount bytes={data.available || data.days.length ? bytes : undefined} /></dd>
    </div>)}
  </dl>
}

function Usage({ data }: { data: Traffic }) {
  const [date, setDate] = useState<string>()
  const week = recentUsage(data)
  const peak = Math.max(1, ...week.map(day => day.bytes ?? 0))
  const selected = week.find(day => day.date === date) ?? week[6]
  const hasTotals = data.available || data.days.length > 0
  return <section className="sheet usage">
    <div className="panel-title">
      <h2><ChartColumn />近 7 天用量 <small>UTC</small></h2>
      <a href="#traffic" className="sub-link">查看明细<ChevronRight size={15} /></a>
    </div>
    <div className="week-bars" role="group" aria-label="近 7 天流量，按 UTC 日期统计"
      onPointerLeave={e => { if (e.pointerType === 'mouse') setDate(undefined) }}
      onBlur={() => setDate(undefined)} onKeyDown={e => { if (e.key === 'Escape') setDate(undefined) }}>
      {week.map(day => <button type="button" key={day.date} aria-pressed={selected.date === day.date}
        aria-label={`${day.date}，${day.bytes === undefined ? '暂无记录' : format(day.bytes)}`}
        onPointerEnter={e => { if (e.pointerType === 'mouse') setDate(day.date) }}
        onFocus={() => setDate(day.date)} onClick={() => setDate(day.date)}>
        <span className="bar-track" data-empty={day.bytes === undefined}>
          {selected.date === day.date && <span className="day-reading" aria-hidden data-active={!!date}>
            <span className="sr-only">{day.today ? '今日流量' : day.date}</span>
            {day.bytes === undefined ? '暂无记录' : format(day.bytes)}
          </span>}
          <i style={{ height: `${100 * (day.bytes ?? 0) / peak}%` }} />
        </span>
        {day.today ? '今天' : day.date.slice(5).replace('-', '/')}
      </button>)}
    </div>
    <dl className="periods">
      <div><dt><CalendarDays />本月流量</dt><dd><Amount bytes={hasTotals ? data.month : undefined} /></dd></div>
      <div><dt><Database />累计流量</dt><dd><Amount bytes={hasTotals ? data.total : undefined} /></dd></div>
    </dl>
  </section>
}

export function LiveMonitor({ data: snapshot, stopped, unrecognized }: { data: Traffic; stopped: boolean; unrecognized?: number }) {
  const [minutes, setMinutes] = useState(6)
  const [hidden, setHidden] = useState<Direction>()
  // systemd can already be stopped while the final sample is still available.
  const data = stopped ? { ...snapshot, available: false } : snapshot
  const points = recentSamples(data.live, minutes)
  const latest = points.at(-1)
  const ready = data.available && latest && latest.time > points[0].time
  return <div className="monitor">
    <Readings data={data} unrecognized={unrecognized} />
    <section aria-label="实时流量" className="sheet live">
      <div className="panel-title">
        <h2><Activity />实时速率</h2>
        <div className="legend" role="group" aria-label="显示速率曲线">
          {directions.map(({ key, label }) => <button key={key} type="button" aria-pressed={hidden !== key}
            title={(hidden === key ? '显示' : '隐藏') + label + '曲线'}
            onClick={() => setHidden(hidden === key ? undefined : key)}>
            <i className={key} />{label}
          </button>)}
        </div>
        <div className="segments" role="group" aria-label="实时图表时长">
          {[1, 3, 6].map(n => <button type="button" key={n} aria-pressed={minutes === n} onClick={() => setMinutes(n)}>
            {n} 分钟
          </button>)}
        </div>
      </div>
      {ready ? <Plot points={points} hidden={hidden} /> : <div className="empty-chart" role="status">
        <RadioTower className="size-7" />
        {stopped ? '服务已停止，可在上方「服务操作」中启动。'
          : data.available ? '正在等待下一次流量采样…' : '实时数据暂不可用，正在自动重试。'}
      </div>}
      <div className="live-footer">
        <span className={data.available ? 'collecting' : ''}>{data.available ? '每 3 秒刷新' : stopped ? '采样已暂停' : '等待采样'}</span>
        {ready && <span>最近采样 {clock.format(latest.time * 1000)}</span>}
      </div>
    </section>
    <Usage data={data} />
  </div>
}

export function History() {
  const { data, error, pending, refresh } = useQuery('traffic', 30000)
  const [limit, setLimit] = useState(7)
  if (!data) return <Loading error={error} refresh={refresh} />
  const { days, down, up, max } = summarizeDays(data.days, limit)
  return <section className="sheet history">
    <div className="flex flex-wrap items-center justify-between gap-3">
      <h2><ChartColumn />用量概览</h2>
      <Button variant="outline" size="sm" onClick={refresh} disabled={pending}><RefreshCw />刷新</Button>
    </div>
    <p className="hint mt-2">按 UTC 自然日汇总客户端上传和下载量，累计值从开始采集时算起。</p>
    {!data.available && <p className="mt-3 text-sm text-muted-foreground">当前无法获取实时数据，以下仅显示已保存的记录。</p>}
    <Totals data={data} />
    <div className="flex flex-wrap items-center justify-between gap-2">
      <h2><CalendarDays />每日明细</h2>
      <div className="segments" role="group" aria-label="显示记录数">
        {[7, 30, 0].map(n => <button type="button" key={n} aria-pressed={limit === n} onClick={() => setLimit(n)}>
          {n ? `最近 ${n} 条` : '全部'}
        </button>)}
      </div>
    </div>
    {days.length > 0 && <div className="selection-summary" aria-live="polite">
      <strong>{days.length} 条记录共 {format(down + up)}</strong>
      <span className="down"><ArrowDownToLine />下载 {format(down)}</span>
      <span className="up"><ArrowUpFromLine />上传 {format(up)}</span>
    </div>}
    {!days.length ? <p className="empty-chart">暂无历史记录，开始采集后将在这里显示。</p> : <table>
      <thead><tr><th>日期</th><th className="down">下载</th><th className="up">上传</th><th>合计</th></tr></thead>
      <tbody>{days.map(day => <tr key={day.date}>
        <th scope="row">{day.date}</th><td>{format(day.down)}</td><td>{format(day.up)}</td>
        <td>{format(day.up + day.down)}
          <span className="day-bar" aria-hidden>
            <i style={{ width: `${100 * day.down / max}%` }} />
            <i style={{ width: `${100 * day.up / max}%` }} />
          </span>
        </td>
      </tr>)}</tbody>
    </table>}
  </section>
}
