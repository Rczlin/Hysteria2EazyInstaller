import type { ComponentProps, ReactNode } from 'react'
import type { LucideIcon } from 'lucide-react'
import { cn } from '@/lib/utils'

export function Card({ className, ...props }: ComponentProps<'section'>) {
  return <section className={cn('card', className)} {...props} />
}

export function CardHeader({ title, description, icon: Icon, actions, className }: {
  title: ReactNode; description?: ReactNode; icon?: LucideIcon; actions?: ReactNode; className?: string
}) {
  return <header className={cn('card-header', className)}>
    <div className="min-w-0">
      <h2>{Icon && <Icon aria-hidden />}{title}</h2>
      {description && <div className="mt-1 text-fg-muted">{description}</div>}
    </div>
    {actions && <div className="header-actions">{actions}</div>}
  </header>
}

export function CardBody({ className, ...props }: ComponentProps<'div'>) {
  return <div className={cn('min-w-0', className)} {...props} />
}

export function CardFooter({ className, ...props }: ComponentProps<'footer'>) {
  return <footer className={cn('card-footer', className)} {...props} />
}
