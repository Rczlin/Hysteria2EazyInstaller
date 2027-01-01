type Guard = (nextHash: string, proceed: () => void) => boolean

let guard: Guard | undefined

// Returning true blocks the transition. An asynchronous confirmation can call
// proceed later, without asking the same guard a second time.
export function registerGuard(fn: Guard) {
  guard = fn
  return () => { if (guard === fn) guard = undefined }
}

export function watchNavigation(onChange: (hash: string) => void) {
  let current = location.hash
  let position: number = history.state?.hy2Index ?? 0
  let approved: number | undefined
  history.replaceState({ ...history.state, hy2Index: position }, '')

  function click(event: MouseEvent) {
    if (!guard || event.defaultPrevented || event.button || event.metaKey || event.shiftKey || event.ctrlKey || event.altKey) return
    const link = event.target instanceof Element && event.target.closest<HTMLAnchorElement>('a[href^="#"]')
    if (!link || link.target || link.hasAttribute('download') || link.hash === current || link.hash === '#content') return
    event.preventDefault()
    const next = link.hash
    const proceed = () => {
      history.pushState({ hy2Index: ++position }, '', next)
      current = next
      onChange(next)
    }
    if (!guard(next, proceed)) proceed()
  }

  function popState(event: PopStateEvent) {
    // Two distinct entries can have the same hash. Only those traversals lack
    // a hashchange; let hashChange handle all actual route changes once.
    if (location.hash === current && event.state?.hy2Index != null) position = event.state.hy2Index
  }

  function hashChange() {
    const next = location.hash
    if (current === next) return
    const index: number | undefined = history.state?.hy2Index
    // A different hash cannot occupy the same entry. Never pass 0 to go(),
    // which would reload the document and discard the unsaved form.
    const target = index == null || index === position ? position + 1 : index
    if (index !== target) history.replaceState({ ...history.state, hy2Index: target }, '')
    // History traversal and manual edits arrive after the address has changed.
    // Go back to the original entry while the dialog is open; overwriting the
    // destination would silently discard it, even if the user cancels.
    if (approved !== target && guard?.(next, () => {
      approved = target
      history.go(target - position)
    })) {
      history.go(position - target)
      return
    }
    approved = undefined
    current = next
    position = target
    onChange(next)
  }
  document.addEventListener('click', click)
  window.addEventListener('popstate', popState)
  window.addEventListener('hashchange', hashChange)
  return () => {
    document.removeEventListener('click', click)
    window.removeEventListener('popstate', popState)
    window.removeEventListener('hashchange', hashChange)
  }
}
