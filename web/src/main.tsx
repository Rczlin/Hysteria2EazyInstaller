import { createRoot } from 'react-dom/client'
import { useEffect, useLayoutEffect, useState } from 'react'
import { Monitor, Moon, RefreshCw, Sun } from 'lucide-react'
import { Toaster, toast } from 'sonner'
import { ApiError, message, session, type Session } from '@/lib/api'
import { consumeUpdate, rememberUpdate } from '@/lib/updates'
import { Brand, Callout, Loading, Spinner } from '@/components/shared'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Segmented } from '@/components/ui/segmented'
import { AppShell } from '@/app/shell'
import Login from '@/login'
import './styles/index.css'

const themes = [
  { value: 'light', title: '浅色', label: <><Sun /><span className="sr-only">浅色</span></> },
  { value: 'dark', title: '深色', label: <><Moon /><span className="sr-only">深色</span></> },
  { value: 'system', title: '跟随系统', label: <><Monitor /><span className="sr-only">跟随系统</span></> },
] as const

type Theme = typeof themes[number]['value']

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
  const themeSwitch = <Segmented label="显示模式" options={themes} value={theme} onChange={setTheme} className="theme-switch" />
  return { theme, themeSwitch }
}

function Reconnecting({ version }: { version: string }) {
  const [retry, setRetry] = useState(false)
  useEffect(() => {
    const controller = new AbortController()
    const start = Date.now()
    let timer = window.setTimeout(check, 5000)
    async function check() {
      // A session on the old version can still respond until the restart.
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
  return <main className="session-screen"><Card>
    <Brand /><h1>重新连接面板</h1>
    <p className="text-fg-muted">正在更新至 {version}，面板重启后将自动刷新。重新登录后会核对版本。</p>
    {retry ? <><Callout>暂时无法确认更新结果，请重新加载后检查面板版本。</Callout>
      <Button onClick={() => location.reload()}><RefreshCw />重新加载</Button></>
      : <div role="status" className="flex items-center gap-2 text-accent"><Spinner />等待面板重启…</div>}
  </Card></main>
}

function App() {
  const { theme, themeSwitch } = useTheme()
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
      : user === undefined ? <main className="session-screen"><Loading error={failure} refresh={() => setBoot(boot + 1)} /></main>
        : user ? <AppShell user={user} signOut={signOut} updating={updating} themeSwitch={themeSwitch} />
          : <Login onLogin={setUser} notice={notice} themeSwitch={themeSwitch} />}
    <Toaster theme={theme} position="bottom-center" containerAriaLabel="操作提示"
      offset={{ bottom: 'var(--toast-bottom, 20px)' }} mobileOffset={{ bottom: 'var(--toast-bottom, 20px)' }}
      closeButton toastOptions={{ className: 'hy2-toast', closeButtonAriaLabel: '关闭提示' }} />
  </>
}

createRoot(document.getElementById('root')!).render(<App />)
