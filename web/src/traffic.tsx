import { useState, type KeyboardEvent, type PointerEvent } from 'react'
import { ArrowDownLeft, ArrowUpRight, ChevronRight, RadioTower, RefreshCw, UsersRound } from 'lucide-react'
import { useQuery, type Point, type Traffic } from '@/lib/api'
import { Loading } from '@/components/shared'
import { Button } from '@/components/ui/button'

const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB']
function format(bytes: number, rate = false) {
  let index = 0
  while (bytes >= 1024 && index < units.length - 1) {
    bytes /= 1024
    index++
  }
  return `${Number(bytes.toFixed(bytes >= 100 ? 0 : bytes >= 10 ? 1 : 2))} ${units[index]}${rate ? '/s' : ''}`
}

const clock = new Intl.DateTimeFormat('zh-CN', { hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' })
const directions = [
  { key: 'down', label: '下载', icon: ArrowDownLeft },
  { key: 'up', label: '上传', icon: ArrowUpRight },
] as const

function Plot({ points }: { points: Point[] }) {
  const [cursor, setCursor] = useState<number>()
  const start = points[0].time
  const end = points[points.length - 1].time
  const duration = end - start
  const index = points.findIndex(p => p.time === cursor)
  const selected = points[index]
  const highest = points.reduce((max, p) => Math.max(max, p.down, p.up), 0)
  const step = Math.max(1, Math.ceil(highest / 4))
  const x = (point: Point) => 1000 * (point.time - start) / duration
  const y = (rate: number) => 196 - 192 * rate / (step * 4)
  const groups: Point[][] = []
  points.forEach((point, i) => {
    if (!i || point.time - points[i - 1].time > 9) groups.push([])
    groups[groups.length - 1].push(point)
  })

  function scrub(event: PointerEvent<HTMLDivElement>) {
    const { left, width } = event.currentTarget.getBoundingClientRect()
    const time = start + duration * (event.clientX - left) / width
    setCursor(points.reduce((near, point) => Math.abs(point.time - time) < Math.abs(near.time - time) ? point : near).time)
  }
  function keyboard(event: KeyboardEvent) {
    const position = selected ? index : points.length - 1
    const keys: Record<string, number> = {
      Home: 0, End: points.length - 1, ArrowLeft: position - 1, ArrowRight: position + 1,
      ArrowDown: position - 1, ArrowUp: position + 1,
    }
    if (event.key === 'Escape') setCursor(undefined)
    if (!(event.key in keys)) return
    event.preventDefault()
    setCursor(points[Math.max(0, Math.min(points.length - 1, keys[event.key]))].time)
  }
  const active = selected ?? points[points.length - 1]
  const detail = `${clock.format(active.time * 1000)}　下载 ${format(active.down, true)}　上传 ${format(active.up, true)}`
  return <div className="plot">
    <div className="plot-scale" aria-hidden>
      {[4, 3, 2, 1, 0].map(i => <span key={i}>{i ? format(step * i) : '0'}</span>)}
    </div>
    <div className="plot-surface" tabIndex={0} role="slider" aria-label="按左右方向键查看实时速率采样"
      aria-valuemin={start} aria-valuemax={end} aria-valuenow={active.time} aria-valuetext={detail}
      onKeyDown={keyboard} onPointerMove={scrub} onPointerDown={scrub}
      onBlur={() => setCursor(undefined)} onPointerLeave={() => setCursor(undefined)}>
      <svg viewBox="0 0 1000 200" preserveAspectRatio="none" aria-hidden>
        {[4, 52, 100, 148, 196].map(tick => <line key={tick} x1="0" x2="1000" y1={tick} y2={tick}
          stroke="var(--border)" strokeDasharray={tick === 196 ? undefined : '4 4'} />)}
        {directions.map(({ key }) => <g key={key} className={key}>
          <defs><linearGradient id={`fill-${key}`} x1="0" x2="0" y1="0" y2="1">
            <stop stopColor="currentColor" stopOpacity=".16" />
            <stop offset="1" stopColor="currentColor" stopOpacity=".01" />
          </linearGradient></defs>
          {groups.map(group => {
            const path = group.map(p => `${x(p)},${y(p[key])}`).join(' ')
            const first = x(group[0])
            const last = x(group[group.length - 1])
            return <g key={group[0].time}>
              <polygon points={`${first},196 ${path} ${last},196`} fill={`url(#fill-${key})`} />
              <polyline points={path} fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinejoin="round" strokeLinecap="round"
                strokeDasharray={key === 'up' && !highest ? '6 6' : undefined} vectorEffect="non-scaling-stroke" />
              {group.length === 1 && <circle cx={first} cy={y(group[0][key])} r="2.5" fill="currentColor" />}
            </g>
          })}
        </g>)}
        {selected && <line x1={x(selected)} x2={x(selected)} y1="0" y2="200" stroke="var(--muted-foreground)" strokeDasharray="3 3" />}
      </svg>
      <div className="plot-times" aria-hidden>{[0, 1, 2, 3, 4].map(i =>
        <span key={i}>{clock.format((start + i * duration / 4) * 1000)}</span>)}</div>
      {selected && <div className="plot-tooltip">{detail}</div>}
    </div>
  </div>
}

function Totals({ data }: { data: Traffic }) {
  const totals = [['今日流量', data.today], ['本月流量', data.month], ['累计流量', data.total]] as const
  return <dl className="totals">
    <div><dt><UsersRound className="size-4" />在线用户</dt><dd>{data.available ? data.online : '—'}</dd></div>
    {totals.map(([name, bytes]) => <div key={name}>
      <dt>{name}</dt><dd>{!data.available && !data.days.length ? '—' : format(bytes)}</dd>
    </div>)}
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
      <div className="rate-line">
        {directions.map(({ key, label, icon: Icon }) => {
          const [value, unit] = data.available ? format(data[key], true).split(' ') : ['—', '']
          return <div key={key} className={`reading ${key}`}>
            <span><Icon className="size-4" />{label}</span><strong>{value}</strong><small>{unit}</small>
          </div>
        })}
        <div className="sample-hint">{data.available ? '每 3 秒刷新' : '采集已中断'}</div>
      </div>
      {data.available && data.live.length >= 2 ? <Plot points={data.live} /> : <div className="empty-chart">
        <RadioTower className="size-7" />{data.available ? '正在等待下一次流量采样…' : '暂无实时数据，请检查节点服务和流量统计接口。'}
      </div>}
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
