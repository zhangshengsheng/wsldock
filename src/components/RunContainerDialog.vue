<script setup lang="ts">
import { ref, computed, watch } from 'vue'
import { call, errorText, tryCall } from '@/services/tauri'
import AppIcon from '@/components/AppIcon.vue'

/** 编辑/克隆时的预填配置 */
export interface RunPrefill {
  name: string
  cmdText: string
  envs: Array<{ key: string; value: string }>
  binds: Array<{ host: string; container: string; ro: boolean }>
  ports: Array<{ host: string; container: string }>
  restart_policy: string
  working_dir: string
  network: string
  auto_remove: boolean
  privileged: boolean
  tty: boolean
  gpus: boolean
}

const props = defineProps<{
  open: boolean
  image: string
  /** 预填配置（编辑/克隆时传入） */
  initial?: RunPrefill | null
  /** 编辑模式：提交时替换原容器 */
  editTarget?: { id: string; name: string; running: boolean } | null
}>()
const emit = defineEmits<{ close: []; done: [name: string] }>()

type PortRow = { host: string; container: string }
type EnvRow = { key: string; value: string }
type BindRow = { host: string; container: string; ro: boolean }

const name = ref('')
const ports = ref<PortRow[]>([])
const envs = ref<EnvRow[]>([])
const binds = ref<BindRow[]>([])
const cmd = ref('')
const workingDir = ref('')
const restartPolicy = ref('unless-stopped')
const network = ref('default')
const autoRemove = ref(false)
const privileged = ref(false)
const startNow = ref(true)
const tty = ref(false)
const gpus = ref(false)
const submitting = ref(false)
const error = ref('')
const networks = ref<{ name: string; driver: string }[]>([])

const isEdit = computed(() => !!props.editTarget)

const RESTART_POLICIES = [
  { value: 'no', label: '不自动重启 (no)' },
  { value: 'unless-stopped', label: '除非手动停止 (unless-stopped)' },
  { value: 'always', label: '总是重启 (always)' },
  { value: 'on-failure', label: '异常退出时重启 (on-failure)' },
]

/** 由镜像名推导一个合法的容器名，如 nginx:latest -> nginx-1 */
function suggestName(img: string) {
  const base = img.split('@')[0].split('/').pop() || 'container'
  const repo = base.split(':')[0] || 'container'
  return `${repo.replace(/[^a-zA-Z0-9_.-]/g, '')}-1`
}

watch(() => props.open, async (v) => {
  if (!v) return
  error.value = ''
  if (props.initial) {
    // 编辑 / 克隆：按传入配置预填
    const p = props.initial
    name.value = p.name
    ports.value = p.ports.map(x => ({ ...x }))
    envs.value = p.envs.map(x => ({ ...x }))
    binds.value = p.binds.map(x => ({ ...x }))
    cmd.value = p.cmdText
    workingDir.value = p.working_dir
    restartPolicy.value = p.auto_remove ? 'no' : (p.restart_policy || 'no')
    network.value = p.network || 'default'
    autoRemove.value = p.auto_remove
    privileged.value = p.privileged
    tty.value = p.tty
    gpus.value = p.gpus
    startNow.value = props.editTarget ? props.editTarget.running : true
  } else {
    name.value = suggestName(props.image)
    ports.value = []
    envs.value = []
    binds.value = []
    cmd.value = ''
    workingDir.value = ''
    restartPolicy.value = 'unless-stopped'
    network.value = 'default'
    autoRemove.value = false
    privileged.value = false
    startNow.value = true
    tty.value = false
    gpus.value = false
  }
  const list = await tryCall<{ name: string; driver: string }[]>('docker_list_networks')
  networks.value = (list || []).filter(n => n.name && n.name !== 'host' && n.name !== 'none')
})

const portHint = computed(() => ports.value.some(p => p.host && p.container))

function addPort() { ports.value.push({ host: '', container: '' }) }
function addEnv() { envs.value.push({ key: '', value: '' }) }
function addBind() { binds.value.push({ host: '', container: '', ro: false }) }

function buildSpec() {
  const cleanPorts = ports.value
    .filter(p => p.container.trim())
    .map(p => ({ host: p.host.trim(), container: p.container.trim() }))
  const cleanEnv = envs.value
    .filter(e => e.key.trim())
    .map(e => `${e.key.trim()}=${e.value}`)
  const cleanBinds = binds.value
    .filter(b => b.host.trim() && b.container.trim())
    .map(b => `${b.host.trim()}:${b.container.trim()}${b.ro ? ':ro' : ''}`)
  // 命令按空白切分（与 docker run 的 shell 分词一致，不支持引号嵌套）
  const cmdArr = cmd.value.trim() ? cmd.value.trim().split(/\s+/) : []
  return {
    image: props.image,
    name: name.value.trim(),
    cmd: cmdArr,
    env: cleanEnv,
    binds: cleanBinds,
    ports: cleanPorts,
    restart_policy: autoRemove.value ? 'no' : restartPolicy.value,
    working_dir: workingDir.value.trim(),
    network: network.value === 'default' ? '' : network.value,
    auto_remove: autoRemove.value,
    privileged: privileged.value,
    tty: tty.value,
    gpus: gpus.value,
  }
}

/** 等价 docker run 命令预览 */
const runCommand = computed(() => {
  const s = buildSpec()
  const parts = ['docker run -d']
  if (s.name) parts.push(`--name ${s.name}`)
  if (s.restart_policy !== 'no') parts.push(`--restart ${s.restart_policy}`)
  for (const p of s.ports) parts.push(`-p ${p.host || p.container.split('/')[0]}:${p.container}`)
  for (const e of s.env) parts.push(`-e "${e}"`)
  for (const b of s.binds) parts.push(`-v ${b}`)
  if (s.working_dir) parts.push(`-w ${s.working_dir}`)
  if (s.network) parts.push(`--network ${s.network}`)
  if (s.auto_remove) parts.push('--rm')
  if (s.privileged) parts.push('--privileged')
  if (s.gpus) parts.push('--gpus all')
  if (s.tty) parts.push('-t')
  parts.push(props.image || '<镜像>')
  if (s.cmd.length) parts.push(s.cmd.join(' '))
  return parts.join(' ')
})

async function submitEdit() {
  const t = props.editTarget!
  const spec = buildSpec()
  const sameName = spec.name === t.name
  const wasRunning = t.running
  // 同名重建：必须先删旧容器；异名：先建新再删旧，失败时不影响原容器
  if (sameName) {
    if (wasRunning) await call('docker_stop_container', { id: t.id })
    await call('docker_remove_container', { id: t.id, force: true })
  }
  const res = await call<{ id: string; name: string }>('docker_run_container', { spec, start: false })
  if (!sameName) {
    if (wasRunning) await call('docker_stop_container', { id: t.id })
    await call('docker_remove_container', { id: t.id, force: true })
  }
  if (wasRunning) await call('docker_start_container', { id: res.id })
  emit('done', res.name || spec.name)
  emit('close')
}

async function submit() {
  if (submitting.value) return
  submitting.value = true
  error.value = ''
  try {
    if (isEdit.value) {
      await submitEdit()
    } else {
      const res = await call<{ id: string; name: string; started: boolean }>('docker_run_container', {
        spec: buildSpec(),
        start: startNow.value,
      })
      emit('done', res.name || name.value)
      emit('close')
    }
  } catch (e) {
    error.value = errorText(e)
  } finally {
    submitting.value = false
  }
}
</script>

<template>
  <div v-if="open" class="overlay" @click.self="emit('close')">
    <div class="modal" style="width:min(760px, 94vw); max-height:92vh; overflow-y:auto">
      <h3 style="display:flex; align-items:center; gap:8px">
        <AppIcon name="play" :size="17" />
        {{ isEdit ? `编辑容器（${editTarget?.name}）` : '运行容器' }}
      </h3>
      <div class="small muted" style="margin-top:-6px; margin-bottom:16px">
        镜像 <code class="mono">{{ image }}</code>
        <template v-if="isEdit">
          · 保存后将以新配置<strong>替换原容器</strong>（{{ editTarget?.running ? '并重新启动' : '保持停止状态' }}）
        </template>
      </div>

      <div class="form-grid">
        <div class="field">
          <label>容器名称</label>
          <input v-model="name" class="input" placeholder="留空则由 Docker 自动命名" />
        </div>
        <div class="field">
          <label>重启策略</label>
          <select v-model="restartPolicy" class="select" :disabled="autoRemove">
            <option v-for="p in RESTART_POLICIES" :key="p.value" :value="p.value">{{ p.label }}</option>
          </select>
        </div>
      </div>

      <!-- 端口映射 -->
      <div class="section-head">
        <span>端口映射</span>
        <button class="btn btn-sm" @click="addPort">+ 添加</button>
      </div>
      <div v-if="!ports.length" class="small muted" style="margin:-2px 0 12px">未映射端口（容器仅内部可访问）</div>
      <div v-for="(p, i) in ports" :key="'p' + i" class="row" style="margin-bottom:8px">
        <input v-model="p.host" class="input mono" style="flex:1" placeholder="宿主端口 8080" />
        <span class="muted">:</span>
        <input v-model="p.container" class="input mono" style="flex:1" placeholder="容器端口 80" />
        <button class="btn btn-sm" @click="ports.splice(i, 1)">移除</button>
      </div>

      <!-- 环境变量 -->
      <div class="section-head">
        <span>环境变量</span>
        <button class="btn btn-sm" @click="addEnv">+ 添加</button>
      </div>
      <div v-if="!envs.length" class="small muted" style="margin:-2px 0 12px">无</div>
      <div v-for="(e, i) in envs" :key="'e' + i" class="row" style="margin-bottom:8px">
        <input v-model="e.key" class="input mono" style="flex:1" placeholder="KEY" />
        <span class="muted">=</span>
        <input v-model="e.value" class="input mono" style="flex:1.4" placeholder="VALUE" />
        <button class="btn btn-sm" @click="envs.splice(i, 1)">移除</button>
      </div>

      <!-- 目录挂载 -->
      <div class="section-head">
        <span>目录挂载</span>
        <button class="btn btn-sm" @click="addBind">+ 添加</button>
      </div>
      <div v-if="!binds.length" class="small muted" style="margin:-2px 0 12px">无</div>
      <div v-for="(b, i) in binds" :key="'b' + i" class="row" style="margin-bottom:8px">
        <input v-model="b.host" class="input mono" style="flex:1" placeholder="宿主路径 /home/user/data" />
        <span class="muted">:</span>
        <input v-model="b.container" class="input mono" style="flex:1" placeholder="容器路径 /data" />
        <label class="small muted row" style="gap:4px; white-space:nowrap">
          <input v-model="b.ro" type="checkbox" /> 只读
        </label>
        <button class="btn btn-sm" @click="binds.splice(i, 1)">移除</button>
      </div>

      <div class="form-grid" style="margin-top:14px">
        <div class="field">
          <label>启动命令（可选，覆盖镜像 CMD）</label>
          <input v-model="cmd" class="input mono" placeholder="如 nginx -g 'daemon off;'" />
        </div>
        <div class="field">
          <label>工作目录（可选）</label>
          <input v-model="workingDir" class="input mono" placeholder="/app" />
        </div>
      </div>

      <div class="form-grid">
        <div class="field">
          <label>网络</label>
          <select v-model="network" class="select">
            <option value="default">默认 (bridge)</option>
            <option v-for="n in networks" :key="n.name" :value="n.name">{{ n.name }} · {{ n.driver }}</option>
          </select>
        </div>
        <div class="field">
          <label>选项</label>
          <div class="row" style="flex-wrap:wrap; gap:14px; padding-top:6px">
            <label v-if="!isEdit" class="small row" style="gap:6px"><input v-model="startNow" type="checkbox" /> 创建后立即启动</label>
            <label class="small row" style="gap:6px"><input v-model="autoRemove" type="checkbox" /> 退出后自动删除</label>
            <label class="small row" style="gap:6px"><input v-model="privileged" type="checkbox" /> 特权模式</label>
            <label class="small row" style="gap:6px"><input v-model="gpus" type="checkbox" /> 显卡 (GPU)</label>
            <label class="small row" style="gap:6px"><input v-model="tty" type="checkbox" /> 分配 TTY</label>
          </div>
        </div>
      </div>

      <div v-if="gpus" class="small muted" style="margin-top:4px">
        等价 <code class="mono">--gpus all</code>：需要宿主有 NVIDIA GPU，且 WSL 内已安装 NVIDIA Container Toolkit
      </div>
      <div v-if="portHint" class="small muted" style="margin-top:4px">
        提示：容器内服务需监听 <code class="mono">0.0.0.0</code> 才能被宿主访问（监听 127.0.0.1 则映射无效）
      </div>

      <!-- docker run 命令预览 -->
      <div class="section-head"><span>等价命令预览</span></div>
      <pre class="cmd-preview mono">{{ runCommand }}</pre>

      <div v-if="error" class="error-panel" style="margin-top:14px">{{ error }}</div>

      <div class="modal-actions">
        <button class="btn" @click="emit('close')">取消</button>
        <button class="btn btn-primary" :disabled="submitting" @click="submit">
          <span v-if="submitting" class="spinner" />
          <AppIcon v-else name="play" :size="14" />
          {{ isEdit ? '保存并替换' : (startNow ? '创建并启动' : '仅创建') }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.form-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 0 14px; }
.section-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--muted);
  margin: 16px 0 8px;
  padding-bottom: 6px;
  border-bottom: 1px solid var(--border);
  letter-spacing: .03em;
}
.cmd-preview {
  background: var(--bg-2);
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  padding: 10px 12px;
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
  word-break: break-all;
  margin: 0;
  color: var(--text-2);
}
</style>
