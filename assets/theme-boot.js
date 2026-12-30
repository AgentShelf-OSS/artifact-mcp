(function () {
  var data = document.documentElement.dataset;
  var legacy;
  try { legacy = localStorage.getItem('artifact-theme'); } catch (_error) {}
  if (legacy !== 'light' && legacy !== 'dark') legacy = '';
  if (data.workspaceLayout) {
    data.themeChosen = data.theme;
    data.theme = data.theme || legacy || (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');
  } else if (legacy) {
    data.theme = legacy;
  }
})();
