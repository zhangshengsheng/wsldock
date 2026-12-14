<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, nextTick, watch } from 'vue'
import { call, errorText } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import AppIcon from '@/components/AppIcon.vue'
import { parseDockerRun } from '@/services/dockerRunParser'
import type { Container } from '@/types'
// CodeMirror 6 编辑器
import { EditorView, basicSetup } from 'codemirror'
import { keymap } from '@codemirror/view'
import { yaml } from '@codemirror/lang-yaml'
import { oneDark } from '@codemirror/theme-one-dark'

const store = useAppStore()

// ==================== 数据结构 ====================
interface DirEntry {
  name: string
  is_dir: boolean
  size: number
  mtime: number
  is_compose: boolean
}
interface DirListing {
  path: string
  parent: string | null
  home: string
  entries: DirEntry[]
}
interface RecentProject { path: string; name: string; at: number }

// ==================== 运行中的 Compose 项目（来自容器标签） ====================
const containers = ref<Container[]>([])
const loading = ref(false)
const expanded = ref<Set<string>>(new Set())
const notice = ref('')
const error = ref('')

const projects = computed(() => {
  const map = new Map<string, Container[]>()
  for (const c of containers.value) {
    if (c.compose_project) {
      if (!map.has(c.compose_project)) map.set(c.compose_project, [])
      map.get(c.compose_project)!.push(c)
    }
  }
  return [...map.entries()].map(([name, cs]) => ({
    name,
    containers: cs,
    running: cs.filter(c => c.state === 'running').length,
  })).sort((a, b) => a.name.localeCompare(b.name))
})

async function load() {
  loading.value = true
  try { containers.value = await call<Container[]>('docker_list_containers', { all: true }) }
  catch (e) { error.value = errorText(e) }
  finally { loading.value = false }
}

function toggle(name: string) {
  const s = new Set(expanded.value)
  s.has(name) ? s.delete(name) : s.add(name)
  expanded.value = s
}

// ==================== Compose 插件检测 / 安装 ====================
const composeAvailable = ref<boolean | null>(null)
const installing = ref(false)
const installLog = ref<string[]>([])
const installTaskId = ref('')
let unlistenInstall: (() => void) | null = null

async function checkCompose() {
  try { composeAvailable.value = await call<boolean>('compose_check') }
  catch { composeAvailable.value = false }
}

async function installCompose() {
  installing.value = true
  installLog.value = ['开始安装 Compose 插件...']
  installTaskId.value = store.addTask('安装 Compose 插件')
  try {
    const okNow = await call<boolean>('compose_install', { taskId: installTaskId.value })
    installLog.value = [...installLog.value, okNow ? '✓ 安装完成，compose 已可用' : '安装完成，但验证未通过']
    if (okNow) store.toast('Compose 插件安装完成')
    await checkCompose()
  } catch (e) {
    installLog.value = [...installLog.value, `✗ ${errorText(e)}`]
    store.toast('Compose 插件安装失败', 'err')
  } finally { installing.value = false }
}

// ==================== 最近打开的项目 ====================
const RECENT_KEY = 'wsldock_compose_recent'
function readRecents(): RecentProject[] {
  try {
    const raw = JSON.parse(localStorage.getItem(RECENT_KEY) || '[]')
    return Array.isArray(raw) ? raw.filter((r: RecentProject) => r && typeof r.path === 'string') : []
  } catch { return [] }
}
const recents = ref<RecentProject[]>(readRecents())

function projectNameOf(path: string) {
  const parts = path.split('/').filter(Boolean)
  return parts.length >= 2 ? parts[parts.length - 2] : parts[parts.length - 1]?.replace(/\.(ya?ml)$/i, '') || path
}

function remember(path: string) {
  const next = [
    { path, name: projectNameOf(path), at: Date.now() },
    ...recents.value.filter(r => r.path !== path),
  ].slice(0, 8)
  recents.value = next
  localStorage.setItem(RECENT_KEY, JSON.stringify(next))
}

function removeRecent(path: string) {
  recents.value = recents.value.filter(r => r.path !== path)
  localStorage.setItem(RECENT_KEY, JSON.stringify(recents.value))
}

// ==================== 工作区（打开的文件） ====================
const activePath = ref('')
const editing = ref(false)
const editorContent = ref('')
const editorSaving = ref(false)
const editorErr = ref('')
const opLog = ref<string[]>([])
const opRunning = ref(false)
const services = ref<any[]>([])
const servicesLoading = ref(false)
const validateState = ref<'idle' | 'checking' | 'ok' | 'err'>('idle')
const validateMsg = ref('')

const activeProjectName = computed(() => activePath.value ? projectNameOf(activePath.value) : '')
const runningForActive = computed(() =>
  projects.value.find(p => p.name.toLowerCase() === activeProjectName.value.toLowerCase()) || null)
const activeRunningCount = computed(() => runningForActive.value?.running || 0)
const activeTotalCount = computed(() => runningForActive.value?.containers.length || 0)

async function openProject(path: string) {
  activePath.value = path
  editorErr.value = ''
  editing.value = true
  services.value = []
  opLog.value = []
  validateState.value = 'idle'
  validateMsg.value = ''
  editorContent.value = ''
  try {
    editorContent.value = await call<string>('compose_read_file', { path })
    remember(path)
    if (editorContent.value.trim()) await validateFile()
    await loadServices()
  } catch (e) {
    editorErr.value = errorText(e)
  }
}

function closeWorkspace() {
  editing.value = false
  activePath.value = ''
  services.value = []
  opLog.value = []
  validateState.value = 'idle'
  validateMsg.value = ''
}

async function saveFile(quiet = false) {
  if (!activePath.value) return
  editorSaving.value = true; editorErr.value = ''
  try {
    await call('compose_write_file', { path: activePath.value, content: editorContent.value })
    if (!quiet) notice.value = 'compose 文件已保存'
    await validateFile()
  } catch (e) { editorErr.value = errorText(e) }
  finally { editorSaving.value = false }
}

async function validateFile() {
  if (!activePath.value) return
  if (!editorContent.value.trim()) {
    validateState.value = 'idle'
    validateMsg.value = ''
    return
  }
  validateState.value = 'checking'
  validateMsg.value = ''
  try {
    await call('compose_validate', { file: activePath.value })
    validateState.value = 'ok'
  } catch (e) {
    validateState.value = 'err'
    validateMsg.value = errorText(e)
  }
}

async function loadServices() {
  if (!activePath.value) return
  servicesLoading.value = true
  try { services.value = await call<any[]>('compose_ps', { file: activePath.value, project: '' }) }
  catch { services.value = [] }
  finally { servicesLoading.value = false }
}

const confirmAction = ref<'' | 'down'>('')
const stopProject = ref<string>('')

async function composeOp(op: 'up' | 'down' | 'restart') {
  if (!activePath.value) return
  if (op === 'down' && confirmAction.value !== 'down') { confirmAction.value = 'down'; return }
  confirmAction.value = ''
  opRunning.value = true
  opLog.value = [`▶ docker compose ${op} -f ${activePath.value}`]
  const cmdName = op === 'up' ? 'compose_up' : op === 'down' ? 'compose_down' : 'compose_restart'
  const taskId = store.addTask(`docker compose ${op}`)
  try {
    await call(cmdName, { file: activePath.value, project: '', taskId })
    opLog.value = [...opLog.value, '✓ 完成']
    await load()
    await loadServices()
  } catch (e) { opLog.value = [...opLog.value, `✗ ${errorText(e)}`] }
  finally { opRunning.value = false }
}

async function downRunningProject() {
  const name = stopProject.value
  if (!name) return
  opRunning.value = true
  const taskId = store.addTask(`停止 compose 项目 ${name}`)
  try {
    await call('compose_down', { file: '', project: name, taskId })
    store.toast(`已停止项目 ${name}`)
    await load()
  } catch (e) { store.toast(errorText(e), 'err') }
  finally { stopProject.value = ''; opRunning.value = false }
}

function findRecentFor(name: string) {
  return recents.value.find(r => r.name.toLowerCase() === name.toLowerCase())
}

function openRecentFor(name: string) {
  const r = findRecentFor(name)
  if (r) void openProject(r.path)
}

// ==================== 目录 / 文件选择器 ====================
const pickerOpen = ref(false)
const pickerMode = ref<'file' | 'dir'>('file')
const pickerTitle = ref('选择 compose 文件')
const pickerListing = ref<DirListing | null>(null)
const pickerInput = ref('')
const pickerLoading = ref(false)
const pickerErr = ref('')
const pickerNewName = ref('compose.yaml')
const pickerCreating = ref(false)
let pickerOnPick: ((path: string) => void) | null = null

function joinPath(dir: string, name: string) {
  return dir.endsWith('/') ? `${dir}${name}` : `${dir}/${name}`
}

function fmtSize(n: number) {
  if (!n) return '—'
  const u = ['B', 'KB', 'MB', 'GB']
  let v = n, i = 0
  while (v >= 1024 && i < u.length - 1) { v /= 1024; i++ }
  return `${v.toFixed(v < 10 && i > 0 ? 1 : 0)} ${u[i]}`
}

function fmtTime(ts: number) {
  if (!ts) return '—'
  const d = new Date(ts * 1000)
  const p = (n: number) => String(n).padStart(2, '0')
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`
}

async function browse(path?: string) {
  pickerLoading.value = true
  pickerErr.value = ''
  try {
    pickerListing.value = await call<DirListing>('compose_list_dir', { path: path ?? null })
    pickerInput.value = pickerListing.value.path
  } catch (e) {
    pickerErr.value = errorText(e)
  } finally { pickerLoading.value = false }
}

function openPicker(mode: 'file' | 'dir', start: string | undefined, onPick: (path: string) => void) {
  pickerMode.value = mode
  pickerTitle.value = mode === 'dir' ? '选择项目保存目录' : '选择 Compose 文件'
  pickerOnPick = onPick
  pickerNewName.value = 'compose.yaml'
  pickerOpen.value = true
  if (start) void browse(start)
  else if (pickerListing.value?.path) void browse(pickerListing.value.path)
  else void browse()
}

function openFile() {
  openPicker('file', recents.value[0]?.path.split('/').slice(0, -1).join('/'), p => void openProject(p))
}

function chooseEntry(e: DirEntry) {
  const base = pickerListing.value?.path || '/'
  if (e.is_dir) { void browse(joinPath(base, e.name)); return }
  if (pickerMode.value === 'file') {
    pickerOpen.value = false
    pickerOnPick?.(joinPath(base, e.name))
  }
}

function chooseCurrent() {
  if (!pickerListing.value) return
  pickerOpen.value = false
  pickerOnPick?.(pickerListing.value.path)
}

async function createFileHere() {
  if (!pickerListing.value || !pickerNewName.value.trim() || pickerCreating.value) return
  const path = joinPath(pickerListing.value.path, pickerNewName.value.trim())
  pickerCreating.value = true
  pickerErr.value = ''
  try {
    await call('compose_write_file', { path, content: '' })
    pickerOpen.value = false
    await openProject(path)
  } catch (e) { pickerErr.value = errorText(e) }
  finally { pickerCreating.value = false }
}

function crumbs(path: string) {
  const parts = path.split('/').filter(Boolean)
  const out: { name: string; path: string }[] = [{ name: '/', path: '/' }]
  let acc = ''
  for (const p of parts) { acc += `/${p}`; out.push({ name: p, path: acc }) }
  return out
}

// ==================== 新建项目 ====================
const newOpen = ref(false)
const newName = ref('')
const newDir = ref('')
const newTemplate = ref('blank')
const newErr = ref('')
const creating = ref(false)
const homeDir = ref('')

const TEMPLATES: { id: string; label: string; desc: string; yaml: string }[] = [
  {
    id: 'blank', label: '空白', desc: '一个最小 nginx 服务，可自行修改',
    yaml: 'services:\n  app:\n    image: nginx:alpine\n    ports:\n      - "8080:80"\n',
  },
  {
    id: 'nginx', label: 'Nginx 静态站', desc: '挂载当前目录下的 html 到 /usr/share/nginx/html',
    yaml: 'services:\n  web:\n    image: nginx:alpine\n    ports:\n      - "8080:80"\n    volumes:\n      - ./html:/usr/share/nginx/html:ro\n    restart: unless-stopped\n',
  },
  {
    id: 'redis', label: 'Redis', desc: '带持久化数据卷的 Redis 7',
    yaml: 'services:\n  redis:\n    image: redis:7-alpine\n    ports:\n      - "6379:6379"\n    volumes:\n      - redis-data:/data\n    restart: unless-stopped\n\nvolumes:\n  redis-data:\n',
  },
  {
    id: 'postgres', label: 'PostgreSQL', desc: '带数据卷的 PostgreSQL 16',
    yaml: 'services:\n  db:\n    image: postgres:16-alpine\n    environment:\n      POSTGRES_PASSWORD: postgres\n      POSTGRES_DB: app\n    ports:\n      - "5432:5432"\n    volumes:\n      - pg-data:/var/lib/postgresql/data\n    restart: unless-stopped\n\nvolumes:\n  pg-data:\n',
  },
  {
    id: 'wordpress', label: 'WordPress', desc: 'WordPress + MySQL 组合',
    yaml: 'services:\n  db:\n    image: mysql:8\n    environment:\n      MYSQL_ROOT_PASSWORD: root\n      MYSQL_DATABASE: wordpress\n    volumes:\n      - db-data:/var/lib/mysql\n    restart: unless-stopped\n  web:\n    image: wordpress:latest\n    depends_on:\n      - db\n    environment:\n      WORDPRESS_DB_HOST: db\n      WORDPRESS_DB_USER: root\n      WORDPRESS_DB_PASSWORD: root\n      WORDPRESS_DB_NAME: wordpress\n    ports:\n      - "8080:80"\n    restart: unless-stopped\n\nvolumes:\n  db-data:\n',
  },
  {
    id: 'portainer', label: 'Portainer', desc: '容器管理面板，挂载 docker.sock',
    yaml: 'services:\n  portainer:\n    image: portainer/portainer-ce:latest\n    ports:\n      - "9443:9443"\n      - "9000:9000"\n    volumes:\n      - /var/run/docker.sock:/var/run/docker.sock\n      - portainer-data:/data\n    restart: unless-stopped\n\nvolumes:\n  portainer-data:\n',
  },
]

const sanitizedName = computed(() => newName.value.trim().toLowerCase().replace(/[^a-z0-9_-]+/g, '-').replace(/^-+|-+$/g, ''))
const newFilePath = computed(() => (newDir.value && sanitizedName.value
  ? joinPath(newDir.value, `${sanitizedName.value}/compose.yaml`) : ''))

function openNewProject() {
  pendingImportYaml.value = ''
  newOpen.value = true
  newErr.value = ''
  if (!newName.value) newName.value = ''
  if (!newDir.value) newDir.value = homeDir.value
}

function pickNewDir() {
  openPicker('dir', newDir.value || homeDir.value || undefined, (p) => { newDir.value = p })
}

async function createProject() {
  if (creating.value) return
  if (!sanitizedName.value) { newErr.value = '请填写项目名称（小写字母、数字、- 或 _）'; return }
  if (!newDir.value) { newErr.value = '请选择保存目录'; return }
  creating.value = true
  newErr.value = ''
  const tpl = TEMPLATES.find(t => t.id === newTemplate.value) || TEMPLATES[0]
  const content = pendingImportYaml.value || tpl.yaml
  try {
    await call('compose_write_file', { path: newFilePath.value, content })
    pendingImportYaml.value = ''
    newOpen.value = false
    store.toast('项目已创建，可编辑后一键启动')
    await openProject(newFilePath.value)
  } catch (e) { newErr.value = errorText(e) }
  finally { creating.value = false }
}

// ==================== docker run → compose 转换 ====================
const runCmd = ref('')
const runYaml = ref('')
const runWarnings = ref<string[]>([])
const runErr = ref('')
const runOpen = ref(false)

function convertRunCmd() {
  runErr.value = ''
  runYaml.value = ''
  runWarnings.value = []
  try {
    const r = parseDockerRun(runCmd.value)
    runYaml.value = r.yaml
    runWarnings.value = r.warnings
  } catch (e) { runErr.value = (e as Error).message }
}

function useRunYamlAsNewProject() {
  if (!runYaml.value) return
  newName.value = 'imported-app'
  newTemplate.value = 'blank'
  pendingImportYaml.value = runYaml.value
  if (!newDir.value) newDir.value = homeDir.value
  newOpen.value = true
}
const pendingImportYaml = ref('')

async function copyRunYaml() {
  await navigator.clipboard.writeText(runYaml.value)
  store.toast('已复制到剪贴板')
}

// ==================== CodeMirror 6 编辑器 ====================
const cmEl = ref<HTMLDivElement | null>(null)
let cmView: EditorView | null = null
let cmSyncing = false

function mountEditor(initial: string) {
  unmountEditor()
  if (!cmEl.value) return
  cmView = new EditorView({
    doc: initial,
    parent: cmEl.value,
    extensions: [
      basicSetup,
      yaml(),
      keymap.of([{
        key: 'Mod-s',
        preventDefault: true,
        run: () => { void saveFile(); return true },
      }]),
      store.dark ? oneDark : [],
      EditorView.lineWrapping,
      EditorView.theme({
        '&': { fontSize: '12.5px' },
        '.cm-gutters': { backgroundColor: 'transparent', border: 'none' },
      }),
      EditorView.updateListener.of((u) => {
        if (u.docChanged && !cmSyncing) editorContent.value = u.state.doc.toString()
      }),
    ],
  })
}

function unmountEditor() {
  cmView?.destroy()
  cmView = null
}

watch(editorContent, (v) => {
  if (cmView && cmView.state.doc.toString() !== v) {
    cmSyncing = true
    cmView.dispatch({ changes: { from: 0, to: cmView.state.doc.length, insert: v } })
    cmSyncing = false
  }
})

watch(editing, (on) => {
  if (on) nextTick(() => mountEditor(editorContent.value))
  else unmountEditor()
})

watch(() => store.dark, () => {
  if (editing.value) nextTick(() => mountEditor(editorContent.value))
})

onUnmounted(() => { unmountEditor(); unlistenInstall?.() })

// 创建项目时若来自 docker run 导入，用导入内容覆盖模板

onMounted(async () => {
  const { listen } = await import('@tauri-apps/api/event')
  unlistenInstall = await listen<{ task: string; taskId?: string; line: string }>('task:log', (e) => {
    if (e.payload.task !== 'compose-install') return
    // 有 taskId 时精确归属到本次安装，避免并发任务串日志
    if (e.payload.taskId && e.payload.taskId !== installTaskId.value) return
    installLog.value = [...installLog.value.slice(-200), e.payload.line]
  })
  await Promise.all([load(), checkCompose()])
  try {
    const home = await call<DirListing>('compose_list_dir', { path: null })
    homeDir.value = home.path
  } catch { /* 发行版未就绪时忽略 */ }
  // 从应用商店的 Stack 模板跳转过来：自动载入 Compose 内容并打开新建弹窗
  try {
    const imported = sessionStorage.getItem('wsldock_compose_import')
    if (imported) {
      sessionStorage.removeItem('wsldock_compose_import')
      newName.value = 'imported-app'
      newTemplate.value = 'blank'
      pendingImportYaml.value = imported
      if (!newDir.value) newDir.value = homeDir.value
      newOpen.value = true
    }
  } catch { /* sessionStorage 不可用时忽略 */ }
})
</script>

<template>
  <div class="page">
    <div class="page-head">
      <div>
        <div class="page-title">Compose 项目</div>
        <div class="page-sub">新建、浏览与编排 compose 文件，一键启停整个项目</div>
      </div>
      <div class="page-actions">
        <button class="btn btn-primary" @click="openNewProject">
          <AppIcon name="compose" :size="14" /> 新建项目
        </button>
        <button class="btn" @click="openFile"><AppIcon name="file" :size="14" /> 打开文件</button>
        <button class="btn btn-icon" title="刷新" @click="load" :disabled="loading">
          <span v-if="loading" class="spinner" />
          <AppIcon v-else name="refresh" :size="14" />
        </button>
      </div>
    </div>

    <div v-if="error" class="error-panel">{{ error }}</div>
    <div v-if="notice" class="badge badge-ok" style="align-self:flex-start">{{ notice }}</div>

    <!-- Compose 插件缺失 -->
    <div v-if="composeAvailable === false" class="panel">
      <div class="panel-head">
        <AppIcon name="compose" :size="15" />
        <h3>缺少 Compose 插件</h3>
        <div class="spacer" />
        <span class="badge badge-warn">未安装</span>
      </div>
      <div class="panel-body">
        <div class="small muted" style="line-height:1.7">
          当前发行版内没有 <code class="mono">docker compose</code> 插件。可自动安装
          Ubuntu 仓库的 docker-compose-v2，失败时回退 Docker 官方的 docker-compose-plugin。
        </div>
        <div class="row" style="margin-top:12px">
          <button class="btn btn-primary" @click="installCompose" :disabled="installing">
            <span v-if="installing" class="spinner" />
            <AppIcon v-else name="download" :size="13" />
            {{ installing ? '安装中…' : '自动安装 Compose 插件' }}
          </button>
          <button class="btn" @click="checkCompose" :disabled="installing">重新检测</button>
        </div>
        <div v-if="installLog.length" class="log-viewer" style="margin-top:12px; max-height:180px">{{ installLog.join('\n') }}</div>
      </div>
    </div>

    <!-- ==================== 工作区：编辑单个项目 ==================== -->
    <template v-if="activePath">
      <div class="panel">
        <div class="panel-head">
          <AppIcon name="compose" :size="15" />
          <h3>{{ activeProjectName }}</h3>
          <span v-if="activeTotalCount" :class="['badge', activeRunningCount === activeTotalCount ? 'badge-ok' : 'badge-warn']">
            {{ activeRunningCount }}/{{ activeTotalCount }} 运行
          </span>
          <span v-if="validateState === 'checking'" class="badge badge-neutral">校验中…</span>
          <span v-else-if="validateState === 'ok'" class="badge badge-ok">配置有效</span>
          <span v-else-if="validateState === 'err'" class="badge badge-err">配置有误</span>
          <div class="spacer" />
          <button class="btn btn-sm" @click="closeWorkspace"><AppIcon name="close" :size="13" /> 关闭</button>
        </div>
        <div class="panel-body">
          <div class="path-bar mono small" :title="activePath">
            <AppIcon name="file" :size="13" />
            <span class="truncate">{{ activePath }}</span>
            <div class="spacer" />
            <button class="btn btn-sm btn-ghost" @click="openFile">更换文件</button>
          </div>

          <div class="row" style="margin-top:12px; flex-wrap:wrap">
            <button class="btn btn-primary" @click="saveFile()" :disabled="editorSaving">
              <span v-if="editorSaving" class="spinner" /> 保存 <kbd>Ctrl S</kbd>
            </button>
            <button class="btn" @click="validateFile" :disabled="validateState === 'checking'">
              <AppIcon name="check" :size="13" /> 校验
            </button>
            <div class="divider-v" />
            <button class="btn" @click="composeOp('up')" :disabled="opRunning || !composeAvailable">
              <AppIcon name="play" :size="13" /> Up
            </button>
            <button class="btn" @click="composeOp('restart')" :disabled="opRunning || !composeAvailable">
              <AppIcon name="restart" :size="13" /> Restart
            </button>
            <button class="btn btn-danger" @click="composeOp('down')" :disabled="opRunning || !composeAvailable">
              <AppIcon name="stop" :size="13" /> Down
            </button>
            <div class="spacer" />
            <button class="btn btn-sm btn-ghost" @click="loadServices" :disabled="servicesLoading">
              <span v-if="servicesLoading" class="spinner" />
              <AppIcon v-else name="refresh" :size="13" /> 刷新状态
            </button>
          </div>

          <div v-if="validateState === 'err'" class="error-panel" style="margin-top:12px; white-space:pre-wrap">{{ validateMsg }}</div>
          <div v-if="editorErr" class="error-panel" style="margin-top:12px">{{ editorErr }}</div>

          <div ref="cmEl" class="cm-host" style="margin-top:12px" />

          <div v-if="services.length" class="table-wrap" style="margin-top:14px">
            <table class="table">
              <thead><tr><th>服务</th><th>镜像</th><th>状态</th><th>端口</th></tr></thead>
              <tbody>
                <tr v-for="s in services" :key="s.name">
                  <td><strong>{{ s.name }}</strong></td>
                  <td class="small">{{ s.image }}</td>
                  <td><span :class="['badge', s.state === 'running' ? 'badge-ok' : 'badge-warn']">{{ s.state || '—' }}</span></td>
                  <td class="mono small">{{ s.ports || '—' }}</td>
                </tr>
              </tbody>
            </table>
          </div>

          <div v-if="opLog.length" class="log-viewer" style="margin-top:14px; max-height:220px">{{ opLog.join('\n') }}</div>
        </div>
      </div>
    </template>

    <!-- ==================== 项目列表 ==================== -->
    <template v-else>
      <!-- 最近打开 -->
      <div v-if="recents.length" class="panel">
        <div class="panel-head">
          <AppIcon name="file" :size="15" />
          <h3>最近打开</h3>
          <div class="spacer" />
          <span class="small muted">{{ recents.length }} 个</span>
        </div>
        <div class="panel-body flush">
          <div v-for="r in recents" :key="r.path" class="recent-row">
            <AppIcon name="compose" :size="15" />
            <div style="min-width:0; flex:1">
              <div class="row" style="gap:6px">
                <strong class="small">{{ r.name }}</strong>
                <span class="small muted truncate">{{ r.path }}</span>
              </div>
            </div>
            <button class="btn btn-sm" @click="openProject(r.path)"><AppIcon name="edit" :size="12" /> 编辑</button>
            <button class="btn btn-sm btn-ghost btn-icon" title="从列表移除" @click="removeRecent(r.path)">
              <AppIcon name="close" :size="12" />
            </button>
          </div>
        </div>
      </div>

      <!-- 运行中的项目 -->
      <div class="panel">
        <div class="panel-head">
          <AppIcon name="activity" :size="15" />
          <h3>运行中的项目</h3>
          <div class="spacer" />
          <span class="small muted">{{ projects.length }} 个</span>
        </div>
        <div class="panel-body flush">
          <div v-if="loading" class="row muted" style="padding:20px"><span class="spinner" /> 正在读取容器…</div>
          <div v-else-if="!projects.length" class="empty" style="padding:34px">
            <div class="empty-icon"><AppIcon name="compose" :size="22" /></div>
            <div class="empty-title">还没有运行中的 Compose 项目</div>
            <div class="empty-desc">点击右上角「新建项目」，或「打开文件」选择已有 compose.yaml</div>
          </div>
          <template v-else>
            <div v-for="p in projects" :key="p.name" class="proj-row">
              <button class="proj-main" @click="toggle(p.name)">
                <AppIcon name="compose" :size="15" />
                <strong class="small">{{ p.name }}</strong>
                <span :class="['badge', 'small', p.running === p.containers.length ? 'badge-ok' : 'badge-warn']">
                  {{ p.running }}/{{ p.containers.length }} 运行
                </span>
                <div class="spacer" />
                <AppIcon :name="expanded.has(p.name) ? 'chevD' : 'chevR'" :size="13" />
              </button>
              <div class="row" style="gap:4px">
                <button
                  v-if="findRecentFor(p.name)"
                  class="btn btn-sm"
                  @click="openRecentFor(p.name)"
                ><AppIcon name="edit" :size="12" /> 编辑</button>
                <button class="btn btn-sm btn-danger" @click="stopProject = p.name" :disabled="opRunning">
                  <AppIcon name="stop" :size="12" /> 停止
                </button>
              </div>
              <div v-if="expanded.has(p.name)" class="proj-services">
                <div v-for="c in p.containers" :key="c.id" class="row small" style="padding:6px 0">
                  <span :class="['badge', 'small', c.state === 'running' ? 'badge-ok' : 'badge-warn']">{{ c.state }}</span>
                  <strong>{{ c.name }}</strong>
                  <span class="muted truncate">{{ c.image }}</span>
                  <div class="spacer" />
                  <span class="mono muted small">{{ c.id.slice(0, 12) }}</span>
                </div>
              </div>
            </div>
          </template>
        </div>
      </div>

      <!-- docker run 转换 -->
      <div class="panel">
        <div class="panel-head">
          <AppIcon name="terminal" :size="15" />
          <h3>从 docker run 命令生成</h3>
          <div class="spacer" />
          <button class="btn btn-sm btn-ghost" @click="runOpen = !runOpen">{{ runOpen ? '收起' : '展开' }}</button>
        </div>
        <div v-if="runOpen" class="panel-body">
          <div class="row" style="flex-wrap:wrap">
            <input v-model="runCmd" class="input mono" style="flex:1; min-width:280px"
                   placeholder="docker run -d -p 8080:80 --name web nginx" @keyup.enter="convertRunCmd" />
            <button class="btn btn-primary" @click="convertRunCmd" :disabled="!runCmd.trim()">转换</button>
          </div>
          <div v-if="runErr" class="error-panel" style="margin-top:10px">{{ runErr }}</div>
          <template v-if="runYaml">
            <div v-if="runWarnings.length" class="row" style="margin-top:10px; flex-wrap:wrap; gap:4px">
              <span v-for="(w, i) in runWarnings" :key="i" class="badge badge-warn small">{{ w }}</span>
            </div>
            <pre class="log-viewer" style="margin-top:10px; max-height:220px">{{ runYaml }}</pre>
            <div class="row" style="margin-top:10px">
              <button class="btn btn-sm btn-primary" @click="useRunYamlAsNewProject">
                <AppIcon name="compose" :size="13" /> 另存为项目
              </button>
              <button class="btn btn-sm" @click="copyRunYaml"><AppIcon name="copy" :size="13" /> 复制</button>
            </div>
          </template>
        </div>
      </div>
    </template>

    <!-- ==================== 新建项目 ==================== -->
    <div v-if="newOpen" class="overlay" @click.self="newOpen = false">
      <div class="modal" style="width:min(560px, 92vw)">
        <div class="row" style="margin-bottom:16px">
          <div class="tpl-badge"><AppIcon name="compose" :size="18" /></div>
          <div>
            <h3 style="margin:0">新建 Compose 项目</h3>
            <div class="small muted" style="margin-top:2px">将创建一个包含 compose.yaml 的项目目录</div>
          </div>
        </div>

        <div class="field">
          <label>项目名称</label>
          <input v-model="newName" class="input mono" placeholder="my-stack" @keyup.enter="createProject" />
          <div class="small muted">仅支持小写字母、数字、- 与 _；项目名同时用于容器前缀</div>
        </div>

        <div class="field">
          <label>保存位置</label>
          <div class="row">
            <input :value="newDir" class="input mono" readonly placeholder="点击右侧浏览选择目录" />
            <button class="btn" @click="pickNewDir"><AppIcon name="workspace" :size="13" /> 浏览</button>
          </div>
          <div v-if="newFilePath" class="small muted mono" style="overflow:hidden; text-overflow:ellipsis">
            将创建：{{ newFilePath }}
          </div>
        </div>

        <div class="field">
          <label>模板</label>
          <div class="tpl-options">
            <button
              v-for="t in TEMPLATES" :key="t.id"
              :class="['tpl-opt', newTemplate === t.id ? 'active' : '']"
              @click="newTemplate = t.id"
            >
              <strong>{{ t.label }}</strong>
              <span>{{ t.desc }}</span>
            </button>
          </div>
        </div>

        <div v-if="newErr" class="error-panel">{{ newErr }}</div>

        <div class="modal-actions">
          <button class="btn" @click="newOpen = false; pendingImportYaml = ''">取消</button>
          <button class="btn btn-primary" :disabled="creating || !sanitizedName || !newDir" @click="createProject">
            <span v-if="creating" class="spinner" /> 创建项目
          </button>
        </div>
      </div>
    </div>

    <!-- ==================== 文件 / 目录选择器 ==================== -->
    <div v-if="pickerOpen" class="overlay" @click.self="pickerOpen = false">
      <div class="modal picker-modal">
        <div class="row" style="margin-bottom:12px">
          <AppIcon :name="pickerMode === 'dir' ? 'workspace' : 'file'" :size="16" />
          <h3 style="margin:0">{{ pickerTitle }}</h3>
          <div class="spacer" />
          <button class="btn btn-ghost btn-icon" @click="pickerOpen = false"><AppIcon name="close" :size="14" /></button>
        </div>

        <div class="picker-crumbs small">
          <template v-for="(c, i) in crumbs(pickerListing?.path || '/')" :key="c.path">
            <span v-if="i" class="muted">/</span>
            <a class="link" @click="browse(c.path)">{{ c.name }}</a>
          </template>
        </div>

        <div class="row" style="margin:10px 0; flex-wrap:wrap">
          <button class="btn btn-sm" :disabled="!pickerListing?.parent" @click="browse(pickerListing?.parent || '/')">
            <AppIcon name="chevR" :size="12" style="transform:rotate(180deg)" /> 上级
          </button>
          <button class="btn btn-sm" @click="browse(pickerListing?.home)">主目录</button>
          <button class="btn btn-sm" @click="browse('/')">根目录</button>
          <input
            v-model="pickerInput"
            class="input mono"
            style="flex:1; min-width:200px"
            placeholder="/home/user"
            @keydown.enter="browse(pickerInput)"
          />
          <button class="btn btn-sm" @click="browse(pickerInput)">跳转</button>
        </div>

        <div class="picker-list">
          <div v-if="pickerLoading" class="row muted" style="padding:24px"><span class="spinner" /> 读取目录…</div>
          <div v-else-if="pickerErr" class="error-panel">{{ pickerErr }}</div>
          <div v-else-if="!pickerListing?.entries.length" class="empty" style="padding:30px">
            <div class="empty-desc">目录为空</div>
          </div>
          <template v-else>
            <button
              v-for="e in (pickerListing?.entries || [])" :key="e.name"
              class="picker-row"
              :class="{ dim: pickerMode === 'file' && !e.is_dir && !e.is_compose }"
              @click="chooseEntry(e)"
            >
              <AppIcon :name="e.is_dir ? 'workspace' : (e.is_compose ? 'compose' : 'file')" :size="15" />
              <span class="truncate">{{ e.name }}</span>
              <span v-if="e.is_compose && !e.is_dir" class="badge badge-info small">compose</span>
              <div class="spacer" />
              <span class="small muted mono">{{ e.is_dir ? '目录' : fmtSize(e.size) }}</span>
              <span class="small muted" style="width:96px; text-align:right">{{ fmtTime(e.mtime) }}</span>
              <AppIcon v-if="e.is_dir" name="chevR" :size="12" />
            </button>
          </template>
        </div>

        <div class="picker-foot">
          <template v-if="pickerMode === 'file'">
            <input v-model="pickerNewName" class="input mono" style="width:180px" placeholder="新建文件名" />
            <button class="btn btn-sm" :disabled="pickerCreating || !pickerNewName.trim()" @click="createFileHere">
              <span v-if="pickerCreating" class="spinner" /> 在此新建
            </button>
            <div class="spacer" />
            <span class="small muted">点击 .yaml / .yml 文件即可打开</span>
          </template>
          <template v-else>
            <span class="small muted">当前目录：<code class="mono">{{ pickerListing?.path }}</code></span>
            <div class="spacer" />
            <button class="btn btn-primary btn-sm" :disabled="!pickerListing" @click="chooseCurrent">选择此目录</button>
          </template>
        </div>
      </div>
    </div>

    <ConfirmDialog
      :open="confirmAction === 'down'"
      title="确认 Compose Down"
      message="docker compose down 会停止并移除该项目的所有容器与网络（数据卷默认保留）。确定继续吗？"
      confirm-text="Down" danger
      @confirm="composeOp('down')" @cancel="confirmAction=''"
    />
    <ConfirmDialog
      :open="!!stopProject"
      title="确认停止项目"
      message="将对该 Compose 项目执行 docker compose down，容器与网络会被移除（数据卷保留）。"
      confirm-text="停止项目" danger
      @confirm="downRunningProject" @cancel="stopProject=''"
    />
  </div>
</template>

<style scoped>
.path-bar {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 10px;
  background: var(--bg-2);
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  color: var(--muted);
}
.cm-host {
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  overflow: hidden;
  max-height: 46vh;
  min-height: 240px;
}
.cm-host :deep(.cm-editor) { height: 100%; max-height: 46vh; }
.cm-host :deep(.cm-scroller) { overflow: auto; }

.recent-row,
.proj-row {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 16px;
  border-bottom: 1px solid var(--border);
  color: var(--text-2);
}
.recent-row:last-child,
.proj-row:last-child { border-bottom: none; }
.recent-row:hover,
.proj-row:hover { background: var(--panel-hover); }
.proj-main {
  display: flex;
  align-items: center;
  gap: 8px;
  flex: 1;
  min-width: 0;
  background: none;
  border: none;
  color: inherit;
  cursor: pointer;
  text-align: left;
  padding: 0;
}
.proj-services {
  flex-basis: 100%;
  padding: 4px 26px 8px;
  border-top: 1px dashed var(--border);
  margin-top: 8px;
}
.proj-row { flex-wrap: wrap; }

.tpl-badge {
  width: 38px;
  height: 38px;
  border-radius: 10px;
  display: grid;
  place-items: center;
  background: var(--accent-soft);
  color: var(--accent-2);
  border: 1px solid var(--border-accent);
  flex: none;
}
.tpl-options {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
  gap: 8px;
}
.tpl-opt {
  display: flex;
  flex-direction: column;
  gap: 3px;
  text-align: left;
  padding: 9px 10px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--border);
  background: var(--panel-2);
  color: var(--text-2);
  cursor: pointer;
  font-size: 12px;
  line-height: 1.45;
  transition: border-color .14s ease, background .14s ease;
}
.tpl-opt strong { color: var(--text); font-size: 12.5px; }
.tpl-opt span { color: var(--muted); }
.tpl-opt:hover { border-color: var(--border-strong); }
.tpl-opt.active {
  border-color: var(--border-accent);
  background: var(--accent-soft);
}

.picker-modal {
  width: min(720px, 94vw);
  display: flex;
  flex-direction: column;
}
.picker-crumbs {
  display: flex;
  flex-wrap: wrap;
  gap: 2px;
  padding: 6px 8px;
  background: var(--bg-2);
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
}
.picker-list {
  height: min(46vh, 380px);
  overflow-y: auto;
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  background: var(--panel-2);
}
.picker-row {
  display: flex;
  align-items: center;
  gap: 9px;
  width: 100%;
  padding: 8px 12px;
  background: none;
  border: none;
  border-bottom: 1px solid var(--border);
  color: var(--text-2);
  font-size: 12.5px;
  text-align: left;
  cursor: pointer;
}
.picker-row:last-child { border-bottom: none; }
.picker-row:hover { background: var(--panel-3); color: var(--text); }
.picker-row.dim { opacity: .55; }
.picker-foot {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 12px;
  flex-wrap: wrap;
}
</style>
