import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from 'react'
import { Check, ChevronDown, ChevronRight, Eye, EyeOff, LockKeyhole, QrCode } from 'lucide-react'
import { QRCodeSVG } from 'qrcode.react'
import { useQuery, useShare, type Device } from '@/lib/api'
import { Button } from './ui/button'
import { Dialog } from './ui/dialog'
import { Segmented } from './ui/segmented'
import { CopyButton, Loading, Pin } from './shared'

const formats = [
  { value: 'url', label: 'hy2://' }, { value: 'official', label: 'hysteria2://' },
  { value: 'yaml', label: 'YAML' }, { value: 'json', label: 'JSON' }, { value: 'clash', label: 'Clash' },
] as const

function DevicePicker({ devices, selected, onSelect, active, setActive }: {
  devices: Device[]; selected?: Device; onSelect: (id: string) => void; active: number; setActive: (index: number) => void
}) {
  const id = useId()
  const list = useRef<HTMLUListElement>(null)
  const open = active >= 0
  const initial = selected ? devices.indexOf(selected) : 0
  useEffect(() => {
    list.current?.children[active]?.scrollIntoView({ block: 'nearest' })
  }, [active])

  function choose(index: number) {
    onSelect(devices[index].id)
    setActive(-1)
  }
  function keyboard(event: KeyboardEvent<HTMLButtonElement>) {
    switch (event.key) {
      case 'ArrowDown': setActive(open ? Math.min(active + 1, devices.length - 1) : initial); break
      case 'ArrowUp': setActive(open ? Math.max(active - 1, 0) : initial); break
      case 'Home': setActive(0); break
      case 'End': setActive(devices.length - 1); break
      case ' ': case 'Enter':
        if (open) choose(active)
        else setActive(initial)
        break
      default: {
        if (event.key.length !== 1 || event.altKey || event.ctrlKey || event.metaKey) return
        const prefix = event.key.toLowerCase()
        for (let i = 1; i <= devices.length; i++) {
          const index = (active + i) % devices.length
          if (devices[index].name.toLowerCase().startsWith(prefix)) {
            setActive(index)
            break
          }
        }
      }
    }
    event.preventDefault()
  }

  return <div className="device-picker">
    <label htmlFor={id} className="font-medium">设备密码</label>
    <div className="relative min-w-0">
      <button id={id} type="button" role="combobox" aria-expanded={open} aria-controls={`${id}-list`}
        aria-activedescendant={open ? `${id}-${active}` : undefined} disabled={!devices.length}
        onKeyDown={keyboard} onBlur={() => setActive(-1)} onClick={event => {
          event.currentTarget.focus({ preventScroll: true })
          setActive(open ? -1 : initial)
        }}>
        <span>{selected?.name ?? (devices.length ? '请选择要分享的设备' : '当前没有启用的设备密码')}</span>
        <ChevronDown aria-hidden />
      </button>
      <ul id={`${id}-list`} role="listbox" aria-label="设备密码" ref={list} hidden={!open}>
        {devices.map((device, index) => <li key={device.id} id={`${id}-${index}`} role="option"
          aria-selected={device === selected} data-active={index === active}
          onMouseDown={event => event.preventDefault()} onClick={() => choose(index)}>
          <span>{device.name}</span>{device === selected && <Check aria-hidden />}
        </li>)}
      </ul>
    </div>
  </div>
}

export function ShareDialog({ close, deviceId }: { close: () => void; deviceId?: string }) {
  const { data, error, refresh } = useQuery('devices')
  const [chosen, setChosen] = useState(deviceId ?? 'user')
  const [active, setActive] = useState(-1)
  const enabled = useMemo(() => data?.devices.filter(device => device.enabled) ?? [], [data])
  const selected = enabled.find(device => device.id === chosen)
  return <Dialog title="分享节点" description="链接、配置和二维码都包含节点密码，请仅在受信任的设备上导入。" onClose={close}
    onEscapeKeyDown={event => {
      if (active >= 0) {
        event.preventDefault()
        setActive(-1)
      }
    }}>
    {!data ? <Loading error={error} refresh={refresh} /> : data.managed ? <>
      <DevicePicker devices={enabled} selected={selected} onSelect={setChosen} active={active} setActive={setActive} />
      {selected ? <ShareContent key={selected.id} id={selected.id} /> : <p className="text-fg-muted">只能分享已启用的设备密码。</p>}
      <a href="#devices" onClick={close} className="mt-3 inline-flex items-center gap-1 text-accent hover:underline">管理设备密码<ChevronRight /></a>
    </> : deviceId ? <p className="text-fg-muted">面板认证未启用，请重新确认节点配置。</p> : <ShareContent />}
  </Dialog>
}

// Remount on credential changes, so a late response or an open preview can
// never expose the previous password under a different device name.
export function ShareContent({ id }: { id?: string }) {
  const [format, setFormat] = useState<typeof formats[number]['value']>('url')
  const [preview, setPreview] = useState<'text' | 'qr' | null>(null)
  const { data, error, refresh } = useShare(id)
  const previewId = useId()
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
  const content = data[format]
  return <div className="share-content">
    <Segmented label="配置格式" options={formats} value={format} className="share-formats"
      onChange={value => { setFormat(value); setPreview(null) }} />
    <div className="share-actions" data-scan={canScan}>
      <CopyButton key={format} value={content} primary label={'复制' + kind} />
      {canScan && <Button variant="outline" disabled={!content} aria-controls={previewId} aria-expanded={preview === 'qr'}
        onClick={() => setPreview(preview === 'qr' ? null : 'qr')}>
        <QrCode />{preview === 'qr' ? '收起二维码' : '显示二维码'}
      </Button>}
      <Button variant="outline" disabled={!content} aria-controls={previewId} aria-expanded={preview === 'text'}
        onClick={() => setPreview(preview === 'text' ? null : 'text')}>
        {preview === 'text' ? <><EyeOff />隐藏{kind}</> : <><Eye />显示{kind}</>}
      </Button>
    </div>
    <div id={previewId} className="min-w-0">
      {preview === 'qr' && canScan ? <figure className="share-qr">
        <QRCodeSVG title="节点二维码" value={content} size={248} marginSize={4} />
        <figcaption>使用客户端扫码导入，二维码在浏览器内生成。</figcaption>
      </figure> : preview === 'text' ? <pre aria-label={'节点' + kind} className="terminal select-all" tabIndex={0}>{content}</pre>
        : <p className="share-masked"><LockKeyhole aria-hidden />
          {content ? kind + '内容已隐藏，可直接复制。' : '当前格式暂无内容，请切换格式。'}
        </p>}
    </div>
    {data.pinSHA256 && <div className="border-t pt-3"><Pin value={data.pinSHA256} /></div>}
  </div>
}
