import type { ComponentProps, ReactNode, Ref } from 'react'
import type { LucideIcon } from 'lucide-react'
import { cn } from '@/lib/utils'

export function PageHeader({ title, description, actions, className, ref }: {
  title: ReactNode; description?: ReactNode; actions?: ReactNode; className?: string; ref?: Ref<HTMLHeadingElement>
}) {
  return <header className={cn('page-header', className)}>
    <div className="min-w-0">
      <h1 ref={ref} tabIndex={ref ? -1 : undefined}>{title}</h1>
      {description && <div className="mt-1 text-fg-muted">{description}</div>}
    </div>
    {actions && <div className="header-actions">{actions}</div>}
  </header>
}

export function Toolbar({ className, ...props }: ComponentProps<'div'>) {
  return <div className={cn('toolbar', className)} {...props} />
}

export function EmptyState({ icon: Icon, title, description, action, className }: {
  icon?: LucideIcon; title: ReactNode; description?: ReactNode; action?: ReactNode; className?: string
}) {
  return <div className={cn('empty-state', className)}>
    {Icon && <Icon aria-hidden />}
    <div role="status">
      <p className="font-medium text-fg">{title}</p>
      {description && <div className="mt-1">{description}</div>}
    </div>
    {action}
  </div>
}
