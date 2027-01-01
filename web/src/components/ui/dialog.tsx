import * as DialogPrimitive from '@radix-ui/react-dialog'
import { X } from 'lucide-react'
import { useState, type ReactNode } from 'react'
import { Button } from './button'

export function Dialog({ title, description, children, onClose, busy = false, returnFocus, onEscapeKeyDown }: {
  title: string; description: string; children: ReactNode; onClose: () => void; busy?: boolean; returnFocus?: HTMLElement
  onEscapeKeyDown?: (event: KeyboardEvent) => void
}) {
  const [opener] = useState(() => ({ target: returnFocus ?? document.activeElement, hash: location.hash }))
  return <DialogPrimitive.Root open onOpenChange={open => { if (!busy && !open) onClose() }}>
    <DialogPrimitive.Portal>
      <DialogPrimitive.Overlay className="fixed inset-0 z-40 bg-term-bg/65" />
      <DialogPrimitive.Content className="dialog-window" aria-busy={busy} onEscapeKeyDown={onEscapeKeyDown} onCloseAutoFocus={event => {
        event.preventDefault()
        const target = opener.hash === location.hash ? opener.target : document.getElementById('content')
        if (target instanceof HTMLElement && target.isConnected) target.focus()
      }}>
        <div className="dialog-heading">
          <DialogPrimitive.Title className="text-lg">{title}</DialogPrimitive.Title>
          <DialogPrimitive.Close asChild>
            <Button variant="ghost" size="icon" className="-mr-2 size-11" disabled={busy} aria-label="关闭">
              <X />
            </Button>
          </DialogPrimitive.Close>
        </div>
        <DialogPrimitive.Description className="mb-4 leading-relaxed text-fg-muted">
          {description}
        </DialogPrimitive.Description>
        {children}
      </DialogPrimitive.Content>
    </DialogPrimitive.Portal>
  </DialogPrimitive.Root>
}
