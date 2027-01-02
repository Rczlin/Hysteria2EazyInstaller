import { lazy, Suspense, useCallback, useEffect, useState, type ReactNode } from 'react'
import { ArrowLeft, Ellipsis, LogOut, Network } from 'lucide-react'
import { post, useNodeWriteGuard, useQuery } from '@/lib/api'
import { panelConnection } from '@/lib/connection'
import { ClusterSetupDialog, ClusterSetupResult, type Enrollment } from '@/components/cluster-setup'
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
type PanelProps = Omit<ShellProps, 'themeSwitch'> & Pick<PageProps['system'], 'confirm'> & { controls: ReactNode }

const ClusterPage = lazy(() => import('@/pages/cluster').then(({ ClusterPage }) => ({ default: ClusterPage })))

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

export function AppShell({ themeSwitch, ...props }: ShellProps) {
  const [targets] = useState(() => new URLSearchParams(location.search).getAll('node'))
  const [confirmation, setConfirmation] = useState<Confirmation>()
  const [setup, setSetup] = useState(false)
  const [enrollment, setEnrollment] = useState<Enrollment>()
  // A blocked Back gesture must not replace an open or submitting dialog.
  const confirm = useCallback((value: Confirmation) => {
    setConfirmation(current => current ?? value)
  }, [])
  function logout() {
    confirm({
      title: '退出登录？', description: '此浏览器需要重新输入面板密码才能继续管理。', action: '退出登录',
      submit: async () => { await post('logout', {}); props.signOut('') },
    })
  }
  const controls = <div className="app-controls">
    {!props.user.cluster && <Button variant="outline" className="cluster-trigger" aria-haspopup="dialog" onClick={() => setSetup(true)}>
      <Network aria-hidden />集群
    </Button>}
    {themeSwitch}
    <Button variant="ghost" size="icon" onClick={logout} title="退出登录" aria-label="退出登录"><LogOut /></Button>
  </div>

  // The API target is fixed for the lifetime of the document.
  const staleTarget = !props.user.cluster && targets.length > 0
  useEffect(() => {
    if (!staleTarget) return
    const url = new URL(location.href)
    url.searchParams.delete('node')
    location.replace(url.href)
  }, [staleTarget])
  if (staleTarget) return null
  // Stop all standalone polls before the listener closes or changes sessions.
  if (enrollment) return <ClusterSetupResult {...enrollment} />

  return <>
    {props.user.cluster
      ? <ClusterShell {...props} controls={controls} confirm={confirm} targets={targets} />
      : <NodeShell {...props} controls={controls} confirm={confirm} />}
    {setup && <ClusterSetupDialog close={() => setSetup(false)} complete={setEnrollment} />}
    {confirmation && <ConfirmDialog confirmation={confirmation} close={() => setConfirmation(undefined)} />}
  </>
}

function selectNode(id: string) {
  location.assign(`${location.origin}${location.pathname}?node=${encodeURIComponent(id)}#overview`)
}

function ClusterLink({ name }: { name?: string }) {
  return <div className="mb-4 flex flex-wrap items-center gap-3">
    <a href={`${location.origin}${location.pathname}`} className="inline-flex items-center gap-2 rounded-md bg-primary px-4 py-2 font-medium text-primary-foreground">
      <ArrowLeft size={16} />返回集群
    </a>
    {name && <strong className="break-all">当前节点：{name}</strong>}
  </div>
}

function ClusterShell({ targets, ...props }: PanelProps & { targets: string[] }) {
  if (targets.length) return <SelectedNode {...props} id={targets.length === 1 ? targets[0] : ''} />
  return <ClusterLayout controls={props.controls}>
    <Suspense fallback={<CardSkeleton />}>
      <ClusterPage onSelect={selectNode} confirm={props.confirm} />
    </Suspense>
  </ClusterLayout>
}

function ClusterLayout({ controls, children }: { controls: ReactNode; children: ReactNode }) {
  useEffect(() => { document.title = '集群管理 · HY2' }, [])
  return <div className="app-shell">
    <a className="skip-link" href="#content" onClick={event => { event.preventDefault(); focusContent() }}>跳至内容</a>
    <header className="app-bar"><Brand />{controls}</header>
    <main id="content" tabIndex={-1} className="workspace">{children}</main>
  </div>
}

function SelectedNode({ id, ...props }: PanelProps & { id: string }) {
  const cluster = useQuery('cluster', 5000)
  const node = /^[1-9]\d*$/.test(id) ? cluster.data?.nodes.find(node => node.id === id) : undefined
  const lost = cluster.data && cluster.data.leader !== cluster.data.id
  const warning = cluster.error ? `${cluster.error} 暂时无法核实节点，已暂停操作。请重试，或运行 hy2 cluster status 确认当前主控并登录。`
    : lost ? '当前面板已失去主控权，请运行 hy2 cluster status 确认当前主控并登录。'
      : !node ? '节点不存在，请返回集群重新选择。' : ''
  useNodeWriteGuard(warning)
  if (node && !lost) return <>
    {warning && <div className="workspace">
      <ClusterLink name={node.name} />
      <Callout tone="warning" retry={cluster.refresh} pending={cluster.pending}>{warning}</Callout>
    </div>}
    <NodeShell {...props} nodeName={node.name} blocked={!!warning} />
  </>
  return <ClusterLayout controls={props.controls}>
    <ClusterLink />
    {cluster.error || cluster.data
      ? <Callout retry={cluster.refresh} pending={cluster.pending}>{warning}</Callout>
      : <CardSkeleton />}
  </ClusterLayout>
}

function NodeShell({ user, signOut, updating, controls, confirm, nodeName, blocked }: PanelProps & { nodeName?: string; blocked?: boolean }) {
  const [hash, setHash] = useState(location.hash)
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
  useEffect(() => { document.title = nodeName ? `${title} · ${nodeName} · HY2` : `${title} · HY2` }, [title, nodeName])

  function finish() {
    location.hash = 'overview'
    setHash('#overview')
    setEntry('dashboard')
    focusContent()
  }
  return <div className={dashboard ? 'app-shell dashboard' : 'app-shell'} inert={blocked}>
    <a className="skip-link" href="#content" onClick={event => { event.preventDefault(); focusContent() }}>跳至内容</a>
    <header className="app-bar">
      <Brand />
      {dashboard && <>
        <NodeStatus data={status.data} error={status.error} />
        <Navigation active={route} />
        <ConnectionBadge />
      </>}
      {controls}
    </header>
    {dashboard && <TabBar active={route} />}
    <main id="content" tabIndex={-1} className="workspace">
      {nodeName !== undefined && <ClusterLink name={nodeName} />}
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
  </div>
}
