import { useEffect, useState, type ComponentProps, type ReactNode } from 'react'
import { AlertCircle, Check, Copy, Eye, EyeOff, LoaderCircle, RefreshCw } from 'lucide-react'
import { toast } from 'sonner'
import { Button } from './ui/button'
import { Input } from './ui/input'
import { Dialog } from './ui/dialog'
import { useAction } from '@/lib/api'

export function Spinner() {
  return <LoaderCircle className="size-4 animate-spin" aria-hidden />
}

export function Notice({ children, retry }: { children: ReactNode; retry?: () => void }) {
  if (!children) return null
  return <div role="alert" className="notice">
    <AlertCircle className="mt-0.5 size-4 shrink-0" />
    <span className="min-w-0 flex-1">{children}</span>
    {retry && <button type="button" className="inline-flex items-center gap-1 font-medium" onClick={retry}>
      <RefreshCw className="size-3.5" />重试
    </button>}
  </div>
}

export function Loading({ error, refresh }: { error: string; refresh: () => void }) {
  if (error) return <Notice retry={refresh}>{error}</Notice>
  return <div role="status" className="flex items-center justify-center gap-2 py-10 text-sm text-muted-foreground">
    <Spinner />正在加载…
  </div>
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
  return <div className="relative">
    <Input aria-label={label} className={`pr-12 ${className ?? ''}`} type={revealed ? 'text' : 'password'}
      autoCapitalize="none" spellCheck={false} {...props} />
    <Button variant="ghost" size="icon" aria-label={(revealed ? '隐藏' : '显示') + label} aria-controls={props.id}
      disabled={props.disabled} className="absolute top-1/2 right-0 size-11 -translate-y-1/2 focus-visible:outline-offset-[-4px]"
      onClick={() => setVisible(!visible)}>
      {revealed ? <EyeOff /> : <Eye />}
    </Button>
  </div>
}

export function CopyButton({ value, label = '复制', primary = false }: {
  value: string; label?: string; primary?: boolean
}) {
  const [copied, setCopied] = useState(false)
  async function copy() {
    try {
      await navigator.clipboard.writeText(value)
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1500)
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
    <Notice>{error}</Notice>
    <div className="mt-5 flex justify-end gap-2">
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
  return <div className="space-y-2">
    <div className="flex items-center justify-between gap-2 text-sm font-medium">{title}<CopyButton value={value} /></div>
    <code className="block rounded-lg bg-muted px-3 py-2 text-sm leading-6 break-all select-all">{value}</code>
  </div>
}
