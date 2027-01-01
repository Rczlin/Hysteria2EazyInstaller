import { Suspense, useCallback, useEffect, useState, type ReactNode } from 'react'
import { Ellipsis, LogOut } from 'lucide-react'
import { post, useQuery } from '@/lib/api'
import { panelConnection } from '@/lib/connection'
import { Brand, Callout, ConfirmDialog, NodeStatus, type Confirmation } from '@/components/shared'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Menu, MenuContent, MenuItem, MenuTrigger } from '@/components/ui/menu'
import { CardSkeleton } from '@/components/ui/skeleton'
import { currentRoute, installRoute, routes, type PageProps } from './routes'
import { watchNavigation } from './navigation-guard'

type Route = typeof routes[number]
type ShellProps = Pick<PageProps['system'], 'user' | 'signOut' | 'updating'> & { themeSwitch: ReactNode }

const groups = [
  { label: '节点', items: routes.filter(route => route.group === 'node') },
  { label: '面板', items: routes.filter(route => route.group === 'panel') },
]
const primary = routes.slice(0, 4)
const more = routes.slice(4)

function Navigation({ active }: { active: Route }) {
  return <nav className="sidebar-nav" aria-label="主导航">
    {groups.map(({ label, items }) => <div key={label} role="group" aria-label={label}>
      <div className="nav-heading" aria-hidden>{label}</div>
      {items.map(({ id, title, description, icon: Icon }) => <a key={id} href={`#${id}`} title={description}
        aria-current={id === active.id ? 'page' : undefined}><Icon />{title}</a>)}
    </div>)}
  </nav>
}

function TabBar({ active }: { active: Route }) {
  return <nav className="tabbar" aria-label="主导航">
    {primary.map(({ id, title, icon: Icon }) => <a key={id} href={`#${id}`} aria-current={id === active.id ? 'page' : undefined}>
      <Icon />{title}
    </a>)}
    <Menu>
      <MenuTrigger className="more-trigger" aria-current={more.includes(active) ? 'page' : undefined}>
        <Ellipsis />更多
      </MenuTrigger>
      <MenuContent side="top" className="min-w-40" onCloseAutoFocus={event => {
        if (document.activeElement?.id === 'content') event.preventDefault()
      }}>
        {more.map(({ id, title, icon: Icon }) => <MenuItem asChild key={id}>
          <a href={`#${id}`} aria-current={active.id === id ? 'page' : undefined}><Icon />{title}</a>
        </MenuItem>)}
      </MenuContent>
    </Menu>
  </nav>
}

function ConnectionBadge() {
  const { exposed, label, icon: Icon } = panelConnection()
  return <Badge tone={exposed ? 'warning' : label === 'HTTPS' ? 'success' : 'neutral'}>
    <Icon />{label}
  </Badge>
}

function Page({ route, ...props }: PageProps['system'] & { route: Route }) {
  const { status, confirm } = props
  switch (route.id) {
    case 'overview': return <route.Component status={status} confirm={confirm} />
    case 'devices': return <route.Component refreshStatus={status.refresh} />
    case 'config': return <route.Component refreshStatus={status.refresh} confirm={confirm} pin={status.data?.pinSHA256} />
    case 'system': return <route.Component {...props} />
    default: return <route.Component />
  }
}

function focusContent() {
  window.scrollTo(0, 0)
  document.getElementById('content')?.focus({ preventScroll: true })
}

export function AppShell({ user, signOut, updating, themeSwitch }: ShellProps) {
  const [hash, setHash] = useState(location.hash)
  const [confirmation, setConfirmation] = useState<Confirmation>()
  // A blocked Back gesture must not replace an open or submitting dialog.
  const confirm = useCallback((value: Confirmation) => {
    setConfirmation(current => current ?? value)
  }, [])
  const [entry, setEntry] = useState<'setup' | 'dashboard'>()
  const status = useQuery('status', entry === 'setup' ? 5000 : 15000)
  const route = currentRoute(hash)
  const audit = hash === '#login-audit'
  // A failed poll never changes the entry mode. After installation, let the
  // user finish importing the credentials before switching to the dashboard.
  const setup = status.data?.installed === false || entry === 'setup'
  const dashboard = !setup && (!!status.data || entry === 'dashboard')
  const title = audit ? '登录审计' : setup ? installRoute.title : route.title
  useEffect(() => {
    if (status.data?.installed === false) setEntry('setup')
    else if (status.data && !entry) setEntry('dashboard')
  }, [status.data, entry])
  useEffect(() => watchNavigation(next => {
    setHash(next)
    focusContent()
  }), [])
  useEffect(() => { document.title = `${title} · HY2` }, [title])

  function finish() {
    location.hash = 'overview'
    setHash('#overview')
    setEntry('dashboard')
    focusContent()
  }
  function logout() {
    confirm({
      title: '退出登录？', description: '此浏览器需要重新输入面板密码才能继续管理。', action: '退出登录',
      submit: async () => { await post('logout', {}); signOut('') },
    })
  }

  return <div className={dashboard ? 'app-shell dashboard' : 'app-shell'}>
    <a className="skip-link" href="#content" onClick={event => { event.preventDefault(); focusContent() }}>跳至内容</a>
    <header className="app-bar">
      <Brand />
      {dashboard && <>
        <NodeStatus data={status.data} error={status.error} />
        <Navigation active={route} />
        <ConnectionBadge />
      </>}
      <div className="app-controls">
        {themeSwitch}
        <Button variant="ghost" size="icon" onClick={logout} title="退出登录" aria-label="退出登录"><LogOut /></Button>
      </div>
    </header>
    {dashboard && <TabBar active={route} />}
    <main id="content" tabIndex={-1} className="workspace">
      {setup && <div hidden={audit} inert={audit}>
        <Suspense fallback={<CardSkeleton />}>
          <installRoute.Component status={status} confirm={confirm} finish={finish} user={user} updating={updating} />
        </Suspense>
      </div>}
      {!setup && !dashboard && (status.error ? <Card className="node-strip" aria-label="节点状态">
        <NodeStatus error={status.error} />
        <Callout retry={status.refresh} pending={status.pending}>{status.error}</Callout>
      </Card> : <CardSkeleton />)}
      {(dashboard || (setup && audit)) && <Page route={route} status={status} user={user} confirm={confirm}
        signOut={signOut} updating={updating} tab={audit ? 'audit' : 'panel'} standalone={setup} />}
    </main>
    {confirmation && <ConfirmDialog confirmation={confirmation} close={() => setConfirmation(undefined)} />}
  </div>
}
