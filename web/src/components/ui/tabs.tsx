import type { KeyboardEvent, ReactNode } from 'react'
import { cn } from '@/lib/utils'

type TabItem<T> = { value: T; label: ReactNode; panelId?: string; href?: string }

export function Tabs<T extends string | number>({ items, value, onChange, label = '页面标签', className }: {
  items: readonly TabItem<T>[]
  value: T
  onChange: (value: T) => void
  label?: string
  className?: string
}) {
  // Activation follows focus: clicking the target runs its onClick, and for a
  // link it also navigates, so the address and the visible tab never diverge.
  function move(event: KeyboardEvent<HTMLElement>, index: number) {
    let next: number
    switch (event.key) {
      case 'ArrowRight': next = (index + 1) % items.length; break
      case 'ArrowLeft': next = (index + items.length - 1) % items.length; break
      case 'Home': next = 0; break
      case 'End': next = items.length - 1; break
      case ' ': event.preventDefault(); event.currentTarget.click(); return
      default: return
    }
    event.preventDefault()
    const target = event.currentTarget.parentElement?.querySelectorAll<HTMLElement>('[role="tab"]')[next]
    target?.focus()
    target?.click()
  }

  return <div role="tablist" aria-label={label} className={cn('tabs', className)}>
    {items.map((item, index) => {
      // An item with href stays a real link (middle-click, copy address, the
      // navigation guard's click interception) while keeping the tab pattern.
      const tab = {
        role: 'tab', 'aria-selected': item.value === value,
        id: item.panelId && `tab-${item.panelId}`, 'aria-controls': item.panelId,
        tabIndex: item.value === value ? 0 : -1,
        onKeyDown: (event: KeyboardEvent<HTMLElement>) => move(event, index),
        onClick: () => onChange(item.value),
      }
      return item.href
        ? <a key={item.value} {...tab} href={item.href}>{item.label}</a>
        : <button key={item.value} {...tab} type="button">{item.label}</button>
    })}
  </div>
}
