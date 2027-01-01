import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'

export function Switch({ checked, onChange, label, disabled, className }: {
  checked: boolean; onChange: (checked: boolean) => void; label: ReactNode; disabled?: boolean; className?: string
}) {
  return <button type="button" role="switch" aria-checked={checked} disabled={disabled}
    className={cn('switch', className)} onClick={() => onChange(!checked)}>
    <span aria-hidden />{label}
  </button>
}
