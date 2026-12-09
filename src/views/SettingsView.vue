<script setup lang="ts">
import { ref, onMounted, computed } from 'vue'
import { call, AppError } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import VersionCard from '@/components/VersionCard.vue'
import type { MirrorPreset, PrefixPreset, Distro } from '@/types'

const store = useAppStore()
const tab = ref('proxy')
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
  if (!/^https?:\/\//i.test(u)) { notice.value = '✗ 镜像源地址必须以 http:// 或 https:// 开头'; return }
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
    notice.value = list.length ? '✓ 镜像加速已配置并重启引擎' : '✓ 已清空镜像源，恢复直连 Docker Hub'
    await store.refreshHealth()
  } catch (e) { const err = e as AppError; log.value += `\n✗ ${err.message}\n${err.detail || ''}` }
  finally { busy.value = false }
}

async function applyPrefix() {
  const t = activePrefixTemplate.value
  await store.savePrefix(t)
  await preview()
  notice.value = t && t !== '{image}' ? '✓ 拉取前缀代理已启用' : '✓ 已关闭前缀代理'
}

async function testProxy() {
  busy.value = true; log.value = '▶ 测试镜像拉取（alpine 极小镜像）...'
  try {
    const r = await call<any>('proxy_test', { image: 'alpine:latest' })
    log.value += `\n${r.output}`
    if (r.success) notice.value = '✓ 镜像拉取测试成功'
  } catch (e) { log.value += `\n✗ ${(e as Error).message}` }
  finally { busy.value = false }
}

async function installDocker() {
  confirmInstall.value = false
  busy.value = true; log.value = '▶ 安装 Docker（apt）...'
  try {
    const r = await call<any>('install_docker')
    log.value += `\n${r.output}`
    notice.value = '✓ Docker 安装完成'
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
  <div>
    <div class="row"><div><div class="page-title">设置</div><div class="page-sub">镜像代理、Docker 连接与安装配置</div></div></div>

    <div class="tabs" style="margin-top:16px">
      <div v-for="t in [
        { id:'proxy', label:'镜像代理' }, { id:'install', label:'安装与连接' }, { id:'versions', label:'版本与更新' }, { id:'about', label:'关于' }
      ]" :key="t.id" :class="['tab', tab===t.id?'active':'']" @click="tab=t.id">{{ t.label }}</div>
    </div>

    <div v-if="notice" class="badge badge-ok" style="margin-bottom:12px">{{ notice }}</div>

    <!-- 镜像代理 -->
    <template v-if="tab==='proxy'">
      <div class="card">
        <div class="card-title">🐳 镜像加速代理</div>
        <p class="small muted" style="line-height:1.7">国内网络直连 Docker Hub 常失败。这里提供两种方式：<br/>
          <strong>① registry-mirrors</strong>：写入 daemon 配置（引擎级，对所有拉取生效，需重启引擎）。<br/>
          <strong>② 拉取前缀</strong>：拉取时自动给镜像名加代理前缀（应用级，不修改引擎配置）。</p>
      </div>

      <!-- 方式一 -->
      <div class="card" style="margin-top:14px">
        <div class="card-title">方式一：registry-mirrors（引擎级）</div>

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
            <button class="btn btn-primary" @click="addMirror(customMirror); customMirror=''">＋ 添加</button>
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
          <div v-for="m in mirrorList" :key="m" class="row small" style="padding:6px 0; border-top:1px solid var(--border)">
            <code class="mono">{{ m }}</code>
            <div class="spacer" />
            <button class="btn btn-sm" @click="removeMirror(m)">移除</button>
          </div>
          <div v-if="!mirrorList.length" class="small muted" style="padding:6px 0">暂无镜像源，将直连 Docker Hub</div>
        </div>

        <div class="row" style="margin-top:12px">
          <button class="btn btn-primary" :disabled="busy" @click="applyMirrors">应用并重启引擎</button>
          <span v-if="currentMirrors.length" class="small muted">当前生效：{{ currentMirrors.length }} 个</span>
        </div>
      </div>

      <!-- 方式二 -->
      <div class="card" style="margin-top:14px">
        <div class="card-title">方式二：拉取前缀代理（应用级）</div>
        <div class="field">
          <label>前缀模板（{image} 为镜像名占位符）</label>
          <select v-model="selectedPrefix" class="select" @change="preview">
            <option v-for="p in presets.prefixes" :key="p.id" :value="p.id">{{ p.name }} — {{ p.description }}</option>
          </select>
        </div>
        <div v-if="selectedPrefix==='custom'" class="field">
          <label>自定义前缀模板</label>
          <input v-model="customPrefix" class="input mono" placeholder="docker.m.daocloud.io/{image}" @input="preview" />
        </div>
        <div class="field" style="margin-top:10px">
          <label>预览：输入镜像名，查看实际拉取地址</label>
          <div class="row">
            <input v-model="previewImage" class="input mono" style="max-width:300px" @input="preview" />
            <span>→</span>
            <code class="mono badge badge-info">{{ previewResult }}</code>
          </div>
        </div>
        <button class="btn btn-primary" :disabled="busy" @click="applyPrefix">保存前缀设置</button>
      </div>

      <div class="card" style="margin-top:14px">
        <div class="card-title">测试代理</div>
        <div class="small muted">拉取 alpine 极小镜像验证加速是否生效</div>
        <div style="margin-top:10px"><button class="btn" :disabled="busy" @click="testProxy">🧪 测试拉取 alpine</button></div>
      </div>
    </template>

    <!-- 安装与连接 -->
    <template v-if="tab==='install'">
      <div class="card">
        <div class="card-title">目标发行版</div>
        <select class="select" :value="store.distro" @change="store.setDistro(($event.target as HTMLSelectElement).value)">
          <option v-for="d in distros" :key="d.name" :value="d.name">{{ d.name }} ({{ d.state }})</option>
        </select>
      </div>
      <div class="card" style="margin-top:14px">
        <div class="card-title">Docker Engine 连接</div>
        <div class="small" style="line-height:1.9">
          <div>API 端点：<code class="mono">http://127.0.0.1:2375</code></div>
          <div>连接状态：<span :class="['badge', store.apiOnline?'badge-ok':'badge-err']">{{ store.engineStatusText }}</span></div>
          <div>引擎版本：{{ store.health?.docker_version || '—' }}</div>
        </div>
        <div class="row" style="margin-top:12px">
          <button class="btn" @click="configureDaemon">🔧 配置 TCP:2375 端点</button>
          <button class="btn" @click="confirmInstall=true">📦 安装 Docker</button>
          <button class="btn" @click="store.refreshHealth()">🔄 测试连接</button>
        </div>
        <p class="small muted" style="margin-top:10px">⚠️ TCP 端点仅绑定 localhost，但本机其他进程可访问（等同 root 权限）。生产环境请使用 TLS 或 Named Pipe 桥接。</p>
      </div>
    </template>

    <!-- 版本与更新 -->
    <template v-if="tab==='versions'">
      <VersionCard />
    </template>

    <!-- 关于 -->
    <template v-if="tab==='about'">
      <div class="card">
        <div class="card-title">wsldock</div>
        <p class="small" style="line-height:1.8">
          Windows + WSL2 Docker 桌面管理器。<br/>
          Tauri 2 + Rust + Vue 3 + TypeScript。<br/>
          参考 berth 的原生理念，提供 Docker Desktop 式的安装、迁移与管理能力。<br/><br/>
          <strong>数据安全优先于自动化；状态真实优先于界面好看；可恢复优先于一键操作。</strong>
        </p>
      </div>
    </template>

    <div v-if="log" class="card" style="margin-top:14px">
      <div class="card-title">操作日志</div>
      <div class="log-viewer" style="max-height:260px">{{ log }}</div>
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
