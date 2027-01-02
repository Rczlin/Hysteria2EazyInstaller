import type { Status, Traffic } from './api'

export type ClusterNode = {
  id: string; name: string; group: string; addr: string | null
  connected: boolean; lastSeen: number | null; status: Status | null; traffic: Traffic | null
}
export type ClusterStatus = { id: string; leader: string | null; auto: boolean; nodes: ClusterNode[] }
export type MemberReport = ClusterNode & { live: Traffic | null; usage: Traffic | null }
export type ClusterSummary = {
  nodes: MemberReport[]; connected: number; voters: number; onlineVoters: number; now: number
  live: { count: number; down: number; up: number; online: number }
  usage: { count: number; today: number; month: number; total: number }
}
export type ClusterAction =
  | { action: 'invite' }
  | { action: 'auto'; enabled: boolean }
  | { action: 'remove' | 'transfer'; id: string }
  | { action: 'edit'; id: string; name: string; group: string }

// Reports are absolute snapshots. A fresh heartbeat can accompany an older sampler result.
const reportWindow = 30

export function summarizeCluster(cluster: ClusterStatus): ClusterSummary {
  const latest = new Map<string, ClusterNode>()
  for (const node of cluster.nodes) {
    const previous = latest.get(node.id)
    if (!previous || (node.lastSeen ?? 0) >= (previous.lastSeen ?? 0)) latest.set(node.id, node)
  }
  // Compare clocks on the servers, not the browser's wall clock.
  const now = latest.get(cluster.id)?.lastSeen ?? 0
  const live = { count: 0, down: 0, up: 0, online: 0 }
  const usage = { count: 0, today: 0, month: 0, total: 0 }
  let connected = 0, voters = 0, onlineVoters = 0
  const nodes = Array.from(latest.values(), node => {
    const { traffic, status, lastSeen } = node
    const reachable = node.connected && lastSeen !== null && Math.abs(now - lastSeen) <= reportWindow
    if (reachable) connected++
    if (node.addr !== null) {
      voters++
      if (reachable) onlineVoters++
    }
    const fresh = reachable && traffic !== null && Math.abs(now - traffic.now) <= reportWindow
    const hasLive = fresh && traffic.available && !!status?.active
    const hasUsage = fresh && Math.floor(traffic.now / 86400) === Math.floor(now / 86400)
      && (traffic.available || traffic.total > 0 || traffic.days.length > 0)
    if (hasLive) {
      live.count++
      live.down += traffic.down
      live.up += traffic.up
      live.online += traffic.online
    }
    if (hasUsage) {
      usage.count++
      usage.today += traffic.today
      usage.month += traffic.month
      usage.total += traffic.total
    }
    return { ...node, connected: reachable, live: hasLive ? traffic : null, usage: hasUsage ? traffic : null }
  })
  return { nodes, connected, voters, onlineVoters, live, usage, now }
}

function label(value: string) {
  const text = value.trim()
  if (/[\p{Cc}\p{Cs}\p{Zl}\p{Zp}\p{Bidi_Control}]/u.test(value) || new TextEncoder().encode(text).length > 64) {
    throw new Error('名称和分组各限 64 字节，不能包含控制字符或换行。')
  }
  return text
}

export function memberLabels(name: string, group: string) {
  name = label(name)
  if (!name) throw new Error('请输入节点名称。')
  return { name, group: label(group) }
}

export function candidateAddress(value: string) {
  const error = '请输入独立的 HTTPS 域名（如 https://hk.example.com）或直连地址（如 10.0.0.2:9443、[fd00::2]:9443）。'
  // Validate the raw authority: URL would silently normalize whitespace, escapes and dot paths.
  const proxy = /^https:\/\/([a-z0-9.-]{1,253})(?::(\d{1,5}))?\/?$/i.exec(value)
  if (proxy) {
    const host = proxy[1].toLowerCase()
    const port = Number(proxy[2] ?? 443)
    const labels = host.split('.')
    const tld = labels[labels.length - 1]
    if (port < 1 || port > 65535 || labels.length < 2 || !/[a-z]/.test(tld) || /^0x[0-9a-f]*$/.test(tld)
      || labels.some(label => !/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label))) throw new Error(error)
    return `https://${host}${port === 443 ? '' : `:${port}`}`
  }
  const parts = /^(\d{1,3}(?:\.\d{1,3}){3}|\[[\da-fA-F:.]+\]):([1-9]\d{0,4})$/.exec(value)
  if (!parts || Number(parts[2]) > 65535) throw new Error(error)
  const host = parts[1]
  if (host.startsWith('[')) {
    // The URL parser validates bracketed IPv6, including compressed addresses.
    if (!URL.canParse(`https://${host}`) || new URL(`https://${host}`).hostname === '[::]') throw new Error(error)
  } else if (host === '0.0.0.0' || host.split('.').some(part => Number(part) > 255 || String(Number(part)) !== part)) {
    throw new Error(error)
  }
  return value
}

function quote(value: string) {
  return "'" + value.replaceAll("'", "'\\''") + "'"
}

export function joinCommand(name: string, addr: string | null, ticket: string) {
  const node = memberLabels(name, '')
  const address = addr === null ? '' : ` ${quote(candidateAddress(addr))}`
  if (!/^[a-zA-Z0-9._~-]+={0,2}$/.test(ticket)) throw new Error('邀请凭据无效，请重新生成。')
  return `bash <(curl -fsSL https://raw.githubusercontent.com/Rczlin/Hysteria2EazyInstaller/main/Hy2Installer.sh) cluster join ${quote(node.name)}${address} <<< ${quote(ticket)}`
}
