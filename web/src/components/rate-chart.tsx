import { useId, useMemo, useState, type KeyboardEvent, type PointerEvent } from 'react'
import { ArrowDownToLine, ArrowUpFromLine, RadioTower, RotateCcw } from 'lucide-react'
import type { Point } from '@/lib/api'
import { format, rateScale, splitSamples } from '@/lib/traffic'
import { Button } from './ui/button'
import { EmptyState } from './ui/page'

export const sampleClock = new Intl.DateTimeFormat('zh-CN', { hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' })
export const directions = [
  { key: 'down', label: '下载', icon: ArrowDownToLine },
  { key: 'up', label: '上传', icon: ArrowUpFromLine },
] as const

export type Direction = typeof directions[number]['key']
type Cursor = { time: number; source: 'mouse' | 'touch' | 'keyboard' }
type PlotProps = { points: Point[]; hidden?: Direction }

export function RateChart({ points, hidden, available, stopped }: PlotProps & { available: boolean; stopped: boolean }) {
  if (stopped || !available || points.length < 2 || points[points.length - 1].time <= points[0].time) {
    return <EmptyState className="chart-empty" icon={RadioTower} title={stopped ? '服务已停止，可在上方「服务操作」中启动。'
      : available ? '正在等待下一次流量采样…' : '实时数据暂不可用，正在自动重试。'} />
  }
  return <Plot points={points} hidden={hidden} />
}

function Plot({ points, hidden }: PlotProps) {
  const id = useId()
  const [cursor, setCursor] = useState<Cursor>()
  const start = points[0].time
  const latest = points[points.length - 1]
  const duration = latest.time - start
  // Keep the cursor on its timestamp, not its array position, as the window slides.
  const index = cursor ? points.findIndex(point => point.time === cursor.time) : -1
  const selected = points[index]
  const active = selected ?? latest
  const { series, peak, scale, x, y, lines } = useMemo(() => {
    const series = directions.filter(({ key }) => key !== hidden)
    let peak = 0
    for (const point of points) {
      for (const { key } of series) peak = Math.max(peak, point[key])
    }
    const scale = rateScale(peak)
    const x = (point: Point) => 1000 * (point.time - start) / duration
    const y = (rate: number) => 200 * (1 - rate / scale.max)
    const groups = splitSamples(points)
    const lines = series.map(({ key }) => <g key={key} className={key}>
      <defs><linearGradient id={`${id}-${key}`} x1="0" x2="0" y1="0" y2="1">
        <stop stopColor="currentColor" stopOpacity=".21" />
        <stop offset="1" stopColor="currentColor" stopOpacity=".015" />
      </linearGradient></defs>
      {groups.map(group => {
        const first = x(group[0])
        if (group.length === 1) return <line key={group[0].time} x1={first} x2={first} y1={y(group[0][key])} y2={y(group[0][key])}
          stroke="currentColor" strokeWidth="5" strokeLinecap="round" vectorEffect="non-scaling-stroke" />
        const last = x(group[group.length - 1])
        const path = group.map(point => `${x(point)},${y(point[key])}`).join(' ')
        return <g key={group[0].time}>
          <polygon points={`${first},200 ${path} ${last},200`} fill={`url(#${id}-${key})`} />
          <polyline points={path} fill="none" stroke="currentColor" strokeWidth="2" strokeLinejoin="round" strokeLinecap="round"
            vectorEffect="non-scaling-stroke" />
        </g>
      })}
    </g>)
    return { series, peak, scale, x, y, lines }
  }, [points, hidden, start, duration, id])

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
    if (cursor?.time !== nearest.time || cursor.source !== source) setCursor({ time: nearest.time, source })
  }
  function keyboard(event: KeyboardEvent) {
    const position = selected ? index : points.length - 1
    let next: number
    switch (event.key) {
      case 'Home': next = 0; break
      case 'End': next = points.length - 1; break
      case 'ArrowDown': case 'ArrowLeft': next = Math.max(0, position - 1); break
      case 'ArrowUp': case 'ArrowRight': next = Math.min(points.length - 1, position + 1); break
      case 'Escape': return reset()
      default: return
    }
    event.preventDefault()
    setCursor({ time: points[next].time, source: 'keyboard' })
  }
  const time = sampleClock.format(active.time * 1000)
  const detail = [time, ...series.map(({ key, label }) => `${label} ${format(active[key], true)}`)].join('，')
  const left = x(active) / 10
  return <div className="plot" onBlur={event => { if (!event.currentTarget.contains(event.relatedTarget)) reset() }}>
    <p className="sr-only" id={id}>用方向键逐点查看，Home 跳到最早采样，End 跳到最新采样，Esc 回到实时。</p>
    <div className="plot-scale" aria-hidden>
      {scale.labels.map((label, i) => <span key={i} style={{ top: `${i * 25}%` }}>{label}</span>)}
    </div>
    <div className="plot-surface" tabIndex={0} role="slider" aria-label="实时速率采样" aria-describedby={id}
      aria-valuemin={1} aria-valuemax={points.length} aria-valuenow={selected ? index + 1 : points.length} aria-valuetext={detail}
      onKeyDown={keyboard} onPointerMove={scrub} onPointerDown={scrub} onPointerCancel={reset}
      onPointerLeave={event => { if (event.pointerType === 'mouse' && cursor?.source === 'mouse') reset() }}>
      <svg viewBox="0 0 1000 200" preserveAspectRatio="none" aria-hidden>
        {[0, 50, 100, 150, 200].map(tick => <line key={tick} x1="0" x2="1000" y1={tick} y2={tick}
          stroke="var(--border)" strokeDasharray={tick === 200 ? undefined : '4 4'} vectorEffect="non-scaling-stroke" />)}
        {lines}
      </svg>
      <div className="plot-cursor" aria-hidden data-selected={!!selected} data-equal={!hidden && active.down === active.up}
        style={{ left: `${left}%` }}>
        {series.map(({ key }) => <i key={key} className={key} style={{ top: `${y(active[key]) / 2}%` }} />)}
      </div>
      {!selected && !peak && <span className="idle-label">这段时间没有{hidden ? series[0].label : ''}流量</span>}
      {selected && <div className="plot-bubble" aria-hidden
        style={left > 50 ? { right: `calc(${100 - left}% + 12px)` } : { left: `calc(${left}% + 12px)` }}>
        <strong>{time}</strong>
        {series.map(({ key, label }) => <span key={key}><i className={key} />{label}<b>{format(selected[key], true)}</b></span>)}
      </div>}
      <div className="plot-times" aria-hidden>{(duration < 4 ? [0, 4] : [0, 1, 2, 3, 4]).map(i =>
        <span key={i} style={{ left: `${i * 25}%` }}>{sampleClock.format((start + i * duration / 4) * 1000)}</span>)}</div>
    </div>
    {selected && cursor?.source === 'touch' && <Button variant="outline" size="sm" className="plot-reset" onClick={reset}>
      <RotateCcw />回到实时
    </Button>}
  </div>
}
