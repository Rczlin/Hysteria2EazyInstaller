import { useCallback, useEffect, useLayoutEffect, useState } from 'react'
import type { ClusterAction, ClusterStatus } from './cluster'
import type { Updates } from './updates'

export type Session = { version: string; secure: boolean; panelPin: string; cluster?: boolean }
export type Status = {
  installed?: boolean; installing?: boolean; installBlocked?: boolean
  active: boolean; enabled: boolean; since: string; version: string; serverTime?: number
  port: string; sni: string; pinSHA256: string; backup: boolean
}
export type Config = { port: string; hop: number; sni: string; masquerade: string; bandwidth: number; managed: boolean }
export type Rates = { up: number; down: number }
export type Point = Rates & { time: number }
export type Device = { id: string; name: string; enabled: boolean; usage: Rates & { online: number | null } }
export type DeviceAction =
  | { action: 'enable' }
  | { action: 'create'; name: string }
  | { action: 'rotate'; id: string; password?: string }
  | { action: 'disable' | 'resume' | 'delete'; id: string }
export type SourceEvent = { ip: string; port: number; time: number; local: boolean; device?: string }
export type Sources = { events: SourceEvent[]; known: string[]; now: number; truncated: boolean; skipped: number }
export type LoginEvent = {
  time: number; ip: string; result: 'success' | 'failed' | 'limited' | 'error'
  browser: string; os: string; secure: boolean; count: number
}
export type LoginAudit = { now: number; days: number; events: LoginEvent[]; truncated: boolean; degraded: boolean }
export type Traffic = {
  now: number
  available: boolean; online: number; today: number; month: number; total: number
  serverTime?: number
  live: Point[]; days: (Rates & { date: string })[]
} & Rates
export type TrafficRange = { start: number; end: number }
export type HistoryPage = {
  now: number; points: Point[]; step: number; domains: string[]; more: boolean; domainsAvailable: boolean
}
export type Service = 'start' | 'stop' | 'restart' | 'backup' | 'restore' | 'update-core'
type ReadAPI = {
  cluster: ClusterStatus
  devices: { managed: boolean; devices: Device[] }
  sources: Sources
  'login-audit': LoginAudit
  session: Session; status: Status; config: Config; traffic: Traffic; logs: { text: string }
  share: Record<'url' | 'official' | 'yaml' | 'json' | 'clash' | 'pinSHA256', string>
}
type NodeInput = Omit<Config, 'managed'> & { password: string; reissue: boolean }
type WriteAPI = {
  install: NodeInput
  device: DeviceAction
  source: { ip: string; known: boolean }
  login: { password: string }; logout: Record<string, never>; password: { current: string; password: string }
  config: NodeInput
  service: { action: Service } | { action: 'update-panel'; version: string }; diagnose: Record<string, never>
}

export class ApiError extends Error {
  status: number
  constructor(message: string, status: number) {
    super(message)
    this.status = status
  }
}

// A node switch loads a new document. Keep pending actions bound to this one.
const nodeParam = typeof window === 'undefined' ? null : new URLSearchParams(window.location?.search).get('node')
const pageNode = nodeParam && /^[1-9]\d*$/.test(nodeParam) ? nodeParam : undefined
const nodeOperations: Record<string, true> = {
  status: true, config: true, traffic: true, 'traffic-history': true, logs: true, share: true,
  devices: true, 'device-share': true, sources: true, source: true, device: true, install: true, diagnose: true,
}

async function request<T>(op: string, body?: object, signal?: AbortSignal, node = pageNode): Promise<T> {
  const headers: Record<string, string> = { 'X-HY2': '1' }
  if (body) headers['Content-Type'] = 'application/json'
  const nodeServiceAction = op === 'service' && body && 'action' in body && body.action !== 'update-panel'
  if (node && (nodeServiceAction || nodeOperations[op] === true)) headers['X-HY2-Node'] = node
  const controller = new AbortController()
  const abort = () => controller.abort()
  const duration = op === 'service' || op === 'install' ? 400_000 : body ? 180_000
    : op === 'share' ? 50_000 : op === 'updates' ? 40_000 : 15_000
  const deadline = window.setTimeout(abort, duration)
  signal?.addEventListener('abort', abort)
  let response: Response
  let data
  try {
    response = await fetch(`/api/${op}`, {
      method: body ? 'POST' : 'GET',
      headers,
      body: body ? JSON.stringify(body) : undefined,
      cache: 'no-store', redirect: 'error', credentials: 'same-origin',
      signal: controller.signal,
    })
    data = await response.json().catch(() => null)
  } catch {
    throw new ApiError(controller.signal.aborted ? '请求超时，请刷新后确认结果。' : '无法连接面板，请检查网络和面板服务。', 0)
  } finally {
    window.clearTimeout(deadline)
    signal?.removeEventListener('abort', abort)
  }
  if (response.status === 401 && op !== 'login' && op !== 'session' && !signal?.aborted) {
    window.dispatchEvent(new Event('hy2:expired'))
  }
  if (!response.ok) {
    if (response.status === 401 && op === 'login') throw new ApiError('面板密码错误，请重新输入。', 401)
    if (response.status === 401 && op === 'session') {
      throw new ApiError('登录会话未生效，请检查浏览器是否允许 Cookie，以及反向代理是否正确转发 Cookie。', 401)
    }
    const reason = data?.error || (response.status === 429 ? '请求过于频繁，请稍后再试。' : '')
    throw new ApiError(reason || `请求失败（HTTP ${response.status}）`, response.status)
  }
  if (!data) throw new ApiError('未收到有效数据，请刷新后确认结果。', response.status)
  if (op === 'traffic' || op === 'status') {
    // Use the server clock for uptime and UTC day boundaries, including idle nodes.
    const serverTime = Date.parse(response.headers.get('Date') ?? '')
    if (Number.isFinite(serverTime)) data.serverTime = serverTime
  }
  return data
}

// Dialogs can live outside the inert node shell. Check the document's current
// selection at submission time, even for confirmations opened before a poll.
let nodeWriteError = ''
export function useNodeWriteGuard(error: string) {
  useLayoutEffect(() => {
    nodeWriteError = error
    return () => { nodeWriteError = '' }
  }, [error])
}

export function post<K extends keyof WriteAPI>(op: K, body: WriteAPI[K]) {
  if (nodeWriteError && op !== 'logout' && op !== 'login') return Promise.reject(new Error(nodeWriteError))
  return request<K extends 'diagnose' ? { text: string } : K extends 'device' ? { id?: string; kick?: boolean } : object>(op, body)
}

export function session(signal?: AbortSignal) {
  return request<Session>('session', undefined, signal)
}

export function checkUpdates() {
  return request<Updates>('updates')
}

type ClusterSetupAction =
  | { action: 'create'; name: string; addr: string }
  | { action: 'join'; name: string; addr: string | null; ticket: string }
  | { action: 'recover' }

function getClusterSetup(signal: AbortSignal) {
  return request<{ name: string; addr: string; directAddr: string; proxyAddr: string; pending: boolean }>('cluster-setup', undefined, signal)
}

export function useClusterSetup() {
  return useData(getClusterSetup, 0)
}

export function probeCluster(addr: string): Promise<{ ok: boolean }> {
  return request('cluster-probe', { addr })
}

export function setupCluster(data: ClusterSetupAction) {
  return request<{ id: string }>('cluster-setup', data)
}

export function clusterAction(data: ClusterAction): Promise<{ ticket?: string; expires?: number }> {
  return request('cluster', data)
}

export function nodeService(id: string, action: Service): Promise<object> {
  return request('service', { action }, undefined, id)
}

export function useHistory(range: TrafficRange, live: boolean, after: string) {
  const { start, end } = range
  const span = end - start
  // A moving live window must not cancel a slow request on every traffic tick.
  const until = live ? undefined : end
  const fetchData = useCallback(async (signal: AbortSignal) => {
    const body = until === undefined ? { live: span } : { start: until - span, end: until, after }
    const page = await request<HistoryPage>('traffic-history', body, signal)
    const end = until ?? page.now
    return { start: end - span, end, page, after, live }
  }, [until, span, after, live])
  const state = useData(fetchData, live ? 5000 : 0, live ? 0 : 150)
  const data = state.data
  const current = data && data.live === live && data.after === after && data.end - data.start === span
    && (live || data.end === end)
  return { ...state, current: !!current }
}

export function message(error: unknown) {
  return error instanceof Error ? error.message : '操作失败，请重试。'
}

export function useQuery<K extends keyof ReadAPI>(op: K, interval = 0) {
  const fetchData = useCallback((signal: AbortSignal) => request<ReadAPI[K]>(op, undefined, signal), [op])
  return useData(fetchData, interval, 0, op === 'cluster')
}

export function useShare(id?: string) {
  const fetchData = useCallback((signal: AbortSignal) => id
    ? request<ReadAPI['share']>('device-share', { id }, signal)
    : request<ReadAPI['share']>('share', undefined, signal), [id])
  return useData(fetchData, 0)
}

export type QueryState<T> = { data: T | undefined; error: string; pending: boolean; refresh: () => void }

function useData<T>(fetchData: (signal: AbortSignal) => Promise<T>, interval: number, debounce = 0, retainOnError = false): QueryState<T> {
  const [revision, setRevision] = useState(0)
  const [data, setData] = useState<T>()
  const [error, setError] = useState('')
  const [pending, setPending] = useState(true)
  const refresh = useCallback(() => setRevision(value => value + 1), [])

  useEffect(() => {
    const controller = new AbortController()
    const { signal } = controller
    async function load() {
      setPending(true)
      try {
        const result = await fetchData(signal)
        if (!signal.aborted) {
          setData(result)
          setError('')
        }
      } catch (e) {
        if (!signal.aborted) {
          if (!retainOnError) setData(undefined)
          setError(message(e))
        }
      } finally {
        if (!signal.aborted) setPending(false)
      }
    }
    if (debounce) {
      setPending(true)
      setError('')
      const timer = window.setTimeout(load, debounce)
      return () => { window.clearTimeout(timer); controller.abort() }
    }
    void load()
    return () => controller.abort()
  }, [fetchData, revision, debounce, retainOnError])

  useEffect(() => {
    if (pending || !interval) return
    const timer = document.hidden ? undefined : window.setTimeout(refresh, interval)
    function onVisibility() {
      if (document.hidden) window.clearTimeout(timer)
      else refresh()
    }
    document.addEventListener('visibilitychange', onVisibility)
    return () => {
      window.clearTimeout(timer)
      document.removeEventListener('visibilitychange', onVisibility)
    }
  }, [interval, pending, refresh])
  return { data, error, pending, refresh }
}

export function useAction() {
  const [pending, setPending] = useState(false)
  const [error, setError] = useState('')
  async function run(action: () => Promise<void>) {
    if (pending) return
    setError('')
    setPending(true)
    try {
      await action()
    } catch (e) {
      setError(message(e))
    } finally {
      setPending(false)
    }
  }
  return { run, error, pending }
}
