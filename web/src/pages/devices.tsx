import { useEffect, useRef, useState, type FormEvent } from 'react'
import {
  ArrowDown, ArrowUp, Ellipsis, KeyRound, MonitorSmartphone, Pause, Play, Plus, QrCode, RefreshCw, Trash2,
} from 'lucide-react'
import { toast } from 'sonner'
import type { PageProps } from '@/app/routes'
import { post, useAction, useQuery, type Device, type DeviceAction } from '@/lib/api'
import { validDeviceName, validNodePassword } from '@/lib/fields'
import { format } from '@/lib/traffic'
import { ShareDialog } from '@/components/share'
import { Callout, Loading, PasswordField, Spinner } from '@/components/shared'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardBody, CardFooter, CardHeader } from '@/components/ui/card'
import { Dialog } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Menu, MenuContent, MenuItem, MenuTrigger } from '@/components/ui/menu'
import { PageHeader } from '@/components/ui/page'

const deviceLimit = 64
type RowAction = 'rotate' | 'disable' | 'resume' | 'delete'
type HeaderAction = { action: 'enable' | 'create' }
type Edit = HeaderAction | { action: RowAction; device: Device }
type EditTarget = HeaderAction | { action: RowAction; id: string; enabled: boolean }
type EditorState = { target: EditTarget; returnFocus?: HTMLElement }

function resolveEdit(target: EditTarget, managed: boolean, devices: Device[]): Edit | undefined {
  if (!('id' in target)) {
    if (target.action === 'enable') return !managed ? target : undefined
    return managed && devices.length > 0 && devices.length < deviceLimit ? target : undefined
  }
  const device = managed && devices.find(d => d.id === target.id)
  if (!device || device.enabled !== target.enabled) return
  return { action: target.action, device }
}

const labels = {
  enable: '启用面板认证', create: '添加设备', rotate: '换密码', disable: '停用', resume: '恢复', delete: '删除',
}
const feedback = {
  enable: '已启用面板认证，原节点密码已保留', create: '已添加设备，点击「分享」获取配置',
  rotate: '密码已更换，请重新导入新配置', disable: '已停用设备密码', resume: '已恢复设备密码', delete: '已删除设备密码',
}

function description(edit: Edit) {
  const ending = '原密码不能再建立新连接。已有连接可能继续传输，如需全部立即断开，请重启节点。'
  switch (edit.action) {
    case 'enable': return '正在运行的节点将重启一次，原密码保留为默认密码。认证服务独立运行，服务不可用时新连接会被拒绝。旧版官方 hy2 管理脚本会同步更新。'
    case 'create': return '面板将生成随机密码。建议为每台设备单独添加一个，方便核对来源和流量。'
    case 'rotate': return `为「${edit.device.name}」更换密码后，需重新分享配置。${edit.device.enabled ? ending : '此设备将保持停用。'}`
    case 'disable': return `停用「${edit.device.name}」后可随时恢复。${ending}`
    case 'resume': return `恢复后，使用「${edit.device.name}」当前密码的链接可重新连接。如怀疑密码泄露，请先换密码。`
    case 'delete': return `将永久删除「${edit.device.name}」的密码，无法恢复。${ending}`
  }
}

function command(edit: Edit, devices: Device[], value: string): DeviceAction {
  switch (edit.action) {
    case 'enable': return { action: 'enable' }
    case 'create': {
      const name = value.trim()
      if (!validDeviceName(name)) throw new Error('请输入 1–32 个字符的设备名。')
      if (devices.some(device => device.name === name)) throw new Error('已有同名设备，请换一个名字。')
      return { action: 'create', name }
    }
    case 'rotate':
      if (value && !validNodePassword(value)) throw new Error('密码应为 8–128 位，仅支持英文字母、数字和 ._~@+=-')
      return { action: 'rotate', id: edit.device.id, password: value || undefined }
    default: return { action: edit.action, id: edit.device.id }
  }
}

function DeviceEditor({ edit, devices, refreshing, returnFocus, cancel, saved }: {
  edit: Edit; devices: Device[]; refreshing: boolean; returnFocus?: HTMLElement
  cancel: () => void; saved: (id?: string) => void
}) {
  const { pending, error, run } = useAction()
  const input = useRef<HTMLInputElement>(null)
  const { action } = edit
  const destructive = action === 'disable' || action === 'delete'
  const last = destructive && edit.device.enabled && !devices.some(d => d.id !== edit.device.id && d.enabled)
  useEffect(() => {
    if (error) input.current?.focus()
  }, [error])

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (refreshing) return
    void run(async () => {
      const { id, kick } = await post('device', command(edit, devices, input.current?.value ?? ''))
      if (kick === false) toast.warning(feedback[action] + '。断开请求未成功，如需立即清退请重启节点。')
      else if (kick) toast.success(feedback[action] + '。已请求断开，部分连接可能仍在线。')
      else toast.success(feedback[action])
      saved(action === 'create' ? id : undefined)
    })
  }

  return <Dialog title={labels[action]} description={description(edit)} busy={pending} onClose={cancel} returnFocus={returnFocus}>
    <form onSubmit={submit} className="space-y-4">
      {action === 'create' && <div className="space-y-2">
        <label htmlFor="device-name" className="block font-medium">设备名</label>
        <Input ref={input} id="device-name" name="name" required autoComplete="off" placeholder="例如，我的手机" disabled={pending}
          aria-invalid={!!error} aria-describedby={error ? 'device-error' : undefined} />
      </div>}
      {action === 'rotate' && <div className="space-y-2">
        <label htmlFor="device-password" className="block font-medium">新密码</label>
        <PasswordField ref={input} id="device-password" label="新密码" name="password" autoComplete="new-password" disabled={pending}
          placeholder="留空则自动生成随机密码" aria-invalid={!!error}
          aria-describedby={error ? 'device-password-hint device-error' : 'device-password-hint'} />
        <p id="device-password-hint" className="text-xs text-fg-muted">自定义密码为 8–128 位，支持英文字母、数字和 ._~@+=-</p>
      </div>}
      {last && <Callout id="device-last" tone="warning">这是最后一个启用的密码。继续后，所有客户端都将无法新建连接。</Callout>}
      <Callout id="device-error">{error}</Callout>
      <div className="flex flex-wrap justify-end gap-2">
        <Button variant="outline" disabled={pending} onClick={cancel}>取消</Button>
        <Button type="submit" variant={destructive ? 'destructive' : 'default'} disabled={pending || refreshing}
          aria-describedby={last ? 'device-last' : undefined}>
          {pending ? <><Spinner />正在处理…</> : '确认' + labels[action]}
        </Button>
      </div>
    </form>
  </Dialog>
}

function DeviceRow({ device, fresh, disabled, edit, share, menuClosed }: {
  device: Device; fresh: boolean; disabled: boolean; share: (id: string) => void
  edit: (target: EditTarget, trigger: HTMLButtonElement | null) => void; menuClosed: (trigger: HTMLButtonElement | null) => void
}) {
  const trigger = useRef<HTMLButtonElement>(null)
  const { id, name, enabled, usage } = device
  const toggle = enabled ? 'disable' : 'resume'
  function choose(action: RowAction) {
    edit({ action, id, enabled }, trigger.current)
  }

  return <tr data-new={fresh} className="data-[new=true]:bg-accent-soft">
    <td data-label="设备">
      <div className="flex items-center gap-2 font-semibold">
        {id === 'user' ? <KeyRound className="text-accent" aria-hidden /> : <MonitorSmartphone className="text-fg-muted" aria-hidden />}
        <bdi className="min-w-0">{name}</bdi>
      </div>
    </td>
    <td data-label="状态">
      <Badge dot tone={enabled ? 'success' : usage.online ? 'warning' : 'neutral'}>
        {enabled ? '已启用' : usage.online ? '已停用，仍有连接' : '已停用'}
      </Badge>
    </td>
    <td data-label="在线连接" className="text-end">{usage.online ?? '—'}</td>
    <td data-label="累计下载" className="text-end">{format(usage.down)}</td>
    <td data-label="累计上传" className="text-end">{format(usage.up)}</td>
    <td data-label="操作">
      <div className="flex flex-wrap items-center justify-end gap-2">
        <Button size="sm" variant="secondary" aria-label={`分享「${name}」`} aria-haspopup="dialog" disabled={disabled || !enabled}
          onClick={() => share(id)}><QrCode />分享</Button>
        <Menu>
          <MenuTrigger asChild disabled={disabled}>
            <Button ref={trigger} variant="outline" size="icon" title="更多操作" aria-label={`「${name}」的更多操作`}><Ellipsis /></Button>
          </MenuTrigger>
          <MenuContent aria-label={`「${name}」的操作`} onCloseAutoFocus={() => menuClosed(trigger.current)}>
            <MenuItem disabled={disabled} aria-haspopup="dialog" onSelect={() => choose('rotate')}><KeyRound />{labels.rotate}</MenuItem>
            <MenuItem key={toggle} disabled={disabled} aria-haspopup="dialog" onSelect={() => choose(toggle)}>
              {enabled ? <Pause /> : <Play />}{labels[toggle]}
            </MenuItem>
            {id !== 'user' && <MenuItem disabled={disabled} variant="danger" aria-haspopup="dialog" aria-label={'删除' + name} onSelect={() => choose('delete')}>
              <Trash2 />{labels.delete}
            </MenuItem>}
          </MenuContent>
        </Menu>
      </div>
    </td>
  </tr>
}

export default function Devices({ refreshStatus }: PageProps['devices']) {
  const [dialog, setDialog] = useState<EditorState | { deviceId: string }>()
  const [created, setCreated] = useState<string>()
  const [requested, setRequested] = useState(false)
  const heading = useRef<HTMLHeadingElement>(null)
  const deferredFocus = useRef<HTMLElement | undefined>(undefined)
  const { data, error, pending: loading, refresh: reload } = useQuery('devices', dialog ? 0 : 15000)
  const pending = requested || loading
  const blocked = pending || !data || (data.managed && !data.devices.length)
  const remaining = deviceLimit - (data?.devices.length ?? 0)
  const nearLimit = remaining <= 4
  const editor = dialog && 'target' in dialog ? dialog : undefined
  const current = editor && data && resolveEdit(editor.target, data.managed, data.devices)
  const invalid = !!editor && !current

  // useQuery starts loading in an effect. Lock the old list in the same render that closes the editor.
  function refresh() {
    setRequested(true)
    reload()
  }
  useEffect(() => { setRequested(false) }, [data])

  useEffect(() => {
    if (invalid) {
      setDialog(undefined)
      heading.current?.focus()
    }
  }, [invalid])

  // Radix cannot restore focus to a disabled opener while the list is refreshing.
  useEffect(() => {
    const target = deferredFocus.current
    if (pending || !target) return
    deferredFocus.current = undefined
    if (document.activeElement === document.body) {
      const opener = target.isConnected && !target.matches(':disabled') ? target : heading.current
      opener?.focus()
    }
  }, [pending, data])

  function menuClosed(trigger: HTMLButtonElement | null) {
    if (trigger?.disabled) deferredFocus.current = trigger
    else if (!trigger) heading.current?.focus()
  }

  function edit(target: EditTarget, trigger: HTMLButtonElement | null) {
    if (blocked) return
    // Enabling, deleting or filling the last slot removes or disables the opener.
    const fallback = target.action === 'enable' || target.action === 'delete' || (target.action === 'create' && remaining === 1)
    setDialog({ target, returnFocus: (fallback ? heading.current : trigger) ?? undefined })
  }
  function share(deviceId: string) { setDialog({ deviceId }) }
  function close() {
    if (pending) deferredFocus.current = editor?.returnFocus
    setDialog(undefined)
  }
  function saved(id?: string) {
    deferredFocus.current = editor?.returnFocus
    close()
    setCreated(id)
    refresh()
    refreshStatus()
  }

  return <>
    <PageHeader ref={heading} title="设备" description={!data ? '设备密码与分享' : data.managed ? '面板认证已启用' : '节点仍使用共享密码'}
      actions={data && (data.managed ? <>
        <Button aria-haspopup="dialog" disabled={blocked || remaining <= 0} aria-describedby={nearLimit ? 'device-limit' : undefined}
          onClick={event => edit({ action: 'create' }, event.currentTarget)}><Plus />{labels.create}</Button>
        <Button variant="outline" size="icon" aria-label="刷新设备" title="刷新设备" onClick={refresh} disabled={pending}>
          {pending ? <Spinner /> : <RefreshCw />}
        </Button>
      </> : <Button aria-haspopup="dialog" disabled={blocked} onClick={event => edit({ action: 'enable' }, event.currentTarget)}>
        <KeyRound />{labels.enable}
      </Button>)} />
    {!data ? <Loading error={error} refresh={reload} /> : !data.managed ? <Card>
      <CardHeader title="给每台设备一个独立密码" icon={MonitorSmartphone} />
      <CardBody className="max-w-prose space-y-2 leading-relaxed text-fg-muted">
        <p>将认证交给 Rust 面板后，可为手机、电脑分别生成分享链接，查看各自的在线连接和用量。如果某个链接泄露，只需停用对应密码。</p>
        <p>原密码会保留为默认密码。为自己的设备换用独立链接后，建议停用默认密码。</p>
      </CardBody>
    </Card> : <Card>
      <CardHeader title="设备密码" icon={KeyRound} description="每个密码单独统计。同一密码可用于多台设备，其连接和用量会合并显示。" />
      {nearLimit && <Callout id="device-limit" tone="warning">
        {remaining <= 0 ? `已达到 ${deviceLimit} 个密码上限，请先删除不再使用的设备密码。` : `最多可设置 ${deviceLimit} 个密码，还可添加 ${remaining} 台设备。`}
      </Callout>}
      <table className="data-table" aria-label="设备密码列表">
        <thead><tr>
          <th scope="col">设备</th>
          <th scope="col">状态</th>
          <th scope="col" className="text-end">在线连接</th>
          <th scope="col" className="text-end"><span className="inline-flex items-center gap-1 align-middle"><ArrowDown className="text-down" aria-hidden />累计下载</span></th>
          <th scope="col" className="text-end"><span className="inline-flex items-center gap-1 align-middle"><ArrowUp className="text-up" aria-hidden />累计上传</span></th>
          <th scope="col" className="text-end">操作</th>
        </tr></thead>
        <tbody>
          {data.devices.map(device => <DeviceRow key={device.id} device={device} fresh={created === device.id}
            disabled={blocked} edit={edit} share={share} menuClosed={menuClosed} />)}
        </tbody>
      </table>
      <CardFooter className="text-xs leading-relaxed text-fg-muted">
        每 15 秒刷新。累计用量从支持分设备统计的面板开始采样时算起。设备密码单独保存，恢复节点配置不会回滚这些密码。
      </CardFooter>
    </Card>}
    {dialog && 'deviceId' in dialog && <ShareDialog close={close} deviceId={dialog.deviceId} />}
    {editor && current && data && <DeviceEditor edit={current} devices={data.devices} refreshing={pending}
      returnFocus={editor.returnFocus} cancel={close} saved={saved} />}
  </>
}
