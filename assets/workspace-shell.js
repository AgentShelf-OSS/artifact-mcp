(function () {
  'use strict';

  const trigger = document.getElementById('workspace-nav-toggle');
  const dialog = document.getElementById('workspace-drawer');
  const rail = document.getElementById('workspace-rail');
  const nav = document.getElementById('workspace-nav');
  const phone = matchMedia('(max-width: 910px)');

  // Gallery and viewer supply their own authorized cover lists and save handlers.
  // Keep the shared form's palette and live preview local to each open dialog.
  function setupFolderEditor(form, initialOrg, color, members) {
    const fields = form.elements;
    const scope = form.querySelector('[data-folder-scope]');
    const face = form.querySelector('.collection-preview-face');
    const image = face.querySelector('img');
    const picker = fields.customColor;
    form.querySelector('[data-custom-swatch]')?.remove();
    const options = Array.from(form.querySelectorAll('[name=color]'));
    for (const input of options) input.style.setProperty('--swatch', input.value);
    let custom;
    function setColor(value) {
      picker.value = value;
      const preset = options.find(input => input.value === picker.value);
      if (!preset && !custom) {
        const label = document.createElement('label');
        label.className = 'collection-color-option';
        label.dataset.customSwatch = '';
        custom = document.createElement('input');
        custom.type = 'radio';
        custom.name = 'color';
        label.append(custom, 'Custom');
        picker.before(label);
      }
      if (!preset) {
        custom.value = picker.value;
        custom.style.setProperty('--swatch', picker.value);
      }
      (preset || custom).checked = true;
    }
    function update() {
      const cover = fields.coverArtifactId;
      const org = fields.org ? fields.org.value : initialOrg;
      scope.hidden = !org || Boolean(fields.org && !fields.org.disabled);
      scope.textContent = 'Visible in ' + org;
      const count = new Set(cover.value ? [...members, cover.value] : members).size;
      const value = fields.color.value;
      const channels = value.slice(1).match(/.{2}/g).map(hex => {
        const n = parseInt(hex, 16) / 255;
        return n <= .04045 ? n / 12.92 : Math.pow((n + .055) / 1.055, 2.4);
      });
      face.style.backgroundColor = value;
      face.style.color = channels[0] * .2126 + channels[1] * .7152 + channels[2] * .0722 > .18 ? '#17232d' : '#fff';
      face.querySelector('strong').textContent = fields.name.value.trim() || 'Your new folder';
      face.querySelector('span').textContent = count + (count === 1 ? ' artifact' : ' artifacts') + (org ? ' · ' + org : '');
      const thumbnail = cover.selectedOptions[0]?.dataset.thumbnail;
      image.hidden = !thumbnail;
      if (thumbnail && image.src !== thumbnail) image.src = thumbnail;
    }
    setColor(color);
    form.oninput = event => {
      if (event.target === picker) setColor(picker.value);
      if (event.target.name === 'color') picker.value = fields.color.value;
      update();
    };
    update();
    return update;
  }
  window.ArtifactWorkspace = Object.assign(window.ArtifactWorkspace || {}, { setupFolderEditor });

  function workspaceReturnUrl(href, panel) {
    const current = new URL(href, location.href);
    current.hash = '';
    current.searchParams.delete('return');
    if (panel !== 'feedback') current.searchParams.delete('feedback');
    if (['devices', 'reader', 'listen', 'feedback', 'details', 'history', 'share', 'audience'].includes(panel)) {
      current.searchParams.set('panel', panel);
    } else {
      current.searchParams.delete('panel');
    }
    return current.pathname + current.search;
  }

  function workspaceAdminReturnUrl(href, panel, isViewer) {
    const current = new URL(href, location.href);
    return isViewer
      ? workspaceReturnUrl(current.href, panel)
      : current.pathname + current.search + current.hash;
  }

  // Record only same-tab navigation to an artifact. Keep the privacy policy
  // intact even when the browser supplies neither referrer nor activation URL.
  function rememberViewerTransition(href) {
    try {
      const target = new URL(href, location.href);
      if (target.origin !== location.origin || target.pathname === location.pathname ||
          !/^\/[A-Za-z0-9_-]+$/.test(target.pathname) || /^\/(settings|starters|api|cdn-cgi)$/.test(target.pathname)) return;
      sessionStorage.setItem('artifact-viewer-transition', JSON.stringify({
        from: location.pathname, to: target.pathname, at: Date.now()
      }));
    } catch (_) {}
  }
  window.ArtifactWorkspace.rememberViewerTransition = rememberViewerTransition;
  document.addEventListener('click', event => {
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const link = event.target.closest('a[href]');
    if (!link || (link.target && link.target !== '_self') || link.hasAttribute('download')) return;
    if (document.getElementById('vframe') || link.closest('.card')) rememberViewerTransition(link.href);
  });

  function activeViewerPanel() {
    return document.querySelector('#viewer-devices:not([hidden])') ? 'devices'
      : document.querySelector('#vreader-panel:not([hidden])') ? 'reader'
      : document.querySelector('#vreader-mini:not([hidden])') ? 'listen'
      : document.querySelector('#vinspector.open [data-inspector-tab][aria-selected="true"]')?.dataset.inspectorTab;
  }

  // A docked inspector can stay open under Listen. Both controls must use
  // the same panel priority when updating the current history entry.
  if (document.getElementById('vframe')) {
    function syncViewerLocation() {
      if (document.documentElement.dataset.viewerView === 'present') return;
      const current = new URL(location.href);
      const panel = activeViewerPanel();
      if (panel) current.searchParams.set('panel', panel);
      else current.searchParams.delete('panel');
      if (panel !== 'feedback') current.searchParams.delete('feedback');
      if (current.href !== location.href) history.replaceState(history.state, '', current);
    }
    window.ArtifactWorkspace.syncViewerLocation = syncViewerLocation;
    const readerUrl = new MutationObserver(syncViewerLocation);
    const observeSurfaces = () => {
      for (const surface of document.querySelectorAll('#vreader-mini, #vreader-panel, #viewer-devices')) {
        readerUrl.observe(surface, {attributeFilter: ['hidden']});
      }
    };
    observeSurfaces();
    // The Listen player loads after the artifact.
    document.addEventListener('artifact-reader-created', observeSurfaces);
  }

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
        // A gallery link describes the initial panel. Save the view still open now.
        const path = link.matches('.viewer-inbox')
          ? workspaceReturnUrl(location.href, activeViewerPanel())
          : location.pathname + location.search + location.hash;
        destination.searchParams.set('return', path);
        link.href = destination.href;
      } catch (_) {}
    }
  }, true);

  const inboxBack = document.querySelector('.feedback-inbox .inbox-back');
  if (inboxBack && new URL(location.href).searchParams.get('inbox') === '1') {
    try {
      const destination = new URL(location.href).searchParams.get('return');
      const safe = destination && new URL(destination, location.origin);
      const allowedPath = safe && (safe.pathname === '/' || /^\/[A-Za-z0-9_-]+$/.test(safe.pathname) ||
        /^\/starters\/[a-z0-9-]+$/.test(safe.pathname) || safe.pathname === '/settings/connections');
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
    const selectedOrg = document.getElementById('org-filter')?.value;
    const org = selectedOrg && selectedOrg !== 'all' ? selectedOrg
      : document.getElementById('vrecent')?.dataset.org || selectedOrg;
    try {
      const destination = new URL(link.href, location.href);
      const viewer = document.getElementById('vframe');
      destination.searchParams.set('return', workspaceAdminReturnUrl(location.href, activeViewerPanel(), !!viewer));
      if (org && org !== 'all') destination.hash = new URLSearchParams({tab:'organizations',org}).toString();
      link.href = destination.href;
      setTimeout(() => link.setAttribute('href', '/settings'), 0);
    } catch (_) {}
  });

  // Browse and Starters use the explicit return saved by the viewer. Use the
  // referrer only as a compatibility fallback for older tabs.
  const studioReturn = document.querySelector('[data-ui="studio-return"]');
  if (studioReturn) {
    let returnPath;
    try {
      returnPath = sessionStorage.getItem('artifact-studio-return');
      if (!returnPath && document.referrer) {
        const from = new URL(document.referrer);
        if (from.origin === location.origin && /^\/[A-Za-z0-9_-]+$/.test(from.pathname) &&
            !/^\/(starters|settings)$/.test(from.pathname)) returnPath = from.pathname;
      }
    } catch (_) {}
    function updateReturnLink() {
      const studio = document.documentElement.dataset.workspaceLayout === 'studio';
      const label = studio ? 'Studio' : 'Library';
      const returnLabel = studioReturn.querySelector('span:not([aria-hidden])');
      if (returnLabel) returnLabel.textContent = label;
      studioReturn.setAttribute('href', studio && returnPath && /^\/[A-Za-z0-9_-]+$/.test(returnPath) ? returnPath : '/');
      studioReturn.setAttribute('aria-label', 'Back to ' + label);
    }
    updateReturnLink();
    document.addEventListener('workspace-layout-change', updateReturnLink);
  }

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
    if (useDrawer() && document.activeElement === document.body) trigger.focus({ preventScroll: true });
  });
  // The drawer and browsers without native closedby support share the same
  // backdrop hit test. Clicks on the dialog's own padding stay inside.
  document.addEventListener('click', event => {
    const target = event.target;
    if (event.defaultPrevented || !target.open) return;
    if (target !== dialog && ('closedBy' in target || !target.matches('dialog[closedby="any"]'))) return;
    const bounds = target.getBoundingClientRect();
    if (event.clientX < bounds.left || event.clientX > bounds.right ||
        event.clientY < bounds.top || event.clientY > bounds.bottom) target.close('cancel');
  });
  dialog.addEventListener('click', function (event) {
    if (event.defaultPrevented || !dialog.open) return;
    if (event.target.closest('#workspace-nav a[href], #workspace-nav [data-workspace-dismiss]')) {
      dialog.close();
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
