import { useEffect, useMemo, useState, type ComponentProps } from 'react'
import { RefreshCw } from 'lucide-react'
import { ApiError, message, probeCluster, session, setupCluster, useClusterSetup } from '@/lib/api'
import { candidateAddress, memberLabels } from '@/lib/cluster'
import { panelConnection } from '@/lib/connection'
import { Brand, Callout, Loading, Spinner } from './shared'
import { Button } from './ui/button'
import { Card } from './ui/card'
import { Dialog } from './ui/dialog'
import { Input } from './ui/input'
import { Segmented } from './ui/segmented'
import '@/styles/cluster-setup.css'

export type Enrollment = { created: boolean; id: string }
type SetupProps = { close: () => void; complete: (result: Enrollment) => void }
type AddressMode = 'auto' | 'direct' | 'proxy'

// Preview only the routing fields. The panel authenticates the invitation.
function inviter(ticket: string) {
  if (!ticket || ticket.length > 16384 || ticket.length % 2 || !/^[\da-f]+$/i.test(ticket)) return
  const bytes = new Uint8Array(ticket.length / 2)
  for (let i = 0; i < bytes.length; i++) bytes[i] = parseInt(ticket.slice(i * 2, i * 2 + 2), 16)
  try {
    const fields = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(bytes))
    if (!Array.isArray(fields) || fields.length !== 3) return
    const [cluster, voter, secret] = fields
    const token = (value: unknown) => typeof value === 'string' && /^[\da-f]{64}$/i.test(value)
    if (!token(cluster) || !token(secret) || typeof voter?.name !== 'string' || typeof voter.addr !== 'string') return
    return { name: memberLabels(voter.name, '').name, addr: candidateAddress(voter.addr) }
  } catch {
    // Decoder errors can contain invitation material.
    return
  }
}

export function ClusterSetupDialog(props: SetupProps) {
  if (panelConnection().exposed) return <Dialog title="集群" description="当前面板使用明文 HTTP。" onClose={props.close}>
    <Callout tone="warning">请通过 HTTPS 或本机回环地址访问面板，再创建或加入集群，以免泄露邀请码。</Callout>
  </Dialog>
  return <SetupDialog {...props} />
}

function SetupDialog({ close, complete }: SetupProps) {
  const { data, pending: loading, error, refresh } = useClusterSetup()
  const [join, setJoin] = useState(false)
  const [candidate, setCandidate] = useState(false)
  const [mode, setMode] = useState<AddressMode>('auto')
  const [drafts, setDrafts] = useState<{ direct?: string; proxy?: string }>({})
  const [probe, setProbe] = useState<{ pending: boolean; error?: string }>()
  const [ticket, setTicket] = useState('')
  const [confirmed, setConfirmed] = useState(false)
  const [saving, setSaving] = useState(false)
  const [failure, setFailure] = useState('')
  const voter = useMemo(() => inviter(ticket), [ticket])
  const recover = data?.pending
  if (recover && ticket) setTicket('')
  const transport = mode === 'auto' ? (data?.proxyAddr ? 'proxy' : 'direct') : mode
  const proxy = transport === 'proxy'
  const addr = mode === 'auto' ? data?.addr : drafts[mode] ?? (proxy ? data?.proxyAddr : data?.directAddr)
  const busy = saving || !!probe?.pending
  const disabled = busy || loading
  const canSubmit = recover ? confirmed : !join || (!!voter && confirmed)

  function resetConsent() {
    setConfirmed(false)
    setProbe(undefined)
    setFailure('')
  }

  function changeMode(value: AddressMode) {
    if (mode === value) return
    resetConsent()
    setMode(value)
  }

  function address() {
    const value = candidateAddress((addr ?? '').trim())
    if (proxy !== value.startsWith('https://')) {
      throw new Error(proxy ? '域名反代请填写 HTTPS 地址，例如 https://hk.example.com。' : 'IP 直连请填写 IP 和端口，例如 10.0.0.2:9443。')
    }
    if (join && proxy && value === voter?.addr) throw new Error('请使用本机独有的域名，不能与邀请主控共用。')
    return value
  }

  async function checkAddress() {
    if (disabled) return
    setProbe({ pending: true })
    setFailure('')
    let error = ''
    try {
      const { ok } = await probeCluster(address())
      if (!ok) error = '未能通过该域名连接本机，请检查反代配置。'
    } catch (cause) {
      error = message(cause)
    }
    setProbe({ pending: false, error })
  }

  const submit: ComponentProps<'form'>['onSubmit'] = async event => {
    event.preventDefault()
    if (!data || disabled || !canSubmit) return
    setSaving(true)
    setProbe(undefined)
    setFailure('')
    try {
      if (recover) {
        const { id } = await setupCluster({ action: 'recover' })
        complete({ created: false, id })
        return
      }
      const fields = new FormData(event.currentTarget)
      const { name } = memberLabels(String(fields.get('name')), '')
      const { id } = await setupCluster(join
        ? { action: 'join', name, addr: candidate ? address() : null, ticket }
        : { action: 'create', name, addr: address() })
      complete({ created: !join, id })
    } catch (cause) {
      setFailure(message(cause))
      // A candidate might already be registered even when the reply was lost.
      if (!recover && join && candidate && cause instanceof ApiError) {
        setConfirmed(false)
        refresh()
      }
    } finally {
      setSaving(false)
    }
  }

  return <Dialog title="集群" description={recover ? '上次作为候选主控加入时未能确认结果。' : '本机已有的 HY2 配置、设备和流量记录会保留。'}
    onClose={close} busy={busy}>
    {!data ? <Loading error={error} refresh={refresh} /> : <form className="cluster-setup" autoComplete="off" onSubmit={submit}>
      {recover ? <Callout tone="warning">尝试加入第二台投票节点后，原主控面板可能暂时无法使用。恢复时无需打开面板，请确保本机能连接到原主控的集群服务。恢复将使用上次的身份，无需新邀请码。</Callout> : <>
        <Segmented label="集群操作" value={join} onChange={value => {
          if (value === join) return
          resetConsent()
          setTicket('')
          setJoin(value)
        }} options={[
          { value: false, label: '创建集群', disabled }, { value: true, label: '加入集群', disabled },
        ]} />
        {join ? <>
          <label>一次性邀请码<Input type="password" autoComplete="one-time-code" required disabled={disabled} value={ticket}
            aria-invalid={!!ticket && !voter} aria-describedby="inviter" placeholder="粘贴主控面板生成的邀请码"
            onChange={event => { resetConsent(); setTicket(event.target.value.trim()) }} /></label>
          <div id="inviter" aria-live="polite">
            {voter ? <div className="cluster-inviter">
              <span>邀请主控</span><strong><bdi>{voter.name}</bdi></strong>
              <span>通信地址</span><code dir="ltr">{voter.addr}</code>
            </div> : ticket ? <Callout>邀请码格式无效，请从主控面板复制完整的一次性邀请码。</Callout>
              : <p>在原主控面板的「邀请节点」中复制邀请码。请勿分享给他人。</p>}
          </div>
        </> : <p>本机将成为首台主控。面板会重启，请用本机的面板密码重新登录，再邀请其他节点。</p>}
        <label>节点名称<Input name="name" required disabled={disabled} defaultValue={data.name} onChange={resetConsent} /></label>
        {join && <Segmented label="节点角色" value={candidate} onChange={value => { resetConsent(); setCandidate(value) }} options={[
          { value: false, label: '普通节点', disabled }, { value: true, label: '候选主控', disabled },
        ]} />}
        {join && !candidate ? <p>普通节点只需主动连接所有投票节点，无需开放入站端口，不参与投票。若集群入口受 Cloudflare Access 保护，请先在本机配置对应的服务令牌。</p> : <>
          <div className="cluster-address">
            <Segmented<AddressMode> label="集群通信方式" value={mode} onChange={changeMode} options={[
              { value: 'auto', label: '自动', disabled }, { value: 'direct', label: 'IP 直连', disabled },
              { value: 'proxy', label: '域名反代', disabled },
            ]} />
            <label htmlFor="cluster-addr">本机集群通信地址</label>
            <div className="cluster-address-line">
              <Input id="cluster-addr" name="addr" required disabled={disabled} spellCheck={false} autoCapitalize="none" dir="ltr"
                value={addr ?? ''} placeholder={proxy ? 'https://hk.example.com' : '10.0.0.2:9443'} aria-describedby="cluster-addr-help"
                onChange={event => {
                  resetConsent()
                  setMode(transport)
                  setDrafts({ ...drafts, [transport]: event.target.value })
                }} />
              {proxy && <Button variant="secondary" disabled={disabled || !addr?.trim()} onClick={checkAddress}>
                {probe?.pending && <Spinner />}{probe?.pending ? '正在检测…' : '检测连通性'}
              </Button>}
            </div>
            {probe && !probe.pending && (probe.error ? <Callout>{probe.error}
              <Button variant="link" size="sm" onClick={() => changeMode('direct')}>改用 IP 直连</Button>
            </Callout> : <span role="status" className="text-accent">已通过 WSS 连接到本机。提交时会再次检测。</span>)}
            <div id="cluster-addr-help">
              {proxy ? <>
                <p>{mode === 'auto' ? '已选用本机的 Cloudflare Tunnel。' : '可复用面板的 HTTPS 反代。'}使用 Cloudflare Tunnel 时本机无需公网 IP，也不用另开 9443。</p>
                <p>请为本机使用独立、固定的 HTTPS 域名（默认 443），不加路径。反代须将 <code>/cluster/v1</code> 的 WSS 请求转发到本机。</p>
                <p>「检测连通性」只检查本机回连。提交时会自检{join && '，邀请主控还会回连本机验证该入口'}。失败后可手动选择「IP 直连」。</p>
                <p>若此入口受 Cloudflare Access 保护，请先为本机{join && '、邀请主控'}及其他所有调用方（含普通节点）配置对应的服务令牌。</p>
              </> : <p>{mode === 'auto' && (addr ? '未配置 Cloudflare Tunnel，已选用 IP 直连。' : '未检测到可用地址，请填写 IP 和端口，或选择「域名反代」。')}
                请确保其他节点能访问此独立 TCP 端口，可使用内网或 VPN 地址。</p>}
            </div>
          </div>
          {join && <Callout tone="warning">候选主控可接管面板，投票节点间必须双向互通。若现有集群入口受 Cloudflare Access 保护，请先在本机配置对应的服务令牌。若只有两台投票节点，任一台离线都会失去多数票，无法管理集群。建议部署三台。</Callout>}
        </>}
      </>}
      {(recover || join) && <label className="cluster-consent">
        <input type="checkbox" required checked={confirmed} disabled={disabled || (!recover && !voter)} onChange={event => setConfirmed(event.target.checked)} />
        <span>{recover ? '我信任原主控' : '我已核对并信任邀请主控的名称和通信地址'}，同意授予集群对本节点的完整管理权限。加入后本机独立面板将关闭。</span>
      </label>}
      <Callout>{failure}</Callout>
      <div className="flex flex-wrap justify-end gap-2">
        <Button variant="outline" disabled={disabled} onClick={close}>取消</Button>
        <Button type="submit" disabled={disabled || !canSubmit}>{(saving || loading) && <Spinner />}
          {recover ? '恢复加入' : join ? '确认加入' : '确认创建'}
        </Button>
      </div>
    </form>}
  </Dialog>
}

function Reconnect() {
  const [retry, setRetry] = useState(false)
  useEffect(() => {
    if (retry) return
    const controller = new AbortController()
    const { signal } = controller
    const deadline = window.setTimeout(() => { controller.abort(); setRetry(true) }, 30_000)
    let timer = window.setTimeout(check, 1000)
    async function check() {
      if (signal.aborted) return
      // A standalone session can still succeed while the old listener drains.
      let ready: boolean
      try {
        ready = (await session(signal)).cluster === true
      } catch (cause) {
        ready = cause instanceof ApiError && cause.status === 401
      }
      if (signal.aborted) return
      if (ready) location.reload()
      else timer = window.setTimeout(check, 1500)
    }
    return () => { controller.abort(); window.clearTimeout(timer); window.clearTimeout(deadline) }
  }, [retry])
  return retry ? <>
    <Callout>暂时无法确认面板已重启，请检查网络后重新连接，无需再次创建集群。</Callout>
    <Button onClick={() => setRetry(false)}><RefreshCw />重新连接</Button>
  </> : <p role="status" className="flex items-center gap-2 text-accent"><Spinner />正在重新连接主控面板…</p>
}

export function ClusterSetupResult({ created, id }: Enrollment) {
  const title = created ? '集群已创建' : '已加入集群'
  useEffect(() => { document.title = `${title} · HY2` }, [title])
  return <main className="session-screen"><Card>
    <Brand />
    <h1>{title}</h1>
    <p className="text-fg-muted">本机节点 ID：<code>{id}</code></p>
    {created ? <>
      <p>面板重启后将自动刷新。请用本机的面板密码重新登录，进入集群管理。</p>
      <Reconnect />
    </> : <p role="status">本机独立面板将关闭。请返回生成邀请码的原主控面板，在节点列表中查看和管理本机。现在可以关闭此页。</p>}
  </Card></main>
}
