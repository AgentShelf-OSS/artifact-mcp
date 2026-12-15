(function () {
  var data = document.documentElement.dataset;
  var legacy;
  try { legacy = localStorage.getItem('artifact-theme'); } catch (_error) {}
  if (legacy !== 'light' && legacy !== 'dark') legacy = '';
  if (data.workspaceLayout === 'library' || data.workspaceLayout === 'studio') {
    var fallback = legacy || (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');
    data.theme = data.workspaceLayout === 'studio' ? data.studioTheme || 'dark' : data.libraryTheme || fallback;
  } else if (legacy) {
    data.theme = legacy;
  }
})();
