import { lazy, Suspense, useEffect, useState, type ComponentProps, type ComponentType } from 'react'
import { Eye, EyeOff, LockKeyhole, QrCode } from 'lucide-react'
import { useQuery, useShare } from '@/lib/api'
import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { CopyButton, Loading, Pin, Spinner } from '@/components/shared'

type QRProps = ComponentProps<typeof import('qrcode.react').QRCodeSVG>
const QRCodeSVG = lazy<ComponentType<QRProps>>(() => import('qrcode.react')
  .then(module => ({ default: module.QRCodeSVG }))
  .catch(() => ({ default: () => <span role="alert">二维码加载失败，请复制链接或刷新页面。</span> })))

const formats = [
  ['url', 'hy2://'], ['official', 'hysteria2://'], ['yaml', 'YAML'], ['json', 'JSON'], ['clash', 'Clash'],
] as const

export function ShareDialog({ close, deviceId }: { close: () => void; deviceId?: string }) {
  const { data, error, refresh } = useQuery('devices')
  const [chosen, setChosen] = useState(deviceId ?? 'user')
  const enabled = data?.devices.filter(device => device.enabled) ?? []
  const selected = enabled.find(device => device.id === chosen)
  return <Dialog title="分享节点" description="链接、配置和二维码都包含节点密码，请仅在受信任的设备上导入。" onClose={close}>
    {!data ? <Loading error={error} refresh={refresh} /> : data.managed ? <>
      <div className="mb-4 flex flex-wrap items-center gap-2">
        <label className="text-sm font-medium" htmlFor="share-device">设备密码</label>
        <select className="h-11 min-w-0 flex-1 rounded-lg border border-input bg-card px-2 text-base md:text-sm"
          id="share-device" value={selected?.id ?? ''} disabled={!enabled.length} onChange={event => setChosen(event.target.value)}>
          {!selected && <option value="" disabled>{enabled.length ? '请选择要分享的设备' : '当前没有启用的设备密码'}</option>}
          {enabled.map(device => <option key={device.id} value={device.id}>{device.name}</option>)}
        </select>
      </div>
      {selected ? <ShareContent key={selected.id} id={selected.id} /> : <p className="hint">只能分享已启用的设备密码。</p>}
      <a href="#devices" onClick={close} className="sub-link mt-2">管理设备密码</a>
    </> : deviceId ? <p className="hint">面板认证未启用，请重新确认节点配置。</p> : <ShareContent />}
  </Dialog>
}

// Remount when switching credentials so neither the old QR nor a late response
// can appear under the new device's name.
export function ShareContent({ id }: { id?: string }) {
  const [format, setFormat] = useState<typeof formats[number][0]>('url')
  const [preview, setPreview] = useState<'text' | 'qr' | null>(null)
  const { data, error, refresh } = useShare(id)
  const canScan = format === 'url' || format === 'official'
  const kind = canScan ? '链接' : '配置'
  useEffect(() => {
    function conceal() {
      if (document.hidden) setPreview(null)
    }
    document.addEventListener('visibilitychange', conceal)
    return () => document.removeEventListener('visibilitychange', conceal)
  }, [])

  if (!data) return <Loading error={error} refresh={refresh} />
  return <div className="space-y-4">
    <div className="segments share-formats" role="group" aria-label="配置格式">
      {formats.map(([key, name]) => <button type="button" key={key} aria-pressed={key === format}
        onClick={() => { setFormat(key); setPreview(null) }}>{name}</button>)}
    </div>
    <div className="share-actions" data-scan={canScan}>
      <CopyButton key={format} value={data[format]} primary label={'复制' + kind} />
      {canScan && <Button variant="outline" disabled={!data[format]} aria-controls="share-preview" aria-expanded={preview === 'qr'}
        onClick={() => setPreview(preview === 'qr' ? null : 'qr')}>
        <QrCode />{preview === 'qr' ? '收起二维码' : '显示二维码'}
      </Button>}
      <Button variant="outline" disabled={!data[format]} aria-controls="share-preview" aria-expanded={preview === 'text'}
        onClick={() => setPreview(preview === 'text' ? null : 'text')}>
        {preview === 'text' ? <><EyeOff />隐藏{kind}</> : <><Eye />显示{kind}</>}
      </Button>
    </div>
    <div id="share-preview">
      {preview === 'qr' && canScan ? <figure className="share-qr">
        <Suspense fallback={<Spinner />}>
          <QRCodeSVG title="节点二维码" value={data[format]} size={248} marginSize={4} />
        </Suspense>
        <figcaption>使用客户端扫码导入，二维码在浏览器内生成。</figcaption>
      </figure> : preview === 'text' ? <pre aria-label={'节点' + kind} className="config-preview" tabIndex={0}>{data[format]}</pre>
        : <p className="share-masked"><LockKeyhole className="size-4 shrink-0" aria-hidden />
          {data[format] ? kind + '内容已隐藏，可直接复制。' : '当前格式暂无内容，请切换格式。'}
        </p>}
    </div>
    {data.pinSHA256 && <div className="border-t pt-3"><Pin value={data.pinSHA256} /></div>}
  </div>
}
