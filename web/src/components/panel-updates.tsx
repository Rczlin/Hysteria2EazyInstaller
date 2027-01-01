import { useSyncExternalStore, type MouseEventHandler } from 'react'
import { ArrowUpCircle, Box, CircleCheck, ExternalLink, RefreshCw, Search } from 'lucide-react'
import type { PageProps } from '@/app/routes'
import { checkUpdates, message, post, type Session } from '@/lib/api'
import { updateTarget, type Updates } from '@/lib/updates'
import { Callout, Spinner } from './shared'
import { Button } from './ui/button'
import { Card, CardFooter, CardHeader } from './ui/card'
import { Toolbar } from './ui/page'
import { Skeleton } from './ui/skeleton'

type Props = Pick<PageProps['system'], 'user' | 'status' | 'confirm' | 'updating'> & {
  onUpdateCore: MouseEventHandler<HTMLButtonElement>
}
type Check = { state: 'checking' } | { state: 'failed'; error: string }
  | { state: 'checked'; result: Updates; target?: string }

// A manual check can outlive the tab. Keep its progress and validated result only for this login.
const checks = new WeakMap<Session, Check>()
const listeners = new Set<() => void>()

function subscribe(notify: () => void) {
  listeners.add(notify)
  return () => { listeners.delete(notify) }
}

function publish(user: Session, check: Check) {
  checks.set(user, check)
  for (const notify of listeners) notify()
}

async function checkVersion(user: Session) {
  publish(user, { state: 'checking' })
  try {
    const result = await checkUpdates()
    publish(user, { state: 'checked', result, target: updateTarget(result, user.version) })
  } catch (error) {
    publish(user, { state: 'failed', error: message(error) })
  }
}

export function useUpdateCheck(user: Session) {
  const check = useSyncExternalStore(subscribe, () => checks.get(user))
  return {
    checking: check?.state === 'checking',
    error: check?.state === 'failed' ? check.error : '',
    checked: check?.state === 'checked' ? check : undefined,
    recheck: () => { void checkVersion(user) },
  }
}

export function PanelVersionInfo({ user, checking, recheck, rechecked }: {
  user: Session; checking: boolean; recheck: () => void; rechecked: boolean
}) {
  return <Toolbar className="justify-between gap-(--gap-tight)">
    <div className="min-w-0">
      <div className="flex flex-wrap items-center gap-x-3">
        <h3>HY2 个人面板</h3>
        <a href="https://github.com/Rczlin/Hysteria2EazyInstaller" target="_blank" rel="noopener noreferrer"
          className="inline-flex items-center gap-1 text-accent hover:underline">GitHub<ExternalLink className="size-4" aria-hidden /></a>
      </div>
      <p className="mt-1 text-fg-muted">当前版本 <code className="text-fg">{user.version}</code></p>
    </div>
    <Button variant="outline" onClick={recheck} disabled={checking}>
      {checking ? <><Spinner />正在检查…</> : <><Search />{rechecked ? '重新检查' : '检查更新'}</>}
    </Button>
  </Toolbar>
}

export function UpdateResult({ user, checked, target, confirm, updating }: {
  user: Session; checked: Extract<Check, { state: 'checked' }>; target?: string
  confirm: Props['confirm']; updating: Props['updating']
}) {
  function upgrade(version: string, returnFocus: HTMLButtonElement) {
    confirm({
      title: '更新面板？', action: '确认更新', returnFocus,
      description: `将从 GitHub 下载并校验发布版 ${version}。面板会重启，请重新登录核对结果。`,
      submit: async () => {
        await post('service', { action: 'update-panel', version })
        updating(version)
      },
    })
  }

  return <div role="status" className="flex flex-wrap items-center justify-between gap-(--gap-tight) rounded-(--radius-control) bg-surface-2 p-(--gap-tight)">
    <div className="min-w-0 space-y-1 text-fg-muted">
      <p className="flex items-center gap-2 font-semibold text-accent">
        {target ? <><ArrowUpCircle />有可用更新</>
          : <><CircleCheck />{checked.result.latest === user.version ? '已是最新发布版' : '暂无可用更新'}</>}
      </p>
      <p>GitHub 发布版 <code>{checked.result.latest}</code></p>
      {checked.result.building && <p>{checked.result.main === user.version
        ? '正在使用尚未发布的主分支版本。' : <>主分支 <code>{checked.result.main}</code> 尚未发布。</>}</p>}
    </div>
    {target && <Button aria-haspopup="dialog" onClick={event => upgrade(target, event.currentTarget)}><ArrowUpCircle />更新面板</Button>}
  </div>
}

export function PanelUpdates({ user, status, confirm, updating, onUpdateCore }: Props) {
  const { checking, error, checked, recheck } = useUpdateCheck(user)

  function retry() {
    status.refresh()
    if (error) recheck()
  }

  return <Card>
    <CardHeader title="版本与更新" icon={Box} actions={
      <Button variant="outline" size="icon" aria-label="刷新状态" title="刷新状态" disabled={status.pending} onClick={status.refresh}>
        {status.pending ? <Spinner /> : <RefreshCw />}
      </Button>
    } />
    <PanelVersionInfo user={user} checking={checking} recheck={recheck} rechecked={!!checked || !!error} />
    {checked && <UpdateResult user={user} checked={checked} target={checked.target} confirm={confirm} updating={updating} />}
    <CardFooter>
      <div className="min-w-0 grow basis-40 space-y-1">
        <h3>Hysteria 2 内核</h3>
        {!status.data && status.pending ? <Skeleton className="w-24" />
          : <code className="block text-fg-muted">{status.data?.version || '版本未知'}</code>}
      </div>
      <Button variant="outline" aria-haspopup="dialog" onClick={onUpdateCore}><ArrowUpCircle />更新内核</Button>
    </CardFooter>
    <Callout retry={status.error ? retry : undefined} pending={status.pending || checking}>
      {error && status.error && error !== status.error
        ? <><p>检查更新：{error}</p><p>节点状态：{status.error}</p></> : error || status.error}
    </Callout>
  </Card>
}
