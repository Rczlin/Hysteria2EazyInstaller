export type Updates = {
  current: string
  latest: string
  main: string | null
  available: boolean
  building: boolean
}

const revision = /^[a-f0-9]{12}$/

export function updateTarget(result: Updates, current: string) {
  if (!result.current || typeof result.latest !== 'string' || !revision.test(result.latest) || result.current !== current) {
    throw new Error('版本信息有变化或不完整，请刷新面板后重新检查。')
  }
  return result.available === true && result.latest !== current && result.main !== current ? result.latest : undefined
}

const key = 'hy2-update-version'

// Keep only the selected revision across a reload and a new login in this tab.
export function rememberUpdate(target: string) {
  try { sessionStorage.setItem(key, target) } catch { /* Private mode can disable storage. */ }
}

export function consumeUpdate() {
  try {
    const target = sessionStorage.getItem(key)
    sessionStorage.removeItem(key)
    if (target && revision.test(target)) return target
  } catch { /* The current revision is also visible under panel management. */ }
}
