import { useMemo, useState } from 'react'
import {
  ArrowLeft, ArrowRight, ChevronDown, CircleAlert, CircleCheck, CircleX, Clock3, History, LockKeyhole,
  Monitor, RefreshCw, Search, ShieldBan, ShieldCheck,
} from 'lucide-react'
import { useQuery, type LoginAudit, type LoginEvent } from '@/lib/api'
import { auditSummary, filterLogins, type LoginResult } from '@/lib/audit'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Loading, Notice } from '@/components/shared'
import './login-audit.css'

const outcomes = {
  success: { label: '成功', icon: CircleCheck },
  failed: { label: '失败', icon: CircleX },
  limited: { label: '限流', icon: ShieldBan },
  error: { label: '异常', icon: CircleAlert },
}
const results = Object.keys(outcomes) as LoginEvent['result'][]
const batch = 30
const date = new Intl.DateTimeFormat('zh-CN', { year: 'numeric', month: '2-digit', day: '2-digit' })
const clock = new Intl.DateTimeFormat('zh-CN', { hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' })

function Timestamp({ time }: { time: number }) {
  return <time dateTime={new Date(time).toISOString()}>{date.format(time)} <span>{clock.format(time)}</span></time>
}

function Summary({ data }: { data: LoginAudit }) {
  const { latest, totals } = useMemo(() => auditSummary(data), [data])
  return <>
    <div className="audit-summary">
      <div className="audit-last">
        <div className="hint">最近一次成功登录</div>
        {latest ? <><strong>{latest.ip}</strong><Timestamp time={latest.time} /></> : <p className="text-sm">暂无成功记录</p>}
      </div>
      <dl>
        {results.map(key => {
          const { label, icon: Icon } = outcomes[key]
          return <div key={key} data-result={totals[key] ? key : undefined}>
            <dt><Icon />{label}</dt><dd>{totals[key].toLocaleString('zh-CN')}</dd>
          </div>
        })}
      </dl>
    </div>
    {(data.degraded || data.truncated) && <Notice>
      {data.degraded && '审计记录可能有遗漏。'}{data.truncated && '已达到保存上限，部分较早记录可能已移除。'}统计只包含当前可查的记录。
    </Notice>}
  </>
}

function Entry({ event }: { event: LoginEvent }) {
  const { label, icon: Icon } = outcomes[event.result]
  return <li className="audit-row">
    <Timestamp time={event.time} />
    <strong>{event.ip}</strong>
    <span className="audit-client"><Monitor />{event.browser || '未知浏览器'} · {event.os || '未知系统'}</span>
    <span className="audit-transport">{event.secure && <LockKeyhole />}{event.secure ? 'HTTPS' : 'HTTP'}</span>
    <span className="audit-outcome" data-result={event.result}>
      <Icon />{label}{event.count > 1 && <span>× {event.count.toLocaleString('zh-CN')}</span>}
    </span>
  </li>
}

function Records({ data }: { data: LoginAudit }) {
  const [hours, setHours] = useState(data.days * 24)
  const [ip, setIp] = useState('')
  const [result, setResult] = useState<LoginResult>('all')
  const [limit, setLimit] = useState(batch)
  const matches = filterLogins(data, hours, result, ip)
  const filtered = ip || result !== 'all' || hours !== data.days * 24
  const ranges = [[1, '近 1 小时'], [24, '近 24 小时'], [168, '近 7 天'], [data.days * 24, '近 ' + data.days + ' 天']] as const
  return <section className="sheet audit-records">
    <div className="audit-title">
      <h2><History />面板登录记录</h2>
      <span className="hint" role="status">{matches.length.toLocaleString('zh-CN')} 条记录 · 浏览器本地时间</span>
    </div>
    <div className="audit-filters">
      <div className="relative">
        <Search className="absolute top-3.5 left-3 size-4 text-muted-foreground" />
        <Input type="search" aria-label="筛选登录 IP" placeholder="搜索登录 IP" autoComplete="off" spellCheck={false} autoCapitalize="none"
          className="pl-10" value={ip} onChange={e => { setIp(e.target.value); setLimit(batch) }} />
      </div>
      <div className="segments" role="group" aria-label="时间范围">
        {ranges.map(([value, label]) => <button key={value} type="button" aria-pressed={hours === value}
          onClick={() => { setHours(value); setLimit(batch) }}>{label}</button>)}
      </div>
      <div className="segments" role="group" aria-label="登录结果">
        <button type="button" aria-pressed={result === 'all'} onClick={() => { setResult('all'); setLimit(batch) }}>全部</button>
        {results.map(key => <button key={key} type="button" aria-pressed={result === key}
          onClick={() => { setResult(key); setLimit(batch) }}>{outcomes[key].label}</button>)}
      </div>
    </div>
    <details className="audit-notes hint">
      <summary>登录 IP 来源与记录说明<ChevronDown size={15} /></summary>
      <p>默认记录直连 IP，SSH 转发可能显示本机地址。通过已配置的 Cloudflare Tunnel 域名访问时，记录 Cloudflare 提供的客户端 IP。</p>
      <p>仅记录面板登录，最长保留 {data.days} 天。</p>
      <p>浏览器和系统由客户端提供，仅供参考。同一 IP 在同一分钟内的限流请求可能合并，显示最后一次时间和总次数。</p>
    </details>
    {matches.length ? <>
      <div className="audit-row audit-head" aria-hidden>
        <span>登录时间</span><span>登录 IP</span><span>浏览器与系统</span><span>连接</span><span>结果</span>
      </div>
      <ul aria-label="登录记录">{matches.slice(0, limit).map((event, index) => <Entry event={event} key={index} />)}</ul>
      {matches.length > limit && <div className="mt-5 flex justify-center">
        <Button variant="outline" onClick={() => setLimit(limit + batch)}>加载更多（{limit} / {matches.length}）</Button>
      </div>}
    </> : <div className="empty-chart">
      <History />{filtered ? '没有符合筛选条件的登录记录' : '暂无面板登录记录'}
      {filtered && <Button variant="secondary" onClick={() => { setHours(data.days * 24); setIp(''); setResult('all'); setLimit(batch) }}>清除筛选</Button>}
    </div>}
  </section>
}

export default function LoginAuditView({ full, setup }: { full: boolean; setup: boolean }) {
  const { data, refresh, error, pending } = useQuery('login-audit')
  return <div className="login-audit">
    <section className="sheet audit-overview" aria-busy={pending}>
      <div className="audit-title">
        <h2><ShieldCheck />{full ? '登录概览' : '登录审计'}</h2>
        <div className="flex items-center gap-2">
          <Button variant="ghost" size="icon" aria-label="刷新登录审计" title="刷新登录审计" disabled={pending} onClick={refresh}>
            <RefreshCw className={pending ? 'animate-spin' : ''} />
          </Button>
          {full ? <a href={setup ? '#overview' : '#system'}><ArrowLeft />{setup ? '返回安装' : '面板管理'}</a>
            : <a href="#login-audit">查看记录<ArrowRight /></a>}
        </div>
      </div>
      {data ? <>
        <div className="audit-window hint"><Clock3 size={14} />近 24 小时 · 更新于 {clock.format(data.now)}</div>
        <Summary data={data} />
      </> : <Loading error={error} refresh={refresh} />}
    </section>
    {full && data && <Records data={data} />}
  </div>
}
