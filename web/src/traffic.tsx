import { useState, type KeyboardEvent, type PointerEvent } from 'react'
import { ArrowDownLeft, ArrowUpRight, ChevronRight, RadioTower, RefreshCw, UsersRound } from 'lucide-react'
import { useQuery, type Point, type Traffic } from '@/lib/api'
import { Loading } from '@/components/shared'
import { Button } from '@/components/ui/button'

const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB']
function unitIndex(bytes: number) {
  let index = 0
  while (index < units.length - 1 && bytes >= 1024 ** (index + 1)) index++
  return index
}

function quantity(bytes: number, rate = false) {
  const index = unitIndex(bytes)
  const value = bytes / 1024 ** index
  const digits = value >= 100 ? 0 : value >= 10 ? 1 : 2
  return [String(Number(value.toFixed(digits))), units[index] + (rate ? '/s' : '')] as const
}

function format(bytes: number, rate = false) {
  return quantity(bytes, rate).join(' ')
}

// Pick one unit for the whole axis and round the interval up in that unit.
function rateScale(peak: number) {
  const index = unitIndex(peak)
  const factor = 1024 ** index
  const interval = Math.max(1, peak / 4) / factor
  const power = 10 ** Math.floor(Math.log10(interval))
  const step = ([1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10].find(n => n * power >= interval) ?? 10) * power
  return {
    max: 4 * step * factor,
    labels: [4, 3, 2, 1, 0].map(i => i ? Number((step * i).toFixed(2)) + ' ' + units[index] + '/s' : '0'),
  }
}

const clock = new Intl.DateTimeFormat('zh-CN', { hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' })
const directions = [
  { key: 'down', label: '下载', icon: ArrowDownLeft },
  { key: 'up', label: '上传', icon: ArrowUpRight },
] as const

type Cursor = { time: number; source: 'mouse' | 'touch' | 'keyboard' }

function RateLine({ data, sample, source, reset }: {
  data: Traffic; sample?: Point; source?: Cursor['source']; reset?: () => void
}) {
  return <div className="rate-line">
    {directions.map(({ key, label, icon: Icon }) => {
      const [value, unit] = data.available ? quantity((sample ?? data)[key], true) : ['—', '']
      return <div key={key} className={`reading ${key}`}>
        <span><Icon aria-hidden />{label}</span>
        <strong>{value}</strong> <small>{unit}</small>
      </div>
    })}
    <div className="sample-hint">
      {sample ? <>
        <strong>采样 {clock.format(sample.time * 1000)}</strong>
        {source === 'touch' ? <button type="button" onClick={reset}>回到实时</button>
          : <span>{source === 'keyboard' ? '按 Esc 回到实时' : '移出图表回到实时'}</span>}
      </> : data.available ? <>
        <span>每 3 秒刷新</span>
        {data.live.length >= 2 && <>
          <span className="pointer-tip">移动指针或用方向键查看</span>
          <span className="touch-tip">点按或滑动查看采样</span>
        </>}
      </> : <span className="text-[var(--warning)]">采集已中断</span>}
    </div>
  </div>
}

function Plot({ data }: { data: Traffic }) {
  const [cursor, setCursor] = useState<Cursor>()
  const points = data.live
  const start = points[0].time
  const latest = points[points.length - 1]
  const duration = latest.time - start
  // Follow a sample across refreshes until it falls out of the live window.
  const index = points.findIndex(p => p.time === cursor?.time)
  const selected = points[index]
  const active = selected ?? latest
  const scale = rateScale(points.reduce((max, p) => Math.max(max, p.down, p.up), 0))
  const x = (point: Point) => 1000 * (point.time - start) / duration
  const y = (rate: number) => 200 * (1 - rate / scale.max)
  const groups: Point[][] = []
  points.forEach((point, i) => {
    if (!i || point.time - points[i - 1].time > 9) groups.push([])
    groups[groups.length - 1].push(point)
  })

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
  const detail = `${clock.format(active.time * 1000)}，下载 ${format(active.down, true)}，上传 ${format(active.up, true)}`
  return <div onBlur={event => { if (!event.currentTarget.contains(event.relatedTarget)) reset() }}>
    <RateLine data={data} sample={selected} source={cursor?.source} reset={reset} />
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
          {directions.map(({ key }) => <g key={key} className={key}>
            <defs><linearGradient id={`fill-${key}`} x1="0" x2="0" y1="0" y2="1">
              <stop stopColor="currentColor" stopOpacity=".18" />
              <stop offset="1" stopColor="currentColor" stopOpacity=".015" />
            </linearGradient></defs>
            {groups.map(group => {
              const path = group.map(p => `${x(p)},${y(p[key])}`).join(' ')
              const first = x(group[0])
              const last = x(group[group.length - 1])
              if (group.length === 1) return <line key={group[0].time} x1={first} x2={first} y1={y(group[0][key])} y2={y(group[0][key])}
                stroke="currentColor" strokeWidth="5" strokeLinecap="round" vectorEffect="non-scaling-stroke" />
              return <g key={group[0].time}>
                <polygon points={`${first},200 ${path} ${last},200`} fill={`url(#fill-${key})`} />
                <polyline points={path} fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinejoin="round" strokeLinecap="round"
                  strokeDasharray={key === 'up' ? '7 5' : undefined} vectorEffect="non-scaling-stroke" />
              </g>
            })}
          </g>)}
        </svg>
        <div className="plot-cursor" aria-hidden data-selected={!!selected} data-equal={active.down === active.up}
          style={{ left: `${x(active) / 10}%` }}>
          {directions.map(({ key }) => <i key={key} className={key} style={{ top: `${y(active[key]) / 2}%` }} />)}
        </div>
        <div className="plot-times" aria-hidden>{(duration < 4 ? [0, 4] : [0, 1, 2, 3, 4]).map(i =>
          <span key={i} style={{ left: `${i * 25}%` }}>{clock.format((start + i * duration / 4) * 1000)}</span>)}</div>
      </div>
    </div>
  </div>
}

function Totals({ data }: { data: Traffic }) {
  const totals = [['今日流量', data.today], ['本月流量', data.month], ['累计流量', data.total]] as const
  return <dl className="totals">
    <div><dt><UsersRound className="size-4" />在线用户</dt><dd>{data.available ? data.online : '—'}</dd></div>
    {totals.map(([name, bytes]) => {
      const [value, unit] = quantity(bytes)
      return <div key={name}>
        <dt>{name}</dt><dd>{!data.available && !data.days.length ? '—' : <>{value} <small>{unit}</small></>}</dd>
      </div>
    })}
  </dl>
}

export function LiveMonitor() {
  const { data, error, refresh } = useQuery('traffic', 3000)
  return <section aria-label="实时流量" className="monitor">
    <div className="flex items-center justify-between gap-2">
      <h2>实时流量</h2>
      <a href="#traffic" className="sub-link">查看统计<ChevronRight className="size-4" /></a>
    </div>
    {!data ? <Loading error={error} refresh={refresh} /> : <>
      {data.available && data.live.length >= 2 && data.live[data.live.length - 1].time > data.live[0].time
        ? <Plot data={data} /> : <>
          <RateLine data={data} />
          <div className="empty-chart" role="status">
            <RadioTower className="size-7" />{data.available ? '正在等待下一次流量采样…' : '暂无实时数据，请检查节点服务和流量统计接口。'}
          </div>
        </>}
      <Totals data={data} />
    </>}
  </section>
}

export function History() {
  const { data, error, pending, refresh } = useQuery('traffic', 30000)
  const [limit, setLimit] = useState(7)
  if (!data) return <Loading error={error} refresh={refresh} />
  const days = [...data.days].sort((a, b) => b.date.localeCompare(a.date)).slice(0, limit || undefined)
  const max = days.reduce((n, day) => Math.max(n, day.up + day.down), 1)
  return <section className="sheet history">
    <div className="flex flex-wrap items-center justify-between gap-3">
      <h2>流量用量</h2>
      <Button variant="outline" size="sm" onClick={refresh} disabled={pending}><RefreshCw />刷新</Button>
    </div>
    <p className="hint mt-2">按 UTC 自然日汇总客户端上传和下载量，累计值从开始采集时算起。</p>
    {!data.available && <p className="mt-3 text-sm text-muted-foreground">当前无法获取实时数据，以下仅显示已保存的记录。</p>}
    <Totals data={data} />
    <div className="flex flex-wrap items-center justify-between gap-2">
      <h2>每日明细</h2>
      <div className="segments" role="group" aria-label="显示记录数">
        {[7, 30, 0].map(n => <button type="button" key={n} aria-pressed={limit === n} onClick={() => setLimit(n)}>
          {n ? `最近 ${n} 条` : '全部'}
        </button>)}
      </div>
    </div>
    {!days.length ? <p className="empty-chart">暂无历史记录，开始采集后将在这里显示。</p> : <table>
      <thead><tr><th>日期</th><th className="down">下载</th><th className="up">上传</th><th>合计</th></tr></thead>
      <tbody>{days.map(day => <tr key={day.date}>
        <th scope="row">{day.date}</th><td>{format(day.down)}</td><td>{format(day.up)}</td>
        <td>{format(day.up + day.down)}
          <svg viewBox={`0 0 ${max} 1`} preserveAspectRatio="none" aria-hidden>
            <rect fill="var(--primary)" width={day.down} height="1" />
            <rect fill="var(--sea)" x={day.down} width={day.up} height="1" />
          </svg>
        </td>
      </tr>)}</tbody>
    </table>}
  </section>
}
