import { memo, useEffect, useMemo, useRef, useState, type FormEvent, type MouseEventHandler } from 'react'
import {
  Archive, ArrowLeft, ChevronDown, CircleAlert, CircleCheck, CircleX, Fingerprint, History, KeyRound,
  LockKeyhole, Monitor, RefreshCw, Search, ShieldBan, ShieldCheck,
} from 'lucide-react'
import { toast } from 'sonner'
import type { PageProps } from '@/app/routes'
import { post, useQuery, type LoginAudit, type LoginEvent } from '@/lib/api'
import { auditSummary, filterLogins, type LoginResult } from '@/lib/audit'
import { validPanelPassword } from '@/lib/fields'
import { PanelUpdates } from '@/components/panel-updates'
import { Callout, PasswordField, Pin, Spinner } from '@/components/shared'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardBody, CardFooter, CardHeader } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Metric } from '@/components/ui/metric'
import { EmptyState, PageHeader, Toolbar } from '@/components/ui/page'
import { Segmented } from '@/components/ui/segmented'
import { Skeleton } from '@/components/ui/skeleton'
import { Tabs } from '@/components/ui/tabs'

type SystemProps = PageProps['system']
type Tab = SystemProps['tab']

const actions = {
  'update-core': ['更新内核', '将下载并安装最新的 Hysteria 2 内核，已有连接可能短暂中断。'],
  backup: ['备份配置', '创建当前节点配置的备份，已有备份将被覆盖。面板认证的设备密码单独保存。'],
  restore: ['恢复备份', '当前配置将被替换，服务将重启。面板认证的设备密码不会回滚。恢复后请核对端口、密码和证书指纹。'],
} as const

const passwordFields = [
  { name: 'current', label: '当前密码', autoComplete: 'current-password' },
  { name: 'password', label: '新密码', autoComplete: 'new-password' },
  { name: 'repeat', label: '确认新密码', autoComplete: 'new-password' },
] as const

function PasswordForm({ confirm, signOut }: Pick<SystemProps, 'confirm' | 'signOut'>) {
  const [error, setError] = useState<{ field: string; text: string }>()
  const submit = useRef<HTMLButtonElement>(null)

  function change(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = event.currentTarget
    const values = new FormData(form)
    const current = String(values.get('current'))
    const password = String(values.get('password'))
    function invalid(field: 'password' | 'repeat', text: string) {
      setError({ field, text })
      const input = form.elements.namedItem(field)
      if (input instanceof HTMLInputElement) input.focus()
    }
    if (!validPanelPassword(password)) return invalid('password', '新密码长度必须为 12–128 字节，中文字符通常占 3 字节。')
    if (password !== values.get('repeat')) return invalid('repeat', '两次输入的新密码不一致。')
    if (password === current) return invalid('password', '新密码不能与原密码相同。')
    setError(undefined)
    confirm({
      title: '修改面板密码？', description: '修改密码后，所有设备需重新登录。', action: '修改密码', danger: true,
      returnFocus: submit.current ?? undefined,
      submit: async () => {
        await post('password', { current, password })
        signOut('密码已更新，请使用新密码登录。')
      },
    })
  }

  return <Card>
    <CardHeader title="修改面板密码" icon={KeyRound} description={<span id="password-hint">新密码为 12–128 字节。</span>} />
    <form onSubmit={change} onChange={() => { if (error) setError(undefined) }} className="grid grid-cols-1 gap-(--gap) md:grid-cols-3">
      <input type="text" name="username" value="HY2" hidden autoComplete="username" readOnly />
      {passwordFields.map(({ name, label, autoComplete }) => {
        const invalid = error?.field === name
        return <div className="min-w-0 space-y-2" key={name}>
          <label htmlFor={`panel-${name}`} className="block font-medium">{label}</label>
          <PasswordField id={`panel-${name}`} label={label} name={name} autoComplete={autoComplete} required aria-invalid={invalid}
            aria-describedby={invalid ? 'password-error' : name === 'password' ? 'password-hint' : undefined} />
        </div>
      })}
      <Callout className="col-span-full" id="password-error">{error?.text}</Callout>
      <Button type="submit" ref={submit} aria-haspopup="dialog" className="col-span-full justify-self-end max-sm:w-full">修改密码</Button>
    </form>
  </Card>
}

function Settings({ tab, status, confirm, signOut, user, updating }: Omit<SystemProps, 'standalone'>) {
  function perform(action: keyof typeof actions): MouseEventHandler<HTMLButtonElement> {
    const [title, description] = actions[action]
    return event => confirm({
      title: `${title}？`, action: title, description, danger: action === 'restore', returnFocus: event.currentTarget,
      submit: async () => {
        await post('service', { action })
        status.refresh()
        toast.success(`${title}完成`)
      },
    })
  }

  if (tab === 'backup') return <Card>
    <CardHeader title="节点备份" icon={Archive} description={!status.data && status.pending ? <Skeleton className="w-32" />
      : !status.data ? '备份状态未知' : status.data.backup ? '服务器上已有可恢复的备份' : '尚未创建备份'} actions={
        <Button aria-haspopup="dialog" disabled={!status.data} onClick={perform('backup')}><Archive />备份配置</Button>
      } />
    <Callout retry={status.refresh} pending={status.pending}>{status.error}</Callout>
    <CardFooter className="border-danger/30">
      <Callout id="restore-warning" tone="warning" role="note" className="grow basis-80">
        恢复备份会覆盖当前配置并重启服务。面板认证的设备密码不会回滚。
      </Callout>
      <Button variant="destructive" aria-haspopup="dialog" aria-describedby="restore-warning" className="max-sm:w-full"
        disabled={!status.data?.backup} onClick={perform('restore')}><History />恢复备份</Button>
    </CardFooter>
  </Card>

  return <>
    <PanelUpdates user={user} status={status} confirm={confirm} updating={updating} onUpdateCore={perform('update-core')} />
    <PasswordForm confirm={confirm} signOut={signOut} />
    {user.panelPin && <Card>
      <CardHeader title="面板证书 Pin" icon={Fingerprint} />
      <Pin value={user.panelPin} title="SHA-256" />
    </Card>}
  </>
}

const outcomes = {
  success: { label: '成功', icon: CircleCheck, tone: 'success' },
  failed: { label: '失败', icon: CircleX, tone: 'danger' },
  limited: { label: '限流', icon: ShieldBan, tone: 'warning' },
  error: { label: '异常', icon: CircleAlert, tone: 'danger' },
} as const
const results = Object.keys(outcomes) as LoginEvent['result'][]
const resultOptions = [{ value: 'all', label: '全部' }, ...results.map(value => ({ value, label: outcomes[value].label }))] as const
const batch = 30
const date = new Intl.DateTimeFormat('zh-CN', { year: 'numeric', month: '2-digit', day: '2-digit' })
const clock = new Intl.DateTimeFormat('zh-CN', { hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' })

function Timestamp({ time }: { time: number }) {
  return <time className="text-fg-muted" dateTime={new Date(time).toISOString()}>{date.format(time)} {clock.format(time)}</time>
}

function Summary({ data }: { data: LoginAudit }) {
  const { latest, totals } = useMemo(() => auditSummary(data), [data])
  return <>
    <CardBody className="grid grid-cols-1 items-center gap-(--gap) md:grid-cols-3">
      <div className="grid min-w-0 gap-1">
        <p className="text-xs text-fg-muted">最近一次成功登录</p>
        {latest ? <>
          <code className="text-base font-semibold select-all">{latest.ip}</code>
          <Timestamp time={latest.time} />
        </> : <p>暂无成功记录</p>}
      </div>
      <div className="grid grid-cols-2 gap-(--gap-tight) border-t pt-(--gap-tight) min-[380px]:grid-cols-4 md:col-span-2 md:border-t-0 md:border-l md:pt-0 md:pl-(--gap)">
        {results.map(result => {
          const { label, icon: Icon, tone } = outcomes[result]
          return <Metric key={result} label={<><Icon aria-hidden />{label}</>} value={totals[result].toLocaleString('zh-CN')}
            tone={totals[result] ? tone : 'neutral'} />
        })}
      </div>
    </CardBody>
    {(data.degraded || data.truncated) && <Callout tone="warning">
      {data.degraded && '审计记录可能有遗漏。'}{data.truncated && '已达到保存上限，部分较早记录可能已移除。'}统计只包含当前可查的记录。
    </Callout>}
  </>
}

const Entry = memo(function Entry({ event }: { event: LoginEvent }) {
  const { label, icon: Icon, tone } = outcomes[event.result]
  return <tr tabIndex={-1}>
    <td data-label="时间"><Timestamp time={event.time} /></td>
    <td data-label="IP"><code className="font-semibold select-all">{event.ip}</code></td>
    <td data-label="浏览器与系统"><span className="inline-flex items-center gap-2 text-fg-muted">
      <Monitor aria-hidden /><span>{event.browser || '未知浏览器'} · {event.os || '未知系统'}</span>
    </span></td>
    <td data-label="连接"><span className="inline-flex items-center gap-1 text-fg-muted">
      {event.secure && <LockKeyhole className="size-4" aria-hidden />}{event.secure ? 'HTTPS' : 'HTTP'}
    </span></td>
    <td data-label="结果"><Badge tone={tone}>
      <Icon aria-hidden /><span>{label}{event.count > 1 && ` ×${event.count.toLocaleString('zh-CN')}`}</span>
    </Badge></td>
  </tr>
})

function Records({ data }: { data: LoginAudit }) {
  const allHours = data.days * 24
  const [hours, setHours] = useState(allHours)
  const [ip, setIp] = useState('')
  const [result, setResult] = useState<LoginResult>('all')
  const [limit, setLimit] = useState(batch)
  const search = useRef<HTMLInputElement>(null)
  const rows = useRef<HTMLTableSectionElement>(null)
  const matches = useMemo(() => filterLogins(data, hours, result, ip), [data, hours, result, ip])
  const filtered = ip || result !== 'all' || hours !== allHours
  const more = matches.length > limit
  const ranges = [
    { value: 1, label: '近 1 小时' }, { value: 24, label: '近 24 小时' },
    { value: 168, label: '近 7 天' }, { value: allHours, label: `近 ${data.days} 天` },
  ]
  useEffect(() => {
    if (limit > batch) rows.current?.rows[limit - batch]?.focus({ preventScroll: true })
  }, [limit])

  function clear() {
    setHours(allHours)
    setResult('all')
    setIp('')
    setLimit(batch)
    search.current?.focus()
  }

  return <Card>
    <CardHeader title="面板登录记录" icon={History} actions={<span className="text-fg-muted" role="status">
      <span className={more ? 'sr-only' : undefined}>{matches.length.toLocaleString('zh-CN')} 条记录 · </span>浏览器本地时间
    </span>} />
    <Toolbar className="gap-(--gap-tight)">
      <div className="relative min-w-0 grow basis-48 max-[1100px]:basis-full">
        <Search className="absolute top-1/2 left-3 -translate-y-1/2 text-fg-muted" aria-hidden />
        <Input type="search" ref={search} aria-label="筛选登录 IP" placeholder="搜索登录 IP" autoComplete="off" spellCheck={false}
          autoCapitalize="none" className="pl-10" value={ip} onChange={event => { setIp(event.target.value); setLimit(batch) }} />
      </div>
      <Segmented label="时间范围" options={ranges} value={hours} onChange={value => { setHours(value); setLimit(batch) }}
        className="self-center max-[1100px]:grow max-md:basis-full max-[380px]:grid max-[380px]:grid-cols-2" />
      <Segmented label="登录结果" options={resultOptions} value={result} onChange={value => { setResult(value); setLimit(batch) }}
        className="self-center max-[1100px]:grow max-md:basis-full max-[360px]:[&_button]:px-1" />
    </Toolbar>
    <details className="group text-fg-muted">
      <summary className="flex w-fit list-none items-center gap-1 hover:text-accent group-open:text-accent [&::-webkit-details-marker]:hidden">
        登录 IP 来源与记录说明<ChevronDown aria-hidden className="size-4 group-open:rotate-180" />
      </summary>
      <div className="mt-2 space-y-1">
        <p>默认记录直连 IP，SSH 转发可能显示本机地址。通过已配置的 Cloudflare Tunnel 域名访问时，记录 Cloudflare 提供的客户端 IP。</p>
        <p>仅记录面板登录，最长保留 {data.days} 天。</p>
        <p>浏览器和系统由客户端提供，仅供参考。同一 IP 在同一分钟内的限流请求可能合并，显示最后一次时间和总次数。</p>
      </div>
    </details>
    {matches.length ? <>
      <table className="data-table" aria-label="登录记录">
        <thead><tr>
          <th scope="col">时间</th><th scope="col">IP</th><th scope="col">浏览器与系统</th><th scope="col">连接</th><th scope="col">结果</th>
        </tr></thead>
        <tbody ref={rows} id="login-rows">
          {(more ? matches.slice(0, limit) : matches).map((event, index) => <Entry key={index} event={event} />)}
        </tbody>
      </table>
      {more && <Button variant="outline" className="self-center" aria-controls="login-rows" onClick={() => setLimit(limit + batch)}>
        加载更多（{limit} / {matches.length}）
      </Button>}
    </> : <EmptyState icon={History} title={filtered ? '没有符合筛选条件的登录记录' : '暂无面板登录记录'}
      action={filtered && <Button variant="secondary" onClick={clear}>清除筛选</Button>} />}
  </Card>
}

const Audit = memo(function Audit() {
  const { data, error, pending, refresh } = useQuery('login-audit')
  return <>
    <Card aria-busy={pending}>
      <CardHeader title="登录概览" icon={ShieldCheck} description={data && <>近 24 小时 · 更新于 <time>{clock.format(data.now)}</time></>}
        actions={<Button variant="outline" size="icon" aria-label="刷新登录审计" title="刷新登录审计" disabled={pending} onClick={refresh}>
          {pending ? <Spinner /> : <RefreshCw />}
        </Button>} />
      {data ? <Summary data={data} /> : error ? <Callout retry={refresh} pending={pending}>{error}</Callout>
        : <div role="status"><span className="sr-only">正在加载登录审计…</span><Skeleton className="h-16" /></div>}
    </Card>
    {data && <Records data={data} />}
  </>
})

export default function System({ tab, standalone, ...settings }: SystemProps) {
  const [local, setLocal] = useState<Exclude<Tab, 'audit'>>(tab === 'backup' ? 'backup' : 'panel')
  const onAudit = tab === 'audit'
  const active = onAudit ? 'audit' : local
  const requestedFocus = useRef<Tab>(undefined)

  // The shell focuses the workspace on hash changes. Restore only switches started by these tabs.
  useEffect(() => {
    if (requestedFocus.current === active) {
      requestedFocus.current = undefined
      document.getElementById(`tab-${active}`)?.focus({ preventScroll: true })
    }
  }, [active])

  function select(next: Tab) {
    if (onAudit !== (next === 'audit')) requestedFocus.current = next
    if (next !== 'audit') setLocal(next)
  }

  if (standalone) return <>
    <PageHeader title="登录审计" actions={
      <a href="#overview" className="inline-flex items-center gap-1 text-accent hover:underline"><ArrowLeft aria-hidden />返回安装</a>
    } />
    <Audit />
  </>

  const tabs = [
    { value: 'panel', label: '面板', panelId: 'panel', href: onAudit ? '#system' : undefined },
    { value: 'backup', label: '备份', panelId: 'backup', href: onAudit ? '#system' : undefined },
    { value: 'audit', label: '登录审计', panelId: 'audit', href: onAudit ? undefined : '#login-audit' },
  ] as const
  return <>
    <PageHeader title="面板" description="面板管理" />
    <Tabs items={tabs} label="面板管理" value={active} onChange={select} />
    {tabs.map(({ value, panelId }) => <div key={value} role="tabpanel" id={panelId} aria-labelledby={`tab-${panelId}`} tabIndex={0}
      hidden={active !== value} className={active === value ? 'grid min-w-0 grid-cols-1 gap-(--gap) max-[720px]:gap-(--gap-tight)' : undefined}>
      {active === value && (value === 'audit' ? <Audit /> : <Settings {...settings} tab={value} />)}
    </div>)}
  </>
}
