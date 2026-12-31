import * as DialogPrimitive from '@radix-ui/react-dialog'
import { X } from 'lucide-react'
import { useState, type ReactNode } from 'react'
import { Button } from './button'

export function Dialog({ title, description, children, onClose, busy = false }: {
  title: string; description: string; children: ReactNode; onClose: () => void; busy?: boolean
}) {
  const [opener] = useState(() => document.activeElement)
  return <DialogPrimitive.Root open onOpenChange={open => { if (!busy && !open) onClose() }}>
    <DialogPrimitive.Portal>
      <DialogPrimitive.Overlay className="fixed inset-0 z-40 bg-[#06172f]/45 backdrop-blur-[2px]" />
      <DialogPrimitive.Content className="dialog-window" onCloseAutoFocus={event => {
        event.preventDefault()
        if (opener instanceof HTMLElement && opener.isConnected) opener.focus()
      }}>
        <DialogPrimitive.Title className="pr-10 text-xl font-semibold">{title}</DialogPrimitive.Title>
        <DialogPrimitive.Description className="mt-2 mb-5 text-sm leading-relaxed text-muted-foreground">
          {description}
        </DialogPrimitive.Description>
        <DialogPrimitive.Close asChild>
          <Button variant="ghost" size="icon" className="absolute top-3 right-3" disabled={busy} aria-label="关闭">
            <X className="size-5" />
          </Button>
        </DialogPrimitive.Close>
        {children}
      </DialogPrimitive.Content>
    </DialogPrimitive.Portal>
  </DialogPrimitive.Root>
}
