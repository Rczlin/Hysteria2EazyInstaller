import { AlertTriangle, Monitor, ShieldCheck } from 'lucide-react'

// The URL describes the browser-facing connection, including behind a TLS proxy.
export function panelConnection({ protocol, hostname }: Pick<Location, 'protocol' | 'hostname'> = location) {
  if (protocol === 'https:') return { label: 'HTTPS', icon: ShieldCheck, exposed: false }
  if (['localhost', '127.0.0.1', '[::1]'].includes(hostname)) return { label: '本地 HTTP', icon: Monitor, exposed: false }
  return { label: '明文 HTTP', icon: AlertTriangle, exposed: true }
}
