import { useCallback, useEffect, useState } from 'react'

export type Session = { version: string; secure: boolean; panelPin: string }
export type Status = {
  active: boolean; enabled: boolean; since: string; version: string
  port: string; sni: string; pinSHA256: string; backup: boolean
}
export type Config = { port: string; hop: number; sni: string; masquerade: string; bandwidth: number }
export type Rates = { up: number; down: number }
export type Point = Rates & { time: number }
export type Traffic = {
  available: boolean; online: number; today: number; month: number; total: number
  live: Point[]; days: (Rates & { date: string })[]
} & Rates
export type Service = 'start' | 'stop' | 'restart' | 'backup' | 'restore' | 'update-core' | 'update-panel'
type ReadAPI = {
  session: Session; status: Status; config: Config; traffic: Traffic; logs: { text: string }
  share: Record<'url' | 'official' | 'yaml' | 'json' | 'clash' | 'pinSHA256', string>
}
type WriteAPI = {
  login: { password: string }; logout: Record<string, never>; password: { current: string; password: string }
  config: Config & { password: string; reissue: boolean }
  service: { action: Service }; diagnose: Record<string, never>
}

export class ApiError extends Error {
  status: number
  constructor(message: string, status: number) {
    super(message)
    this.status = status
  }
}

async function request<T>(op: string, body?: object, signal?: AbortSignal): Promise<T> {
  const controller = new AbortController()
  const abort = () => controller.abort()
  const deadline = window.setTimeout(abort, op === 'service' ? 400_000 : body ? 180_000 : op === 'share' ? 50_000 : 15_000)
  signal?.addEventListener('abort', abort)
  let response: Response
  let data
  try {
    response = await fetch(`/api/${op}`, {
      method: body ? 'POST' : 'GET',
      headers: body ? { 'X-HY2': '1', 'Content-Type': 'application/json' } : { 'X-HY2': '1' },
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
    const reason = response.status === 429 ? '请求过于频繁，请稍后再试。' : data?.error
    throw new ApiError(reason || `请求失败（HTTP ${response.status}）`, response.status)
  }
  if (!data) throw new ApiError('未收到有效数据，请刷新后确认结果。', response.status)
  return data
}

export function post<K extends keyof WriteAPI>(op: K, body: WriteAPI[K]) {
  return request<K extends 'diagnose' ? { text: string } : object>(op, body)
}

export function session(signal?: AbortSignal) {
  return request<Session>('session', undefined, signal)
}

export function message(error: unknown) {
  return error instanceof Error ? error.message : '操作失败，请重试。'
}

export function useQuery<K extends keyof ReadAPI>(op: K, interval = 0) {
  const [revision, setRevision] = useState(0)
  const [data, setData] = useState<ReadAPI[K]>()
  const [error, setError] = useState('')
  const [pending, setPending] = useState(true)
  const refresh = useCallback(() => setRevision(value => value + 1), [])

  useEffect(() => {
    const controller = new AbortController()
    const { signal } = controller
    async function load() {
      setPending(true)
      try {
        const result = await request<ReadAPI[K]>(op, undefined, signal)
        if (!signal.aborted) {
          setData(result)
          setError('')
        }
      } catch (e) {
        if (!signal.aborted) {
          setData(undefined)
          setError(message(e))
        }
      } finally {
        if (!signal.aborted) setPending(false)
      }
    }
    void load()
    return () => controller.abort()
  }, [op, revision])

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
