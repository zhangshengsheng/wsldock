<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { call, AppError } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import { open as openDialog, save as saveDialog } from '@tauri-apps/plugin-dialog'

const store = useAppStore()
const dd = ref<any>(null)
const busy = ref(false)
const log = ref('')
const notice = ref('')
const targetDistro = ref('')
const installPath = ref('')
const tarPath = ref('')

const confirmAction = ref('')
const confirmPhrase = ref('')
const reinstallTarget = ref('')

async function load() {
  busy.value = true
  try {
    dd.value = await call<any>('dd_detect')
    if (!targetDistro.value) targetDistro.value = store.distro
  } catch (e) { log.value = (e as Error).message }
  finally { busy.value = false }
}

async function pickTar() {
  const p = await saveDialog({ title: '选择迁移归档保存位置', defaultPath: 'dd-docker-data.tar.gz', filters: [{ name: '归档', extensions: ['gz', 'tar'] }] })
  if (p) tarPath.value = p
}

async function pickInstallDir() {
  const p = await openDialog({ title: '选择 WSL 发行版安装目录', directory: true })
  if (p) installPath.value = p
}

async function migrate() {
  confirmAction.value = ''
  log.value = '▶ 开始迁移 Docker Desktop 数据...'
  try {
    const r = await call<any>('dd_migrate', { targetDistro: targetDistro.value, tarPath: tarPath.value || 'C:/Windows/Temp/dd-docker-data.tar.gz' })
    log.value += `\n${r.output}`
    notice.value = '✓ 数据迁移完成，请校验镜像/容器/卷后决定是否卸载 Docker Desktop'
    await store.refreshHealth()
  } catch (e) { const err = e as AppError; log.value += `\n✗ ${err.message}\n${err.detail || ''}` }
}

async function uninstall() {
  confirmAction.value = ''
  log.value = '▶ 开始卸载 Docker Desktop...'
  try {
    const r = await call<any>('dd_uninstall')
    log.value += `\n${r.output}\n\n注意：发行版注销与应用卸载结果已分别列出。`
    await load()
  } catch (e) { const err = e as AppError; log.value += `\n✗ ${err.message}\n${err.detail || ''}` }
}

async function installAtLocation() {
  if (!installPath.value) return
  log.value = `▶ 安装发行版到 ${installPath.value}...`
  try {
    const r = await call<any>('wsl_install_at_location', { distro: targetDistro.value, location: installPath.value })
    log.value += `\n${r.output}`
    await load()
  } catch (e) { log.value += `\n✗ ${(e as Error).message}` }
}

async function backupFirst() {
  // 重装前导出备份的提示入口
  log.value = '▶ 导出备份请在 WSL 终端执行：\nwsl --export ' + (reinstallTarget.value || store.distro) + ' <备份路径>.tar\n\n或使用 Windows 命令行：wsl.exe --export ...'
}

async function doReinstall() {
  confirmAction.value = ''
  const target = reinstallTarget.value || targetDistro.value
  log.value = `▶ 重新安装 WSL 发行版 ${target}...\n⚠ 该发行版全部数据将被删除。`
  try {
    const r = await call<any>('wsl_reinstall', { distro: target, location: null })
    log.value += `\n${r.output}`
    notice.value = '✓ 重装指令已执行，首次启动可能需要初始化'
    await load()
  } catch (e) { const err = e as AppError; log.value += `\n✗ ${err.message}\n${err.detail || ''}` }
}

const isConfirm = (a: string) => confirmAction.value === a
const phraseFor = (a: string) => a === 'reinstall' ? 'REINSTALL WSL' : a === 'uninstall' ? 'UNINSTALL DOCKER DESKTOP' : 'MIGRATE DOCKER DATA'

onMounted(load)
</script>

<template>
  <div>
    <div class="row"><div><div class="page-title">迁移与重装</div><div class="page-sub">Docker Desktop 迁移、卸载与 WSL 高级维护</div></div>
      <div class="spacer"/><button class="btn btn-sm" @click="load" :disabled="busy">🔄 重新检测</button></div>

    <div v-if="notice" class="badge badge-ok" style="margin-top:12px">{{ notice }}</div>

    <!-- 检测 -->
    <div class="card" style="margin-top:16px">
      <div class="card-title">Docker Desktop 检测</div>
      <div v-if="busy" class="row"><span class="spinner"/> 检测中...</div>
      <div v-else-if="dd" class="grid-2 small">
        <div>Windows 应用：<span :class="['badge', dd.app_installed ? 'badge-ok' : 'badge-warn']">{{ dd.app_installed ? '已安装' : '未安装' }}</span></div>
        <div>数据发行版：<span :class="['badge', dd.data_distro_exists ? 'badge-ok' : 'badge-warn']">{{ dd.data_distro_exists ? '存在' : '不存在' }}</span></div>
        <div>引擎发行版：<span :class="['badge', dd.engine_distro_exists ? 'badge-ok' : 'badge-warn']">{{ dd.engine_distro_exists ? '存在' : '不存在' }}</span></div>
        <div>数据大小：<strong>{{ dd.data_size_hint || '未知' }}</strong></div>
        <div v-if="dd.data_distro_exists">镜像 {{ dd.images }} · 容器 {{ dd.containers }} · 卷 {{ dd.volumes }}</div>
      </div>
    </div>

    <!-- 迁移 -->
    <div class="card" style="margin-top:14px">
      <div class="card-title">① 迁移 Docker Desktop 数据到 WSL Docker</div>
      <div class="small muted">把 docker-desktop-data 的 /var/lib/docker 导入到目标发行版（需已安装 Docker）。</div>
      <div class="badge badge-warn" style="margin-top:8px">
        ⚠ 原始数据盘复制方式（灾难恢复级）：迁移前会强制预检——Docker Desktop 必须已完全退出（含引擎进程），
        打包后做 SHA-256 传输校验；属主/权限按原样保留。日常迁移建议等待后续版本提供的逻辑迁移向导。
      </div>
      <div class="grid-2" style="margin-top:12px">
        <div class="field"><label>目标发行版</label><input v-model="targetDistro" class="input" placeholder="Ubuntu" /></div>
        <div class="field"><label>临时归档路径</label><div class="row"><input v-model="tarPath" class="input" placeholder="C:/Windows/Temp/dd-docker-data.tar.gz" /><button class="btn btn-sm" @click="pickTar">选择</button></div></div>
      </div>
      <button class="btn btn-primary" :disabled="busy || !dd?.data_distro_exists" @click="confirmAction='migrate'">📦 迁移数据</button>
      <span v-if="!dd?.data_distro_exists" class="small muted" style="margin-left:10px">未检测到 Docker Desktop 数据发行版</span>
    </div>

    <!-- 卸载 -->
    <div class="card" style="margin-top:14px">
      <div class="card-title">② 卸载 Docker Desktop</div>
      <div class="small muted">注销内部发行版 + winget 卸载应用。请先确认数据已迁移。两项结果会分别报告。</div>
      <div style="margin-top:12px"><button class="btn btn-danger" :disabled="busy" @click="confirmAction='uninstall'">🗑 卸载 Docker Desktop</button></div>
    </div>

    <!-- 指定盘安装 / 重装 -->
    <div class="card" style="margin-top:14px">
      <div class="card-title">③ WSL 指定盘安装与重装</div>
      <div class="grid-2" style="margin-top:12px">
        <div class="field"><label>发行版名称</label><input v-model="targetDistro" class="input" /></div>
        <div class="field"><label>安装盘目录（留空用默认）</label><div class="row"><input v-model="installPath" class="input" placeholder="D:\\WSL\\Ubuntu" /><button class="btn btn-sm" @click="pickInstallDir">选择</button></div></div>
      </div>
      <div class="row">
        <button class="btn" :disabled="busy || !installPath" @click="installAtLocation">💽 安装到指定盘</button>
        <button class="btn" @click="backupFirst">💾 重装前备份说明</button>
        <button class="btn btn-danger" :disabled="busy" @click="confirmAction='reinstall'; reinstallTarget=targetDistro">♻ 重新安装 WSL（清空数据）</button>
      </div>
    </div>

    <!-- 日志 -->
    <div v-if="log" class="card" style="margin-top:14px">
      <div class="card-title">执行日志</div>
      <div class="log-viewer" style="max-height:300px">{{ log }}</div>
    </div>

    <ConfirmDialog
      :open="!!confirmAction"
      :title="confirmAction === 'reinstall' ? '⚠ 确认重装 WSL 发行版' : confirmAction === 'uninstall' ? '⚠ 确认卸载 Docker Desktop' : '⚠ 确认迁移数据'"
      :message="confirmAction === 'reinstall'
        ? `即将注销并重装「${reinstallTarget}」，该发行版全部数据将被永久删除。不可撤销。`
        : confirmAction === 'uninstall'
        ? '即将注销 Docker Desktop 内部发行版并卸载 Windows 应用。发行版内数据将丢失，请先确认已迁移。'
        : `即将把 docker-desktop-data 的数据导入到「${targetDistro}」。迁移期间相关容器不可用，目标原数据会先备份。`"
      :confirm-text="confirmAction === 'reinstall' ? '确认重装' : confirmAction === 'uninstall' ? '确认卸载' : '确认迁移'"
      danger
      :require-phrase="phraseFor(confirmAction)"
      @confirm="confirmAction === 'reinstall' ? doReinstall() : confirmAction === 'uninstall' ? uninstall() : migrate()"
      @cancel="confirmAction=''"
    />
  </div>
</template>
