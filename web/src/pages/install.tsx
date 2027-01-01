import { useEffect, useRef, useState, type ComponentProps, type FormEvent } from 'react'
import {
  Box, Cable, Check, ChevronDown, ChevronRight, DownloadCloud, FileText, FileWarning, History, KeyRound,
  LayoutDashboard, RefreshCw, ShieldCheck, SlidersHorizontal, Timer, type LucideIcon,
} from 'lucide-react'
import type { PageProps } from '@/app/routes'
import { post, useAction } from '@/lib/api'
import { panelConnection } from '@/lib/connection'
import { nodeSettings, validPort } from '@/lib/fields'
import { cn } from '@/lib/utils'
import { Coast } from '@/components/coast'
import { PanelVersionInfo, UpdateResult, useUpdateCheck } from '@/components/panel-updates'
import { ShareContent } from '@/components/share'
import { Callout, PasswordField, Spinner } from '@/components/shared'
import { StatusPill } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardFooter, CardHeader } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { PageHeader, Toolbar } from '@/components/ui/page'
import { LogsPanel } from '@/pages/logs'

const guidance = {
  form: { title: '安装 Hysteria 2', description: '使用默认设置即可安装，之后可随时在面板里调整。' },
  busy: { title: '正在安装节点', description: '面板将下载并校验内核，签发证书后启动服务。' },
  blocked: { title: '检测到已有节点文件', description: '请先检查现有节点，以免覆盖原来的配置。' },
  ready: { title: '节点已安装', description: '在客户端导入下方链接或扫描二维码。' },
}
const steps = ['登录面板', '安装节点', '导入客户端']

function InstallSteps({ ready }: { ready: boolean }) {
  const current = ready ? 2 : 1
  return <ol aria-label="安装流程" className="flex items-start px-(--pad-card) py-1">
    {steps.map((label, index) => {
      const done = index < current
      const active = index === current
      return <li key={label} aria-current={active ? 'step' : undefined}
        className={cn('flex items-start gap-2 sm:gap-4', index > 0 && 'flex-auto', active ? 'font-semibold text-accent' : 'font-medium text-fg-muted')}>
        {index > 0 && <span aria-hidden className={cn('mt-3.5 ml-2 grow border-t sm:ml-4', index <= current ? 'border-accent' : 'border-border-strong')} />}
        <span className="flex flex-col items-center gap-1 text-center sm:flex-row sm:gap-2">
          <span aria-hidden className={cn('grid size-7 shrink-0 place-items-center rounded-full border font-mono font-semibold',
            done ? 'border-accent/30 bg-accent-soft text-accent' : active ? 'border-accent bg-accent text-accent-fg forced-colors:outline forced-colors:outline-offset-2'
              : 'border-border-strong bg-surface')}>
            {done ? <Check /> : index + 1}
          </span>
          <span>{label}{done && <span className="sr-only">（已完成）</span>}</span>
        </span>
      </li>
    })}
  </ol>
}

function ExistingFiles({ status: { data, pending, refresh }, confirm }: Pick<PageProps['install'], 'status' | 'confirm'>) {
  const [showLogs, setShowLogs] = useState(false)
  return <>
    <Card>
      <CardHeader icon={FileWarning} title="已暂停安装，保留现有文件"
        description="服务器上已有部分 Hysteria 2 文件。请检查节点配置、证书和服务是否完整，处理后重新检测。" />
      <Toolbar>
        <Button onClick={refresh} disabled={pending}>{pending ? <Spinner /> : <RefreshCw aria-hidden />}重新检测</Button>
        <Button variant="outline" aria-expanded={showLogs} aria-controls={showLogs ? 'setup-logs' : undefined} onClick={() => setShowLogs(!showLogs)}>
          <FileText aria-hidden />{showLogs ? '收起日志' : '查看日志'}
        </Button>
      </Toolbar>
      {data?.backup && <CardFooter className="border-danger/30">
        <p className="text-fg-muted">备份中的配置和证书将替换当前节点文件。</p>
        <Button variant="outline" className="border-danger/40 text-danger hover:bg-danger-soft" aria-haspopup="dialog" onClick={event => confirm({
          title: '恢复节点备份？', action: '恢复备份', danger: true, returnFocus: event.currentTarget,
          description: '备份中的配置和证书将替换当前节点文件。设备密码单独保存，恢复后请核对端口和证书指纹。',
          submit: async () => { await post('service', { action: 'restore' }); refresh() },
        })}><History aria-hidden />恢复备份</Button>
      </CardFooter>}
    </Card>
    {showLogs && <div id="setup-logs" className="min-w-0"><LogsPanel /></div>}
  </>
}

// The node is not installed yet, so this offers the panel update only, without the core section.
function PanelVersion({ user, confirm, updating }: Pick<PageProps['install'], 'user' | 'confirm' | 'updating'>) {
  const { checking, error, checked, recheck } = useUpdateCheck(user)
  return <details className="group rounded-(--radius-card) border bg-surface px-(--pad-card) py-1">
    <summary className="flex min-h-11 list-none items-center gap-2 font-medium hover:text-accent group-open:text-accent [&::-webkit-details-marker]:hidden">
      <Box aria-hidden />面板版本与更新<ChevronDown aria-hidden className="ml-auto group-open:rotate-180" />
    </summary>
    <div className="grid min-w-0 grid-cols-1 gap-(--gap-tight) pt-2 pb-(--gap)">
      <PanelVersionInfo user={user} checking={checking} recheck={recheck} rechecked={!!checked || !!error} />
      {checked && <UpdateResult user={user} checked={checked} target={checked.target} confirm={confirm} updating={updating} />}
      <Callout retry={recheck} pending={checking}>{error}</Callout>
    </div>
  </details>
}

type FieldError = { field: string; text: string }

function InstallField({ name, label, hint, icon: Icon, invalid, ...props }: ComponentProps<'input'> & {
  name: string; label: string; hint: string; icon?: LucideIcon; invalid?: FieldError
}) {
  const id = `setup-${name}`
  const error = invalid?.field === name ? invalid.text : undefined
  const input = { ...props, id, name, 'aria-invalid': !!error, 'aria-describedby': `${id}-hint` }
  return <div className="grid min-w-0 content-start gap-1.5">
    <label htmlFor={id} className="flex items-center gap-1.5 font-medium">{Icon && <Icon aria-hidden className="text-fg-muted" />}{label}</label>
    {props.type === 'password' ? <PasswordField {...input} label={label} /> : <Input {...input} />}
    <span id={`${id}-hint`} role={error ? 'alert' : undefined} className={error ? 'text-xs text-danger' : 'text-xs text-fg-muted'}>{error || hint}</span>
  </div>
}

export default function Install({ status, confirm, finish, user, updating }: PageProps['install']) {
  const { data, error, refresh, pending } = status
  const action = useAction()
  const [accepted, setAccepted] = useState(false)
  const [port, setPort] = useState('443')
  const [invalid, setInvalid] = useState<FieldError>()
  const heading = useRef<HTMLHeadingElement>(null)
  const busy = action.pending || !!data?.installing || (accepted && !data?.installed && !data?.installBlocked)
  const blocked = !busy && data?.installBlocked === true
  const ready = !busy && !blocked && data?.installed === true
  const stage = ready ? 'ready' : busy ? 'busy' : blocked ? 'blocked' : 'form'
  const disabled = stage !== 'form' || data?.installed !== false
  const udp = port.trim().replace('~', '-')
  const range = udp.includes('-')
  const firewall = <>请在云服务器安全组放行 <code>UDP {ready ? data.port : validPort(udp) ? udp : '节点端口'}</code></>

  // A failed status poll must not unlock a second submission after a successful POST.
  useEffect(() => { if (data) setAccepted(false) }, [data])
  useEffect(() => {
    if (heading.current?.closest('[inert]')) return
    window.scrollTo(0, 0)
    heading.current?.focus({ preventScroll: true })
  }, [stage])

  function install(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (disabled) return
    const form = event.currentTarget
    const result = nodeSettings(new FormData(form))
    if ('error' in result) {
      setInvalid(result.error)
      const input = form.elements.namedItem(result.error.field)
      if (input instanceof HTMLInputElement) {
        const details = input.closest('details')
        if (details) details.open = true
        input.focus()
      }
      return
    }
    setInvalid(undefined)
    void action.run(async () => {
      try {
        await post('install', result.body)
        setAccepted(true)
      } finally {
        // The node may have finished installing even if the response was lost.
        refresh()
      }
    })
  }

  return <>
    <div className="relative isolate mx-auto flex h-40 min-h-fit max-w-4xl items-center overflow-hidden rounded-t-(--radius-card) px-(--pad-card) py-2 sm:h-46">
      <Coast lit={ready && data.active} />
      <PageHeader ref={heading} {...guidance[stage]} className="w-3/5 flex-col flex-nowrap items-start gap-1 text-balance sm:w-1/2 forced-colors:bg-bg"
        actions={<a href="#login-audit" className="inline-flex min-h-11 items-center gap-1 text-accent hover:underline">
          <ShieldCheck aria-hidden />登录审计<ChevronRight aria-hidden />
        </a>} />
    </div>
    <div className="mx-auto grid max-w-4xl grid-cols-1 gap-(--gap-tight) sm:gap-(--gap)">
      <InstallSteps ready={ready} />
      {panelConnection().exposed && <Callout tone="warning">当前使用明文 HTTP，节点密码和分享链接可能被截获。建议改用 HTTPS。</Callout>}
      <Callout retry={refresh} pending={pending}>{error}</Callout>
      {blocked ? <ExistingFiles status={status} confirm={confirm} /> : ready ? <Card aria-label="导入客户端">
        <CardHeader title={<StatusPill state={data.active ? 'running' : 'stopped'} label={data.active ? '节点运行中' : '节点已停止'} />}
          description={<>{firewall}。链接和二维码含节点密码，仅在可信设备上导入。</>} />
        <ShareContent />
        <CardFooter className="justify-end">
          <Button onClick={finish} className="w-full sm:w-auto"><LayoutDashboard aria-hidden />进入节点概览</Button>
        </CardFooter>
      </Card> : <Card aria-label="安装参数">
        <form noValidate aria-busy={busy} onSubmit={install} onChange={event => {
          if (event.target instanceof HTMLInputElement && invalid?.field === event.target.name) setInvalid(undefined)
        }}>
          <fieldset className="min-w-0" disabled={disabled}>
            <legend className="sr-only">节点设置</legend>
            <div className={cn('grid grid-cols-1 gap-(--gap) sm:grid-cols-2', range && 'md:grid-cols-3')}>
              <InstallField name="port" label="UDP 端口" icon={Cable} invalid={invalid} hint="支持单端口或端口范围，如 30000-31000"
                className="font-mono" autoComplete="off" value={port} onChange={event => setPort(event.target.value)} required />
              <InstallField name="password" label="节点密码" icon={KeyRound} invalid={invalid} hint="由面板管理，一条密码即可供多台设备使用"
                type="password" disabled={disabled} autoComplete="new-password" placeholder="留空自动生成随机密码" />
              {range && <InstallField name="hop" label="跳跃间隔（秒）" icon={Timer} invalid={invalid} hint="每隔指定秒数切换端口，最短 5 秒"
                type="number" inputMode="numeric" defaultValue={25} min={5} required />}
            </div>
            <details className="group mt-(--gap) border-t py-1">
              <summary className="flex min-h-11 list-none items-center gap-2 font-medium hover:text-accent group-open:text-accent [&::-webkit-details-marker]:hidden">
                <SlidersHorizontal aria-hidden />高级设置<ChevronDown aria-hidden className="ml-auto group-open:rotate-180" />
              </summary>
              <div className="grid grid-cols-1 gap-(--gap) pt-2 pb-(--gap-tight) sm:grid-cols-2 md:grid-cols-3">
                <InstallField name="sni" label="SNI 域名" invalid={invalid} hint="用于签发自签名节点证书" className="font-mono"
                  defaultValue="www.bing.com" autoComplete="off" spellCheck={false} autoCapitalize="none" required />
                <InstallField name="masquerade" label="伪装站点" invalid={invalid} hint="使用 HTTPS 反向代理，留空返回 403 页面" className="font-mono"
                  placeholder="www.example.org" autoComplete="off" spellCheck={false} autoCapitalize="none" />
                <InstallField name="bandwidth" label="带宽限制（Mbps）" invalid={invalid} hint="同时限制上传和下载，0 表示不限速"
                  type="number" inputMode="numeric" defaultValue={0} min={0} required />
              </div>
            </details>
            <Callout className="mb-(--gap)">{action.error}</Callout>
            <CardFooter>
              <p className="flex items-center gap-2 text-fg-muted"><ShieldCheck aria-hidden /><span>{firewall}</span></p>
              <Button type="submit" disabled={disabled} className="w-full sm:w-auto"><DownloadCloud aria-hidden />安装并启动</Button>
            </CardFooter>
          </fieldset>
        </form>
        {busy && <div role="status" className="rounded-(--radius-control) bg-surface-2 p-3">
          <h2 className="flex items-center gap-2 text-accent"><Spinner />正在配置 Hysteria 2 服务</h2>
          <p className="mt-1 text-fg-muted">安装可能需要几分钟。页面会自动刷新安装状态，请勿重复提交。</p>
        </div>}
      </Card>}
      {(stage === 'form' || stage === 'blocked') && <PanelVersion user={user} confirm={confirm} updating={updating} />}
    </div>
  </>
}
