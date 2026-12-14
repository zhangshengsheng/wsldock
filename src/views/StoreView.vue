<script setup lang="ts">
import { computed, onUnmounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import RunContainerDialog from '@/components/RunContainerDialog.vue'
import AppIcon from '@/components/AppIcon.vue'
import type { RunPrefill } from '@/components/RunContainerDialog.vue'
import { call, errorText } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import { apps, categories, countByCategory } from '@/data/apps'
import type { AppPrefill, CategoryId, StoreApp } from '@/data/apps'

const store = useAppStore()
const router = useRouter()

/** 本地精选目录 / Docker Hub 云端搜索 / Portainer 模板源 */
const source = ref<'local' | 'cloud' | 'portainer'>('local')
const query = ref('')
const activeCategory = ref<CategoryId | 'all'>('all')
const onlyFeatured = ref(false)
const deployingKey = ref('')

// ==================== Docker Hub 公共镜像搜索 ====================
interface HubResult {
  name: string
  description: string
  stars: number
  pulls: number
  official: boolean
  updated: string
}
interface HubResponse {
  query: string
  count: number
  hasMore: boolean
  results: HubResult[]
}

const hubQuery = ref('')
const hubSort = ref<'pulls' | 'stars' | 'name'>('pulls')
const hubResults = ref<HubResult[]>([])
const hubCount = ref(0)
const hubPage = ref(1)
const hubHasMore = ref(false)
const hubLoading = ref(false)
const hubSearched = ref(false)
const hubError = ref('')
const hotKeywords = ['nginx', 'redis', 'postgres', 'ollama', 'jellyfin', 'minecraft', 'portainer', 'node']

let hubSeq = 0
let hubTimer: ReturnType<typeof setTimeout> | null = null

const sortedHubResults = computed(() => {
  const list = [...hubResults.value]
  if (hubSort.value === 'pulls') list.sort((a, b) => b.pulls - a.pulls)
  else if (hubSort.value === 'stars') list.sort((a, b) => b.stars - a.stars)
  else list.sort((a, b) => a.name.localeCompare(b.name))
  return list
})

function formatCount(n: number) {
  if (n >= 100_000_000) return `${(n / 100_000_000).toFixed(1)}亿`
  if (n >= 10_000) return `${(n / 10_000).toFixed(1)}万`
  return String(n)
}

async function searchHub(reset = true) {
  const q = hubQuery.value.trim()
  if (!q) {
    hubResults.value = []
    hubSearched.value = false
    hubError.value = ''
    return
  }
  if (reset) hubPage.value = 1
  const seq = ++hubSeq
  hubLoading.value = true
  hubError.value = ''
  try {
    const r = await call<HubResponse>('dockerhub_search', {
      query: q, page: hubPage.value, pageSize: 30,
    })
    if (seq !== hubSeq) return
    hubResults.value = reset ? (r.results || []) : [...hubResults.value, ...(r.results || [])]
    hubCount.value = r.count || 0
    hubHasMore.value = !!r.hasMore
    hubSearched.value = true
  } catch (e) {
    if (seq !== hubSeq) return
    hubError.value = errorText(e)
    hubResults.value = []
    hubSearched.value = true
  } finally {
    if (seq === hubSeq) hubLoading.value = false
  }
}

function onHubInputEvent(e: Event) {
  hubQuery.value = (e.target as HTMLInputElement).value
  if (hubTimer) clearTimeout(hubTimer)
  hubTimer = setTimeout(() => { void searchHub(true) }, 350)
}

const hubSortLabel = computed(() =>
  hubSort.value === 'pulls' ? '拉取数' : hubSort.value === 'stars' ? '星标数' : '名称'
)

function quickSearch(kw: string) {
  hubQuery.value = kw
  void searchHub(true)
}

function loadMoreHub() {
  if (!hubHasMore.value || hubLoading.value) return
  hubPage.value += 1
  void searchHub(false)
}

onUnmounted(() => {
  if (hubTimer) clearTimeout(hubTimer)
})

// ==================== Portainer v3 模板源 ====================
interface PortainerTemplate {
  id: string
  title: string
  description: string
  type: number
  image: string
  categories: string[]
  ports: Array<{ host: string; container: string }>
  volumes: Array<{ host: string; container: string; ro: boolean }>
  env: Array<{ key: string; value: string }>
  command: string
  restartPolicy: string
  privileged: boolean
  tty: boolean
  note: string
  /** Stack 模板：Compose 文件所在仓库与相对路径（部署时按需拉取） */
  stackRepo: string
  stackPath: string
  /** 个别来源直接内联的 Compose 内容 */
  stackfile: string
}
interface PortainerResponse {
  count: number
  templates: PortainerTemplate[]
}

const ptQuery = ref('')
const ptCategory = ref('all')
const ptType = ref<'all' | 'container' | 'stack'>('all')
const ptItems = ref<PortainerTemplate[]>([])
const ptLoading = ref(false)
const ptError = ref('')
const ptLoaded = ref(false)
/** 自定义模板源（该列表支持自托管）；为空时用内置候选源 */
const ptSourceUrl = ref((() => {
  try { return localStorage.getItem('wsldock_template_source') || '' } catch { return '' }
})())

/** Portainer 原始分类（英文，几十个且粒度太碎）→ 中文大类聚合。
 * 短关键词（≤3 字符）按整词匹配（避免 "ai" 误中 "email"），长关键词按包含匹配。 */
const PT_GROUPS: { key: string; label: string; match: string[] }[] = [
  { key: 'ai', label: 'AI 与自动化', match: ['ai', 'llm', 'machine learning', 'automation', 'chatbot', 'voice', 'speech'] },
  { key: 'media', label: '影音媒体', match: ['media', 'video', 'music', 'audio', 'photo', 'streaming', 'audiobook', 'podcast', 'ebook', 'books', 'torrent', 'usenet', 'download', 'arr', 'iptv', 'radio', 'anime', 'subtitle'] },
  { key: 'dev', label: '开发与运维', match: ['developer', 'development', 'code', 'git', 'ci', 'database', 'sql', 'nosql', 'api', 'backend', 'monitoring', 'metrics', 'logging', 'devops', 'deploy', 'terminal', 'ide'] },
  { key: 'net', label: '网络与安全', match: ['network', 'proxy', 'vpn', 'dns', 'firewall', 'security', 'adblock', 'adblocking', 'authentication', 'password', '2fa', 'encryption', 'privacy', 'access proxy', 'gateway'] },
  { key: 'files', label: '存储与文件', match: ['file', 'storage', 'sync', 'backup', 'cloud', 'sharing', 'document'] },
  { key: 'work', label: '办公与效率', match: ['productivity', 'project', 'wiki', 'notes', 'note-taking', 'documentation', 'crm', 'erp', 'email', 'calendar', 'task', 'todo', 'pm', 'finance', 'budget', 'business', 'cms', 'blog', 'website', 'e-commerce', 'inventory', 'shop'] },
  { key: 'home', label: '家庭与生活', match: ['home', 'iot', 'smart', '3d print', 'camera', 'cam', 'health', 'cook', 'recipe', 'garden', 'tracking'] },
  { key: 'game', label: '游戏娱乐', match: ['game', 'gaming', 'minecraft', 'emulator'] },
]

function catMatches(cat: string, kw: string): boolean {
  const c = cat.toLowerCase()
  if (kw.length <= 3) return c.split(/[^a-z0-9]+/).includes(kw)
  return c.includes(kw)
}

function ptGroupOf(t: PortainerTemplate): string {
  for (const g of PT_GROUPS) {
    if (t.categories.some(c => g.match.some(kw => catMatches(c, kw)))) return g.key
  }
  return 'other'
}

/** 中文大类 chips（含计数），「其他」有内容才显示且排最后 */
const ptGroups = computed(() => {
  const counts = new Map<string, number>()
  ptItems.value.forEach((t) => { const g = ptGroupOf(t); counts.set(g, (counts.get(g) || 0) + 1) })
  const list = PT_GROUPS
    .filter(g => (counts.get(g.key) || 0) > 0)
    .map(g => ({ ...g, count: counts.get(g.key)! }))
  if ((counts.get('other') || 0) > 0) list.push({ key: 'other', label: '其他', match: [], count: counts.get('other')! })
  return list
})

const visiblePtItems = computed(() => {
  const q = ptQuery.value.trim().toLowerCase()
  return ptItems.value.filter((t) => {
    if (ptType.value === 'container' && t.type !== 1) return false
    // 注意：v3 格式 type 3 才是 Stack（2 是 Swarm，已跳过）
    if (ptType.value === 'stack' && t.type === 1) return false
    if (ptCategory.value !== 'all' && ptGroupOf(t) !== ptCategory.value) return false
    if (!q) return true
    return [t.title, t.description, t.image, ...t.categories].some(s => s.toLowerCase().includes(q))
  })
})

async function loadPortainer(force = false) {
  if (ptLoading.value) return
  ptLoading.value = true
  ptError.value = ''
  try {
    const r = await call<PortainerResponse>('portainer_templates', {
      force,
      sourceUrl: ptSourceUrl.value.trim() || null,
    })
    ptItems.value = r.templates || []
    ptLoaded.value = true
  } catch (e) {
    ptError.value = errorText(e)
  } finally {
    ptLoading.value = false
  }
}

function switchSource(next: typeof source.value) {
  source.value = next
  if (next === 'portainer' && !ptLoaded.value && !ptLoading.value) void loadPortainer()
}

function savePtSource() {
  try { localStorage.setItem('wsldock_template_source', ptSourceUrl.value.trim()) } catch { /* 忽略 */ }
  void loadPortainer(true)
}

async function installPortainer(t: PortainerTemplate) {
  // Stack 模板（type 2/3）：stackfile 通常是仓库相对路径，需按需下载 Compose 内容
  if (t.type !== 1) {
    deployingKey.value = `pt:${t.id}`
    try {
      const yaml = t.stackfile
        || await call<string>('portainer_stack_yaml', { repoUrl: t.stackRepo, stackPath: t.stackPath })
      sessionStorage.setItem('wsldock_compose_import', yaml)
      router.push({ name: 'compose' })
      store.toast(`已载入「${t.title}」，请在 Compose 弹窗中确认创建`, 'info')
    } catch (e) {
      store.toast(`载入 Stack 失败：${errorText(e)}`, 'err')
    } finally {
      deployingKey.value = ''
    }
    return
  }
  const slug = t.title.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'app'
  return installImage(`pt:${t.id}`, t.image, slug, {
    name: slug,
    // "80/tcp" 这类只写容器端口的条目不发布到宿主机，直接过滤
    ports: t.ports.filter(p => p.host).map(p => ({ ...p })),
    binds: t.volumes.filter(v => v.host).map(v => ({ ...v })),
    envs: t.env.map(e => ({ ...e })),
    cmdText: t.command,
    restart_policy: t.restartPolicy || 'unless-stopped',
    privileged: t.privileged,
    tty: t.tty,
  })
}

const featuredApps = computed(() => apps.filter(a => a.featured).slice(0, 8))
const currentCategory = computed(() => categories.find(c => c.id === activeCategory.value))
const showFeatured = computed(() => !query.value.trim() && activeCategory.value === 'all' && !onlyFeatured.value)

const visibleApps = computed(() => {
  const q = query.value.trim().toLowerCase()
  return apps.filter((a) => {
    if (activeCategory.value !== 'all' && a.category !== activeCategory.value) return false
    if (onlyFeatured.value && !a.featured) return false
    if (!q) return true
    const haystack = [a.name, a.desc, a.image, a.key, categoryLabel(a.category), ...a.tags]
    return haystack.some(s => s.toLowerCase().includes(q))
  })
})

function categoryLabel(id: CategoryId) {
  return categories.find(c => c.id === id)?.label || id
}

function chooseCategory(id: CategoryId | 'all') {
  activeCategory.value = id
}

/** 查本地镜像 → 缺失则拉取 → 打开可编辑的创建容器弹窗 */
async function installImage(key: string, image: string, displayName: string, prefill: AppPrefill) {
  if (deployingKey.value) return
  deployingKey.value = key
  try {
    const images = await call<{ name: string }[]>('docker_list_images', {})
    const wanted = image.includes(':') ? image : `${image}:latest`
    const exists = images.some(i => i.name === image || i.name === wanted)
    if (!exists) {
      store.toast(`首次安装「${displayName}」，正在拉取镜像 ${image}…`, 'info')
      await call<string[]>('docker_pull_image', { image })
      store.toast(`镜像 ${image} 拉取完成`, 'ok')
    }
  } catch (e) {
    store.toast(`镜像拉取失败：${errorText(e)}`, 'err')
    deployingKey.value = ''
    return
  }
  deployingKey.value = ''
  runImage.value = image
  runPrefill.value = {
    name: prefill.name || displayName,
    cmdText: prefill.cmdText || '',
    envs: [...(prefill.envs || [])],
    binds: [...(prefill.binds || [])],
    ports: [...(prefill.ports || [])],
    restart_policy: prefill.restart_policy || 'unless-stopped',
    working_dir: prefill.working_dir || '',
    network: prefill.network || 'default',
    auto_remove: prefill.auto_remove || false,
    privileged: prefill.privileged || false,
    tty: prefill.tty || false,
    gpus: prefill.gpus || false,
  } as RunPrefill
  runOpen.value = true
}

function deploy(app: StoreApp) {
  return installImage(app.key, app.image, app.name, app.prefill)
}

function installHub(r: HubResult) {
  const short = r.name.split('/').pop() || 'app'
  const name = short.replace(/[^a-zA-Z0-9_.-]/g, '-') || 'app'
  return installImage(`hub:${r.name}`, r.name, short, { name })
}

const runOpen = ref(false)
const runImage = ref('')
const runPrefill = ref<RunPrefill | null>(null)

function onDone() {
  setTimeout(() => { runOpen.value = false }, 300)
}
</script>

<template>
  <div class="page store-page">
    <div class="page-head">
      <div>
        <div class="page-title">应用商店</div>
        <div class="page-sub">分类浏览精选应用，或搜索 Docker Hub 公共镜像一键部署</div>
      </div>
      <div class="page-actions">
        <div class="seg">
          <button class="seg-item" :class="{ active: source === 'local' }" @click="switchSource('local')">本地目录</button>
          <button class="seg-item" :class="{ active: source === 'cloud' }" @click="switchSource('cloud')">云端搜索</button>
          <button class="seg-item" :class="{ active: source === 'portainer' }" @click="switchSource('portainer')">Portainer 模板</button>
        </div>
        <span v-if="source === 'local'" class="tag">{{ apps.length }} 款应用 · {{ categories.length }} 个分类</span>
        <span v-else-if="source === 'cloud'" class="tag">Docker Hub 公共镜像</span>
        <span v-else class="tag">500+ 社区模板</span>
      </div>
    </div>

    <!-- 精选区 -->
    <div v-if="source === 'local' && showFeatured" class="featured">
      <div class="section-head">
        <AppIcon name="star" :size="14" />
        <span>本周精选</span>
        <span class="small muted">热门且易上手，点击即可安装</span>
      </div>
      <div class="feature-grid">
        <div v-for="app in featuredApps" :key="app.key" class="feature-card" :class="`tone-${app.category}`">
          <div class="feature-icon"><AppIcon :name="app.icon" :size="17" /></div>
          <div class="feature-name">{{ app.name }}</div>
          <div class="small muted feature-desc">{{ app.desc }}</div>
          <div class="feature-foot">
            <code class="mini-image mono">{{ app.image }}</code>
            <button
              class="btn btn-sm btn-primary"
              :disabled="deployingKey === app.key"
              @click="deploy(app)"
            >
              <AppIcon v-if="deployingKey === app.key" name="refresh" :size="12" />
              {{ deployingKey === app.key ? '拉取中' : '安装' }}
            </button>
          </div>
        </div>
      </div>
    </div>

    <div class="store-layout" :class="{ 'cloud-mode': source === 'cloud' }">
      <!-- 分类侧栏 -->
      <aside v-if="source === 'local'" class="cat-rail">
        <div class="rail-title">应用分类</div>
        <button
          class="cat-item"
          :class="{ active: activeCategory === 'all' }"
          @click="chooseCategory('all')"
        >
          <AppIcon name="layers" :size="15" />
          <span class="cat-label">全部应用</span>
          <span class="cat-count">{{ countByCategory('all') }}</span>
        </button>
        <button
          v-for="c in categories"
          :key="c.id"
          class="cat-item"
          :class="{ active: activeCategory === c.id }"
          :title="c.desc"
          @click="chooseCategory(c.id)"
        >
          <AppIcon :name="c.icon" :size="15" />
          <span class="cat-label">{{ c.label }}</span>
          <span class="cat-count">{{ countByCategory(c.id) }}</span>
        </button>
        <div class="rail-note small muted">
          所有应用均在本地 Docker 中运行，数据由你掌控。
        </div>
      </aside>

      <!-- 本地应用列表 -->
      <section v-if="source === 'local'" class="store-main">
        <div class="toolbar">
          <div class="search-box search-field">
            <AppIcon name="search" :size="14" />
            <input v-model="query" class="input" placeholder="搜索应用、镜像或标签…" />
          </div>
          <div class="seg">
            <button class="seg-item" :class="{ active: !onlyFeatured }" @click="onlyFeatured = false">全部</button>
            <button class="seg-item" :class="{ active: onlyFeatured }" @click="onlyFeatured = true">仅看精选</button>
          </div>
        </div>

        <div class="result-head">
          <div class="result-title">{{ currentCategory?.label || '全部应用' }}</div>
          <span class="small muted">
            {{ visibleApps.length }} 款 · {{ currentCategory?.desc || '覆盖工作、娱乐、开发与效率场景' }}
          </span>
        </div>

        <div v-if="visibleApps.length" class="tpl-grid">
          <button
            v-for="app in visibleApps"
            :key="app.key"
            class="tpl-card"
            :class="`tone-${app.category}`"
            :disabled="deployingKey === app.key"
            @click="deploy(app)"
          >
            <div class="tpl-icon"><AppIcon :name="app.icon" :size="18" /></div>
            <div class="tpl-body">
              <div class="row" style="gap:6px">
                <span class="tpl-name">{{ app.name }}</span>
                <span v-if="app.featured" class="star-mark" title="精选"><AppIcon name="star" :size="11" /></span>
                <div class="spacer" />
                <span v-if="deployingKey === app.key" class="spinner" />
                <span v-else class="install-hint">安装 <AppIcon name="chevR" :size="11" /></span>
              </div>
              <div class="small muted tpl-desc">{{ app.desc }}</div>
              <div class="tag-row">
                <span class="mini-tag cat-tag">{{ categoryLabel(app.category) }}</span>
                <span v-for="tag in app.tags" :key="tag" class="mini-tag">{{ tag }}</span>
              </div>
              <code class="tpl-image mono">
                {{ deployingKey === app.key ? '正在拉取镜像…' : app.image }}
              </code>
              <div v-if="app.note" class="app-note">
                <AppIcon name="shield" :size="11" />
                <span>{{ app.note }}</span>
              </div>
            </div>
          </button>
        </div>

        <div v-else class="empty">
          <div class="empty-icon"><AppIcon name="search" :size="22" /></div>
          <div class="empty-title">没有找到匹配的应用</div>
          <div class="empty-desc">换个关键词，或从左侧选择一个分类</div>
        </div>

        <div class="small muted foot-note">
          挂载卷（如 <code class="mono">postgres-data</code>）会以 Docker 命名卷自动创建；安装前可在弹窗中修改端口、环境变量、挂载与启动参数。带 <AppIcon name="shield" :size="11" /> 的条目请留意部署提示。
        </div>
      </section>

      <!-- Docker Hub 云端搜索 -->
      <section v-else-if="source === 'cloud'" class="store-main cloud-main">
        <div class="toolbar">
          <div class="search-box search-field">
            <AppIcon name="search" :size="14" />
            <input
              :value="hubQuery"
              class="input"
              placeholder="搜索 Docker Hub 公共镜像，如 ollama…"
              @input="onHubInputEvent"
              @keyup.enter="searchHub(true)"
            />
          </div>
          <button
            class="btn btn-sm btn-primary"
            :disabled="hubLoading || !hubQuery.trim()"
            @click="searchHub(true)"
          >
            <AppIcon v-if="hubLoading" name="refresh" :size="12" />
            {{ hubLoading ? '搜索中' : '搜索' }}
          </button>
          <div class="spacer" />
          <span class="small muted">排序</span>
          <select v-model="hubSort" class="select sort-select">
            <option value="pulls">拉取数最多</option>
            <option value="stars">星标数最多</option>
            <option value="name">名称 A-Z</option>
          </select>
        </div>

        <div v-if="!hubSearched" class="hot-block">
          <div class="small muted">热门关键词</div>
          <div class="hot-chips">
            <button v-for="kw in hotKeywords" :key="kw" class="hot-chip" @click="quickSearch(kw)">{{ kw }}</button>
          </div>
          <div class="small muted hot-tip">
            星标数与拉取数来自 Docker Hub 公开数据，可作为判断镜像热度与常用程度的客观参考。
          </div>
        </div>

        <div v-if="hubError" class="hub-error">
          <AppIcon name="shield" :size="13" />
          <span>{{ hubError }}</span>
          <button class="btn btn-sm" @click="searchHub(true)">重试</button>
        </div>

        <div v-if="hubSearched && !hubError" class="result-head">
          <div class="result-title">搜索结果</div>
          <span class="small muted">
            找到 {{ formatCount(hubCount) }} 个匹配仓库 · 当前按{{ hubSortLabel }}排序
          </span>
        </div>

        <div v-if="hubLoading" class="hub-loading">
          <span class="spinner" /> 正在搜索 Docker Hub…
        </div>

        <div v-if="sortedHubResults.length" class="hub-grid">
          <div v-for="r in sortedHubResults" :key="r.name" class="hub-card">
            <div class="row" style="gap:7px">
              <span class="hub-name mono">{{ r.name }}</span>
              <span v-if="r.official" class="badge badge-ok">官方</span>
              <div class="spacer" />
              <button
                class="btn btn-sm btn-primary"
                :disabled="deployingKey === `hub:${r.name}`"
                @click="installHub(r)"
              >
                {{ deployingKey === `hub:${r.name}` ? '拉取中' : '安装' }}
              </button>
            </div>
            <div class="small muted hub-desc">{{ r.description || '暂无描述' }}</div>
            <div class="hub-stats">
              <span title="星标数"><AppIcon name="star" :size="12" /> {{ formatCount(r.stars) }} 星标</span>
              <span title="拉取数"><AppIcon name="download" :size="12" /> {{ formatCount(r.pulls) }} 拉取</span>
              <span v-if="r.updated" class="muted" title="最后更新">{{ r.updated.slice(0, 10) }}</span>
            </div>
          </div>
        </div>

        <div v-else-if="hubSearched && !hubLoading && !hubError" class="empty">
          <div class="empty-icon"><AppIcon name="search" :size="22" /></div>
          <div class="empty-title">没有找到匹配的公共镜像</div>
          <div class="empty-desc">换个关键词试试，例如 nginx、python、ollama</div>
        </div>

        <div v-if="hubHasMore && !hubLoading" class="more-row">
          <button class="btn btn-sm" @click="loadMoreHub">加载更多</button>
        </div>

        <div class="small muted foot-note">
          安装时会自动拉取缺失镜像并打开参数弹窗；部署前请确认镜像来源与许可，谨慎使用非官方镜像。
        </div>
      </section>

      <!-- Portainer v3 社区模板 -->
      <section v-else class="store-main">
        <div class="toolbar">
          <div class="search-box search-field">
            <AppIcon name="search" :size="14" />
            <input v-model="ptQuery" class="input" placeholder="搜索 500+ 社区模板…" />
          </div>
          <div class="seg">
            <button class="seg-item" :class="{ active: ptType === 'all' }" @click="ptType = 'all'">全部</button>
            <button class="seg-item" :class="{ active: ptType === 'container' }" @click="ptType = 'container'">容器</button>
            <button class="seg-item" :class="{ active: ptType === 'stack' }" @click="ptType = 'stack'">Stack</button>
          </div>
          <button class="btn btn-sm" :disabled="ptLoading" @click="loadPortainer(true)">
            <AppIcon name="refresh" :size="12" /> 刷新源
          </button>
        </div>

        <div class="pt-source">
          <input
            v-model="ptSourceUrl"
            class="input"
            placeholder="自定义模板源 URL（可选，支持自托管 http://主机:端口/templates.json）"
            @keyup.enter="savePtSource"
          />
          <button class="btn btn-sm" :disabled="ptLoading" @click="savePtSource">保存并刷新</button>
        </div>

        <div v-if="ptGroups.length" class="pt-cats">
          <button class="cat-chip" :class="{ active: ptCategory === 'all' }" @click="ptCategory = 'all'">
            全部分类 <span class="chip-count">{{ ptItems.length }}</span>
          </button>
          <button
            v-for="g in ptGroups"
            :key="g.key"
            class="cat-chip"
            :class="{ active: ptCategory === g.key }"
            :title="g.match.length ? '' : '不属于以上分类的模板'"
            @click="ptCategory = g.key"
          >{{ g.label }} <span class="chip-count">{{ g.count }}</span></button>
        </div>

        <div class="result-head">
          <div class="result-title">Portainer 模板</div>
          <span class="small muted">
            共 {{ ptItems.length }} 个 · 当前显示 {{ visiblePtItems.length }} 个 ·
            来源 {{ ptSourceUrl.trim() ? '自定义模板源' : 'Lissy93/portainer-templates' }}
          </span>
        </div>

        <div v-if="ptError" class="hub-error">
          <AppIcon name="shield" :size="13" />
          <span>{{ ptError }}</span>
          <button class="btn btn-sm" @click="loadPortainer(true)">重试</button>
        </div>

        <div v-if="ptLoading" class="hub-loading"><span class="spinner" /> 正在加载模板源…</div>

        <div v-if="visiblePtItems.length" class="tpl-grid">
          <div v-for="t in visiblePtItems" :key="t.id" class="tpl-card pt-card">
            <div class="tpl-icon"><AppIcon :name="t.type === 1 ? 'package' : 'compose'" :size="18" /></div>
            <div class="tpl-body">
              <div class="row" style="gap:6px">
                <span class="tpl-name">{{ t.title }}</span>
                <span class="mini-tag">{{ t.type === 1 ? '容器' : 'Stack' }}</span>
                <div class="spacer" />
                <button
                  class="btn btn-sm btn-primary"
                  :disabled="deployingKey === `pt:${t.id}`"
                  @click="installPortainer(t)"
                >
                  {{ deployingKey === `pt:${t.id}` ? '拉取中' : '安装' }}
                </button>
              </div>
              <div class="small muted tpl-desc clamp" :title="t.description">{{ t.description || '暂无描述' }}</div>
              <div v-if="ptGroupOf(t) !== 'other' || t.categories.length" class="tag-row">
                <span
                  class="mini-tag cat-tag"
                  :title="t.categories.join(' / ')"
                >{{ ptGroups.find(g => g.key === ptGroupOf(t))?.label || '其他' }}</span>
                <span
                  v-for="c in t.categories.slice(0, 2)"
                  :key="c"
                  class="mini-tag"
                  :title="t.categories.join(' / ')"
                >{{ c }}</span>
              </div>
              <code class="tpl-image mono" :title="t.type !== 1 ? t.stackPath : ''">
                {{ t.type !== 1 ? (t.stackPath || '内联 Compose') : (t.image || '未指定镜像') }}
              </code>
              <div v-if="t.note" class="app-note">
                <AppIcon name="shield" :size="11" />
                <span class="clamp" :title="t.note">{{ t.note }}</span>
              </div>
            </div>
          </div>
        </div>

        <div v-else-if="!ptLoading && !ptError" class="empty">
          <div class="empty-icon"><AppIcon name="layers" :size="22" /></div>
          <div class="empty-title">没有匹配的模板</div>
          <div class="empty-desc">换个关键词，或切换分类 / 类型筛选</div>
        </div>

        <div class="small muted foot-note">
          容器模板会打开参数弹窗，可修改端口、环境变量与挂载；Stack 模板将跳转到 Compose 页，确认后再创建项目。模板由社区维护，部署前请自行审阅内容。
        </div>
      </section>
    </div>

    <RunContainerDialog
      :open="runOpen"
      :image="runImage"
      :initial="runPrefill"
      @close="runOpen = false"
      @done="onDone"
    />
  </div>
</template>

<style scoped>
/* ---------- 精选 ---------- */
.featured { margin-bottom: 18px; }
.section-head {
  display: flex; align-items: center; gap: 7px;
  font-size: 13px; font-weight: 600; color: var(--text);
  margin-bottom: 10px;
}
.section-head .app-icon { color: var(--warning); }
.section-head .small { font-weight: 400; margin-left: 4px; }
.feature-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(238px, 1fr));
  gap: 12px;
}
.feature-card {
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  padding: 13px 14px;
  display: flex; flex-direction: column; gap: 5px;
  min-width: 0;
}
.feature-icon {
  width: 30px; height: 30px; border-radius: 8px;
  display: grid; place-items: center; margin-bottom: 3px;
  background: var(--accent-soft); color: var(--accent-2);
  border: 1px solid color-mix(in srgb, var(--accent) 20%, transparent);
}
.feature-name { font-weight: 620; font-size: 13.5px; }
.feature-desc { line-height: 1.45; min-height: 34px; }
.feature-foot { display: flex; align-items: center; gap: 8px; margin-top: 4px; }
.mini-image {
  flex: 1; min-width: 0; font-size: 10.5px; color: var(--muted);
  background: var(--bg-2); border: 1px solid var(--border);
  padding: 3px 6px; border-radius: 5px;
  overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
}

/* ---------- 布局 ---------- */
.store-layout {
  display: grid;
  grid-template-columns: 186px minmax(0, 1fr);
  gap: 16px;
  align-items: start;
}
.cat-rail {
  position: sticky; top: 12px;
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  padding: 10px 8px;
  display: flex; flex-direction: column; gap: 2px;
}
.rail-title {
  font-size: 11px; font-weight: 600; color: var(--faint);
  letter-spacing: .04em; padding: 4px 8px 8px;
}
.cat-item {
  display: flex; align-items: center; gap: 9px;
  width: 100%; height: 32px; padding: 0 9px;
  background: transparent; border: 1px solid transparent;
  border-radius: 7px; color: var(--text-2);
  font-size: 12.5px; text-align: left; cursor: pointer;
  transition: background .12s ease, color .12s ease;
}
.cat-item:hover { background: var(--panel-2); color: var(--text); }
.cat-item.active {
  background: var(--accent-soft); color: var(--accent-2);
  font-weight: 600;
}
.cat-item .app-icon { color: var(--muted); }
.cat-item.active .app-icon { color: var(--accent-2); }
.cat-label { flex: 1; min-width: 0; }
.cat-count {
  font-size: 10.5px; color: var(--faint);
  background: var(--panel-3); border-radius: 4px;
  padding: 1px 5px;
}
.cat-item.active .cat-count { color: var(--accent-2); }
.rail-note {
  border-top: 1px solid var(--border);
  margin-top: 8px; padding: 10px 8px 2px;
  line-height: 1.5; font-size: 10.5px;
}

.toolbar { display: flex; align-items: center; gap: 10px; margin-bottom: 14px; flex-wrap: wrap; }
.search-field { flex: 1; min-width: 220px; max-width: 400px; }
.result-head { display: flex; align-items: baseline; gap: 10px; margin-bottom: 11px; flex-wrap: wrap; }
.result-title { font-size: 14px; font-weight: 620; }

/* ---------- 应用卡片 ---------- */
.tpl-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(272px, 1fr));
  gap: 12px;
}
.tpl-card {
  display: flex; gap: 11px; align-items: flex-start;
  text-align: left; background: var(--panel);
  border: 1px solid var(--border); border-radius: var(--radius-lg);
  padding: 13px; cursor: pointer; min-width: 0;
  transition: transform .14s ease, border-color .14s ease, background .14s ease;
}
.tpl-card:hover {
  transform: translateY(-1px);
  border-color: var(--border-accent); background: var(--panel-2);
}
.tpl-card:disabled { opacity: .65; cursor: progress; transform: none; }
.tpl-icon {
  width: 34px; height: 34px; border-radius: 9px;
  display: grid; place-items: center; flex: none;
  background: var(--accent-soft); color: var(--accent-2);
  border: 1px solid color-mix(in srgb, var(--accent) 20%, transparent);
}
.tpl-body { min-width: 0; display: flex; flex-direction: column; gap: 5px; flex: 1; }
.tpl-name { font-weight: 620; font-size: 13.5px; }
.tpl-desc { line-height: 1.45; }
.star-mark { color: var(--warning); display: flex; }
.install-hint {
  display: flex; align-items: center; gap: 1px;
  font-size: 11px; color: var(--faint);
  opacity: 0; transition: opacity .12s ease;
}
.tpl-card:hover .install-hint { opacity: 1; color: var(--accent-2); }
.tag-row { display: flex; flex-wrap: wrap; gap: 4px; }
.mini-tag {
  font-size: 10px; line-height: 1.6;
  padding: 0 5px; border-radius: 4px;
  background: var(--bg-2); color: var(--muted);
  border: 1px solid var(--border);
}
.cat-tag { background: var(--accent-softer); color: var(--accent-2); }
.tpl-image {
  font-size: 10.5px; color: var(--muted);
  background: var(--bg-2); border: 1px solid var(--border);
  padding: 2px 6px; border-radius: 5px;
  width: fit-content; max-width: 100%;
  overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
}
.app-note {
  display: flex; gap: 5px; align-items: flex-start;
  font-size: 10.5px; line-height: 1.45; color: var(--muted);
  border-left: 2px solid var(--warning-soft);
  padding-left: 6px; margin-top: 1px;
}
.app-note .app-icon { color: var(--warning); margin-top: 1px; }
.foot-note { margin-top: 14px; line-height: 1.6; font-size: 10.5px; }
.foot-note .app-icon { display: inline-block; vertical-align: -1px; color: var(--warning); }
.foot-note code { background: var(--bg-2); padding: 0 3px; border-radius: 3px; }

/* ---------- 分类配色 ---------- */
.tone-media .tpl-icon, .tone-media .feature-icon {
  background: var(--violet-soft); color: var(--violet);
  border-color: color-mix(in srgb, var(--violet) 24%, transparent);
}
.tone-ai .tpl-icon, .tone-ai .feature-icon {
  background: var(--violet-soft); color: var(--violet);
  border-color: color-mix(in srgb, var(--violet) 24%, transparent);
}
.tone-dev .tpl-icon, .tone-dev .feature-icon {
  background: var(--success-soft); color: var(--success);
  border-color: color-mix(in srgb, var(--success) 24%, transparent);
}
.tone-tools .tpl-icon, .tone-tools .feature-icon {
  background: var(--warning-soft); color: var(--warning);
  border-color: color-mix(in srgb, var(--warning) 24%, transparent);
}
.tone-download .tpl-icon, .tone-download .feature-icon {
  background: var(--accent-soft); color: var(--accent-2);
}
.tone-productivity .tpl-icon, .tone-productivity .feature-icon {
  background: var(--violet-soft); color: var(--accent-2);
  border-color: color-mix(in srgb, var(--accent) 24%, transparent);
}
.tone-games .tpl-icon, .tone-games .feature-icon {
  background: var(--danger-soft); color: var(--danger);
  border-color: color-mix(in srgb, var(--danger) 24%, transparent);
}
.tone-media .cat-tag, .tone-ai .cat-tag,
.tone-media .install-hint, .tone-ai .install-hint { color: var(--violet); }
.tone-dev .cat-tag, .tone-dev .install-hint { color: var(--success); }
.tone-tools .cat-tag, .tone-tools .install-hint { color: var(--warning); }
.tone-games .cat-tag, .tone-games .install-hint { color: var(--danger); }

/* ---------- Docker Hub 云端搜索 ---------- */
.cloud-mode { grid-template-columns: 1fr; }
.sort-select { width: 132px; height: 30px; font-size: 12px; }
.hot-block {
  background: var(--panel); border: 1px solid var(--border);
  border-radius: var(--radius-lg); padding: 14px; margin-bottom: 14px;
}
.hot-chips { display: flex; flex-wrap: wrap; gap: 7px; margin: 9px 0 8px; }
.hot-chip {
  padding: 4px 11px; border-radius: 14px; cursor: pointer;
  background: var(--bg-2); border: 1px solid var(--border);
  color: var(--text-2); font-size: 11.5px;
  transition: background .12s ease, border-color .12s ease, color .12s ease;
}
.hot-chip:hover {
  background: var(--accent-soft); border-color: var(--border-accent);
  color: var(--accent-2);
}
.hot-tip { font-size: 11px; }
.hub-error {
  display: flex; align-items: center; gap: 8px;
  padding: 10px 12px; margin-bottom: 12px;
  background: var(--danger-soft); color: var(--danger);
  border: 1px solid color-mix(in srgb, var(--danger) 26%, transparent);
  border-radius: 8px; font-size: 12px;
}
.hub-error .spacer { flex: 1; }
.hub-loading {
  display: flex; align-items: center; gap: 8px;
  padding: 10px 0 14px; font-size: 12px; color: var(--muted);
}
.hub-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(320px, 1fr));
  gap: 10px;
}
.hub-card {
  display: flex; flex-direction: column; gap: 7px;
  background: var(--panel); border: 1px solid var(--border);
  border-radius: var(--radius-lg); padding: 12px 13px;
}
.hub-name { font-size: 12.5px; font-weight: 600; word-break: break-all; }
.hub-desc { line-height: 1.45; min-height: 32px; }
.hub-stats {
  display: flex; flex-wrap: wrap; gap: 14px;
  font-size: 11px; color: var(--text-2);
}
.hub-stats span { display: flex; align-items: center; gap: 4px; }
.hub-stats .app-icon { color: var(--muted); }
.more-row { display: flex; justify-content: center; margin-top: 14px; }

/* ---------- Portainer 模板 ---------- */
.pt-source {
  display: flex; align-items: center; gap: 8px;
  margin-bottom: 13px;
}
.pt-source .input {
  flex: 1; min-width: 0; max-width: 560px;
  height: 30px; font-size: 12px;
}
.pt-cats {
  display: flex; flex-wrap: wrap; gap: 6px;
  margin-bottom: 13px;
}
.cat-chip {
  padding: 3px 9px; border-radius: 12px; cursor: pointer;
  background: var(--panel); border: 1px solid var(--border);
  color: var(--muted); font-size: 11px;
  transition: background .12s ease, color .12s ease, border-color .12s ease;
}
.cat-chip .chip-count {
  margin-left: 3px; font-size: 10px; opacity: .75;
}
.cat-chip:hover { color: var(--text); border-color: var(--border-accent); }
.cat-chip.active {
  background: var(--accent-soft); color: var(--accent-2);
  border-color: var(--border-accent);
}
/* 长描述 / note 截断：悬停 title 可看全文 */
.clamp {
  display: -webkit-box;
  -webkit-line-clamp: 3;
  -webkit-box-orient: vertical;
  overflow: hidden;
  word-break: break-word;
}
.pt-card .tpl-desc.clamp { -webkit-line-clamp: 3; }
.pt-card .app-note .clamp { -webkit-line-clamp: 2; }
.pt-card { cursor: default; }
.pt-card:hover { transform: none; }
.pt-card .btn-sm { flex: none; }

@media (max-width: 880px) {
  .store-layout { grid-template-columns: 1fr; }
  .cat-rail {
    position: static;
    flex-direction: row; flex-wrap: nowrap;
    overflow-x: auto; padding: 6px;
  }
  .rail-title, .rail-note { display: none; }
  .cat-item { width: auto; flex: none; }
  .cat-count { display: none; }
}
</style>
