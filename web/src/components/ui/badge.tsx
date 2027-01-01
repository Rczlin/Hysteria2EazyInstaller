import type { ComponentProps, ReactNode } from 'react'
import { cn } from '@/lib/utils'

export type Tone = 'neutral' | 'accent' | 'success' | 'warning' | 'danger'

export function Badge({ tone = 'neutral', dot, className, children, ...props }:
  ComponentProps<'span'> & { tone?: Tone; dot?: boolean }) {
  return <span className={cn('badge', className)} data-tone={tone} {...props}>
    {dot && <span className="badge-dot" aria-hidden />}{children}
  </span>
}

const states = {
  running: { tone: 'success', label: '运行中' }, stopped: { tone: 'danger', label: '已停止' },
  unknown: { tone: 'warning', label: '状态未知' }, pending: { tone: 'neutral', label: '连接中' },
} as const

export function StatusPill({ state, label }: { state: keyof typeof states; label?: ReactNode }) {
  return <Badge role="status" className="status-pill" tone={states[state].tone} dot>{label ?? states[state].label}</Badge>
}
