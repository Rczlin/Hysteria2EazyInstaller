import { useEffect, useRef, useState, type FormEvent } from 'react'
import {
  Cable, Check, ChevronDown, ChevronRight, CircleCheck, DownloadCloud, FileText, History, KeyRound,
  LayoutGrid, RefreshCw, ShieldCheck, SlidersHorizontal,
} from 'lucide-react'
import { post, useAction } from '@/lib/api'
import { panelConnection } from '@/lib/connection'
import { nodeSettings, validPort } from '@/lib/fields'
import { Coast } from '@/components/coast'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Notice, PasswordField, Spinner } from '@/components/shared'
import type { Operations } from '@/overview'
import { Logs } from '@/system'
import { ShareContent } from '@/share'
import { PanelUpdates, type UpdateProps } from '@/updates'
import './install.css'

function ExistingFiles({ status: { data, refresh, pending }, confirm }: Operations) {
  const [showLogs, setShowLogs] = useState(false)
  return <>
    <section className="sheet setup-blocked">
      <h2>已暂停安装，保留现有文件</h2>
      <p>服务器上已有部分 Hysteria 2 文件。请检查节点配置、证书和服务是否完整，处理后重新检测。</p>
      <div className="flex flex-wrap gap-3">
        <Button onClick={refresh} disabled={pending}><RefreshCw />重新检测</Button>
        {data?.backup && <Button variant="outline" onClick={() => confirm({
          title: '恢复节点备份？', action: '恢复备份', danger: true,
          description: '备份中的配置和证书将替换当前节点文件。设备密码单独保存，恢复后请核对端口和证书指纹。',
          submit: async () => { await post('service', { action: 'restore' }); refresh() },
        })}><History />恢复备份</Button>}
        <Button variant="outline" onClick={() => setShowLogs(!showLogs)} aria-expanded={showLogs}>
          <FileText />{showLogs ? '收起日志' : '查看日志'}
        </Button>
      </div>
    </section>
    {showLogs && <Logs />}
  </>
}

export default function Install({ status, confirm, finish, user, updating }: Operations & UpdateProps & { finish: () => void }) {
  const { data, error, refresh } = status
  const { exposed } = panelConnection()
  const action = useAction()
  const [accepted, setAccepted] = useState(false)
  const [port, setPort] = useState('443')
  const [invalid, setInvalid] = useState<{ field: string; text: string }>()
  const advanced = useRef<HTMLDetailsElement>(null)
  const heading = useRef<HTMLHeadingElement>(null)
  const range = /[-~]/.test(port)
  const busy = action.pending || !!data?.installing || (accepted && !data?.installed && !data?.installBlocked)
  const blocked = data?.installBlocked && !busy
  const ready = data?.installed === true && !busy
  const udp = port.trim().replace('~', '-')
  const title = ready ? '节点已安装' : busy ? '正在安装节点' : blocked ? '检测到已有节点文件' : '安装 Hysteria 2'
  const intro = ready ? '在客户端导入下方链接或扫描二维码。' : busy ? '面板将下载并校验内核，签发证书后启动服务。'
    : blocked ? '请先检查现有节点，以免覆盖原来的配置。' : '使用默认设置即可安装，之后可随时在面板里调整。'

  // Keep the install button hidden between a successful POST and the next
  // authoritative status response, including over a momentary network outage.
  useEffect(() => { if (data) setAccepted(false) }, [data])

  useEffect(() => {
    if (busy || ready || blocked) {
      window.scrollTo(0, 0)
      heading.current?.focus({ preventScroll: true })
    }
  }, [busy, ready, blocked])

  function install(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (busy || blocked || data?.installed !== false) return
    const form = event.currentTarget
    const result = nodeSettings(new FormData(form))
    if ('error' in result) {
      setInvalid(result.error)
      const input = form.elements.namedItem(result.error.field)
      if (input instanceof HTMLInputElement) {
        if (advanced.current?.contains(input)) advanced.current.open = true
        input.focus()
      }
      return
    }
    setInvalid(undefined)
    void action.run(async () => {
      try {
        await post('install', result.body)
        setAccepted(true)
      } finally {
        // Reconcile even after a lost response. Installation can finish while
        // the browser is disconnected, and another tab can own the same job.
        refresh()
      }
    })
  }

  function field(name: string) {
    return { name, 'aria-invalid': invalid?.field === name, 'aria-describedby': name + '-hint' }
  }
  function hint(name: string, text: string) {
    return invalid?.field === name
      ? <span id={name + '-hint'} role="alert">{invalid.text}</span>
      : <span id={name + '-hint'}>{text}</span>
  }

  return <div className="setup">
    <header className="setup-banner">
      <Coast lit={ready && data.active} />
      <h1 ref={heading} tabIndex={-1}>{title}</h1>
      <p>{intro}</p>
      <a className="mt-1 inline-flex min-h-11 items-center gap-1.5 self-start text-sm font-medium text-primary hover:underline" href="#login-audit">
        <ShieldCheck size={17} />登录审计<ChevronRight size={15} />
      </a>
    </header>
    {exposed && <Notice>当前使用明文 HTTP，节点密码和分享链接可能被截获。建议改用 HTTPS。</Notice>}
    <Notice retry={refresh}>{error}</Notice>
    {blocked ? <ExistingFiles status={status} confirm={confirm} /> : <section className="sheet setup-sheet">
      <ol className="setup-path" aria-label="安装流程">
        <li><Check />登录面板</li>
        <li aria-current={!ready ? 'step' : undefined}>{ready ? <Check /> : <span>2</span>}安装节点</li>
        <li aria-current={ready ? 'step' : undefined} data-next={!ready}><span>3</span>导入客户端</li>
      </ol>
      {ready ? <div className="setup-success">
        <h2><CircleCheck />{data.active ? '节点运行中' : '节点已停止'}</h2>
        <p className="hint">请在云服务器安全组放行 UDP {data.port}。链接和二维码含节点密码，仅在可信设备上导入。</p>
        <ShareContent />
        <div className="setup-footer"><Button onClick={finish}><LayoutGrid />进入节点概览</Button></div>
      </div> : <>
        {busy && <div role="status" className="setup-wait">
          <Spinner /><h2>正在配置 Hysteria 2 服务</h2>
          <p>安装可能需要几分钟。页面会自动刷新安装状态，请勿重复提交。</p>
        </div>}
        <form onSubmit={install} noValidate hidden={busy} onChange={event => {
          if (event.target instanceof HTMLInputElement && invalid?.field === event.target.name) setInvalid(undefined)
        }}>
          <fieldset className="setup-form" disabled={busy || !data}>
            <div className="field-grid">
              <label><span className="setup-label"><Cable />UDP 端口</span>
                <Input {...field('port')} value={port} autoComplete="off" required onChange={e => setPort(e.target.value)} />
                {hint('port', '支持单端口或端口范围，如 30000-31000')}</label>
              <div><label className="setup-label" htmlFor="setup-password"><KeyRound />节点密码</label>
                <PasswordField {...field('password')} id="setup-password" label="节点密码" autoComplete="new-password"
                  disabled={busy} placeholder="留空自动生成随机密码" />
                {hint('password', '由面板管理，一条密码即可供多台设备使用')}
              </div>
              {range && <label>跳跃间隔（秒）<Input type="number" {...field('hop')} defaultValue={25} min={5} required />
                {hint('hop', '每隔指定秒数切换端口，最短 5 秒')}</label>}
            </div>
            <details ref={advanced} className="setup-advanced">
              <summary><SlidersHorizontal />高级设置<ChevronDown /></summary>
              <div className="field-grid">
                <label>SNI 域名<Input {...field('sni')} defaultValue="www.bing.com" autoComplete="off" spellCheck={false} autoCapitalize="none" required />
                  {hint('sni', '用于签发自签名节点证书')}</label>
                <label>伪装站点<Input {...field('masquerade')} placeholder="www.example.org" autoComplete="off" spellCheck={false} autoCapitalize="none" />
                  {hint('masquerade', '使用 HTTPS 反向代理，留空返回 403 页面')}</label>
                <label>带宽限制（Mbps）<Input type="number" {...field('bandwidth')} defaultValue={0} min={0} required />
                  {hint('bandwidth', '同时限制上传和下载，0 表示不限速')}</label>
              </div>
            </details>
            <Notice>{action.error}</Notice>
            <div className="setup-footer">
              <p className="hint"><ShieldCheck />请在云服务器安全组放行 UDP {validPort(udp) ? udp : '节点端口'}</p>
              <Button type="submit"><DownloadCloud />安装并启动</Button>
            </div>
          </fieldset>
        </form>
      </>}
    </section>}
    {!ready && !busy && <section className="setup-updates" aria-label="面板更新">
      <PanelUpdates user={user} confirm={confirm} updating={updating} />
    </section>}
  </div>
}
