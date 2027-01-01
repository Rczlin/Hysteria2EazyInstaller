import { createElement, lazy, type ComponentType } from 'react'
import { ChartNoAxesCombined, DownloadCloud, FileText, LayoutDashboard, MonitorSmartphone, Radar, Settings2, SlidersHorizontal } from 'lucide-react'
import type { Session, Status } from '@/lib/api'
import { Callout, type Confirmation } from '@/components/shared'
import Overview from '@/pages/overview'
import Traffic from '@/pages/traffic'
import Devices from '@/pages/devices'
import Sources from '@/pages/sources'
import Config from '@/pages/config'
import Logs from '@/pages/logs'
import System from '@/pages/system'

type Operations = {
  status: { data?: Status; error: string; pending: boolean; refresh: () => void }
  confirm: (value: Confirmation) => void
}

type Panel = Operations & { user: Session; updating: (version: string) => void }

export type PageProps = {
  overview: Operations
  traffic: {}
  devices: { refreshStatus: () => void }
  sources: {}
  config: { refreshStatus: () => void; confirm: Operations['confirm']; pin?: string }
  logs: {}
  system: Panel & { signOut: (notice: string) => void; tab: 'panel' | 'backup' | 'audit'; standalone: boolean }
  install: Panel & { finish: () => void }
}

export const routes = [
  { id: 'overview', title: '概览', description: '节点状态与实时流量', group: 'node', icon: LayoutDashboard, Component: Overview },
  { id: 'traffic', title: '流量', description: '按日用量明细', group: 'node', icon: ChartNoAxesCombined, Component: Traffic },
  { id: 'devices', title: '设备', description: '设备密码与分享', group: 'node', icon: MonitorSmartphone, Component: Devices },
  { id: 'sources', title: '来源', description: '连接来源核对', group: 'node', icon: Radar, Component: Sources },
  { id: 'config', title: '配置', description: '节点连接参数', group: 'node', icon: SlidersHorizontal, Component: Config },
  { id: 'logs', title: '日志', description: '运行日志', group: 'node', icon: FileText, Component: Logs },
  { id: 'system', title: '面板', description: '面板管理', group: 'panel', icon: Settings2, Component: System },
] as const

export const installRoute = {
  id: 'install', title: '安装节点', description: '安装 Hysteria 2', icon: DownloadCloud,
  Component: lazy<ComponentType<PageProps['install']>>(() => import('@/pages/install').catch(() => ({
    default: () => createElement(Callout, { retry: () => location.reload() }, '节点安装页面加载失败，请重新加载面板。'),
  }))),
} as const

export function currentRoute(hash: string) {
  const id = hash === '#login-audit' ? 'system' : hash.slice(1)
  return routes.find(route => route.id === id) ?? routes[0]
}
