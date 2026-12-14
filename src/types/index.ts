/** 主题模式：dark/light/sepia/nord 为固定主题，system 跟随操作系统深浅色 */
export type ThemeMode = 'dark' | 'light' | 'system' | 'sepia' | 'nord'

/** 实际渲染时生效的主题（system 会被展开为 dark 或 light） */
export type EffectiveTheme = Exclude<ThemeMode, 'system'>

export interface Distro {
  name: string
  state: 'Running' | 'Stopped' | string
  wsl_version: string
  is_default: boolean
  install_path?: string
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

/** 容器详情（inspect） */
export interface ContainerDetail {
  id: string
  name: string
  image: string
  image_id: string
  state: string
  status: string
  created: number
  command: string[]
  entrypoint: string[]
  env: string[]
  tty: boolean
  restart_policy: string
  privileged: boolean
  auto_remove: boolean
  network_mode: string
  networks: Array<{ name: string; ip: string; gateway: string; mac: string }>
  ports: Array<{ host_ip: string; host_port: string; container: string }>
  port_spec: Array<{ host: string; container: string }>
  mounts: Array<{ source: string; destination: string; rw: boolean; kind: string }>
  binds: string[]
  working_dir: string
  labels: Record<string, string>
  gpu: boolean
}

/** 容器进程列表（top） */
export interface TopInfo {
  titles: string[]
  processes: string[][]
}

/** 镜像详情（inspect） */
export interface ImageDetail {
  id: string
  tags: string[]
  size: number
  created: number
  architecture: string
  os: string
  env: string[]
  cmd: string[]
  entrypoint: string[]
  working_dir: string
  exposed_ports: string[]
  volumes: string[]
  labels: Record<string, string>
}
