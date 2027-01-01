import { useEffect, useRef, useState, type ComponentProps } from 'react'
import { AlertCircle, AlertTriangle, Check, Copy, Eye, EyeOff, Info, LoaderCircle, RefreshCw } from 'lucide-react'
import { toast } from 'sonner'
import { StatusPill } from './ui/badge'
import { Button } from './ui/button'
import { Input } from './ui/input'
import { Dialog } from './ui/dialog'
import { CardSkeleton } from './ui/skeleton'
import { useAction, type Status } from '@/lib/api'
import { uptime } from '@/lib/traffic'
import { cn } from '@/lib/utils'

export function Brand() {
  return <div className="brand"><img src="/hy2.svg" width="32" height="32" alt="" />Hysteria 2</div>
}

export function NodeStatus({ data, error }: { data?: Status; error: string }) {
  const elapsed = data?.active && uptime(data.since, data.serverTime)
  return <div className="node-status">
    <StatusPill state={data ? data.active ? 'running' : 'stopped' : error ? 'unknown' : 'pending'} />
    {elapsed && <span className="text-xs text-fg-muted" title={data.since}>已运行 {elapsed}</span>}
  </div>
}

export function Spinner() {
  return <LoaderCircle className="animate-spin" aria-hidden />
}

const calloutIcons = { info: Info, warning: AlertTriangle, danger: AlertCircle }

export function Callout({ children, tone = 'danger', retry, pending, className, ...props }: ComponentProps<'div'> & {
  tone?: keyof typeof calloutIcons; retry?: () => void; pending?: boolean
}) {
  if (!children) return null
  const Icon = calloutIcons[tone]
  return <div role={tone === 'info' ? 'status' : 'alert'} className={cn('callout', className)} data-tone={tone} {...props}>
    <Icon aria-hidden />
    <div className="min-w-0 flex-1">{children}</div>
    {retry && <Button variant="link" size="sm" className="shrink-0 px-1 text-current" disabled={pending} onClick={retry}>
      {pending ? <Spinner /> : <RefreshCw />}重试
    </Button>}
  </div>
}

export function Loading({ error, refresh }: { error: string; refresh: () => void }) {
  return error ? <Callout retry={refresh}>{error}</Callout> : <CardSkeleton />
}

export function PasswordField({ label, className, ...props }: ComponentProps<'input'> & { label: string }) {
  const [visible, setVisible] = useState(false)
  const revealed = visible && !props.disabled
  useEffect(() => {
    if (!visible) return
    if (props.disabled) {
      setVisible(false)
      return
    }
    function conceal() {
      if (document.hidden) setVisible(false)
    }
    document.addEventListener('visibilitychange', conceal)
    return () => document.removeEventListener('visibilitychange', conceal)
  }, [props.disabled, visible])
  return <div className="relative min-w-0">
    <Input aria-label={label} className={cn('pr-12', className)} autoCapitalize="none" spellCheck={false}
      {...props} type={revealed ? 'text' : 'password'} />
    <Button variant="ghost" size="icon" aria-label={(revealed ? '隐藏' : '显示') + label} aria-controls={props.id}
      disabled={props.disabled} className="absolute top-1/2 right-px -translate-y-1/2 focus-visible:-outline-offset-4"
      onClick={() => setVisible(!visible)}>
      {revealed ? <EyeOff /> : <Eye />}
    </Button>
  </div>
}

export function CopyButton({ value, label = '复制', primary = false }: {
  value: string; label?: string; primary?: boolean
}) {
  const [copied, setCopied] = useState(false)
  const timer = useRef<number>(undefined)
  useEffect(() => () => window.clearTimeout(timer.current), [])
  async function copy() {
    try {
      await navigator.clipboard.writeText(value)
      setCopied(true)
      window.clearTimeout(timer.current)
      timer.current = window.setTimeout(() => setCopied(false), 1500)
      toast.success('已复制到剪贴板')
    } catch {
      toast.error('浏览器不允许复制，请展开内容后手动复制。')
    }
  }
  return <Button variant={primary ? 'default' : 'outline'} onClick={copy} disabled={!value} aria-live="polite">
    {copied ? <Check /> : <Copy />}{copied ? '已复制' : label}
  </Button>
}

export type Confirmation = {
  title: string; description: string; action: string; danger?: boolean; submit: () => Promise<void>; returnFocus?: HTMLElement
}

export function ConfirmDialog({ confirmation, close }: { confirmation: Confirmation; close: () => void }) {
  const { pending, error, run } = useAction()
  return <Dialog title={confirmation.title} description={confirmation.description} onClose={close} busy={pending} returnFocus={confirmation.returnFocus}>
    <Callout>{error}</Callout>
    <div className="mt-5 flex flex-wrap justify-end gap-2">
      <Button variant="outline" disabled={pending} onClick={close}>取消</Button>
      <Button variant={confirmation.danger ? 'destructive' : 'default'} disabled={pending}
        onClick={() => run(async () => { await confirmation.submit(); close() })}>
        {pending && <Spinner />}{pending ? '正在处理…' : confirmation.action}
      </Button>
    </div>
  </Dialog>
}

export function Pin({ value, title = '节点证书 pinSHA256' }: { value: string; title?: string }) {
  if (!value) return null
  return <div className="min-w-0 space-y-2">
    <div className="flex flex-wrap items-center justify-between gap-2 font-medium">{title}<CopyButton value={value} /></div>
    <code className="block rounded-(--radius-control) bg-surface-2 px-3 py-2 leading-6 break-all select-all">{value}</code>
  </div>
}
