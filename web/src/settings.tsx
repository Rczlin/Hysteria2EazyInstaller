import { useState, type FormEvent } from 'react'
import { Save, ShieldAlert } from 'lucide-react'
import { toast } from 'sonner'
import { post, useQuery, type Config } from '@/lib/api'
import { validDomain, validMasquerade, validPort } from '@/lib/fields'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Loading, Notice, PasswordField, Pin, type Confirmation } from '@/components/shared'

type SettingsProps = { refreshStatus: () => void; confirm: (value: Confirmation) => void }

function NodeForm({ initial, confirm, saved }: {
  initial: Config; confirm: SettingsProps['confirm']; saved: () => void
}) {
  const [port, setPort] = useState(initial.port)
  const [sni, setSni] = useState(initial.sni)
  const [rotate, setRotate] = useState(false)
  const [error, setError] = useState('')
  const range = /[-~]/.test(port)
  const changed = sni.trim() !== initial.sni
  const reissue = rotate || changed

  function apply(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = event.currentTarget
    const input = new FormData(form)
    const value = (name: string) => String(input.get(name) ?? '')
    const body = {
      port: port.trim().replace('~', '-'), hop: range ? Number(value('hop')) : initial.hop,
      sni: sni.trim(), masquerade: value('masquerade').trim().replace(/^https?:\/\//i, '').replace(/\/$/, ''),
      password: value('password'), bandwidth: Number(value('bandwidth')), reissue,
    }
    const invalid = (name: string, text: string) => {
      setError(text)
      const element = form.elements.namedItem(name)
      if (element instanceof HTMLInputElement) element.focus()
    }
    if (!validPort(body.port)) return invalid('port', '请输入 1–65535 的端口或从小到大的端口范围。')
    if (!Number.isSafeInteger(body.hop) || body.hop < 5) return invalid('hop', '跳跃间隔至少为 5 秒，请输入整数。')
    if (!validDomain(body.sni)) return invalid('sni', '请输入有效的 SNI 域名，不含协议和路径。')
    if (!validMasquerade(body.masquerade)) return invalid('masquerade', '请输入有效的伪装站点，如 www.example.org 或 www.example.org/path。')
    if (body.password && !/^[A-Za-z0-9._~@+=-]{8,128}$/.test(body.password)) {
      return invalid('password', '节点密码应为 8–128 位，仅支持英文字母、数字和 ._~@+=-')
    }
    if (!Number.isSafeInteger(body.bandwidth) || body.bandwidth < 0) return invalid('bandwidth', '带宽限制应为非负整数。')
    setError('')
    if (!reissue && !body.password && body.port === initial.port && body.hop === initial.hop && body.bandwidth === initial.bandwidth && body.masquerade === initial.masquerade) {
      toast.info('节点配置没有变化')
      return
    }
    confirm({
      title: reissue ? '重新签发节点证书？' : '保存并重启节点？',
      description: reissue ? '服务将重启，原有 pinSHA256 随即失效。请重新分享节点并更新所有客户端，否则将无法连接。'
        : '已有连接会短暂中断。更改端口、跳跃间隔或节点密码后，请重新导入客户端配置。',
      action: reissue ? '重新签发并保存' : '保存并重启',
      danger: reissue,
      submit: async () => {
        await post('config', body)
        saved()
        toast.success(reissue ? '证书已更新，请重新分享节点。' : '已保存节点配置')
      },
    })
  }

  return <form className="sheet form-sheet" onSubmit={apply}>
    <h2>连接参数</h2>
    <div className="field-grid">
      <label>UDP 端口<Input name="port" value={port} required autoComplete="off" onChange={e => setPort(e.target.value)} />
        <span>单端口或端口范围，例如 443、30000-40000</span></label>
      <label>跳跃间隔（秒）<Input type="number" name="hop" min={5} step={1} required defaultValue={initial.hop} disabled={!range} />
        <span>{range ? '端口跳跃最小间隔为 5 秒' : '配置端口范围后启用'}</span></label>
      <div><label htmlFor="node-password">节点密码</label>
        <PasswordField id="node-password" name="password" label="节点密码" autoComplete="new-password" placeholder="留空保持不变" />
        <span>8–128 位，支持英文字母、数字和 ._~@+=-</span></div>
      <label>带宽限制（Mbps）<Input type="number" name="bandwidth" defaultValue={initial.bandwidth} min={0} step={1} required />
        <span>同时限制上传和下载，0 表示不限速</span></label>
    </div>
    <h2>证书与伪装</h2>
    <div className="field-grid">
      <label>SNI 域名<Input name="sni" value={sni} required autoComplete="off" autoCapitalize="none" spellCheck={false} onChange={e => setSni(e.target.value)} />
        <span>修改域名会重新签发自签证书</span></label>
      <label>伪装站点<Input name="masquerade" defaultValue={initial.masquerade} placeholder="www.example.org" autoCapitalize="none" spellCheck={false} />
        <span>使用 HTTPS 反向代理，留空返回 403 页面</span></label>
    </div>
    <label className="flex w-fit cursor-pointer items-center gap-2 text-sm font-medium">
      <input type="checkbox" className="size-4 accent-primary" checked={reissue} disabled={changed} onChange={e => setRotate(e.target.checked)} />
      重新签发节点证书
    </label>
    {reissue && <p className="notice"><ShieldAlert className="size-5 shrink-0" />签发后 pinSHA256 会改变，所有客户端都需要更新配置。</p>}
    <Notice>{error}</Notice>
    <div className="flex flex-wrap items-center justify-end gap-3">
      <Button variant="outline" type="reset" onClick={() => { setRotate(false); setPort(initial.port); setSni(initial.sni); setError('') }}>重置修改</Button>
      <Button type="submit"><Save />保存并重启</Button>
    </div>
  </form>
}

export function NodeSettings({ refreshStatus, confirm, pin }: SettingsProps & { pin?: string }) {
  const { data, refresh, error, pending } = useQuery('config')
  if (!data || pending) return <Loading error={error} refresh={refresh} />
  return <>
    <NodeForm initial={data} confirm={confirm} saved={() => { refresh(); refreshStatus() }} />
    {pin && <section className="sheet"><Pin value={pin} /></section>}
  </>
}
