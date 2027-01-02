import { useEffect, useMemo, useState, type ComponentProps } from 'react'
import { RefreshCw } from 'lucide-react'
import { ApiError, message, session, setupCluster, useClusterSetup } from '@/lib/api'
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
  const [ticket, setTicket] = useState('')
  const [confirmed, setConfirmed] = useState(false)
  const [saving, setSaving] = useState(false)
  const [failure, setFailure] = useState('')
  const voter = useMemo(() => inviter(ticket), [ticket])
  const recover = data?.pending
  const disabled = saving || loading
  const canSubmit = recover ? confirmed : !join || (!!voter && confirmed)

  function resetConsent() {
    setConfirmed(false)
    setFailure('')
  }

  const submit: ComponentProps<'form'>['onSubmit'] = async event => {
    event.preventDefault()
    if (!data || disabled || !canSubmit) return
    setSaving(true)
    setFailure('')
    try {
      if (recover) {
        const { id } = await setupCluster({ action: 'recover' })
        complete({ created: false, id })
        return
      }
      const fields = new FormData(event.currentTarget)
      const { name } = memberLabels(String(fields.get('name')), '')
      const address = () => candidateAddress(String(fields.get('addr')).trim())
      const { id } = await setupCluster(join
        ? { action: 'join', name, addr: candidate ? address() : null, ticket }
        : { action: 'create', name, addr: address() })
      complete({ created: !join, id })
    } catch (cause) {
      setFailure(message(cause))
      // A candidate might already be registered even when the reply was lost.
      if (!recover && join && candidate && cause instanceof ApiError) {
        setTicket('')
        setConfirmed(false)
        refresh()
      }
    } finally {
      setSaving(false)
    }
  }

  return <Dialog title="集群" description={recover ? '上次作为候选主控加入时未能确认结果。' : '本机已有的 HY2 配置、设备和流量记录会保留。'}
    onClose={close} busy={saving}>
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
        {join && !candidate ? <p>普通节点只需主动连接主控，无需开放入站端口，不参与投票。</p> : <>
          <label>本机集群通信地址<Input name="addr" required disabled={disabled} spellCheck={false} defaultValue={data.addr}
            placeholder="10.0.0.2:9443" onChange={resetConsent} /></label>
          <p>填写其他节点可访问的本机固定 IP 和 TCP 端口，建议使用内网或 VPN。此地址用于节点通信，不是面板网址。</p>
          {join && <Callout tone="warning">候选主控可接管面板，投票节点间必须双向互通。若只有两台投票节点，任一台离线都会失去多数票，无法管理集群。建议部署三台。</Callout>}
        </>}
      </>}
      {(recover || join) && <label className="cluster-consent">
        <input type="checkbox" required checked={confirmed} disabled={disabled || (!recover && !voter)} onChange={event => setConfirmed(event.target.checked)} />
        <span>{recover ? '我信任原主控' : '我已核对并信任邀请主控的名称和通信地址'}，同意授予集群对本节点的完整管理权限。加入后本机独立面板将关闭。</span>
      </label>}
      <Callout>{failure}</Callout>
      <div className="flex flex-wrap justify-end gap-2">
        <Button variant="outline" disabled={disabled} onClick={close}>取消</Button>
        <Button type="submit" disabled={disabled || !canSubmit}>{disabled && <Spinner />}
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
