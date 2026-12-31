import * as DialogPrimitive from '@radix-ui/react-dialog'
import { X } from 'lucide-react'
import { useState, type ReactNode } from 'react'
import { Button } from './button'

export function Dialog({ title, description, children, onClose, busy = false, returnFocus }: {
  title: string; description: string; children: ReactNode; onClose: () => void; busy?: boolean; returnFocus?: HTMLElement
}) {
  const [opener] = useState(() => returnFocus ?? document.activeElement)
  return <DialogPrimitive.Root open onOpenChange={open => { if (!busy && !open) onClose() }}>
    <DialogPrimitive.Portal>
      <DialogPrimitive.Overlay className="fixed inset-0 z-40 bg-[#06172f]/45 backdrop-blur-[2px]" />
      <DialogPrimitive.Content className="dialog-window" onCloseAutoFocus={event => {
        event.preventDefault()
        if (opener instanceof HTMLElement && opener.isConnected) opener.focus()
      }}>
        <div className="dialog-heading">
          <DialogPrimitive.Title className="text-xl font-semibold">{title}</DialogPrimitive.Title>
          <DialogPrimitive.Close asChild>
            <Button variant="ghost" size="icon" className="-mr-2 size-11" disabled={busy} aria-label="关闭">
              <X className="size-5" />
            </Button>
          </DialogPrimitive.Close>
        </div>
        <DialogPrimitive.Description className="mb-5 text-sm leading-relaxed text-muted-foreground">
          {description}
        </DialogPrimitive.Description>
        {children}
      </DialogPrimitive.Content>
    </DialogPrimitive.Portal>
  </DialogPrimitive.Root>
}
