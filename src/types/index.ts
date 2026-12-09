export interface Distro {
  name: string
  state: 'Running' | 'Stopped' | string
  wsl_version: string
  is_default: boolean
}

export interface HealthReport {
  distro_installed: boolean
  docker_installed: boolean
  engine_running: boolean
  user_in_group: boolean
  tcp_ready: boolean
  docker_version: string
  api_online: boolean
}

/** 单个组件（Docker / WSL）的版本检查结果 */
export interface ComponentVersion {
  key: string
  name: string
  installed: string
  installed_normalized: string
  latest: string | null
  /** true=需要更新, false=已是最新, null=无法判断 */
  update_available: boolean | null
  source: string
  check_error: string | null
}

export interface VersionsReport {
  checked_at: string
  docker: ComponentVersion
  wsl: ComponentVersion
  any_update: boolean
  any_check_failed: boolean
}

export interface Container {
  id: string
  name: string
  image: string
  state: string
  status: string
  ports: string
  created: number
  compose_project: string | null
}

export interface ImageInfo {
  id: string
  name: string
  size: number
  size_text: string
  created: number
  containers: number
}

export interface EngineInfo {
  server_version: string
  api_version: string
  operating_system: string
  kernel_version: string
  ncpu: number
  mem_total: number
  driver: string
  containers: number
  images: number
}

export interface MirrorPreset {
  id: string
  name: string
  url: string
  description: string
}

export interface PrefixPreset {
  id: string
  name: string
  template: string
  description: string
}

export type TaskStatus = 'queued' | 'running' | 'succeeded' | 'failed'

export interface Task {
  id: string
  title: string
  status: TaskStatus
  stage?: string
  logs: string[]
  startedAt: number
  finishedAt?: number
  error?: string
}
