import { createRoot } from 'react-dom/client'
import { useEffect, useLayoutEffect, useState, type FormEvent, type ReactNode } from 'react'
import {
  Activity, ArrowRight, ChartNoAxesCombined, ChevronDown, FileText, LogOut, Monitor, Moon,
  RefreshCw, Settings2, ShieldCheck, SlidersHorizontal, Sun,
} from 'lucide-react'
import { Toaster, toast } from 'sonner'
import { ApiError, message, post, session, useAction, useQuery, type Session } from '@/lib/api'
import { Button } from '@/components/ui/button'
import { ConfirmDialog, CopyButton, Loading, Notice, PasswordField, Spinner, type Confirmation } from '@/components/shared'
import { Overview } from '@/overview'
import { History } from '@/traffic'
import { NodeSettings } from '@/settings'
import { Logs, System } from '@/system'
import './style.css'

const pages = [
  { id: 'overview', name: '节点概览', short: '概览', icon: Activity },
  { id: 'traffic', name: '流量统计', short: '流量', icon: ChartNoAxesCombined },
  { id: 'config', name: '节点配置', short: '配置', icon: SlidersHorizontal },
  { id: 'logs', name: '运行日志', short: '日志', icon: FileText },
  { id: 'system', name: '面板管理', short: '管理', icon: Settings2 },
]

const themes = [
  { id: 'light', label: '浅色', icon: Sun },
  { id: 'dark', label: '深色', icon: Moon },
  { id: 'system', label: '跟随系统', icon: Monitor },
] as const

type Theme = typeof themes[number]['id']

function readTheme(): Theme {
  try {
    const saved = localStorage.getItem('hy2-theme')
    if (saved === 'dark' || saved === 'light') return saved
  } catch { /* Storage can be disabled in a private window. */ }
  return 'system'
}

function useTheme() {
  const [theme, setTheme] = useState(readTheme)
  useLayoutEffect(() => {
    const media = window.matchMedia('(prefers-color-scheme: dark)')
    const apply = () => {
      document.documentElement.dataset.theme = theme === 'system' ? (media.matches ? 'dark' : 'light') : theme
    }
    apply()
    try { localStorage.setItem('hy2-theme', theme) } catch { /* Keep the current tab usable. */ }
    if (theme === 'system') {
      media.addEventListener('change', apply)
      return () => media.removeEventListener('change', apply)
    }
  }, [theme])
  return { theme, setTheme }
}

function ThemeSwitch({ theme, setTheme }: ReturnType<typeof useTheme>) {
  return <div aria-label="显示模式" role="group" className="theme-switch">
    {themes.map(({ id, label, icon: Icon }) => <button key={id} type="button" aria-label={label} title={label}
      aria-pressed={theme === id} onClick={() => setTheme(id)}><Icon size={17} /></button>)}
  </div>
}

function Brand() {
  return <div className="brand"><img src="/hy2.svg" width="38" height="35" alt="" />HY2</div>
}

function Login({ onLogin, notice, themeSwitch }: { onLogin: (user: Session) => void; notice: string; themeSwitch: ReactNode }) {
  const { pending, run, error } = useAction()
  useEffect(() => {
    if (error) document.getElementById('password')?.focus()
  }, [error])
  function login(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const password = String(new FormData(event.currentTarget).get('password'))
    void run(async () => {
      await post('login', { password })
      onLogin(await session())
    })
  }
  return <div className="login-screen">
    <div className="login-theme">{themeSwitch}</div>
    <main className="login-card">
      <header className="welcome">
        <Brand />
        <div className="welcome-copy">
          <p>欢迎回来</p>
          <p>管理此服务器上的 Hysteria 2 节点</p>
        </div>
        <svg aria-hidden className="login-trace" viewBox="0 0 460 180" preserveAspectRatio="none" fill="none">
          {Array.from({ length: 14 }, (_, i) => <g key={i} transform={`translate(0 ${i * 3.8})`}>
            <path stroke="var(--primary)" d={`M-20 50 C85 55 124 ${165 - i * 5} 235 71 S385 ${12 + i * 4} 480 60`} />
            <path stroke="var(--sea)" d={`M-20 95 C70 ${80 - i * 6} 120 -28 232 57 S359 ${150 - i * 6} 480 22`} />
          </g>)}
        </svg>
      </header>
      <div className="login-form">
        <h1>登录个人面板</h1>
        <form onSubmit={login} className="mt-6 space-y-5" aria-busy={pending}>
          <input type="text" hidden name="username" autoComplete="username" value="HY2" readOnly />
          <div className="space-y-2">
            <label htmlFor="password" className="text-sm font-medium">面板密码</label>
            <PasswordField id="password" label="面板密码" name="password" className="h-12 md:text-base" autoComplete="current-password" required
              autoFocus={window.matchMedia('(pointer: fine)').matches} placeholder="请输入面板密码" disabled={pending}
              aria-describedby={error || notice ? 'login-message' : undefined} />
          </div>
          {(error || notice) && <div id="login-message">{error ? <Notice>{error}</Notice>
            : <p role="status" className="text-sm text-primary">{notice}</p>}</div>}
          <Button type="submit" className="h-12 w-full text-base" disabled={pending}>
            {pending ? <><Spinner />正在登录…</> : <>登录<ArrowRight /></>}
          </Button>
        </form>
        <details className="password-help">
          <summary>忘记密码？<ChevronDown size={16} aria-hidden /></summary>
          <p>在服务器上运行以下命令，重置面板密码。</p>
          <div className="mt-2 flex flex-wrap items-center justify-between gap-2">
            <code>hy2 panel reset</code><CopyButton value="hy2 panel reset" label="复制命令" />
          </div>
        </details>
      </div>
    </main>
  </div>
}

function currentPage() {
  return pages.find(item => item.id === location.hash.slice(1)) ?? pages[0]
}

function Console({ user, signOut, updating, themeSwitch }: {
  user: Session; signOut: (notice: string) => void; updating: () => void; themeSwitch: ReactNode
}) {
  const [page, setPage] = useState(currentPage)
  const [confirm, setConfirm] = useState<Confirmation>()
  const status = useQuery('status', 15000)
  useEffect(() => {
    const navigate = () => {
      setPage(currentPage())
      window.scrollTo(0, 0)
      document.getElementById('content')?.focus({ preventScroll: true })
    }
    window.addEventListener('hashchange', navigate)
    return () => window.removeEventListener('hashchange', navigate)
  }, [])
  useEffect(() => { document.title = `${page.name} · HY2` }, [page])

  function logout() {
    setConfirm({
      title: '退出登录？', description: '此浏览器需要重新输入面板密码才能继续管理。', action: '退出登录',
      submit: async () => { await post('logout', {}); signOut('') }
    })
  }

  return <div className="shell">
    <a className="skip-link" href="#content" onClick={e => { e.preventDefault(); document.getElementById('content')?.focus() }}>跳至内容</a>
    <aside className="rail">
      <Brand />
      <nav aria-label="主导航">
        {pages.map(({ id, name, short, icon: Icon }) => <a key={id} href={`#${id}`} aria-label={name} aria-current={page.id === id ? 'page' : undefined}>
          <Icon size={20} /><span className="nav-full">{name}</span><span className="nav-short">{short}</span>
        </a>)}
      </nav>
      <div className="rail-end">
        {themeSwitch}
        <Button variant="ghost" className="max-[820px]:size-11 max-[820px]:p-0" onClick={logout} aria-label="退出登录">
          <LogOut /><span className="nav-full">退出登录</span>
        </Button>
      </div>
    </aside>
    <main id="content" tabIndex={-1} className="workspace">
      <header className="workspace-header">
        <h1>{page.name}</h1>
        <div className="flex items-center gap-2 text-[13px] text-muted-foreground">
          <ShieldCheck className="size-4" />{user.secure ? 'HTTPS 连接' : '本地 HTTP'}
          {(page.id === 'overview' || page.id === 'system') && <Button variant="ghost" size="icon"
            aria-label="刷新节点状态" title="刷新节点状态" onClick={status.refresh} disabled={status.pending}>
            <RefreshCw className={status.pending ? 'animate-spin' : ''} />
          </Button>}
        </div>
      </header>
      {page.id === 'overview' && <Overview status={status} confirm={setConfirm} />}
      {page.id === 'traffic' && <History />}
      {page.id === 'config' && <NodeSettings refreshStatus={status.refresh} confirm={setConfirm} pin={status.data?.pinSHA256} />}
      {page.id === 'logs' && <Logs />}
      {page.id === 'system' && <System user={user} status={status} confirm={setConfirm} signOut={signOut} updating={updating} />}
    </main>
    {confirm && <ConfirmDialog confirmation={confirm} close={() => setConfirm(undefined)} />}
  </div>
}

function App() {
  const appearance = useTheme()
  const themeSwitch = <ThemeSwitch {...appearance} />
  const [user, setUser] = useState<Session | null>()
  const [notice, setNotice] = useState('')
  const [failure, setFailure] = useState('')
  const [boot, setBoot] = useState(0)
  const [restarting, setRestarting] = useState(false)
  function signOut(text: string) {
    toast.dismiss()
    document.title = 'HY2 个人面板'
    setUser(null)
    setNotice(text)
  }
  useEffect(() => {
    const controller = new AbortController()
    const expired = () => signOut('登录已过期，请重新登录。')
    window.addEventListener('hy2:expired', expired)
    setFailure('')
    session(controller.signal).then(data => {
      if (!controller.signal.aborted) setUser(data)
    }).catch(e => {
      if (controller.signal.aborted) return
      if (e instanceof ApiError && e.status === 401) setUser(null)
      else setFailure(message(e))
    })
    return () => { controller.abort(); window.removeEventListener('hy2:expired', expired) }
  }, [boot])

  return <>
    {restarting ? <main className="login-screen"><div className="login-form space-y-5">
      <Brand /><h1>重新连接面板</h1>
      <p className="text-muted-foreground">更新过程中面板会重启。请稍后重新加载并登录，核对面板版本。</p>
      <Button onClick={() => location.reload()}><RefreshCw />重新加载</Button>
    </div></main> : user === undefined ? <main className="login-screen"><Loading error={failure} refresh={() => setBoot(boot + 1)} /></main>
      : user ? <Console user={user} signOut={signOut} updating={() => setRestarting(true)} themeSwitch={themeSwitch} />
        : <Login onLogin={setUser} notice={notice} themeSwitch={themeSwitch} />}
    <Toaster theme={appearance.theme} position="top-center" closeButton toastOptions={{ className: 'hy2-toast' }} />
  </>
}

createRoot(document.getElementById('root')!).render(<App />)
