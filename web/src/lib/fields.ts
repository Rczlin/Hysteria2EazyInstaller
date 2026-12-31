export function validPort(value: string) {
  const parts = /^([1-9]\d{0,4})(?:-([1-9]\d{0,4}))?$/.exec(value)
  if (!parts) return false
  const [, start, end] = parts
  return Number(start) <= 65535 && (!end || (Number(end) > Number(start) && Number(end) <= 65535))
}

export function validDomain(value: string) {
  return value.length <= 253 && value.split('.').every(label =>
    /^[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?$/.test(label))
}

export function validMasquerade(value: string) {
  if (!value) return true
  const parts = /^([^:/]+)(?::(\d{1,5}))?(?:\/[a-zA-Z0-9._~/%-]*)?$/.exec(value)
  return !!parts && validDomain(parts[1]) && (!parts[2] || validPort(parts[2]))
}

export function validPanelPassword(value: string) {
  const length = new TextEncoder().encode(value).length
  return length >= 12 && length <= 128
}
