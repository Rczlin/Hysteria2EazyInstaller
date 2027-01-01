import type { ComponentProps } from 'react'
import { cn } from '@/lib/utils'

export function Input({ className, ...props }: ComponentProps<'input'>) {
  return <input data-slot="input" className={cn(
    'h-10 w-full min-w-0 rounded-(--radius-control) border border-border-strong bg-surface px-3 font-normal transition-colors placeholder:text-fg-subtle disabled:cursor-not-allowed disabled:bg-surface-2 disabled:opacity-65 aria-invalid:border-danger aria-invalid:outline-danger',
    className,
  )} {...props} />
}
