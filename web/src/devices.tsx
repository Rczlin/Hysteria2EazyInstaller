import { useRef, useState, type FormEvent } from 'react'
import { ArrowDown, ArrowUp, KeyRound, MonitorSmartphone, Plus, QrCode, RefreshCw, ShieldCheck, Trash2 } from 'lucide-react'
import { toast } from 'sonner'
import { post, useAction, useQuery, type Device, type DeviceAction } from '@/lib/api'
import { validDeviceName, validNodePassword } from '@/lib/fields'
import { format } from '@/lib/traffic'
import { Loading, Notice, PasswordField, Spinner } from '@/components/shared'
import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { ShareDialog } from '@/share'
import './devices.css'

type Edit = { action: 'enable' | 'create' } | { action: 'rotate' | 'disable' | 'resume' | 'delete'; device: Device }
const buttons = {
  enable: '启用面板认证', create: '添加设备', rotate: '换密码', disable: '停用', resume: '恢复', delete: '删除',
}
const feedback = {
  enable: '已启用面板认证，原节点密码已保留', create: '已添加设备，点击「分享」获取配置',
  rotate: '密码已更换，请重新导入新配置', disable: '已停用设备密码', resume: '已恢复设备密码', delete: '已删除设备密码',
}

function DeviceEditor({ edit, devices, cancel, saved, fallback }: {
  edit: Edit; devices: Device[]; cancel: () => void; saved: (id?: string) => void; fallback: HTMLElement | null
}) {
  const { pending, error, run } = useAction()
  const { action } = edit
  const device = 'device' in edit ? edit.device : undefined
  const name = device && '「' + device.name + '」'
  const last = device?.enabled && !devices.some(d => d.id !== device.id && d.enabled)
  const ending = '原密码不能再建立新连接。已有连接可能继续传输，如需全部立即断开，请重启节点。'
  const descriptions = {
    enable: '正在运行的节点将重启一次，原密码保留为默认密码。认证服务独立运行，服务不可用时新连接会被拒绝。旧版官方 hy2 管理脚本会同步更新。',
    create: '面板将生成随机密码。建议为每台设备单独添加一个，方便核对来源和流量。',
    rotate: '为' + name + '更换密码后，需重新分享配置。' + (device?.enabled ? ending : '此设备将保持停用。'),
    disable: '停用' + name + '后可随时恢复。' + ending,
    resume: '恢复后，使用' + name + '当前密码的链接可重新连接。如怀疑密码泄露，请先换密码。',
    delete: '将永久删除' + name + '的密码，无法恢复。' + ending,
  }

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = new FormData(event.currentTarget)
    void run(async () => {
      let command: DeviceAction
      if (edit.action === 'create') {
        const value = String(form.get('name') ?? '').trim()
        if (!validDeviceName(value)) throw new Error('请输入 1–32 个字符的设备名。')
        if (devices.some(d => d.name === value)) throw new Error('已有同名设备，请换一个名字。')
        command = { action: 'create', name: value }
      } else if (edit.action === 'rotate') {
        const password = String(form.get('password') ?? '')
        if (password && !validNodePassword(password)) throw new Error('密码应为 8–128 位，仅支持英文字母、数字和 ._~@+=-')
        command = { action: 'rotate', id: edit.device.id, password: password || undefined }
      } else if ('device' in edit) {
        command = { action: edit.action, id: edit.device.id }
      } else {
        command = { action: 'enable' }
      }
      const { id, kick } = await post('device', command)
      if (kick === false) toast.warning(feedback[action] + '。断开请求未成功，如需立即清退请重启节点。')
      else if (kick) toast.success(feedback[action] + '。已请求断开，部分连接可能仍在线。')
      else toast.success(feedback[action])
      saved(action === 'create' ? id : undefined)
    })
  }

  return <Dialog title={buttons[action]} description={descriptions[action]} busy={pending} onClose={cancel}
    returnFocus={action === 'delete' || action === 'enable' ? fallback ?? undefined : undefined}>
    <form onSubmit={submit} className="space-y-4">
      {action === 'create' && <div className="space-y-2">
        <label htmlFor="device-name" className="text-sm font-medium">设备名</label>
        <Input id="device-name" name="name" required autoComplete="off" placeholder="例如，我的手机" disabled={pending} />
      </div>}
      {action === 'rotate' && <div className="space-y-2">
        <label htmlFor="device-password" className="text-sm font-medium">新密码</label>
        <PasswordField id="device-password" label="新密码" name="password" autoComplete="new-password" disabled={pending}
          placeholder="留空则自动生成随机密码" />
        <p className="hint">自定义密码为 8–128 位，支持英文字母、数字和 ._~@+=-</p>
      </div>}
      {last && (action === 'disable' || action === 'delete') && <p className="notice">
        这是最后一个启用的密码。继续后，所有客户端都将无法新建连接。
      </p>}
      <Notice>{error}</Notice>
      <div className="flex justify-end gap-2">
        <Button variant="outline" disabled={pending} onClick={cancel}>取消</Button>
        <Button type="submit" variant={action === 'delete' || action === 'disable' ? 'destructive' : 'default'} disabled={pending}>
          {pending ? <><Spinner />正在处理…</> : '确认' + buttons[action]}
        </Button>
      </div>
    </form>
  </Dialog>
}

export default function Devices({ refreshStatus }: { refreshStatus: () => void }) {
  const [edit, setEdit] = useState<Edit>()
  const [share, setShare] = useState<string>()
  const [created, setCreated] = useState<string>()
  const heading = useRef<HTMLHeadingElement>(null)
  const { data, error, pending, refresh } = useQuery('devices', edit || share ? 0 : 15000)
  if (!data) return <Loading error={error} refresh={refresh} />
  const { devices, managed } = data
  return <>
    <div className="device-header">
      <h2 tabIndex={-1} ref={heading}><ShieldCheck />{managed ? '面板认证已启用' : '节点仍使用共享密码'}</h2>
      <div className="flex gap-2">
        {managed && <Button variant="outline" size="icon" aria-label="刷新设备" title="刷新设备" onClick={refresh} disabled={pending}>
          {pending ? <Spinner /> : <RefreshCw />}
        </Button>}
        {managed ? <Button disabled={devices.length >= 64} onClick={() => setEdit({ action: 'create' })}><Plus />添加设备</Button>
          : <Button onClick={() => setEdit({ action: 'enable' })}><KeyRound />启用面板认证</Button>}
      </div>
    </div>
    {!managed ? <div className="device-setup">
      <MonitorSmartphone aria-hidden />
      <div>
        <h3>给每台设备一个独立密码</h3>
        <p>将认证交给 Rust 面板后，可为手机、电脑分别生成分享链接，查看各自的在线连接和用量。如果某个链接泄露，只需停用对应密码。</p>
        <p>原密码会保留为默认密码。为自己的设备换用独立链接后，建议停用默认密码。</p>
      </div>
    </div> : <>
      <p className="hint">每个密码单独统计。同一密码可用于多台设备，其连接和用量会合并显示。</p>
      {devices.length >= 64 && <p className="notice mt-3">已达到 64 个密码上限，请先删除不再使用的设备密码。</p>}
      <ul className="device-list" aria-label="设备密码列表">
        {devices.map(device => <li key={device.id} className="device-row" data-new={device.id === created}>
          <div className="device-name">
            {device.id === 'user' ? <KeyRound /> : <MonitorSmartphone />}
            <div>
              <h3>{device.name}</h3>
              <span data-enabled={device.enabled}>{device.enabled ? '已启用' : device.usage.online ? '已停用，仍有连接' : '已停用'}</span>
            </div>
          </div>
          <dl className="device-usage">
            <div><dt>在线连接</dt><dd>{device.usage.online ?? '—'}</dd></div>
            <div><dt><ArrowDown className="down" />累计下载</dt><dd>{format(device.usage.down)}</dd></div>
            <div><dt><ArrowUp className="up" />累计上传</dt><dd>{format(device.usage.up)}</dd></div>
          </dl>
          <div className="device-actions">
            <Button size="sm" variant="secondary" disabled={!device.enabled} onClick={() => setShare(device.id)}><QrCode />分享</Button>
            <Button size="sm" variant="outline" onClick={() => setEdit({ action: 'rotate', device })}>换密码</Button>
            <Button size="sm" variant="outline" onClick={() => setEdit({ action: device.enabled ? 'disable' : 'resume', device })}>
              {device.enabled ? '停用' : '恢复'}
            </Button>
            {device.id !== 'user' && <Button variant="ghost" size="icon" className="delete-device" title="删除" aria-label={'删除' + device.name}
              onClick={() => setEdit({ action: 'delete', device })}><Trash2 /></Button>}
          </div>
        </li>)}
      </ul>
      <p className="hint">每 15 秒刷新。累计用量从支持分设备统计的面板开始采样时算起。设备密码单独保存，恢复节点配置不会回滚这些密码。</p>
    </>}
    {edit && <DeviceEditor edit={edit} devices={devices} cancel={() => setEdit(undefined)} fallback={heading.current}
      saved={id => {
        if (edit.action === 'enable') refreshStatus()
        setEdit(undefined)
        setCreated(id)
        refresh()
      }} />}
    {share && <ShareDialog close={() => setShare(undefined)} deviceId={share} />}
  </>
}
