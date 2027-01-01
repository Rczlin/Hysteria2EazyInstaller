import type { ComponentProps } from 'react'
import { cn } from '@/lib/utils'
import { Card } from './card'

export function Skeleton({ className, ...props }: ComponentProps<'div'>) {
  return <div aria-hidden className={cn('h-4 animate-pulse rounded-(--radius-badge) bg-surface-2', className)} {...props} />
}

export function CardSkeleton({ className }: { className?: string }) {
  return <Card role="status" className={className}>
    <span className="sr-only">正在加载…</span>
    <Skeleton className="h-5 w-1/3" />
    <Skeleton />
    <Skeleton className="w-2/3" />
  </Card>
}
