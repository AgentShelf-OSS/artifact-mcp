(function () {
  'use strict';

  const trigger = document.getElementById('workspace-nav-toggle');
  const dialog = document.getElementById('workspace-drawer');
  const rail = document.getElementById('workspace-rail');
  const nav = document.getElementById('workspace-nav');
  const phone = matchMedia('(max-width: 910px)');

  // Keep the workspace destination when a viewer opens the feedback inbox. The
  // gallery updates its URL as filters change, so save that state before leaving.
  document.addEventListener('click', event => {
    const link = event.target.closest('#notif-toggle, .viewer-inbox');
    if (!link || link.target || event.defaultPrevented || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    if (document.querySelector('.feedback-inbox:not([hidden])')) return;
    const destination = new URL(link.href, location.href);
    if (destination.searchParams.get('inbox') === '1') {
      window.ArtifactPortal?.saveLibraryState?.();
      try {
        const current = new URL(location.href);
        current.hash = '';
        // A gallery link describes the initial panel. Save the view still open now.
        if (link.matches('.viewer-inbox')) {
          const panel = document.querySelector('#viewer-devices:not([hidden])') ? 'devices'
            : document.querySelector('#vreader-panel:not([hidden])') ? 'reader'
            : document.querySelector('#vreader-mini:not([hidden])') ? 'listen'
            : document.querySelector('#vinspector.open [data-inspector-tab][aria-selected="true"]')?.dataset.inspectorTab;
          if (panel !== 'feedback') current.searchParams.delete('feedback');
          if (['devices', 'reader', 'listen', 'feedback', 'details', 'history'].includes(panel)) current.searchParams.set('panel', panel);
          else current.searchParams.delete('panel');
        }
        destination.searchParams.set('return', current.pathname + current.search);
        link.href = destination.href;
      } catch (_) {}
    }
  }, true);

  const inboxBack = document.querySelector('.feedback-inbox .inbox-back');
  if (inboxBack && new URL(location.href).searchParams.get('inbox') === '1') {
    try {
      const destination = new URL(location.href).searchParams.get('return');
      const safe = destination && new URL(destination, location.origin);
      const allowedPath = safe && (safe.pathname === '/' || /^\/[A-Za-z0-9_-]+$/.test(safe.pathname));
      if (safe && safe.origin === location.origin && allowedPath) {
        inboxBack.href = safe.href;
        if (safe.pathname !== '/') inboxBack.textContent = '← Back to work';
      }
    } catch (_) {}
  }

  // Keep the selected organization when entering Administration from work.
  document.addEventListener('click', event => {
    const link = event.target.closest('a[href="/settings"]');
    if (!link) return;
    const org = document.getElementById('vrecent')?.dataset.org || document.getElementById('org-filter')?.value;
    if (org && org !== 'all') {
      link.hash = new URLSearchParams({tab:'organizations',org}).toString();
      setTimeout(() => link.setAttribute('href', '/settings'), 0);
    }
  });

  function useDrawer() {
    return phone.matches || document.documentElement.dataset.workspaceLayout === 'studio';
  }

  function placeNavigation() {
    const focused = document.activeElement;
    if (useDrawer()) {
      if (nav.parentNode !== dialog) dialog.append(nav);
      trigger.hidden = false;
      if (!dialog.open && nav.contains(focused)) trigger.focus({ preventScroll: true });
    } else {
      const wasOpen = dialog.open;
      if (wasOpen) dialog.close();
      trigger.setAttribute('aria-expanded', 'false');
      trigger.hidden = true;
      if (nav.parentNode !== rail) rail.append(nav);
      if (wasOpen) {
        const destination = nav.contains(focused) ? focused : nav.querySelector('[aria-current="page"]');
        destination?.focus({ preventScroll: true });
      }
    }
  }

  trigger.addEventListener('click', function () {
    if (!useDrawer() || dialog.open) return;
    dialog.showModal();
    trigger.setAttribute('aria-expanded', 'true');
  });
  dialog.addEventListener('close', function () {
    if (dialog.open) return;
    trigger.setAttribute('aria-expanded', 'false');
    if (useDrawer()) trigger.focus({ preventScroll: true });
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
  document.addEventListener('workspace-layout-change', function (event) {
    placeNavigation();
    const browse = nav.querySelector('[data-ui="nav-artifacts"]');
    if (browse && !browse.hasAttribute('data-filter-view')) {
      browse.href = event.detail.layout === 'studio' || document.body.classList.contains('artifact-workspace') ? '/?browse=1' : '/';
    }
  });
  placeNavigation();
})();
