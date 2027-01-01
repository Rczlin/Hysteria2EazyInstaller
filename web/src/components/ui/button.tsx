import type { ComponentProps } from 'react'
import { cva, type VariantProps } from 'class-variance-authority'
import { cn } from '@/lib/utils'

const buttonVariants = cva(
  'inline-flex max-w-full items-center justify-center gap-2 rounded-(--radius-control) text-sm font-semibold transition-colors disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none',
  {
    variants: {
      variant: {
        default: 'bg-accent text-accent-fg hover:bg-accent/90',
        destructive: 'bg-danger text-accent-fg hover:bg-danger/90',
        outline: 'border border-border-strong bg-surface hover:bg-surface-2 data-[state=open]:bg-surface-2',
        secondary: 'bg-accent-soft text-accent hover:bg-accent/20',
        ghost: 'text-fg-muted hover:bg-surface-2 hover:text-fg',
        link: 'text-accent hover:underline underline-offset-4',
      },
      size: {
        default: 'h-9 min-h-fit px-3.5 py-1',
        sm: 'h-8 min-h-fit gap-1.5 px-2.5 py-1 text-[13px]',
        icon: 'size-9 shrink-0',
      },
    },
    defaultVariants: { variant: 'default', size: 'default' },
  },
)

export function Button({ className, variant, size, type = 'button', ...props }:
  ComponentProps<'button'> & VariantProps<typeof buttonVariants>) {
  return <button data-slot="button" data-size={size} type={type} className={cn(buttonVariants({ variant, size, className }))} {...props} />
}
