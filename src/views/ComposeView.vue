<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, nextTick, watch } from 'vue'
import { call, errorText } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import AppIcon from '@/components/AppIcon.vue'
import { parseDockerRun } from '@/services/dockerRunParser'
import type { Container } from '@/types'
// CodeMirror 6 编辑器（Portainer/Arcane/Dockge/Dozzle 的共同选择）
import { EditorView, basicSetup } from 'codemirror'
import { yaml } from '@codemirror/lang-yaml'
import { oneDark } from '@codemirror/theme-one-dark'

const store = useAppStore()

// Compose 项目分组（来自容器标签）
const containers = ref<Container[]>([])
const loading = ref(false)
const expanded = ref<Set<string>>(new Set())
const notice = ref('')
const error = ref('')

// Compose 文件操作
const composeFile = ref('')
const composeAvailable = ref<boolean | null>(null)
const editing = ref(false)
const editorContent = ref('')
const editorSaving = ref(false)
const editorErr = ref('')
const opLog = ref<string[]>([])
const opRunning = ref(false)
const services = ref<any[]>([])
const servicesLoading = ref(false)

// 停止/重启确认
const confirmAction = ref<'' | 'down' | 'restart'>('')

// ==================== Compose 插件自动安装 ====================
const installing = ref(false)
const installLog = ref<string[]>([])
let unlistenInstall: (() => void) | null = null

async function installCompose() {
  installing.value = true
  installLog.value = ['开始安装 Compose 插件...']
  try {
    const okNow = await call<boolean>('compose_install')
    installLog.value = [...installLog.value, okNow ? '✓ 安装完成，compose 已可用' : '安装完成，但验证未通过']
    if (okNow) store.toast('Compose 插件安装完成')
    await checkCompose()
  } catch (e) {
    installLog.value = [...installLog.value, `✗ ${errorText(e)}`]
    store.toast('Compose 插件安装失败', 'err')
  } finally { installing.value = false }
}

onMounted(async () => {
  const { listen } = await import('@tauri-apps/api/event')
  unlistenInstall = await listen<{ task: string; line: string }>('task:log', (e) => {
    if (e.payload.task !== 'compose-install') return
    installLog.value = [...installLog.value.slice(-200), e.payload.line]
  })
})
onUnmounted(() => unlistenInstall?.())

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

const standalone = computed(() => containers.value.filter(c => !c.compose_project))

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

// ==================== compose 文件操作 ====================
async function checkCompose() {
  try { composeAvailable.value = await call<boolean>('compose_check') }
  catch { composeAvailable.value = false }
}

async function loadFile() {
  if (!composeFile.value.trim()) return
  editorErr.value = ''
  try {
    editorContent.value = await call<string>('compose_read_file', { path: composeFile.value.trim() })
    editing.value = true
  } catch (e) { editorErr.value = errorText(e); editing.value = false }
}

async function saveFile() {
  editorSaving.value = true; editorErr.value = ''
  try {
    await call('compose_write_file', { path: composeFile.value.trim(), content: editorContent.value })
    notice.value = '✓ compose 文件已保存'
  } catch (e) { editorErr.value = errorText(e) }
  finally { editorSaving.value = false }
}

function pushLog(line: string) {
  opLog.value = [...opLog.value.slice(-200), line]
}

async function composeOp(op: 'up' | 'down' | 'restart') {
  if (op === 'down' && confirmAction.value === 'down') {
    confirmAction.value = ''
  } else if (op === 'down') {
    confirmAction.value = 'down'
    return
  }
  opRunning.value = true
  opLog.value = [`▶ docker compose ${op} -f ${composeFile.value.trim()} ...`]
  const cmdName = op === 'up' ? 'compose_up' : op === 'down' ? 'compose_down' : 'compose_restart'
  try {
    await call(cmdName, { file: composeFile.value.trim(), project: '' })
    opLog.value = [...opLog.value, '✓ 完成']
    await load()
    await loadServices()
  } catch (e) { opLog.value = [...opLog.value, `✗ ${errorText(e)}`] }
  finally { opRunning.value = false }
}

async function loadServices() {
  if (!composeFile.value.trim()) return
  servicesLoading.value = true
  try { services.value = await call<any[]>('compose_ps', { file: composeFile.value.trim(), project: '' }) }
  catch { services.value = [] }
  finally { servicesLoading.value = false }
}

// ==================== docker run → compose 转换（借鉴 Dockge） ====================
const runCmd = ref('')
const runYaml = ref('')
const runWarnings = ref<string[]>([])
const runErr = ref('')

function convertRunCmd() {
  runErr.value = ''
  runYaml.value = ''
  runWarnings.value = []
  try {
    const r = parseDockerRun(runCmd.value)
    runYaml.value = r.yaml
    runWarnings.value = r.warnings
  } catch (e) {
    runErr.value = (e as Error).message
  }
}

function useRunYamlAsNewFile() {
  if (!runYaml.value) return
  if (!composeFile.value.trim()) {
    editorErr.value = '请先在上方输入要保存的 compose 文件路径'
    return
  }
  editorContent.value = runYaml.value
  editing.value = true
  store.toast('已填入编辑器，保存后即可 compose up')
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

/** 外部程序化修改内容时同步进 CM（如「填入编辑器」） */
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

// 主题切换时重建编辑器（oneDark ↔ 默认亮色）
watch(() => store.dark, () => {
  if (editing.value) nextTick(() => mountEditor(editorContent.value))
})

onUnmounted(unmountEditor)

async function copyRunYaml() {
  await navigator.clipboard.writeText(runYaml.value)
  store.toast('已复制到剪贴板')
}

onMounted(async () => {
  await load()
  await checkCompose()
})
</script>

<template>
  <div>
    <div class="page-head">
      <div><div class="page-title">Compose 项目</div><div class="page-sub">分组管理与 compose 文件操作</div></div>
      <div class="page-actions">
        <button class="btn" @click="load" :disabled="loading">
          <span v-if="loading" class="spinner" />
          <AppIcon v-else name="refresh" :size="14" /> 刷新
        </button>
      </div>
    </div>

    <div v-if="error" class="error-panel">{{ error }}</div>
    <div v-if="notice" class="badge badge-ok" style="align-self:flex-start">{{ notice }}</div>

    <!-- docker run → compose 转换（借鉴 Dockge） -->
    <div class="panel">
      <div class="panel-head">
        <AppIcon name="terminal" :size="15" />
        <h3>从 docker run 命令生成</h3>
      </div>
      <div class="panel-body">
        <div class="row" style="flex-wrap:wrap">
          <input v-model="runCmd" class="input mono" style="flex:1; min-width:280px"
                 placeholder="粘贴 docker run 命令，如 docker run -d -p 8080:80 --name web nginx" @keyup.enter="convertRunCmd" />
          <button class="btn btn-primary" @click="convertRunCmd" :disabled="!runCmd.trim()">转换</button>
        </div>
        <div v-if="runErr" class="error-panel" style="margin-top:10px">{{ runErr }}</div>
        <template v-if="runYaml">
          <div v-if="runWarnings.length" class="small" style="margin-top:10px">
            <div v-for="(w, i) in runWarnings" :key="i" class="badge badge-warn" style="margin:2px 4px 2px 0">{{ w }}</div>
          </div>
          <textarea :value="runYaml" readonly class="input mono" spellcheck="false"
                    style="margin-top:10px; width:100%; min-height:180px; font-size:12.5px; line-height:1.5" />
          <div class="row" style="margin-top:10px">
            <button class="btn btn-sm btn-primary" @click="useRunYamlAsNewFile"><AppIcon name="edit" :size="13" /> 填入编辑器</button>
            <button class="btn btn-sm" @click="copyRunYaml"><AppIcon name="copy" :size="13" /> 复制</button>
            <span class="small muted">填入编辑器后记得在上方设置保存路径再保存</span>
          </div>
        </template>
      </div>
    </div>

    <!-- compose 文件操作卡片 -->
    <div class="panel">
      <div class="panel-head">
        <AppIcon name="compose" :size="15" />
        <h3>Compose 文件操作</h3>
        <div class="spacer" />
        <span v-if="composeAvailable === false" class="badge badge-warn">未安装 Compose 插件</span>
        <span v-else-if="composeAvailable" class="badge badge-ok">插件可用</span>
      </div>
      <div class="panel-body">
      <div v-if="composeAvailable === false" class="error-panel" style="margin-bottom:12px">
        当前发行版内没有 docker compose 插件。可以自动安装（Ubuntu 仓库的 docker-compose-v2，失败自动回退 Docker 官方的 docker-compose-plugin）：
        <div class="row" style="margin-top:10px">
          <button class="btn btn-sm btn-primary" @click="installCompose" :disabled="installing">
            <span v-if="installing" class="spinner" /> <AppIcon v-else name="download" :size="13" />
            {{ installing ? '安装中…' : '自动安装 Compose 插件' }}
          </button>
          <button class="btn btn-sm" @click="checkCompose" :disabled="installing"><AppIcon name="refresh" :size="13" /> 重新检测</button>
        </div>
      </div>
      <div v-if="installLog.length" class="log-viewer" style="margin-bottom:12px; max-height:180px">{{ installLog.join('\n') }}</div>
      <div class="row" style="flex-wrap:wrap">
        <input v-model="composeFile" class="input mono" style="flex:1; min-width:280px"
               placeholder="发行版内路径，如 /home/user/compose.yaml（~ 可用）" />
        <button class="btn btn-sm" @click="loadFile" :disabled="!composeFile.trim()"><AppIcon name="file" :size="13" /> 打开</button>
        <button class="btn btn-sm" @click="loadServices" :disabled="!composeFile.trim()"><AppIcon name="activity" :size="13" /> 状态</button>
      </div>
      <div v-if="services.length" class="table-wrap" style="margin-top:12px">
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

      <template v-if="editing">
        <div class="row" style="margin-top:12px">
          <span class="small muted">正在编辑 <code class="mono">{{ composeFile }}</code></span>
          <div class="spacer"/>
          <button class="btn btn-sm btn-primary" @click="saveFile" :disabled="editorSaving">
            <span v-if="editorSaving" class="spinner" /> 保存
          </button>
          <button class="btn btn-sm" @click="editing=false">关闭编辑</button>
        </div>
        <div ref="cmEl" class="cm-host" style="margin-top:10px" />
        <div v-if="editorErr" class="error-panel" style="margin-top:10px">{{ editorErr }}</div>
        <div class="row" style="margin-top:12px; flex-wrap:wrap">
          <button class="btn btn-sm btn-primary" @click="composeOp('up')" :disabled="opRunning || !composeAvailable"><AppIcon name="play" :size="13" /> Up（启动/重建）</button>
          <button class="btn btn-sm" @click="composeOp('restart')" :disabled="opRunning || !composeAvailable"><AppIcon name="restart" :size="13" /> Restart</button>
          <button class="btn btn-sm btn-danger" @click="confirmAction='down'" :disabled="opRunning || !composeAvailable"><AppIcon name="stop" :size="13" /> Down（停止并移除）</button>
        </div>
        <div v-if="opLog.length" class="log-viewer" style="margin-top:12px; max-height:220px">{{ opLog.join('\n') }}</div>
      </template>
      </div>
    </div>

    <div v-if="loading" class="row muted" style="margin:20px 0"><span class="spinner"/> 加载中...</div>
    <template v-else>
      <div v-if="!projects.length" class="empty">
        <div class="empty-icon"><AppIcon name="compose" :size="24" /></div>
        <div class="empty-title">未发现 Compose 项目</div>
        <div class="empty-desc">使用 docker compose up 启动的项目会自动显示在这里</div>
      </div>
      <div v-for="p in projects" :key="p.name" class="panel">
        <div class="panel-head">
          <AppIcon name="compose" :size="15" />
          <h3>{{ p.name }}</h3>
          <span :class="['badge', p.running === p.containers.length ? 'badge-ok' : 'badge-warn']">{{ p.running }}/{{ p.containers.length }} 运行</span>
          <div class="spacer"/>
          <button class="btn btn-sm" @click="toggle(p.name)">{{ expanded.has(p.name) ? '收起' : '展开' }} 服务</button>
        </div>
        <div v-if="expanded.has(p.name)" class="panel-body" style="padding:4px 16px 12px">
          <div v-for="c in p.containers" :key="c.id" class="row small" style="padding:8px 0; border-bottom:1px solid var(--border)">
            <span :class="['badge', c.state === 'running' ? 'badge-ok' : 'badge-warn']">{{ c.state }}</span>
            <strong>{{ c.name }}</strong><span class="muted">{{ c.image }}</span>
            <div class="spacer"/><span class="mono muted">{{ c.id.slice(0,12) }}</span>
          </div>
        </div>
      </div>
      <div v-if="standalone.length" class="panel">
        <div class="panel-head">
          <h3>独立容器（非 Compose）</h3>
        </div>
        <div class="panel-body small muted">{{ standalone.length }} 个 · 前往「容器」页面管理</div>
      </div>
    </template>

    <ConfirmDialog
      :open="confirmAction === 'down'"
      title="确认 Compose Down"
      :message="`即将停止并移除「${composeFile}」定义的全部容器与网络。\n数据卷默认保留（--volumes 未指定）。确认继续？`"
      confirm-text="确认 Down" danger
      @confirm="composeOp('down')" @cancel="confirmAction=''"
    />
  </div>
</template>

<style scoped>
.cm-host {
  border: 1px solid var(--border);
  border-radius: 8px;
  overflow: hidden;
  min-height: 280px;
  background: var(--bg-2, rgba(127, 127, 127, 0.05));
}
.cm-host :deep(.cm-editor) { min-height: 280px; max-height: 56vh; }
.cm-host :deep(.cm-editor.cm-focused) { outline: none; }
</style>
