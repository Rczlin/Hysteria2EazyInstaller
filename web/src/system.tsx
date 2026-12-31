import { useEffect, useRef, useState, type FormEvent } from 'react'
import { Archive, ArrowDownToLine, ArrowUpCircle, Box, History, KeyRound, LogsIcon, Pause, Play, RefreshCw, Search } from 'lucide-react'
import { toast } from 'sonner'
import { post, useAction, useQuery, type Session } from '@/lib/api'
import { validPanelPassword } from '@/lib/fields'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { CopyButton, Loading, Notice, PasswordField, Pin, Spinner } from '@/components/shared'
import type { Operations } from '@/overview'

const warningPattern = /\bwarn(?:ing)?\b|警告/i
const errorPattern = /\b(?:err(?:or)?|fail(?:ure|ed)?|fatal|panic|critical)\b|错误|失败/i
const levels = [
  { title: '全部', regex: null },
  { title: '警告', regex: warningPattern },
  { title: '错误', regex: errorPattern },
]

export function Logs() {
  const [live, setLive] = useState(true)
  const [filter, setFilter] = useState('')
  const [level, setLevel] = useState(levels[0])
  const { data, refresh, error, pending } = useQuery('logs', live ? 5000 : 0)
  const log = useRef<HTMLPreElement>(null)
  const [follow, setFollow] = useState(true)
  const search = filter.trim().toLowerCase()
  const lines = data?.text ?? ''
  const matches = lines.split('\n').filter(line => line && (!search || line.toLowerCase().includes(search)))
  const result = !search && !level.regex ? lines : matches.filter(line => !level.regex || level.regex.test(line)).join('\n')
  useEffect(() => {
    if (log.current && follow) log.current.scrollTop = log.current.scrollHeight
  }, [result, follow])

  return <section className="sheet logs space-y-5">
    <div className="flex flex-wrap items-center justify-between gap-2">
      <h2><LogsIcon />服务日志</h2>
      <div className="flex items-center gap-2">
        <Button size="sm" variant="outline" onClick={() => setLive(!live)}>
          {live ? <><Pause />暂停刷新</> : <><Play />自动刷新</>}
        </Button>
        <Button variant="outline" size="icon" title="刷新日志" aria-label="刷新日志" disabled={pending} onClick={refresh}><RefreshCw /></Button>
      </div>
    </div>
    <div className="flex flex-wrap items-center gap-3">
      <div className="relative grow basis-48">
        <Search className="absolute top-3.5 left-3 size-4 text-muted-foreground" />
        <Input className="pl-10" type="search" aria-label="筛选日志" placeholder="搜索日志内容" value={filter} onChange={e => setFilter(e.target.value)} />
      </div>
      <div className="segments log-filter" role="group" aria-label="日志级别">
        {levels.map(item => <button type="button" key={item.title} aria-pressed={level === item} onClick={() => setLevel(item)}>
          {item.title}{data && <span>{item.regex ? matches.filter(line => item.regex?.test(line)).length : matches.length}</span>}
        </button>)}
      </div>
    </div>
    {!data ? <Loading error={error} refresh={refresh} /> : <>
      <pre className="terminal log" aria-label="日志内容" tabIndex={0} ref={log} onScroll={event => {
        const { scrollHeight, scrollTop, clientHeight } = event.currentTarget
        setFollow(scrollHeight - scrollTop - clientHeight < 12)
      }}>{result ? result.split('\n').map((line, index) => {
        const severity = errorPattern.test(line) ? 'error' : warningPattern.test(line) ? 'warning' : undefined
        return <span key={index} data-severity={severity}>{line}</span>
      }) : lines ? '没有匹配的日志，请调整筛选条件。' : '暂无服务日志。'}</pre>
      <div className="flex items-center justify-between gap-2">
        {follow ? <span className="hint">{live ? '每 5 秒刷新' : '自动刷新已暂停'}</span>
          : <Button variant="secondary" size="sm" onClick={() => { setFollow(true); log.current?.focus({ preventScroll: true }) }}>
            <ArrowDownToLine />回到最新
          </Button>}
        <CopyButton value={result} label="复制当前日志" />
      </div>
    </>}
  </section>
}

type SystemProps = Operations & { user: Session; signOut: (notice: string) => void; updating: () => void }

function PasswordForm({ signOut }: Pick<SystemProps, 'signOut'>) {
  const { pending, error, run } = useAction()
  function change(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = new FormData(event.currentTarget)
    const current = String(form.get('current'))
    const password = String(form.get('password'))
    void run(async () => {
      if (!validPanelPassword(password)) throw new Error('新密码长度必须为 12–128 字节，中文字符通常占 3 字节。')
      if (password !== form.get('repeat')) throw new Error('两次输入的新密码不一致。')
      if (password === current) throw new Error('新密码不能与原密码相同。')
      await post('password', { current, password })
      signOut('密码已更新，请使用新密码登录。')
    })
  }
  return <form className="sheet form-sheet" onSubmit={change}>
    <div><h2><KeyRound />修改面板密码</h2><p className="hint mt-1">新密码为 12–128 字节。修改后所有设备均需重新登录。</p></div>
    <input type="text" name="username" value="HY2" hidden autoComplete="username" readOnly />
    <div className="field-grid">
      <div className="col-span-full"><label htmlFor="current">当前密码</label>
        <PasswordField id="current" label="当前密码" name="current" required autoComplete="current-password" /></div>
      <div><label htmlFor="new">新密码</label><PasswordField id="new" label="新密码" name="password" required autoComplete="new-password" /></div>
      <div><label htmlFor="repeat">确认新密码</label><PasswordField id="repeat" label="确认新密码" name="repeat" required autoComplete="new-password" /></div>
    </div>
    <Notice>{error}</Notice>
    <Button type="submit" disabled={pending} className="self-end">{pending ? <Spinner /> : <KeyRound />}修改密码</Button>
  </form>
}

export function System({ user, status: { data, error, refresh }, confirm, signOut, updating }: SystemProps) {
  const actions = {
    'update-panel': ['更新面板', '更新后面板会重启，请重新加载页面并登录。'],
    'update-core': ['更新内核', '将下载并安装最新的 Hysteria 2 内核，已有连接可能短暂中断。'],
    backup: ['备份配置', '创建当前节点配置的备份，已有备份将被覆盖。面板认证的设备密码单独保存。'],
    restore: ['恢复备份', '当前配置将被替换，服务将重启。面板认证的设备密码不会回滚。恢复后请核对端口、密码和证书指纹。'],
  } as const
  function perform(action: keyof typeof actions) {
    const [title, description] = actions[action]
    confirm({
      title: `${title}？`, action: title, description, danger: action === 'restore',
      submit: async () => {
        await post('service', { action })
        if (action === 'update-panel') updating()
        else {
          refresh()
          toast.success(`${title}完成`)
        }
      }
    })
  }
  return <div className="system-settings">
    <section className="sheet service-sheet">
      <h2><Box />版本与更新</h2>
      <div className="setting-row">
        <div><h3>HY2 个人面板</h3><p className="hint">{user.version}</p></div>
        <Button variant="outline" onClick={() => perform('update-panel')}><ArrowUpCircle />更新面板</Button>
      </div>
      <div className="setting-row">
        <div><h3>Hysteria 2 内核</h3><p className="hint">{data?.version || '版本未知'}</p></div>
        <Button variant="outline" onClick={() => perform('update-core')}><ArrowUpCircle />更新内核</Button>
      </div>
      {user.panelPin && <Pin title="面板证书 SHA-256" value={user.panelPin} />}
      <Notice retry={refresh}>{error}</Notice>
    </section>
    <section className="sheet setting-row">
      <div><h2><Archive />节点备份</h2><p className="hint mt-1">{!data ? '备份状态未知' : data.backup ? '服务器上已有可恢复的备份' : '尚未创建备份'}</p></div>
      <div className="flex flex-wrap gap-2">
        <Button variant="outline" disabled={!data?.backup} onClick={() => perform('restore')}><History />恢复备份</Button>
        <Button variant="secondary" disabled={!data} onClick={() => perform('backup')}><Archive />备份配置</Button>
      </div>
    </section>
    <PasswordForm signOut={signOut} />
  </div>
}
