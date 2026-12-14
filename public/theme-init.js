// 在 Vue 挂载前应用主题，避免深浅色闪烁（FOUC）。
// 独立文件而非内联脚本：满足严格 CSP 的 script-src 'self'。
(function () {
  try {
    var valid = ['dark', 'light', 'system', 'sepia', 'nord'];
    var mode = localStorage.getItem('wsldock_theme') || 'dark';
    if (valid.indexOf(mode) < 0) mode = 'dark';
    var theme = mode;
    if (mode === 'system') {
      theme = window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches
        ? 'dark' : 'light';
    }
    document.documentElement.setAttribute('data-theme', theme);
    if (theme === 'dark' || theme === 'nord') {
      document.documentElement.classList.add('dark');
    }
  } catch (e) { /* localStorage 不可用时按默认深色渲染 */ }
})();
