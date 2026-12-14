<script setup lang="ts">
import { ref, onMounted, computed } from 'vue'
import { call, AppError } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import VersionCard from '@/components/VersionCard.vue'
import AppUpdateCard from '@/components/AppUpdateCard.vue'
import AppIcon from '@/components/AppIcon.vue'
import type { MirrorPreset, PrefixPreset, Distro } from '@/types'

const store = useAppStore()
const tab = ref('appearance')
const tabs = [
  { id: 'appearance', label: '外观' },
  { id: 'proxy', label: '镜像代理' },
  { id: 'install', label: '安装与连接' },
  { id: 'versions', label: '版本与更新' },
  { id: 'about', label: '关于' },
]

/** 主题卡片：bg 用预览色模拟各主题的实际观感 */
const themeChoices = [
  { value: 'dark', label: '深色', desc: '沉稳专业的深灰蓝，默认主题', icon: 'moon', bg: '#0b0d12', accent: '#6084ff', text: '#e9edf6', muted: '#78839a' },
  { value: 'light', label: '明亮', desc: '清爽通透的冷灰白', icon: 'sun', bg: '#f6f7fb', accent: '#3b63f0', text: '#3c4658', muted: '#9aa3b5' },
  { value: 'system', label: '跟随系统', desc: '随 Windows 深浅模式自动切换', icon: 'monitor', bg: 'linear-gradient(135deg, #0b0d12 50%, #f6f7fb 50%)', accent: '#6084ff', text: '#b6bfd0', muted: '#78839a' },
  { value: 'sepia', label: '护眼', desc: '低蓝光的暖色纸张质感', icon: 'leaf', bg: '#f4efe6', accent: '#b5672f', text: '#514a3f', muted: '#b3a795' },
  { value: 'nord', label: '极光', desc: 'Nord 风格冷蓝灰，对比柔和', icon: 'cloud', bg: '#2e3440', accent: '#88c0d0', text: '#d8dee9', muted: '#7b879b' },
] as const
const presets = ref<{ mirrors: MirrorPreset[]; prefixes: PrefixPreset[] }>({ mirrors: [], prefixes: [] })
const currentMirrors = ref<string[]>([])
/** 待应用的镜像源列表，支持自由添加/删除任意地址 */
const mirrorList = ref<string[]>([])
const customMirror = ref('')
const selectedPrefix = ref('')
const customPrefix = ref('')
const previewImage = ref('nginx:latest')
const previewResult = ref('')
const busy = ref(false)
const log = ref('')
const notice = ref('')
const distros = ref<Distro[]>([])
const confirmInstall = ref(false)

const activePrefixTemplate = computed(() => {
  if (selectedPrefix.value === 'custom') return customPrefix.value
  return presets.value.prefixes.find(p => p.id === selectedPrefix.value)?.template || ''
})

onMounted(async () => {
  try {
    presets.value = await call<{ mirrors: MirrorPreset[]; prefixes: PrefixPreset[] }>('proxy_presets')
    currentMirrors.value = await call<string[]>('proxy_get_mirrors')
    mirrorList.value = [...currentMirrors.value]
    const curPrefix = await call<string>('proxy_get_prefix')
    if (curPrefix) {
      const found = presets.value.prefixes.find(p => p.template === curPrefix)
      if (found) selectedPrefix.value = found.id
      else { selectedPrefix.value = 'custom'; customPrefix.value = curPrefix }
    } else {
      selectedPrefix.value = 'none'
    }
    distros.value = await call<Distro[]>('wsl_list_distros')
    await preview()
  } catch (e) { log.value = (e as Error).message }
})

async function preview() {
  try {
    previewResult.value = await call<string>('proxy_preview', { image: previewImage.value, template: activePrefixTemplate.value })
  } catch { previewResult.value = previewImage.value }
}

/** 添加一个镜像源（自动去重、校验协议） */
function addMirror(url: string) {
  const u = (url || '').trim().replace(/\/+$/, '')
  if (!u) { notice.value = '请输入镜像源地址'; return }
  if (!/^https?:\/\//i.test(u)) { notice.value = '镜像源地址必须以 http:// 或 https:// 开头'; return }
  if (mirrorList.value.includes(u)) { notice.value = '该镜像源已在列表中'; return }
  mirrorList.value.push(u)
  notice.value = ''
}

function removeMirror(url: string) {
  mirrorList.value = mirrorList.value.filter(m => m !== url)
}

async function applyMirrors() {
  const list = mirrorList.value.map(s => s.trim()).filter(Boolean)
  busy.value = true; log.value = `▶ 配置 registry-mirrors（${list.length} 个）...`
  try {
    const r = await call<any>('proxy_set_mirrors', { mirrors: list })
    log.value += `\n${r.output}`
    currentMirrors.value = list
    notice.value = list.length ? '镜像加速已配置并重启引擎' : '已清空镜像源，恢复直连 Docker Hub'
    await store.refreshHealth()
  } catch (e) { const err = e as AppError; log.value += `\n✗ ${err.message}\n${err.detail || ''}` }
  finally { busy.value = false }
}

async function applyPrefix() {
  const t = activePrefixTemplate.value
  await store.savePrefix(t)
  await preview()
  notice.value = t && t !== '{image}' ? '拉取前缀代理已启用' : '已关闭前缀代理'
}

async function testProxy() {
  busy.value = true; log.value = '▶ 测试镜像拉取（alpine 极小镜像）...'
  try {
    const r = await call<any>('proxy_test', { image: 'alpine:latest' })
    log.value += `\n${r.output}`
    if (r.success) notice.value = '镜像拉取测试成功'
  } catch (e) { log.value += `\n✗ ${(e as Error).message}` }
  finally { busy.value = false }
}

async function installDocker() {
  confirmInstall.value = false
  busy.value = true; log.value = '▶ 安装 Docker（apt）...'
  try {
    const r = await call<any>('install_docker')
    log.value += `\n${r.output}`
    notice.value = 'Docker 安装完成'
    await store.refreshHealth()
  } catch (e) { const err = e as AppError; log.value += `\n✗ ${err.message}\n${err.detail || ''}` }
  finally { busy.value = false }
}

async function configureDaemon() {
  busy.value = true; log.value = '▶ 配置 daemon TCP 端点...'
  try {
    const r = await call<any>('configure_daemon')
    log.value += `\n${r.output}`
    await store.refreshHealth()
  } catch (e) { log.value += `\n✗ ${(e as Error).message}` }
  finally { busy.value = false }
}
</script>

<template>
  <div class="page">
    <div class="page-head">
      <div><div class="page-title">设置</div><div class="page-sub">镜像代理、Docker 连接与版本更新</div></div>
    </div>

    <div class="tabs">
      <button
        v-for="t in tabs" :key="t.id"
        :class="['tab', tab === t.id ? 'active' : '']"
        @click="tab = t.id"
      >{{ t.label }}</button>
    </div>

    <div v-if="notice" class="badge badge-ok" style="align-self:flex-start">{{ notice }}</div>

    <!-- 外观主题 -->
    <template v-if="tab === 'appearance'">
      <div class="panel">
        <div class="panel-head">
          <AppIcon name="palette" :size="15" />
          <h3>主题外观</h3>
          <div class="spacer" />
          <span class="badge badge-neutral small">当前：{{ themeChoices.find(t => t.value === store.themeMode)?.label }}</span>
        </div>
        <div class="panel-body">
          <div class="small muted" style="margin-bottom:14px; line-height:1.7">
            选择适合当前环境的界面主题。「跟随系统」会随 Windows 的深色 / 浅色模式自动切换，无需手动调整。
            侧栏底部的图标也可快速切换。
          </div>
          <div class="theme-grid">
            <button
              v-for="t in themeChoices" :key="t.value"
              class="theme-card" :class="{ active: store.themeMode === t.value }"
              @click="store.setThemeMode(t.value)"
            >
              <span class="theme-preview" :style="{ background: t.bg }">
                <span class="tp-rail" :style="{ background: t.accent }" />
                <span class="tp-body">
                  <span class="tp-bar" :style="{ background: t.text }" />
                  <span class="tp-bar short" :style="{ background: t.muted }" />
                  <span class="tp-chip" :style="{ background: t.accent }" />
                </span>
              </span>
              <span class="theme-card-foot">
                <span class="theme-card-title"><AppIcon :name="t.icon" :size="13" /> {{ t.label }}</span>
                <span class="theme-card-desc">{{ t.desc }}</span>
              </span>
              <span v-if="store.themeMode === t.value" class="theme-card-check"><AppIcon name="check" :size="12" /></span>
            </button>
          </div>
        </div>
      </div>
    </template>

    <!-- 镜像代理 -->
    <template v-if="tab === 'proxy'">
      <div class="panel">
        <div class="panel-head">
          <AppIcon name="networks" :size="15" />
          <h3>国内网络加速</h3>
        </div>
        <div class="panel-body small muted" style="line-height:1.8">
          国内网络直连 Docker Hub 常失败。这里提供两种方式：<br />
          <strong style="color:var(--text-2)">① registry-mirrors</strong>：写入 daemon 配置（引擎级，对所有拉取生效，需重启引擎）。<br />
          <strong style="color:var(--text-2)">② 拉取前缀</strong>：拉取时自动给镜像名加代理前缀（应用级，不修改引擎配置）。
        </div>
      </div>

      <!-- 方式一 -->
      <div class="panel">
        <div class="panel-head">
          <h3>方式一 · registry-mirrors（引擎级）</h3>
        </div>
        <div class="panel-body">
          <div class="field">
            <label>添加自定义镜像源</label>
            <div class="row">
              <input
                v-model="customMirror"
                class="input mono"
                style="flex:1"
                placeholder="https://docker.m.daocloud.io"
                @keyup.enter="addMirror(customMirror); customMirror=''"
              />
              <button class="btn btn-primary" @click="addMirror(customMirror); customMirror=''">添加</button>
            </div>
            <div class="small muted" style="margin-top:6px">可添加任意 registry-mirrors 地址，支持多个，Docker 会按顺序尝试。</div>
          </div>

          <div class="field">
            <label>常用镜像源（点击添加）</label>
            <div class="row" style="flex-wrap:wrap">
              <button
                v-for="m in presets.mirrors" :key="m.id"
                class="btn btn-sm"
                :disabled="!m.url"
                :title="m.description"
                @click="addMirror(m.url)"
              >{{ m.name }}</button>
            </div>
            <div class="small muted" style="margin-top:6px">阿里云需在控制台获取专属地址后，用上方输入框添加。</div>
          </div>

          <div class="field">
            <label>当前镜像源列表（{{ mirrorList.length }}）</label>
            <div v-for="m in mirrorList" :key="m" class="row small" style="padding:7px 0; border-top:1px solid var(--border)">
              <code class="mono">{{ m }}</code>
              <div class="spacer" />
              <button class="btn btn-sm btn-ghost" @click="removeMirror(m)">移除</button>
            </div>
            <div v-if="!mirrorList.length" class="small muted" style="padding:6px 0">暂无镜像源，将直连 Docker Hub</div>
          </div>

          <div class="row" style="margin-top:12px">
            <button class="btn btn-primary" :disabled="busy" @click="applyMirrors">
              <span v-if="busy" class="spinner" /> 应用并重启引擎
            </button>
            <span v-if="currentMirrors.length" class="small muted">当前生效：{{ currentMirrors.length }} 个</span>
          </div>
        </div>
      </div>

      <!-- 方式二 -->
      <div class="panel">
        <div class="panel-head">
          <h3>方式二 · 拉取前缀代理（应用级）</h3>
        </div>
        <div class="panel-body">
          <div class="field">
            <label>前缀模板（{image} 为镜像名占位符）</label>
            <select v-model="selectedPrefix" class="select" @change="preview">
              <option v-for="p in presets.prefixes" :key="p.id" :value="p.id">{{ p.name }} — {{ p.description }}</option>
            </select>
          </div>
          <div v-if="selectedPrefix === 'custom'" class="field">
            <label>自定义前缀模板</label>
            <input v-model="customPrefix" class="input mono" placeholder="docker.m.daocloud.io/{image}" @input="preview" />
          </div>
          <div class="field" style="margin-top:10px">
            <label>预览：输入镜像名，查看实际拉取地址</label>
            <div class="row">
              <input v-model="previewImage" class="input mono" style="max-width:300px" @input="preview" />
              <span class="muted">→</span>
              <code class="mono badge badge-info">{{ previewResult }}</code>
            </div>
          </div>
          <button class="btn btn-primary" :disabled="busy" @click="applyPrefix">保存前缀设置</button>
        </div>
      </div>

      <div class="panel">
        <div class="panel-head">
          <h3>测试代理</h3>
        </div>
        <div class="panel-body row" style="justify-content:space-between; flex-wrap:wrap">
          <span class="small muted">拉取 alpine 极小镜像验证加速是否生效</span>
          <button class="btn" :disabled="busy" @click="testProxy">
            <span v-if="busy" class="spinner" /> 测试拉取 alpine
          </button>
        </div>
      </div>
    </template>

    <!-- 安装与连接 -->
    <template v-if="tab === 'install'">
      <div class="panel">
        <div class="panel-head">
          <AppIcon name="workspace" :size="15" />
          <h3>目标发行版</h3>
        </div>
        <div class="panel-body">
          <select class="select" :value="store.distro" @change="store.setDistro(($event.target as HTMLSelectElement).value)">
            <option v-for="d in distros" :key="d.name" :value="d.name">{{ d.name }} ({{ d.state }})</option>
          </select>
        </div>
      </div>

      <div class="panel">
        <div class="panel-head">
          <AppIcon name="containers" :size="15" />
          <h3>Docker Engine 连接</h3>
          <div class="spacer" />
          <span :class="['badge', store.apiOnline ? 'badge-ok' : 'badge-err']">{{ store.engineStatusText }}</span>
        </div>
        <div class="panel-body">
          <div class="kv-row"><span class="kv-key">API 端点</span><span class="kv-val mono">http://127.0.0.1:2375</span></div>
          <div class="kv-row"><span class="kv-key">引擎版本</span><span class="kv-val mono">{{ store.health?.docker_version || '—' }}</span></div>
          <div class="row" style="margin-top:14px; flex-wrap:wrap">
            <button class="btn" @click="configureDaemon"><span v-if="busy" class="spinner" /> 配置 TCP:2375 端点</button>
            <button class="btn" @click="confirmInstall=true"><AppIcon name="download" :size="13" /> 安装 Docker</button>
            <button class="btn" @click="store.refreshHealth()"><AppIcon name="refresh" :size="13" /> 测试连接</button>
          </div>
          <div class="small muted" style="margin-top:12px; line-height:1.7">
            注意：TCP 端点仅绑定 localhost，但本机其他进程可访问（等同 root 权限）。生产环境请使用 TLS 或 Named Pipe 桥接。
          </div>
        </div>
      </div>
    </template>

    <!-- 版本与更新 -->
    <template v-if="tab === 'versions'">
      <AppUpdateCard />
      <VersionCard />
    </template>

    <!-- 关于 -->
    <template v-if="tab === 'about'">
      <div class="panel">
        <div class="panel-head">
          <AppIcon name="logo" :size="15" />
          <h3>wsldock</h3>
        </div>
        <div class="panel-body">
          <div class="small" style="line-height:1.9">
            Windows + WSL2 Docker 桌面管理器，Tauri 2 + Rust + Vue 3 + TypeScript。<br />
            参考 berth 的原生理念，提供 Docker Desktop 式的安装、迁移与管理能力。
          </div>
          <div class="grid-3" style="margin-top:16px">
            <div class="check-item">数据安全优先于自动化</div>
            <div class="check-item">状态真实优先于界面好看</div>
            <div class="check-item">可恢复优先于一键操作</div>
          </div>
        </div>
      </div>
    </template>

    <div v-if="log" class="panel">
      <div class="panel-head">
        <h3>操作日志</h3>
        <span class="small muted">安装 / 升级类任务在完成后汇总输出，进度非实时</span>
        <div class="spacer" />
        <button class="btn btn-sm" @click="log=''">清空</button>
      </div>
      <div class="panel-body flush">
        <div class="log-viewer" style="max-height:260px; border:none; border-radius:0">{{ log }}</div>
      </div>
    </div>

    <ConfirmDialog
      :open="confirmInstall"
      title="确认安装 Docker"
      message="将在目标发行版内通过 apt 安装 Docker Engine，并配置 TCP 端点与用户权限。"
      confirm-text="确认安装"
      @confirm="installDocker" @cancel="confirmInstall=false"
    />
  </div>
</template>

<style scoped>
.theme-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(206px, 1fr));
  gap: 12px;
}
.theme-card {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 10px;
  text-align: left;
  cursor: pointer;
  background: var(--panel-2);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  transition: border-color .15s ease, background .15s ease, box-shadow .15s ease;
}
.theme-card:hover { border-color: var(--border-strong); background: var(--panel-3); }
.theme-card.active { border-color: var(--accent); box-shadow: var(--ring); }
.theme-preview {
  display: flex;
  height: 74px;
  border-radius: 8px;
  overflow: hidden;
  border: 1px solid rgba(127, 127, 127, .25);
}
.tp-rail { width: 22px; flex: none; opacity: .85; }
.tp-body { flex: 1; padding: 11px; display: flex; flex-direction: column; gap: 6px; }
.tp-bar { display: block; height: 5px; width: 72%; border-radius: 3px; opacity: .85; }
.tp-bar.short { width: 46%; height: 4px; opacity: .55; }
.tp-chip { display: block; height: 12px; width: 36px; border-radius: 4px; margin-top: auto; opacity: .9; }
.theme-card-foot { display: flex; flex-direction: column; gap: 3px; padding: 0 2px 2px; }
.theme-card-title {
  display: flex; align-items: center; gap: 6px;
  font-size: 12.5px; font-weight: 600; color: var(--text);
}
.theme-card-desc { font-size: 11px; color: var(--muted); line-height: 1.4; }
.theme-card-check {
  position: absolute;
  top: 16px; right: 16px;
  width: 20px; height: 20px;
  border-radius: 50%;
  display: grid; place-items: center;
  background: var(--accent);
  color: var(--on-accent);
  box-shadow: var(--shadow-xs);
}
</style>
