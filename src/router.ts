import { createRouter, createWebHashHistory } from 'vue-router'

const routes = [
  { path: '/', name: 'dashboard', component: () => import('@/views/DashboardView.vue'), meta: { title: '总览', icon: '◈' } },
  { path: '/containers', name: 'containers', component: () => import('@/views/ContainersView.vue'), meta: { title: '容器', icon: '▣' } },
  { path: '/compose', name: 'compose', component: () => import('@/views/ComposeView.vue'), meta: { title: 'Compose 项目', icon: '▤' } },
  { path: '/images', name: 'images', component: () => import('@/views/ImagesView.vue'), meta: { title: '镜像', icon: '▥' } },
  { path: '/networks', name: 'networks', component: () => import('@/views/NetworksView.vue'), meta: { title: '网络', icon: '◎' } },
  { path: '/volumes', name: 'volumes', component: () => import('@/views/VolumesView.vue'), meta: { title: '数据卷', icon: '▦' } },
  { path: '/system', name: 'system', component: () => import('@/views/SystemView.vue'), meta: { title: '系统', icon: '⚙' } },
  { path: '/migration', name: 'migration', component: () => import('@/views/MigrationView.vue'), meta: { title: '迁移与重装', icon: '⇄' } },
  { path: '/settings', name: 'settings', component: () => import('@/views/SettingsView.vue'), meta: { title: '设置', icon: '☰' } },
]

export default createRouter({
  history: createWebHashHistory(),
  routes,
})
