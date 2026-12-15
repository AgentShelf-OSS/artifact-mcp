(function () {
  'use strict';

  const trigger = document.getElementById('workspace-nav-toggle');
  const dialog = document.getElementById('workspace-drawer');
  const rail = document.getElementById('workspace-rail');
  const nav = document.getElementById('workspace-nav');
  const destinations = nav.querySelector('.workspace-destinations');
  const phone = matchMedia('(max-width: 910px)');

  function useDrawer() {
    return phone.matches || document.documentElement.dataset.workspaceLayout === 'studio';
  }

  function placeNavigation() {
    const focused = document.activeElement;
    if (useDrawer()) {
      // Keep keyboard order aligned with the drawer and the bottom of the Library rail.
      if (destinations && nav.parentNode !== dialog) destinations.parentNode.prepend(destinations);
      if (nav.parentNode !== dialog) dialog.append(nav);
      trigger.hidden = false;
      if (!dialog.open && nav.contains(focused)) trigger.focus({ preventScroll: true });
    } else {
      const wasOpen = dialog.open;
      if (wasOpen) dialog.close();
      trigger.setAttribute('aria-expanded', 'false');
      trigger.hidden = true;
      if (destinations && nav.parentNode !== rail) destinations.parentNode.append(destinations);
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
