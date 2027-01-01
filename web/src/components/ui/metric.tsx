import type { ComponentProps, ReactNode } from 'react'
import type { Tone } from './badge'
import { cn } from '@/lib/utils'

type ValueTone = Tone | 'down' | 'up'

export function Metric({ label, value, unit, hint, tone = 'neutral', size = 'md', className }: {
  label: ReactNode; value: ReactNode; unit?: ReactNode; hint?: ReactNode; tone?: ValueTone; size?: 'lg' | 'md'; className?: string
}) {
  return <dl className={cn('metric', className)} data-size={size}>
    <dt>{label}</dt>
    <dd><span data-tone={tone}>{value}</span>{unit && <small>{unit}</small>}{hint != null && <div className="metric-hint">{hint}</div>}</dd>
  </dl>
}

export function DataList({ items, className, ...props }: ComponentProps<'dl'> & {
  items: readonly { label: string; value: ReactNode; mono?: boolean; tone?: ValueTone }[]
}) {
  return <dl className={cn('data-list', className)} {...props}>
    {items.map(({ label, value, mono, tone }) => <div key={label}>
      <dt>{label}</dt><dd className={mono ? 'font-mono' : undefined} data-tone={tone}>{value}</dd>
    </div>)}
  </dl>
}
