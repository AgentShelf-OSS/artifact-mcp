(function () {
  'use strict';

  const dialog = document.querySelector('[data-ui="account-appearance"]');
  if (!dialog) return;

  const root = document.documentElement;
  const systemTheme = matchMedia('(prefers-color-scheme: dark)');
  const themeButtons = document.querySelectorAll('#theme, #vtheme');
  const discovery = document.querySelector('[data-ui="studio-discovery"]');
  const status = document.querySelectorAll('[data-appearance-status]');
  const retryButtons = document.querySelectorAll('[data-retry-appearance]');
  const layoutChoices = dialog.querySelectorAll('[name="workspace-layout"]');
  const themeChoices = dialog.querySelectorAll('[name="workspace-color"]');
  const pending = [];
  let saved = {
    workspaceLayout: root.dataset.workspaceLayout,
    libraryTheme: root.dataset.libraryTheme || null,
    studioTheme: root.dataset.studioTheme || null,
    studioDiscoveryDismissed: root.dataset.studioDiscoveryDismissed === "true"
  };
  let visible = saved;
  let opener;
  let failedPatch;
  let legacy;
  try { legacy = localStorage.getItem('artifact-theme'); } catch (_error) {}
  if (legacy !== 'light' && legacy !== 'dark') legacy = null;

  function themeField() {
    return visible.workspaceLayout === 'studio' ? 'studioTheme' : 'libraryTheme';
  }

  function paint() {
    visible = Object.assign({}, saved, ...pending);
    const layout = visible.workspaceLayout;
    const previousLayout = root.dataset.workspaceLayout;
    const theme = visible[themeField()] || (layout === 'studio' ? 'dark' :
      legacy || (systemTheme.matches ? 'dark' : 'light'));
    root.dataset.workspaceLayout = layout;
    root.dataset.libraryTheme = visible.libraryTheme || '';
    root.dataset.studioTheme = visible.studioTheme || '';
    root.dataset.theme = theme;
    layoutChoices.forEach(choice => { choice.checked = choice.value === layout; });
    themeChoices.forEach(choice => { choice.checked = choice.value === theme; });
    themeButtons.forEach(button => {
      button.title = theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme';
      button.setAttribute('aria-label', button.title);
      button.querySelector('[data-theme-icon="light"]')?.toggleAttribute('hidden', theme === 'dark');
      button.querySelector('[data-theme-icon="dark"]')?.toggleAttribute('hidden', theme === 'light');
    });
    if (discovery) discovery.hidden = visible.studioDiscoveryDismissed || layout !== 'library';
    if (layout !== previousLayout) {
      document.dispatchEvent(new CustomEvent('workspace-layout-change', {
        detail: { layout, previousLayout }
      }));
    }
  }

  function report(message) {
    status.forEach(node => { node.textContent = message; });
    retryButtons.forEach(button => { button.hidden = !failedPatch; });
  }

  function forgetFailure(patch) {
    if (!failedPatch) return;
    Object.keys(patch).forEach(key => { delete failedPatch[key]; });
    if (!Object.keys(failedPatch).length) failedPatch = null;
  }

  async function flush() {
    while (pending.length) {
      const patch = pending[0];
      try {
        const response = await fetch('/api/me/appearance', {
          method: 'PATCH',
          keepalive: true,
          headers: { 'content-type': 'application/json', 'x-artifact-mutation': '1' },
          body: JSON.stringify(patch)
        });
        if (!response.ok) throw new Error('save failed');
        saved = await response.json();
        forgetFailure(patch);
      } catch (_error) {
        failedPatch = Object.assign({}, failedPatch, patch);
      }
      pending.shift();
      paint();
    }
    report(failedPatch ? 'Appearance could not be saved.' : 'Appearance saved.');
  }

  function save(patch) {
    // A new choice overrides an older failed choice for the same field.
    forgetFailure(patch);
    pending.push(patch);
    paint();
    report('Saving appearance…');
    if (pending.length === 1) void flush();
  }

  function focusIfVisible(element) {
    if (!element?.getClientRects().length) return false;
    element.focus({ preventScroll: true });
    return document.activeElement === element;
  }

  // Gallery actions are populated lazily when a card menu opens.
  document.addEventListener('click', event => {
    const button = event.target.closest('[data-open-appearance]');
    if (!button) return;
    opener = button;
    dialog.showModal();
  });
  dialog.addEventListener('close', () => {
    if (document.activeElement?.id === 'vmore-toggle') return;
    if (focusIfVisible(opener)) return;
    Array.from(document.querySelectorAll('[data-open-appearance]')).some(focusIfVisible);
  });
  layoutChoices.forEach(choice => {
    choice.addEventListener('change', () => save({ workspaceLayout: choice.value }));
  });
  themeChoices.forEach(choice => {
    const select = () => {
      const field = themeField();
      if (visible[field] !== choice.value) save({ [field]: choice.value });
    };
    choice.addEventListener('change', select);
    choice.addEventListener('click', select);
  });
  themeButtons.forEach(button => {
    button.addEventListener('click', () => save({ [themeField()]: root.dataset.theme === 'dark' ? 'light' : 'dark' }));
  });
  discovery?.querySelector('[data-dismiss-studio]').addEventListener('click', () => {
    save({ studioDiscoveryDismissed: true });
    Array.from(document.querySelectorAll('[data-open-appearance]')).some(focusIfVisible);
  });
  retryButtons.forEach(button => {
    button.addEventListener('click', () => {
      if (!failedPatch) return;
      const patch = failedPatch;
      failedPatch = null;
      save(patch);
    });
  });
  systemTheme.addEventListener('change', paint);
  paint();
})();
