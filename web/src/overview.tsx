import { useState } from 'react'
import * as Menu from '@radix-ui/react-dropdown-menu'
import { ChevronDown, Play, QrCode, RotateCw, Square, Stethoscope } from 'lucide-react'
import { toast } from 'sonner'
import { post, useAction, type Status } from '@/lib/api'
import { Button } from '@/components/ui/button'
import { CopyButton, Loading, Notice, Spinner, type Confirmation } from '@/components/shared'
import { LiveMonitor } from '@/traffic'
import { ShareDialog } from '@/share'

export type Operations = {
  status: { data?: Status; error: string; refresh: () => void }
  confirm: (value: Confirmation) => void
}

const controls = [
  { key: 'start', name: '启动', icon: Play, hint: '按当前配置启动 Hysteria 2 服务。' },
  { key: 'restart', name: '重启', icon: RotateCw, hint: '已有连接将短暂中断，客户端可能需要重新连接。' },
  { key: 'stop', name: '停止', icon: Square, hint: '所有客户端将断开连接，手动启动前无法使用节点。' },
] as const

function NodeHeader({ status: { data, error, refresh }, confirm }: Operations) {
  const [sharing, setSharing] = useState(false)
  if (!data) return <Loading error={error} refresh={refresh} />
  return <header className="node-header">
    <div className="node-title">
      <h2>Hysteria 2</h2>
      <span role="status" className={data.active ? 'state online' : 'state'}>{data.active ? '运行中' : '已停止'}</span>
      {data.version && <span className="version">{data.version}</span>}
    </div>
    <div className="node-actions">
      <Menu.Root>
        <Menu.Trigger asChild><Button variant="outline">服务操作<ChevronDown aria-hidden /></Button></Menu.Trigger>
        <Menu.Portal>
          <Menu.Content align="start" sideOffset={6} collisionPadding={12} className="service-menu">
            {controls.map(({ key, name, icon: Icon, hint }) => <Menu.Item key={key}
              disabled={key === 'start' ? data.active : !data.active}
              onSelect={() => confirm({
                title: `${name}节点服务？`, description: hint, action: `${name}服务`, danger: key === 'stop',
                submit: async () => {
                  await post('service', { action: key })
                  refresh()
                  toast.success(`已${name}节点服务`)
                }
              })}>
              <Icon size={16} />{name}服务
            </Menu.Item>)}
          </Menu.Content>
        </Menu.Portal>
      </Menu.Root>
      <Button aria-haspopup="dialog" onClick={() => setSharing(true)}><QrCode />分享节点</Button>
    </div>
    <dl className="node-meta">
      <div><dt>UDP 端口</dt><dd>{data.port || '—'}</dd></div>
      <div className="node-domain"><dt>SNI</dt><dd>{data.sni || '—'}</dd></div>
      <div><dt>开机启动</dt><dd>{data.enabled ? '已启用' : '已关闭'}</dd></div>
      {data.active && data.since && <div className="node-since"><dt>启动时间</dt><dd>{data.since}</dd></div>}
    </dl>
    {sharing && <ShareDialog close={() => setSharing(false)} />}
  </header>
}

function Diagnosis() {
  const [report, setReport] = useState<string>()
  const { error, pending, run } = useAction()
  return <section className="diagnosis">
    <div className="flex items-center gap-3">
      <Stethoscope className="size-6 shrink-0 text-primary" />
      <div className="flex-1">
        <h2>快速诊断</h2>
        <p className="hint mt-1">检查服务、端口和证书配置</p>
      </div>
      <Button variant="outline" disabled={pending} onClick={() => run(async () => {
        setReport(undefined)
        setReport((await post('diagnose', {})).text)
      })}>{pending ? <><Spinner />诊断中…</> : report === undefined ? '运行诊断' : '重新诊断'}</Button>
    </div>
    <Notice>{error}</Notice>
    {report !== undefined && <div className="space-y-3">
      <pre className="terminal" tabIndex={0}>{report || '未收到诊断输出。'}</pre>
      <div className="flex justify-end gap-2">
        <Button variant="ghost" onClick={() => setReport(undefined)}>收起</Button>
        <CopyButton value={report} label="复制报告" />
      </div>
    </div>}
  </section>
}

export function Overview(props: Operations) {
  return <>
    <div className="sheet overview">
      <div className="node-summary"><NodeHeader {...props} /></div>
      <LiveMonitor />
    </div>
    <Diagnosis />
  </>
}
