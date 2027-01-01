import { useEffect, useRef, type FormEvent, type ReactNode } from 'react'
import { ArrowRight, ChevronDown } from 'lucide-react'
import { post, session, useAction, type Session } from '@/lib/api'
import { panelConnection } from '@/lib/connection'
import { Coast } from '@/components/coast'
import { Brand, Callout, CopyButton, PasswordField, Spinner } from '@/components/shared'
import { Button } from '@/components/ui/button'
import { Card, CardBody } from '@/components/ui/card'

export default function Login({ onLogin, notice, themeSwitch }: {
  onLogin: (user: Session) => void; notice: string; themeSwitch: ReactNode
}) {
  const { pending, run, error } = useAction()
  const { exposed } = panelConnection()
  const passwordField = useRef<HTMLInputElement>(null)
  useEffect(() => {
    if (error) passwordField.current?.focus()
  }, [error])

  function login(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const password = String(new FormData(event.currentTarget).get('password'))
    void run(async () => {
      await post('login', { password })
      onLogin(await session())
    })
  }

  return <main className="session-screen">
    <Card className="login-card">
      <div className="login-banner"><Coast lit /></div>
      <CardBody className="login-body">
        <header className="flex flex-wrap items-center justify-between gap-2"><Brand />{themeSwitch}</header>
        <div>
          <h1>欢迎回来</h1>
          <p className="mt-1 text-fg-muted">登录后安装或管理 Hysteria 2 节点</p>
        </div>
        <form onSubmit={login} className="space-y-4" aria-busy={pending}>
          <input type="text" hidden name="username" autoComplete="username" value="HY2" readOnly />
          {exposed && <Callout id="http-warning" tone="warning">当前使用明文 HTTP，面板密码和登录凭证可能被截获。建议改用 HTTPS。</Callout>}
          <div className="space-y-2">
            <label htmlFor="password" className="block font-medium">面板密码</label>
            <PasswordField id="password" ref={passwordField} label="面板密码" name="password" className="h-11" autoComplete="current-password" required
              autoFocus={window.matchMedia('(pointer: fine)').matches} placeholder="请输入面板密码" disabled={pending}
              aria-invalid={!!error}
              aria-describedby={[exposed && 'http-warning', (error || notice) && 'login-message'].filter(Boolean).join(' ') || undefined} />
          </div>
          {error ? <Callout id="login-message">{error}</Callout>
            : notice && <p id="login-message" role="status" className="text-accent">{notice}</p>}
          <Button type="submit" className="h-11 w-full text-base" disabled={pending}>
            {pending ? <><Spinner />正在登录…</> : <>登录面板<ArrowRight /></>}
          </Button>
        </form>
        <details className="password-help">
          <summary>忘记密码？<ChevronDown aria-hidden /></summary>
          <p>在服务器上运行以下命令，重置面板密码。</p>
          <div className="mt-2 flex flex-wrap items-center justify-between gap-2">
            <code className="text-fg select-all">hy2 panel reset</code><CopyButton value="hy2 panel reset" label="复制命令" />
          </div>
        </details>
      </CardBody>
    </Card>
  </main>
}
