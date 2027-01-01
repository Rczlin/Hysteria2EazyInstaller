import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'

export function Segmented<T extends string | number | boolean>({ label, options, value, onChange, className }: {
  label: string
  options: readonly { value: T; label: ReactNode; badge?: ReactNode; title?: string; disabled?: boolean }[]
  value: T
  onChange: (value: T) => void
  className?: string
}) {
  return <div role="group" aria-label={label} className={cn('segmented', className)}>
    {options.map(option => <button type="button" key={String(option.value)} disabled={option.disabled} title={option.title}
      aria-pressed={option.value === value} onClick={() => onChange(option.value)}>
      {option.label}{option.badge != null && <span className="segment-count">{option.badge}</span>}
    </button>)}
  </div>
}
