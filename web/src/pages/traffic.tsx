import { memo, useState } from 'react'
import { CalendarDays, ChartColumn, RefreshCw } from 'lucide-react'
import type { PageProps } from '@/app/routes'
import { useQuery, type Traffic as TrafficData } from '@/lib/api'
import { format, quantity, summarizeDays } from '@/lib/traffic'
import { directions } from '@/components/rate-chart'
import { Callout, Loading, Spinner } from '@/components/shared'
import { Button } from '@/components/ui/button'
import { Card, CardBody, CardHeader } from '@/components/ui/card'
import { Metric } from '@/components/ui/metric'
import { EmptyState, PageHeader } from '@/components/ui/page'
import { Segmented } from '@/components/ui/segmented'

const totals = [['today', '今日'], ['month', '本月'], ['total', '累计']] as const
const limits = [7, 30, 0].map(value => ({ value, label: value ? `最近 ${value} 条` : '全部' }))

function UsageOverview({ data }: { data: TrafficData }) {
  const hasTotals = data.available || data.days.length > 0
  return <Card>
    <CardHeader title="用量概览" icon={ChartColumn} description="按 UTC 自然日汇总客户端上传和下载量，累计值从开始采集时算起。" />
    {!data.available && <Callout tone="warning">当前无法获取实时数据，以下仅显示已保存的记录。</Callout>}
    <CardBody className="grid grid-cols-3 gap-(--gap-tight)">
      {totals.map(([key, label]) => {
        const [value, unit] = hasTotals ? quantity(data[key]) : ['—']
        return <Metric key={key} size="lg" label={label} value={value} unit={unit} />
      })}
    </CardBody>
  </Card>
}

const UsageTable = memo(function UsageTable({ history, limit }: { history: TrafficData['days']; limit: number }) {
  if (!history.length) return <EmptyState title="暂无历史记录，开始采集后将在这里显示。" />
  const summary = summarizeDays(history, limit)
  const { days, down, up, max } = summary
  return <>
    <div className="flex flex-wrap items-center gap-x-(--gap) gap-y-1.5 rounded-(--radius-control) bg-surface-2 p-(--gap-tight)"
      aria-live="polite" aria-atomic="true">
      <strong className="max-sm:basis-full">{days.length} 条记录共 {format(down + up)}</strong>
      {directions.map(({ key, label, icon: Icon }) => <span key={key} className={`inline-flex items-center gap-1.5 font-medium ${key}`}>
        <Icon aria-hidden />{label} {format(summary[key])}
      </span>)}
    </div>
    <table className="data-table table-fixed text-end" aria-label="每日流量明细（UTC）">
      <thead><tr>
        <th scope="col" className="text-start">日期</th>
        <th scope="col" className="down">下载</th>
        <th scope="col" className="up">上传</th>
        <th scope="col">合计</th>
      </tr></thead>
      <tbody>{days.map(day => <tr key={day.date}>
        <th scope="row" data-label="日期" className="text-start"><time dateTime={day.date}>{day.date}</time></th>
        <td data-label="下载">{format(day.down)}</td>
        <td data-label="上传">{format(day.up)}</td>
        <td data-label="合计">
          <div className="ml-auto w-full max-w-52 font-semibold">
            {format(day.down + day.up)}
            <span className="bar-track mt-1.5 h-1.5 w-full flex-row bg-surface-3" aria-hidden>
              <i className="down" style={{ width: `${100 * day.down / max}%` }} />
              <i className="up" style={{ width: `${100 * day.up / max}%` }} />
            </span>
          </div>
        </td>
      </tr>)}</tbody>
    </table>
  </>
})

export default function Traffic(_props: PageProps['traffic']) {
  const { data, error, pending, refresh } = useQuery('traffic', 30000)
  const [limit, setLimit] = useState(7)
  return <>
    <PageHeader title="流量" description="按日用量明细" actions={
      <Button variant="outline" onClick={refresh} disabled={pending} aria-busy={pending}>
        {pending ? <Spinner /> : <RefreshCw aria-hidden />}刷新
      </Button>
    } />
    {!data ? <Loading error={error} refresh={refresh} /> : <>
      <UsageOverview data={data} />
      <Card>
        <CardHeader title="每日明细" icon={CalendarDays} actions={
          <Segmented label="显示记录数" options={limits} value={limit} onChange={setLimit} />
        } />
        <UsageTable history={data.days} limit={limit} />
      </Card>
    </>}
  </>
}
