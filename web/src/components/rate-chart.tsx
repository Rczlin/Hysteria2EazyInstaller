import { memo, useEffect, useEffectEvent, useId, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react'
import { ArrowDownToLine, ArrowUpFromLine } from 'lucide-react'
import type { Point } from '@/lib/api'
import { HISTORY_SECONDS, MIN_SPAN, localTime, panRange, sampleNear, splitSamples, zoomRange } from '@/lib/plot-window'
import { format, rateScale } from '@/lib/traffic'
import './rate-chart.css'

export const sampleClock = new Intl.DateTimeFormat('zh-CN', { hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' })
export const directions = [
  { key: 'down', label: '下载', icon: ArrowDownToLine },
  { key: 'up', label: '上传', icon: ArrowUpFromLine },
] as const

export type Direction = typeof directions[number]['key']
type Cursor = { time: number; source: 'mouse' | 'touch' | 'keyboard' }
type Range = { start: number; end: number }
type PlotProps = Range & { points: Point[]; hidden?: Direction; now: number; sampledAt: number; status?: string; step: number; onRange: (range: Range) => void }
type Drag = { pointer: number; x: number; width: number; range: Range; moved: boolean }

const TimeAxis = memo(function TimeAxis({ start, end }: Range) {
  const duration = end - start
  const ticks = [0, 1, 2, 3, 4].map(i => localTime(start + Math.round(i * duration / 4)))
  const dates = ticks[0].slice(0, 10) !== ticks[4].slice(0, 10)
  const showClock = duration < 7 * 86_400
  return <div className="plot-times" data-two-rows={dates && showClock} aria-hidden>{ticks.map((tick, i) => {
    return <span key={i} style={{ left: `${i * 25}%` }}>
      {dates && <time>{tick.slice(5, 10).replace('-', '/')}</time>}
      {showClock && tick.slice(11, duration < 86_400 ? 19 : 16)}
    </span>
  })}</div>
})

export function RateChart({ points, hidden, start, end, now, sampledAt, status, step, onRange }: PlotProps) {
  const id = useId()
  const surface = useRef<HTMLDivElement>(null)
  const drag = useRef<Drag | null>(null)
  const [preview, setPreview] = useState<Range>()
  const [cursor, setCursor] = useState<Cursor>()
  const duration = end - start
  const view = preview ?? { start, end }
  // Keep the cursor on its timestamp, not its array position, as the window slides.
  const index = cursor ? points.findIndex(point => point.time === cursor.time) : -1
  const selected = points[index]
  const active = selected ?? points.at(-1)
  const { series, peak, scale, x, y, lines } = useMemo(() => {
    const series = directions.filter(({ key }) => key !== hidden)
    let peak = 0
    for (const point of points) {
      for (const { key } of series) peak = Math.max(peak, point[key])
    }
    const scale = rateScale(peak)
    const x = (point: Point) => 1000 * (point.time - start) / duration
    const y = (rate: number) => 200 * (1 - rate / scale.max)
    const groups = splitSamples(points, step, sampledAt)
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
  }, [points, hidden, start, duration, id, step, sampledAt])

  function reset() { setCursor(undefined) }
  function change(range: Range) {
    reset()
    if (range.start !== start || range.end !== end) onRange(range)
  }

  // Retain sub-second trackpad deltas and handle multiple events before React commits.
  const wheel = useRef({ start, end, span: duration })
  useLayoutEffect(() => {
    if (wheel.current.start !== start || wheel.current.end !== end) wheel.current = { start, end, span: duration }
  }, [start, end, duration])
  const zoom = useEffectEvent((event: WheelEvent) => {
    if (!event.deltaY || event.ctrlKey || event.metaKey) return
    event.preventDefault()
    if (drag.current) return
    const { left, width } = surface.current!.getBoundingClientRect()
    const anchor = Math.min(1, Math.max(0, (event.clientX - left) / width))
    const unit = event.deltaMode === WheelEvent.DOM_DELTA_LINE ? 20 : event.deltaMode === WheelEvent.DOM_DELTA_PAGE ? 200 : 1
    const previous = wheel.current
    const factor = 2 ** Math.max(-1, Math.min(1, event.deltaY * unit / 200))
    const span = Math.max(MIN_SPAN, Math.min(HISTORY_SECONDS, previous.span * factor))
    const next = zoomRange(previous, span / (previous.end - previous.start), anchor, now)
    wheel.current = { ...next, span }
    if (previous.start !== next.start || previous.end !== next.end) {
      reset()
      onRange(next)
    }
  })
  useEffect(() => {
    const node = surface.current!
    const handle = (event: WheelEvent) => zoom(event)
    node.addEventListener('wheel', handle, { passive: false })
    return () => node.removeEventListener('wheel', handle)
  }, [])

  function scrub(event: PointerEvent<HTMLDivElement>) {
    const { left, width } = event.currentTarget.getBoundingClientRect()
    const secondsPerPixel = duration / width
    const time = start + (event.clientX - left) * secondsPerPixel
    const point = sampleNear(points, time, step, sampledAt, 10 * secondsPerPixel)
    const source = event.pointerType === 'mouse' ? 'mouse' : 'touch'
    if (!point || (source === 'touch' && cursor?.time === point.time)) return reset()
    if (cursor?.time !== point.time || cursor.source !== source) setCursor({ time: point.time, source })
  }
  function begin(event: PointerEvent<HTMLDivElement>) {
    if (!event.isPrimary || event.button !== 0) return
    const node = event.currentTarget
    node.focus({ preventScroll: true })
    node.setPointerCapture(event.pointerId)
    drag.current = { pointer: event.pointerId, x: event.clientX, width: node.getBoundingClientRect().width, range: { start, end }, moved: false }
  }
  function release() {
    drag.current = null
    setPreview(undefined)
  }
  function move(event: PointerEvent<HTMLDivElement>) {
    const origin = drag.current
    if (!origin) {
      if (event.pointerType === 'mouse' && !event.buttons) scrub(event)
      return
    }
    if (origin.pointer !== event.pointerId) return
    const delta = origin.x - event.clientX
    const done = event.type === 'pointerup'
    if (done) release()
    if (!origin.moved && Math.abs(delta) < 4) {
      if (done) scrub(event)
      return
    }
    origin.moved = true
    const next = panRange(origin.range, delta * (origin.range.end - origin.range.start) / origin.width, now)
    if (done) change(next)
    else {
      reset()
      setPreview(next)
    }
  }
  function keyboard(event: KeyboardEvent) {
    if (event.ctrlKey || event.metaKey || event.altKey) return
    if (event.key === '+' || event.key === '=' || event.key === '-') {
      event.preventDefault()
      return change(zoomRange({ start, end }, event.key === '-' ? 2 : 0.5, selected ? x(selected) / 1000 : 0.5, now))
    }
    if (event.shiftKey && (event.key === 'ArrowLeft' || event.key === 'ArrowRight')) {
      event.preventDefault()
      return change(panRange({ start, end }, duration * (event.key === 'ArrowLeft' ? -0.25 : 0.25), now))
    }
    if (!active) return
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
  const time = active && localTime(active.time).replace('T', ' ')
  const detail = active && [time, ...series.map(({ key, label }) => `${label} ${format(active[key], true)}`)].join('，')
  const left = active ? x(active) / 10 : 0
  return <div className="plot history-plot" onBlur={reset}>
    <p className="sr-only" id={id}>加减键缩放，Shift 加左右键平移。{active && '方向键逐点查看，Home 跳到最早采样，End 跳到最新采样，Esc 取消选择。'}</p>
    <div className="plot-scale" aria-hidden style={{ visibility: active ? 'visible' : 'hidden' }}>
      {scale.labels.map((label, i) => <span key={i} style={{ top: `${i * 25}%` }}>{label}</span>)}
    </div>
    <div className="plot-surface" ref={surface} tabIndex={0} data-panning={!!preview} role={active ? 'slider' : 'group'}
      aria-label={active ? '历史速率采样' : status ?? '所选时段暂无速率采样'} aria-describedby={id}
      aria-valuemin={active && 1} aria-valuemax={active && points.length} aria-valuenow={active && (selected ? index + 1 : points.length)} aria-valuetext={detail}
      onKeyDown={keyboard} onPointerMove={move} onPointerDown={begin} onPointerUp={move} onLostPointerCapture={release} onPointerCancel={release}
      onPointerLeave={event => { if (event.pointerType === 'mouse' && cursor?.source === 'mouse') reset() }}>
      <svg viewBox="0 0 1000 200" preserveAspectRatio="none" aria-hidden>
        {[0, 50, 100, 150, 200].map(tick => <line key={tick} x1="0" x2="1000" y1={tick} y2={tick}
          stroke="var(--border)" strokeDasharray={tick === 200 ? undefined : '4 4'} vectorEffect="non-scaling-stroke" />)}
        <g transform={`translate(${1000 * (start - view.start) / duration} 0)`}>{lines}</g>
      </svg>
      {active && !preview && <div className="plot-cursor" aria-hidden data-selected={!!selected} data-equal={!hidden && active.down === active.up}
        style={{ left: `${left}%` }}>
        {series.map(({ key }) => <i key={key} className={key} style={{ top: `${y(active[key]) / 2}%` }} />)}
      </div>}
      {!preview && !selected && !peak && <span className="idle-label">{active ? `这段时间没有${hidden ? series[0].label : ''}流量`
        : status ?? '所选时段暂无速率采样，可缩小图表或平移到其他时段。'}</span>}
      {selected && <div className="plot-bubble" aria-hidden
        style={left > 50 ? { right: `calc(${100 - left}% + 12px)` } : { left: `calc(${left}% + 12px)` }}>
        <strong>{time?.slice(5)}</strong>
        {series.map(({ key, label }) => <span key={key}><i className={key} />{label}<b>{format(selected[key], true)}</b></span>)}
      </div>}
      <TimeAxis {...view} />
    </div>
  </div>
}
