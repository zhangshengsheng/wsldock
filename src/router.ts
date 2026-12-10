import { createRouter, createWebHashHistory } from 'vue-router'

const routes = [
  { path: '/', name: 'dashboard', component: () => import('@/views/DashboardView.vue'), meta: { title: '总览', icon: 'dashboard' } },
  { path: '/containers', name: 'containers', component: () => import('@/views/ContainersView.vue'), meta: { title: '容器', icon: 'containers' } },
  { path: '/logs', name: 'logs', component: () => import('@/views/LogsCenterView.vue'), meta: { title: '日志中心', icon: 'file' } },
  { path: '/templates', name: 'templates', component: () => import('@/views/TemplatesView.vue'), meta: { title: '应用模板', icon: 'play' } },
  { path: '/compose', name: 'compose', component: () => import('@/views/ComposeView.vue'), meta: { title: 'Compose 项目', icon: 'compose' } },
  { path: '/images', name: 'images', component: () => import('@/views/ImagesView.vue'), meta: { title: '镜像', icon: 'images' } },
  { path: '/networks', name: 'networks', component: () => import('@/views/NetworksView.vue'), meta: { title: '网络', icon: 'networks' } },
  { path: '/volumes', name: 'volumes', component: () => import('@/views/VolumesView.vue'), meta: { title: '数据卷', icon: 'volumes' } },
  { path: '/system', name: 'system', component: () => import('@/views/SystemView.vue'), meta: { title: '系统', icon: 'system' } },
  { path: '/migration', name: 'migration', component: () => import('@/views/MigrationView.vue'), meta: { title: '迁移与重装', icon: 'migration' } },
  { path: '/settings', name: 'settings', component: () => import('@/views/SettingsView.vue'), meta: { title: '设置', icon: 'settings' } },
]

export default createRouter({
  history: createWebHashHistory(),
  routes,
})
