import { useEffect, useState } from 'react'
import { Eye, EyeOff, LockKeyhole, QrCode } from 'lucide-react'
import { QRCodeSVG } from 'qrcode.react'
import { useQuery } from '@/lib/api'
import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { CopyButton, Loading, Pin } from '@/components/shared'

const formats = [
  ['url', 'hy2://'], ['official', 'hysteria2://'], ['yaml', 'YAML'], ['json', 'JSON'], ['clash', 'Clash'],
] as const

export function ShareDialog({ close }: { close: () => void }) {
  const [format, setFormat] = useState<typeof formats[number][0]>('url')
  const [preview, setPreview] = useState<'text' | 'qr' | null>(null)
  const { data, error, refresh } = useQuery('share')
  const canScan = format === 'url' || format === 'official'
  const kind = canScan ? '链接' : '配置'
  useEffect(() => {
    function conceal() {
      if (document.hidden) setPreview(null)
    }
    document.addEventListener('visibilitychange', conceal)
    return () => document.removeEventListener('visibilitychange', conceal)
  }, [])

  return <Dialog title="分享节点" description="链接、配置和二维码都包含节点密码，请仅在受信任的设备上导入。" onClose={close}>
    {!data ? <Loading error={error} refresh={refresh} /> : <div className="space-y-4">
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
          <QRCodeSVG title="节点二维码" value={data[format]} size={248} marginSize={4} />
          <figcaption>使用客户端扫码导入，二维码在浏览器内生成。</figcaption>
        </figure> : preview === 'text' ? <pre aria-label={'节点' + kind} className="config-preview" tabIndex={0}>{data[format]}</pre>
          : <p className="share-masked"><LockKeyhole className="size-4 shrink-0" aria-hidden />
            {data[format] ? kind + '内容已隐藏，可直接复制。' : '当前格式暂无内容，请切换格式。'}
          </p>}
      </div>
      {data.pinSHA256 && <div className="border-t pt-3"><Pin value={data.pinSHA256} /></div>}
    </div>}
  </Dialog>
}
