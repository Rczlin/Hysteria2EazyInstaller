import { createRoot } from 'react-dom/client'
import { lazy, Suspense, useEffect, useLayoutEffect, useState, type FormEvent, type ReactNode } from 'react'
import {
  LayoutGrid, ArrowRight, ChartNoAxesCombined, ChevronDown, FileText, KeyRound, LogOut, Monitor, Moon,
  Radar, RefreshCw, Settings2, SlidersHorizontal, Sun,
} from 'lucide-react'
import { Toaster, toast } from 'sonner'
import { ApiError, message, post, session, useAction, useQuery, type Session } from '@/lib/api'
import { panelConnection } from '@/lib/connection'
import { consumeUpdate, rememberUpdate } from '@/lib/updates'
import { Button } from '@/components/ui/button'
import { ConfirmDialog, CopyButton, Loading, Notice, PasswordField, Spinner, type Confirmation } from '@/components/shared'
import { Coast } from '@/components/coast'
import { Overview } from '@/overview'
import { History } from '@/traffic'
import { SourceHistory } from '@/sources'
import { NodeSettings } from '@/settings'
import { Logs, System } from '@/system'
import './style.css'

const Devices = lazy(() => import('@/devices').catch(() => ({
  default: () => <Notice retry={() => location.reload()}>设备管理页面加载失败，请重新加载面板。</Notice>,
})))
const Install = lazy(() => import('@/install').catch(() => ({
  default: () => <Notice retry={() => location.reload()}>节点安装页面加载失败，请重新加载面板。</Notice>,
})))
const LoginAudit = lazy(() => import('@/login-audit').catch(() => ({
  default: () => <Notice retry={() => location.reload()}>登录审计加载失败，请重新加载面板。</Notice>,
})))
const devicePage = { id: 'devices', name: '设备密码' }
const auditPage = { id: 'login-audit', name: '登录审计' }

const pages = [
  { id: 'overview', name: '节点概览', short: '概览', icon: LayoutGrid },
  { id: 'traffic', name: '流量统计', short: '流量', icon: ChartNoAxesCombined },
  { id: 'sources', name: '连接来源', short: '来源', icon: Radar },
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
  return <div className="brand"><img src="/hy2.svg" width="36" height="36" alt="" />Hysteria 2</div>
}

function Login({ onLogin, notice, themeSwitch }: { onLogin: (user: Session) => void; notice: string; themeSwitch: ReactNode }) {
  const { pending, run, error } = useAction()
  const { exposed, icon: ConnectionIcon } = panelConnection()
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
    <Coast lit />
    <header className="login-top"><Brand />{themeSwitch}</header>
    <main className="login-form">
      <h1>欢迎回来</h1>
      <p className="mt-2 text-sm text-muted-foreground">登录后安装或管理 Hysteria 2 节点</p>
      <form onSubmit={login} className="mt-8 space-y-5" aria-busy={pending}>
        <input type="text" hidden name="username" autoComplete="username" value="HY2" readOnly />
        {exposed && <div id="http-warning" className="notice">
          <ConnectionIcon className="mt-0.5 size-4 shrink-0" />
          <span>当前使用明文 HTTP，面板密码和登录凭证可能被截获。建议改用 HTTPS。</span>
        </div>}
        <div className="space-y-2">
          <label htmlFor="password" className="text-sm font-medium">面板密码</label>
          <PasswordField id="password" label="面板密码" name="password" className="h-12 md:text-base" autoComplete="current-password" required
            autoFocus={window.matchMedia('(pointer: fine)').matches} placeholder="请输入面板密码" disabled={pending}
            aria-describedby={[exposed && 'http-warning', (error || notice) && 'login-message'].filter(Boolean).join(' ') || undefined} />
        </div>
        {(error || notice) && <div id="login-message">{error ? <Notice>{error}</Notice>
          : <p role="status" className="text-sm text-primary">{notice}</p>}</div>}
        <Button type="submit" className="h-12 w-full text-base" disabled={pending}>
          {pending ? <><Spinner />正在登录…</> : <>登录面板<ArrowRight /></>}
        </Button>
      </form>
      <details className="password-help">
        <summary>忘记密码？<ChevronDown size={16} aria-hidden /></summary>
        <p>在服务器上运行以下命令，重置面板密码。</p>
        <div className="mt-2 flex flex-wrap items-center justify-between gap-2">
          <code>hy2 panel reset</code><CopyButton value="hy2 panel reset" label="复制命令" />
        </div>
      </details>
    </main>
  </div>
}

function currentPage() {
  if (location.hash === '#devices') return devicePage
  if (location.hash === '#login-audit') return auditPage
  return pages.find(item => item.id === location.hash.slice(1)) ?? pages[0]
}

function Console({ user, signOut, updating, themeSwitch }: {
  user: Session; signOut: (notice: string) => void; updating: (version: string) => void; themeSwitch: ReactNode
}) {
  const [page, setPage] = useState(currentPage)
  const { exposed, label, icon: ConnectionIcon } = panelConnection()
  const audit = page.id === 'login-audit'
  const navId = page.id === 'devices' ? 'sources' : audit ? 'system' : page.id
  const [confirm, setConfirm] = useState<Confirmation>()
  const [entry, setEntry] = useState<'setup' | 'dashboard'>()
  const status = useQuery('status', entry === 'setup' ? 5000 : 15000)
  // Only an explicit missing-node status enters setup. Stay there through a
  // transient network error and until the user has finished importing the link.
  const setup = status.data?.installed === false || entry === 'setup'
  const dashboard = !setup && (!!status.data || entry === 'dashboard')
  useEffect(() => {
    if (status.data?.installed === false) setEntry('setup')
    else if (status.data && !entry) setEntry('dashboard')
  }, [status.data, entry])
  useEffect(() => {
    const navigate = () => {
      setPage(currentPage())
      window.scrollTo(0, 0)
      document.getElementById('content')?.focus({ preventScroll: true })
    }
    window.addEventListener('hashchange', navigate)
    return () => window.removeEventListener('hashchange', navigate)
  }, [])
  useEffect(() => { document.title = `${setup && !audit ? '安装节点' : page.name} · HY2` }, [page, setup, audit])

  function enterDashboard() {
    location.hash = 'overview'
    setPage(pages[0])
    setEntry('dashboard')
    window.scrollTo(0, 0)
    document.getElementById('content')?.focus({ preventScroll: true })
  }

  function logout() {
    setConfirm({
      title: '退出登录？', description: '此浏览器需要重新输入面板密码才能继续管理。', action: '退出登录',
      submit: async () => { await post('logout', {}); signOut('') }
    })
  }

  return <div className="shell">
    <a className="skip-link" href="#content" onClick={e => { e.preventDefault(); document.getElementById('content')?.focus() }}>跳至内容</a>
    <header className="topbar">
      <div className="topbar-inner">
        <Brand />
        {dashboard && <nav aria-label="主导航">
          {pages.map(({ id, name, short, icon: Icon }) => <a key={id} href={`#${id}`} aria-label={name} aria-current={navId === id ? 'page' : undefined}>
            <Icon size={18} /><span className="nav-full">{name}</span><span className="nav-short">{short}</span>
          </a>)}
        </nav>}
        <div className="topbar-end">
          {themeSwitch}
          <Button variant="ghost" size="icon" onClick={logout} title="退出登录" aria-label="退出登录">
            <LogOut className="size-[18px]" />
          </Button>
        </div>
      </div>
    </header>
    <main id="content" tabIndex={-1} className="workspace">
      {setup && <div hidden={audit}><Suspense fallback={<Loading error="" refresh={status.refresh} />}>
        <Install status={status} confirm={setConfirm} finish={enterDashboard} user={user} updating={updating} />
      </Suspense></div>}
      {!setup && !dashboard && <Loading error={status.error} refresh={status.refresh} />}
      {(dashboard || (setup && audit)) && <>
        {page.id !== 'overview' && <header className="workspace-header">
          <Coast lit={!!status.data?.active} />
          <h1>{page.name}</h1>
          <div className="flex items-center gap-2 text-[13px] text-muted-foreground">
            <span className={exposed ? 'inline-flex items-center gap-2 text-(--warning)' : 'inline-flex items-center gap-2'}>
              <ConnectionIcon className="size-4" />{label === 'HTTPS' ? 'HTTPS 连接' : label}
            </span>
            {page.id === 'system' && <Button variant="ghost" size="icon"
              aria-label="刷新节点状态" title="刷新节点状态" onClick={status.refresh} disabled={status.pending}>
              <RefreshCw className={status.pending ? 'animate-spin' : ''} />
            </Button>}
          </div>
        </header>}
        {page.id === 'overview' && <Overview status={status} confirm={setConfirm} />}
        {page.id === 'traffic' && <History />}
        {navId === 'sources' && <section className="sheet source-panel">
          <nav className="source-nav" aria-label="来源与设备">
            <a href="#sources" aria-current={page.id === 'sources' ? 'page' : undefined}><Radar />来源记录</a>
            <a href="#devices" aria-current={page.id === 'devices' ? 'page' : undefined}><KeyRound />设备密码</a>
          </nav>
          {page.id === 'sources' ? <SourceHistory />
            : <Suspense fallback={<div className="empty-chart" role="status"><Spinner />正在加载…</div>}>
              <Devices refreshStatus={status.refresh} />
            </Suspense>}
        </section>}
        {page.id === 'config' && <NodeSettings refreshStatus={status.refresh} confirm={setConfirm} pin={status.data?.pinSHA256} />}
        {page.id === 'logs' && <Logs />}
        {navId === 'system' && <Suspense fallback={<div className="empty-chart" role="status"><Spinner />正在加载登录审计…</div>}>
          <LoginAudit full={audit} setup={setup} />
        </Suspense>}
        {page.id === 'system' && <System user={user} status={status} confirm={setConfirm} signOut={signOut} updating={updating} />}
      </>}
    </main>
    {confirm && <ConfirmDialog confirmation={confirm} close={() => setConfirm(undefined)} />}
  </div>
}

function Reconnecting({ version }: { version: string }) {
  const [retry, setRetry] = useState(false)
  useEffect(() => {
    const controller = new AbortController()
    const start = Date.now()
    let timer = window.setTimeout(check, 5000)
    async function check() {
      // Wait for the server switch before reloading, or we could reconnect
      // to the old version in the brief interval before its restart.
      let ready = false
      try {
        ready = (await session(controller.signal)).version === version
      } catch (e) {
        ready = e instanceof ApiError && e.status === 401
      }
      if (controller.signal.aborted) return
      if (ready) location.reload()
      else if (Date.now() - start > 30000) setRetry(true)
      else timer = window.setTimeout(check, 2000)
    }
    return () => { controller.abort(); window.clearTimeout(timer) }
  }, [version])
  return <main className="login-screen"><Coast lit={false} /><div className="login-form space-y-5">
    <Brand /><h1>重新连接面板</h1>
    <p className="text-muted-foreground">正在更新至 {version}，面板重启后将自动刷新。重新登录后会核对版本。</p>
    {retry ? <><Notice>暂时无法确认更新结果，请重新加载后检查面板版本。</Notice>
      <Button onClick={() => location.reload()}><RefreshCw />重新加载</Button></>
      : <div role="status" className="flex items-center gap-2 text-sm text-primary"><Spinner />等待面板重启…</div>}
  </div></main>
}

function App() {
  const appearance = useTheme()
  const themeSwitch = <ThemeSwitch {...appearance} />
  const [user, setUser] = useState<Session | null>()
  const [notice, setNotice] = useState('')
  const [failure, setFailure] = useState('')
  const [boot, setBoot] = useState(0)
  const [restarting, setRestarting] = useState('')
  function updating(version: string) {
    rememberUpdate(version)
    setRestarting(version)
  }
  useEffect(() => {
    if (!user) return
    const target = consumeUpdate()
    if (target === user.version) toast.success('面板已更新至 ' + target, { duration: 8000 })
    else if (target) toast.warning('面板仍运行 ' + user.version + '，未切换到 ' + target + '。请稍后重新检查更新。', { duration: Infinity })
  }, [user])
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
    {restarting ? <Reconnecting version={restarting} />
      : user === undefined ? <main className="login-screen"><Loading error={failure} refresh={() => setBoot(boot + 1)} /></main>
      : user ? <Console user={user} signOut={signOut} updating={updating} themeSwitch={themeSwitch} />
        : <Login onLogin={setUser} notice={notice} themeSwitch={themeSwitch} />}
    <Toaster theme={appearance.theme} position="bottom-center" containerAriaLabel="操作提示"
      offset={{ bottom: 'var(--toast-bottom, 20px)' }} mobileOffset={{ bottom: 'var(--toast-bottom, 20px)' }}
      closeButton toastOptions={{ className: 'hy2-toast', closeButtonAriaLabel: '关闭提示' }} />
  </>
}

createRoot(document.getElementById('root')!).render(<App />)
