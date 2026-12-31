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

// First install and later edits use the same formats and validation rules.
export function nodeSettings(input: FormData, defaultHop = 25, reissue = false) {
  const value = (name: string) => String(input.get(name) ?? '')
  const port = value('port').trim().replace('~', '-')
  const hop = port.includes('-') ? Number(value('hop')) : defaultHop
  const sni = value('sni').trim()
  const masquerade = value('masquerade').trim().replace(/^https?:\/\//i, '').replace(/\/$/, '')
  const password = value('password')
  const bandwidth = Number(value('bandwidth'))
  function invalid(field: string, text: string) {
    return { error: { field, text } }
  }
  if (!validPort(port)) return invalid('port', '请输入 1–65535 的端口或从小到大的端口范围。')
  if (!Number.isInteger(hop) || hop < 5 || hop > 4294967295) return invalid('hop', '跳跃间隔至少为 5 秒，请输入有效整数。')
  if (!validDomain(sni)) return invalid('sni', '请输入有效的 SNI 域名，不含协议和路径。')
  if (!validMasquerade(masquerade)) return invalid('masquerade', '请输入有效的伪装站点，如 www.example.org 或 www.example.org/path。')
  if (password && !validNodePassword(password)) return invalid('password', '节点密码应为 8–128 位，仅支持英文字母、数字和 ._~@+=-')
  if (!value('bandwidth').trim() || !Number.isInteger(bandwidth) || bandwidth < 0 || bandwidth > 4294967295) {
    return invalid('bandwidth', '带宽限制应为非负整数，0 表示不限速。')
  }
  return { body: { port, hop, sni, masquerade, password, bandwidth, reissue } }
}
