import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { ArrowDownToLine, LogsIcon, RefreshCw, Search } from 'lucide-react'
import type { PageProps } from '@/app/routes'
import { useQuery } from '@/lib/api'
import { CopyButton, Loading, Spinner } from '@/components/shared'
import { Button } from '@/components/ui/button'
import { Card, CardFooter, CardHeader } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { PageHeader, Toolbar } from '@/components/ui/page'
import { Segmented } from '@/components/ui/segmented'
import { Switch } from '@/components/ui/switch'

const warningPattern = /\bwarn(?:ing)?\b|警告/i
const errorPattern = /\b(?:err(?:or)?|fail(?:ure|ed)?|fatal|panic|critical)\b|错误|失败/i
type Level = 'all' | 'warning' | 'error'
type PanelProps = { className?: string }
type LogState = {
  live: boolean
  filter: string; setFilter: (value: string) => void
  level: Level; setLevel: (value: Level) => void
  query: { data: { text: string } | undefined; error: string; refresh: () => void }
  view: { counts: Record<Level, number>; rows: ReactNode[]; result: string }
  actions: ReactNode
}
const PageLogs = createContext<LogState | null>(null)

function filterLogs(text: string, search: string, level: Level) {
  const counts = { all: 0, warning: 0, error: 0 }
  const rows: ReactNode[] = []
  const filtered: string[] | undefined = search || level !== 'all' ? [] : undefined
  for (const line of text.split('\n')) {
    if ((filtered && !line) || (search && !line.toLowerCase().includes(search))) continue
    const warning = warningPattern.test(line)
    const error = errorPattern.test(line)
    if (line) counts.all++
    if (warning) counts.warning++
    if (error) counts.error++
    if ((level === 'warning' && !warning) || (level === 'error' && !error)) continue
    filtered?.push(line)
    if (rows.length) rows.push('\n')
    rows.push(<span key={rows.length} data-severity={error ? 'error' : warning ? 'warning' : undefined}>{line}</span>)
  }
  return { counts, rows, result: filtered ? filtered.join('\n') : text }
}

function useLogs(): LogState {
  const [live, setLive] = useState(true)
  const [filter, setFilter] = useState('')
  const [level, setLevel] = useState<Level>('all')
  const query = useQuery('logs', live ? 5000 : 0)
  const text = query.data?.text ?? ''
  const search = filter.trim().toLowerCase()
  const view = useMemo(() => filterLogs(text, search, level), [text, search, level])
  const actions = <>
    <Switch label="自动刷新" checked={live} onChange={setLive} />
    <Button variant="outline" size="icon" title="刷新日志" aria-label="刷新日志" disabled={query.pending} onClick={query.refresh}>
      {query.pending ? <Spinner /> : <RefreshCw />}
    </Button>
    <CopyButton value={view.result} label="复制当前日志" />
  </>
  return { live, filter, setFilter, level, setLevel, query, view, actions }
}

function LogCard({ className, logs, embedded }: PanelProps & { logs: LogState; embedded?: boolean }) {
  const { filter, setFilter, level, setLevel, live, query: { data, error, refresh }, view: { rows, result, counts } } = logs
  const terminal = useRef<HTMLPreElement>(null)
  const [follow, setFollow] = useState(true)
  useEffect(() => {
    if (terminal.current && follow) terminal.current.scrollTop = terminal.current.scrollHeight
  }, [result, follow])

  return <Card className={className} aria-label="服务日志">
    {embedded && <CardHeader title="服务日志" icon={LogsIcon} actions={logs.actions} />}
    <Toolbar className="gap-3">
      <div className="relative min-w-0 grow basis-48">
        <Search className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-fg-muted" aria-hidden />
        <Input className="pl-10" type="search" aria-label="筛选日志" placeholder="搜索日志内容" value={filter}
          onChange={event => setFilter(event.currentTarget.value)} />
      </div>
      <Segmented<Level> label="日志级别" className="self-center max-sm:w-full max-sm:[&_button]:px-2" value={level} onChange={setLevel} options={[
        { value: 'all', label: '全部', badge: data && counts.all },
        { value: 'warning', label: '警告', badge: data && counts.warning },
        { value: 'error', label: '错误', badge: data && counts.error },
      ]} />
    </Toolbar>
    {!data ? <Loading error={error} refresh={refresh} /> : <>
      <pre className="terminal log" aria-label="日志内容" tabIndex={0} ref={terminal} onScroll={event => {
        const { scrollHeight, scrollTop, clientHeight } = event.currentTarget
        setFollow(scrollHeight - scrollTop - clientHeight < 12)
      }}>{result ? rows : data.text ? '没有匹配的日志，请调整筛选条件。' : '暂无服务日志。'}</pre>
      <CardFooter>
        <span role="status" className="text-xs text-fg-muted">{live ? '每 5 秒刷新' : '自动刷新已暂停'}</span>
        {!follow && <Button variant="secondary" size="sm" onClick={() => {
          setFollow(true)
          terminal.current?.focus({ preventScroll: true })
        }}><ArrowDownToLine />回到最新</Button>}
      </CardFooter>
    </>}
  </Card>
}

function EmbeddedLogs({ className }: PanelProps) {
  const logs = useLogs()
  return <LogCard className={className} logs={logs} embedded />
}

export function LogsPanel({ className }: PanelProps) {
  const logs = useContext(PageLogs)
  return logs ? <LogCard className={className} logs={logs} /> : <EmbeddedLogs className={className} />
}

export default function Logs(_props: PageProps['logs']) {
  const logs = useLogs()
  return <>
    <PageHeader title="日志" description="运行日志" actions={logs.actions} />
    <PageLogs value={logs}><LogsPanel /></PageLogs>
  </>
}
