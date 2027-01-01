import { useEffect, useRef, useState, type ChangeEvent, type ComponentProps, type FormEvent } from 'react'
import { Cable, ChevronRight, KeyRound, Save, ShieldAlert, ShieldCheck } from 'lucide-react'
import { toast } from 'sonner'
import { registerGuard } from '@/app/navigation-guard'
import type { PageProps } from '@/app/routes'
import { post, useQuery, type Config as NodeConfig } from '@/lib/api'
import { nodeSettings } from '@/lib/fields'
import { Callout, Loading, PasswordField, Pin } from '@/components/shared'
import { Button } from '@/components/ui/button'
import { Card, CardBody, CardHeader } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { PageHeader, Toolbar } from '@/components/ui/page'
import { Switch } from '@/components/ui/switch'

type Draft = Pick<NodeConfig, 'port' | 'sni' | 'masquerade'> & {
  hop: number | string; bandwidth: number | string; password: string; reissue: boolean
}
type Editor = { initial: NodeConfig; draft: Draft; readback?: boolean }
const rangePattern = /[-~]/
const fieldGrid = 'grid grid-cols-1 items-start gap-(--gap) md:grid-cols-2'
const fieldGroup = 'grid min-w-0 grid-cols-1 gap-1.5'

function editorFor(initial: NodeConfig): Editor {
  const { port, hop, sni, masquerade, bandwidth } = initial
  return { initial, draft: { port, hop, sni, masquerade, bandwidth, password: '', reissue: false } }
}

function changedFields(initial: NodeConfig, values: Draft) {
  return [
    values.port !== initial.port && 'UDP 端口',
    rangePattern.test(values.port) && String(values.hop) !== String(initial.hop) && '跳跃间隔',
    values.password && '节点密码',
    String(values.bandwidth) !== String(initial.bandwidth) && '带宽限制',
    values.sni !== initial.sni && 'SNI 域名',
    values.masquerade !== initial.masquerade && '伪装站点',
    values.reissue && '节点证书',
  ].filter(Boolean)
}

export default function Config({ confirm, refreshStatus, pin }: PageProps['config']) {
  const { data, error, refresh, pending } = useQuery('config')
  const [editor, setEditor] = useState<Editor>()
  const [invalid, setInvalid] = useState<{ field: string; text: string }>()
  const heading = useRef<HTMLHeadingElement>(null)
  const dirty = !!editor && changedFields(editor.initial, editor.draft).length > 0

  // Only accept the first load or a post-save readback. Editing again while
  // that request is in flight takes ownership of the new snapshot immediately.
  useEffect(() => {
    if (data) setEditor(current => current && !current.readback ? current : editorFor(data))
  }, [data])
  useEffect(() => {
    if (!dirty) return
    return registerGuard((_nextHash, proceed) => {
      confirm({
        title: '放弃未保存的修改？', description: '离开配置页将丢失尚未保存的节点配置。',
        action: '放弃修改并离开', danger: true, submit: async () => proceed(),
      })
      return true
    })
  }, [confirm, dirty])

  const header = <PageHeader ref={heading} title="配置" description="节点连接参数" />
  if (!editor) return <>{header}<Loading error={error} refresh={refresh} /></>
  const { initial, draft } = editor
  const range = rangePattern.test(draft.port)
  const changedSni = draft.sni.trim() !== initial.sni
  const reissue = changedSni || draft.reissue

  function reset() {
    setEditor(editorFor(initial))
    setInvalid(undefined)
    heading.current?.focus()
  }

  function field(name: Exclude<keyof Draft, 'reissue'>, label: string, hint: string, props: ComponentProps<'input'>) {
    const id = 'node-' + name
    const failed = invalid?.field === name
    const input = {
      ...props, id, name, value: name === 'hop' && !range ? initial.hop : draft[name],
      'aria-invalid': failed, 'aria-describedby': id + '-hint',
      onChange: (event: ChangeEvent<HTMLInputElement>) => {
        const value = event.currentTarget.value
        setEditor({ initial, draft: { ...draft, [name]: value } })
        if (failed || (name === 'port' && invalid?.field === 'hop' && !rangePattern.test(value))) setInvalid(undefined)
      },
    }
    return <div className={fieldGroup}>
      <label htmlFor={id} className="font-medium">{label}</label>
      {name === 'password' ? <PasswordField {...input} label={label} /> : <Input {...input} className="font-mono" />}
      {failed ? <span id={id + '-hint'} role="alert" className="text-xs text-danger">{invalid.text}</span>
        : <span id={id + '-hint'} className="text-xs text-fg-muted">{hint}</span>}
      {name === 'password' && <a href="#devices" className="inline-flex w-fit items-center gap-1 text-accent hover:underline">
        为不同设备设置独立密码<ChevronRight aria-hidden />
      </a>}
    </div>
  }

  function apply(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = event.currentTarget
    const result = nodeSettings(new FormData(form), initial.hop, reissue)
    if ('error' in result) {
      setInvalid(result.error)
      const element = form.elements.namedItem(result.error.field)
      if (element instanceof HTMLInputElement) element.focus()
      return
    }
    setInvalid(undefined)
    const { body } = result
    const edits = changedFields(initial, body)
    if (!edits.length) {
      reset()
      toast.info('节点配置没有变化')
      return
    }
    confirm({
      title: reissue ? '重新签发节点证书？' : '保存并重启节点？',
      description: '将更新' + edits.join('、') + '。' + (reissue
        ? '服务将重启，原有 pinSHA256 随即失效。请重新分享节点并更新所有客户端。'
        : '已有连接会短暂中断。更改端口、跳跃间隔或节点密码后，请重新导入客户端配置。'),
      action: reissue ? '重新签发并保存' : '保存并重启', danger: reissue,
      submit: async () => {
        await post('config', body)
        const { port, hop, sni, masquerade, bandwidth } = body
        setEditor({ ...editorFor({ port, hop, sni, masquerade, bandwidth, managed: initial.managed }), readback: true })
        refresh()
        refreshStatus()
        toast.success(reissue ? '证书已更新，请重新分享节点。' : '已保存节点配置')
        // The successful save removes the button that opened the dialog.
        requestAnimationFrame(() => { if (document.activeElement === document.body) heading.current?.focus() })
      },
    })
  }

  return <>
    {header}
    <Callout retry={refresh} pending={pending}>{error}</Callout>
    <form noValidate className="grid min-w-0 grid-cols-1 gap-(--gap) [&_:focus-visible]:scroll-mb-24" onSubmit={apply}
      onReset={event => { event.preventDefault(); reset() }}>
      <Card>
        <CardHeader title="连接参数" icon={Cable} />
        <CardBody className={fieldGrid}>
          {field('port', 'UDP 端口', '单端口或端口范围，例如 443、30000-40000', { required: true, autoComplete: 'off' })}
          {field('hop', '跳跃间隔（秒）', range ? '端口跳跃最小间隔为 5 秒' : '配置端口范围后启用', {
            type: 'number', min: 5, step: 1, required: true, disabled: !range,
          })}
          {initial.managed ? <div className={fieldGroup}>
            <span className="font-medium">节点密码</span>
            <a href="#devices" className="inline-flex min-h-10 items-center gap-2 rounded-(--radius-control) border bg-surface-2 px-3 py-1 text-accent hover:underline">
              <KeyRound aria-hidden />面板认证已启用，管理设备密码<ChevronRight className="ml-auto" aria-hidden />
            </a>
            <span className="text-xs text-fg-muted">可单独更换或停用各设备的密码</span>
          </div> : field('password', '节点密码', '8–128 位，支持英文字母、数字和 ._~@+=-', {
            autoComplete: 'new-password', placeholder: '留空保持不变',
          })}
          {field('bandwidth', '带宽限制（Mbps）', '同时限制上传和下载，0 表示不限速', {
            type: 'number', min: 0, step: 1, required: true,
          })}
        </CardBody>
      </Card>
      <Card>
        <CardHeader title="证书与伪装" icon={ShieldCheck} />
        <CardBody className={fieldGrid}>
          {field('sni', 'SNI 域名', '修改域名会重新签发自签证书', {
            required: true, autoComplete: 'off', autoCapitalize: 'none', spellCheck: false,
          })}
          {field('masquerade', '伪装站点', '使用 HTTPS 反向代理，留空返回 403 页面', {
            placeholder: 'www.example.org', autoCapitalize: 'none', spellCheck: false,
          })}
        </CardBody>
        {pin && <div className="border-t pt-(--gap-tight)"><Pin value={pin} /></div>}
      </Card>
      <Card className="border-danger/40">
        <CardHeader title="危险操作" icon={ShieldAlert} className="[&_h2]:text-danger [&_h2_svg]:text-danger" actions={
          <Switch label="重新签发节点证书" checked={reissue} disabled={changedSni}
            onChange={checked => setEditor({ initial, draft: { ...draft, reissue: checked } })} />
        } />
        {reissue && <Callout tone="warning">
          {changedSni && 'SNI 域名已修改，必须重新签发节点证书。'}签发后 pinSHA256 会改变，所有客户端都需要更新配置。
        </Callout>}
      </Card>
      {dirty && <Toolbar className="sticky bottom-[calc(var(--tabbar-h)+env(safe-area-inset-bottom))] z-10 justify-end border-t bg-bg py-3 lg:bottom-0">
        <Button type="reset" variant="outline">重置修改</Button>
        <Button type="submit" aria-haspopup="dialog"><Save />保存并重启</Button>
      </Toolbar>}
    </form>
  </>
}
