import { useState } from 'react'
import { ArrowUpCircle, CircleCheck, RefreshCw } from 'lucide-react'
import { checkUpdates, post, useAction, type Session } from '@/lib/api'
import { updateTarget, type Updates } from '@/lib/updates'
import { Button } from '@/components/ui/button'
import { Notice, Spinner, type Confirmation } from '@/components/shared'

export type UpdateProps = {
  user: Session
  updating: (version: string) => void
  confirm: (value: Confirmation) => void
}

export function PanelUpdates({ user, confirm, updating }: UpdateProps) {
  const { pending, error, run } = useAction()
  const [checked, setChecked] = useState<{ result: Updates; target?: string }>()
  const target = checked?.target

  function check() {
    setChecked(undefined)
    void run(async () => {
      const result = await checkUpdates()
      setChecked({ result, target: updateTarget(result, user.version) })
    })
  }

  function upgrade(version: string) {
    confirm({
      title: '更新面板？', action: '确认更新',
      description: '将从 GitHub 下载并校验发布版 ' + version + '。面板会重启，请重新登录核对结果。',
      submit: async () => {
        await post('service', { action: 'update-panel', version })
        updating(version)
      },
    })
  }

  return <div className="setting-row panel-updates">
    <div>
      <h3>HY2 个人面板</h3>
      <p className="hint mt-1">当前版本 {user.version} · <a className="text-primary hover:underline" target="_blank" rel="noopener noreferrer"
        href="https://github.com/Rczlin/Hysteria2EazyInstaller">GitHub</a></p>
    </div>
    <Button variant="outline" onClick={check} disabled={pending}>
      {pending ? <><Spinner />正在检查…</> : <><RefreshCw />{error ? '重新检查' : '检查更新'}</>}
    </Button>
    {error && <div className="w-full"><Notice>{error}</Notice></div>}
    {checked && <div role="status" className="flex w-full flex-wrap items-center justify-between gap-3 rounded-xl bg-muted p-4">
      <div className="min-w-0 flex-auto text-sm">
        <p className="flex items-center gap-2 font-semibold text-primary">
          {target ? <><ArrowUpCircle size={17} />有可用更新</>
            : <><CircleCheck size={17} />{checked.result.latest === user.version ? '已是最新发布版' : '暂无可用更新'}</>}
        </p>
        <p className="hint mt-1">GitHub 发布版 {checked.result.latest}</p>
        {checked.result.building && <p className="hint">{checked.result.main === user.version
          ? '正在使用尚未发布的主分支版本。' : '主分支 ' + checked.result.main + ' 尚未发布。'}</p>}
      </div>
      {target && <Button onClick={() => upgrade(target)}><ArrowUpCircle />更新面板</Button>}
    </div>}
  </div>
}
