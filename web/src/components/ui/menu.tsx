import type { ComponentProps } from 'react'
import * as Dropdown from '@radix-ui/react-dropdown-menu'
import { cn } from '@/lib/utils'

export const Menu = Dropdown.Root
export const MenuTrigger = Dropdown.Trigger

export function MenuContent({ className, ...props }: ComponentProps<typeof Dropdown.Content>) {
  return <Dropdown.Portal>
    <Dropdown.Content align="end" sideOffset={6} collisionPadding={12} loop className={cn('menu-content', className)} {...props} />
  </Dropdown.Portal>
}

export function MenuItem({ variant = 'default', className, ...props }:
  ComponentProps<typeof Dropdown.Item> & { variant?: 'default' | 'danger' }) {
  return <Dropdown.Item data-variant={variant} className={cn('menu-item', className)} {...props} />
}
