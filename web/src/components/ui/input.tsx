import type { ComponentProps } from 'react'
import { cn } from '@/lib/utils'

export function Input({ className, ...props }: ComponentProps<'input'>) {
  return <input data-slot="input" className={cn(
    'h-11 w-full min-w-0 rounded-lg border border-input bg-card px-3 text-base font-normal transition-colors placeholder:text-muted-foreground disabled:cursor-not-allowed disabled:bg-muted disabled:opacity-65 aria-invalid:border-destructive md:text-sm',
    className,
  )} {...props} />
}
