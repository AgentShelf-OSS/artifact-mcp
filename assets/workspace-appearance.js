(function () {
  'use strict';

  const personal = document.querySelector('[data-ui="personal-settings"]');
  if (!personal) return;

  const root = document.documentElement;
  const systemTheme = matchMedia('(prefers-color-scheme: dark)');
  const themeButtons = document.querySelectorAll('#theme, #vtheme');
  const discovery = document.querySelector('[data-ui="studio-discovery"]');
  const accountDialog = document.getElementById('workspace-account-dialog');
  const workspaceContent = document.querySelector('.workspace-content');
  const status = document.querySelectorAll('[data-appearance-status]');
  const retryButtons = document.querySelectorAll('[data-retry-appearance]');
  const layoutChoices = personal.querySelectorAll('[name="workspace-layout"]');
  const themeChoices = personal.querySelectorAll('[name="workspace-color"]');
  const openWorkspace = personal.querySelector('[data-open-workspace]');
  const pending = [];
  let saved = {
    workspaceLayout: root.dataset.workspaceLayout,
    libraryTheme: root.dataset.libraryTheme || null,
    studioTheme: root.dataset.studioTheme || null,
    studioDiscoveryDismissed: root.dataset.studioDiscoveryDismissed === "true"
  };
  let visible = saved;
  let opener;
  let accountOpener;
  let workspaceScrollY = 0;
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
    if (openWorkspace) {
      openWorkspace.textContent = layout === 'studio' ? 'Open Studio' : 'Open Library';
      openWorkspace.disabled = pending.length > 0;
    }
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

  function openPersonal(trigger) {
    if (!personal.hidden) return;
    opener = trigger?.closest('.card-menu') ? document.activeElement : trigger || document.activeElement;
    if (accountDialog?.open) {
      const returnTarget = accountOpener;
      accountDialog.close();
      if (returnTarget) opener = returnTarget;
    }
    document.getElementById('workspace-drawer')?.open && document.getElementById('workspace-drawer').close();
    const navigationPopover = document.getElementById('workspace-rail');
    if (navigationPopover?.matches(':popover-open')) navigationPopover.hidePopover();
    workspaceScrollY = window.scrollY;
    if (workspaceContent) workspaceContent.hidden = true;
    personal.hidden = false;
    personal.querySelector('[data-personal-back]')?.focus({ preventScroll: true });
    window.scrollTo(0, 0);
  }

  function closePersonal() {
    personal.hidden = true;
    if (workspaceContent) workspaceContent.hidden = false;
    window.scrollTo(0, workspaceScrollY);
    if (!focusIfVisible(opener) && !focusIfVisible(document.querySelector('.viewer-studio-appearance'))) {
      Array.from(document.querySelectorAll('[data-open-personal], [data-open-account], #workspace-nav-toggle'))
        .some(focusIfVisible);
    }
    personal.dispatchEvent(new Event('close'));
  }

  function openAccount(trigger) {
    if (!accountDialog || accountDialog.open) return;
    accountOpener = trigger || document.activeElement;
    accountDialog.showModal();
  }

  window.ArtifactWorkspace = Object.assign(window.ArtifactWorkspace || {}, {
    openPersonal: () => openPersonal(),
    openAccount: () => openAccount()
  });

  // Gallery actions are populated lazily when a card menu opens.
  document.addEventListener('click', event => {
    const personalButton = event.target.closest('[data-open-personal], [data-open-appearance]');
    if (personalButton) {
      event.preventDefault();
      openPersonal(personalButton);
      return;
    }
    const accountButton = event.target.closest('[data-open-account]');
    if (accountButton) {
      event.preventDefault();
      openAccount(accountButton);
    }
  });
  openWorkspace?.addEventListener('click', () => location.assign('/'));
  personal.querySelector('[data-personal-back]')?.addEventListener('click', event => {
    event.preventDefault();
    closePersonal();
  });
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && !personal.hidden && !document.querySelector('dialog[open]')) {
      // The page beneath Personal may still own an inspector, reader, or draft.
      event.preventDefault();
      event.stopImmediatePropagation();
      closePersonal();
    }
  }, true);
  accountDialog?.addEventListener('close', () => {
    if (!personal.hidden || focusIfVisible(accountOpener)) return;
    focusIfVisible(document.querySelector('[data-open-account]'));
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
    Array.from(document.querySelectorAll('.vsettings, [data-open-appearance], [data-open-account]')).some(focusIfVisible);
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
