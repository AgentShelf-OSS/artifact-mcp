(function () {
  'use strict';

  const theme = document.getElementById('theme');
  const systemTheme = matchMedia('(prefers-color-scheme: dark)');
  const root = document.documentElement;
  function isDark() {
    const saved = root.dataset.theme;
    return saved === 'dark' || (saved !== 'light' && systemTheme.matches);
  }
  function updateThemeButton() {
    const dark = isDark();
    theme.title = dark ? 'Switch to light theme' : 'Switch to dark theme';
    theme.querySelector('[data-theme-icon="light"]').toggleAttribute('hidden', dark);
    theme.querySelector('[data-theme-icon="dark"]').toggleAttribute('hidden', !dark);
  }
  theme.addEventListener('click', function () {
    const next = isDark() ? 'light' : 'dark';
    root.dataset.theme = next;
    try { localStorage.setItem('artifact-theme', next); } catch (_error) {}
    updateThemeButton();
  });
  systemTheme.addEventListener('change', updateThemeButton);
  updateThemeButton();

  const trigger = document.getElementById('workspace-nav-toggle');
  const dialog = document.getElementById('workspace-drawer');
  const rail = document.getElementById('workspace-rail');
  const nav = document.getElementById('workspace-nav');
  const phone = matchMedia('(max-width: 910px)');

  function placeNavigation() {
    const focused = document.activeElement;
    if (phone.matches) {
      dialog.append(nav);
      trigger.hidden = false;
      if (nav.contains(focused)) trigger.focus({ preventScroll: true });
    } else {
      const wasOpen = dialog.open;
      if (wasOpen) dialog.close();
      trigger.setAttribute('aria-expanded', 'false');
      trigger.hidden = true;
      rail.append(nav);
      if (wasOpen) {
        const destination = nav.contains(focused) ? focused : nav.querySelector('[aria-current="page"]');
        destination?.focus({ preventScroll: true });
      }
    }
  }

  trigger.addEventListener('click', function () {
    if (!phone.matches || dialog.open) return;
    dialog.showModal();
    trigger.setAttribute('aria-expanded', 'true');
  });
  dialog.addEventListener('close', function () {
    if (dialog.open) return;
    trigger.setAttribute('aria-expanded', 'false');
    if (phone.matches) trigger.focus({ preventScroll: true });
  });
  dialog.addEventListener('click', function (event) {
    if (event.defaultPrevented || !dialog.open) return;
    if (event.target.closest('#workspace-nav a[href], #workspace-nav [data-workspace-dismiss]')) {
      dialog.close();
    } else if (event.target === dialog) {
      const bounds = dialog.getBoundingClientRect();
      if (event.clientX < bounds.left || event.clientX > bounds.right ||
          event.clientY < bounds.top || event.clientY > bounds.bottom) dialog.close();
    }
  });
  phone.addEventListener('change', placeNavigation);
  placeNavigation();
})();
