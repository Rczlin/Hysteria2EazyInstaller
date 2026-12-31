import { useState } from 'react'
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
  const [visible, setVisible] = useState(false)
  const [qr, setQr] = useState(false)
  const { data, error, refresh } = useQuery('share')
  const canScan = format === 'url' || format === 'official'
  return <Dialog title="分享节点" description="配置和二维码包含节点密码。仅在受信任的设备上导入。" onClose={close}>
    {!data ? <Loading error={error} refresh={refresh} /> : <div className="space-y-4">
      <div className="segments flex-wrap" role="group" aria-label="配置格式">
        {formats.map(([key, name]) => <button type="button" key={key} aria-pressed={key === format}
          onClick={() => { setFormat(key); setQr(false); setVisible(false) }}>{name}</button>)}
      </div>
      {qr && canScan && <div className="space-y-1 text-center">
        <QRCodeSVG className="mx-auto h-auto max-w-full rounded-lg" title="节点二维码" value={data[format]} size={232} marginSize={4} />
        <p className="text-xs text-muted-foreground">二维码在浏览器内生成</p>
      </div>}
      {visible ? <pre className="config-preview" tabIndex={0}>{data[format]}</pre>
        : <p className="flex items-center justify-center gap-2 rounded-lg bg-muted p-5 text-sm text-muted-foreground">
          <LockKeyhole className="size-4" />配置内容已隐藏
        </p>}
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="outline" onClick={() => setVisible(!visible)}>
          {visible ? <><EyeOff />隐藏</> : <><Eye />显示</>}
        </Button>
        {canScan && <Button variant="outline" onClick={() => setQr(!qr)} aria-pressed={qr}>
          <QrCode />{qr ? '收起二维码' : '二维码'}
        </Button>}
        <div className="ml-auto"><CopyButton key={format} value={data[format]} primary label={canScan ? '复制链接' : '复制配置'} /></div>
      </div>
      <Pin value={data.pinSHA256} />
    </div>}
  </Dialog>
}
