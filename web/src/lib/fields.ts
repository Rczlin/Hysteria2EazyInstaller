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

export function validNodePassword(value: string) {
  return /^[A-Za-z0-9._~@+=-]{8,128}$/.test(value)
}

export function validDeviceName(value: string) {
  const name = value.trim()
  return !!name && [...name].length <= 32 && !/\p{Cc}/u.test(name)
}
