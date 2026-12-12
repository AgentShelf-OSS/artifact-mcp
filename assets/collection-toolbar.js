// SPDX-License-Identifier: Apache-2.0
// The toolbar presents the existing portal filters and collection preferences.
(function () {
  'use strict';
  const tools = document.querySelector('.collection-tools');
  const config = document.getElementById('collection-config');
  const surface = document.getElementById('collection-surface');
  if (!tools || !config || !surface) return;

  const search = document.getElementById('q');
  const sort = document.getElementById('sort');
  const org = document.getElementById('org-filter');
  const category = document.getElementById('category-filter');
  const layout = tools.querySelector('.layout-toggle');
  const reset = tools.querySelector('[data-reset-filters]');
  const unfiledCount = document.querySelector('[data-library-total="uncollected"]');
  const wrapper = document.createElement('div');
  wrapper.className = 'library-controls';
  wrapper.id = 'library-controls';
  tools.before(wrapper);
  wrapper.append(tools);

  if (org) {
    const organization = org.closest('.workspace-organization');
    const destinations = organization.nextElementSibling;
    const library = document.querySelector('[data-ui="nav-artifacts"]');
    const phone = matchMedia('(max-width: 910px)');

    function placeOrganization() {
      // The shell moves the whole navigation. Move its one selector ahead of the
      // Library links inside the drawer, where it follows the global destinations.
      const anchor = phone.matches ? library : destinations;
      if (organization.nextElementSibling === anchor) return;
      const focused = document.activeElement === org;
      anchor.before(organization);
      if (focused) org.focus({ preventScroll: true });
    }

    phone.addEventListener('change', placeOrganization);
    placeOrganization();
  }

  // The collection owner reads libraryView before applying the viewer's saved presentation.
  // Start in the library when the URL has no explicit presentation.
  const url = new URL(location.href);
  if (!url.searchParams.has('libraryView')) {
    url.searchParams.set('libraryView', 'all');
    history.replaceState(history.state, '', url);
  }

  function el(tag, props, text) {
    const node = document.createElement(tag);
    Object.assign(node, props || {});
    if (text != null) node.textContent = text;
    return node;
  }

  const view = el('div', { className: 'library-view', id: 'library-view' });
  const viewToggle = el('button', { type: 'button', id: 'library-view-toggle', className: 'library-tool-button' }, 'View');
  viewToggle.setAttribute('aria-expanded', 'false');
  viewToggle.setAttribute('aria-controls', 'library-view-menu');
  const menu = el('div', { id: 'library-view-menu', className: 'library-view-menu', hidden: true });
  menu.setAttribute('role', 'group');
  menu.setAttribute('aria-label', 'View options');
  view.append(viewToggle, menu);

  const folderGroup = el('div', { className: 'library-view-group library-view-folders' });
  folderGroup.setAttribute('role', 'group');
  folderGroup.setAttribute('aria-labelledby', 'library-view-folders-label');
  folderGroup.append(el('p', { className: 'library-view-heading', id: 'library-view-folders-label' }, 'Presentation'));
  for (const [value, label] of [
    ['all', 'Artifact library'],
    ['reel', 'Shelf'],
    ['sheets', 'Contact sheets'],
    ['ribbons', 'Ribbons']
  ]) {
    const button = el('button', { type: 'button', className: 'library-view-choice' }, label);
    button.dataset.libraryView = value;
    button.addEventListener('click', () => {
      window.ArtifactCollections?.setView(value);
      setMenu(false, true);
    });
    folderGroup.append(button);
  }

  const sizeRow = el('div', { className: 'library-view-row', id: 'library-view-size' });
  sizeRow.setAttribute('role', 'group');
  sizeRow.setAttribute('aria-labelledby', 'library-view-size-label');
  sizeRow.append(el('p', { className: 'library-view-heading', id: 'library-view-size-label' }, 'Previews'));
  const size = el('div', { className: 'layout-toggle library-size-toggle' });
  for (const [value, label] of [['compact', 'Compact'], ['large', 'Large']]) {
    const button = el('button', { type: 'button' }, label);
    button.dataset.previewSize = value;
    button.addEventListener('click', () => window.ArtifactCollections?.setDensity(value));
    size.append(button);
  }
  sizeRow.append(size);
  menu.append(folderGroup, sizeRow);

  const create = el('button', { type: 'button', id: 'new-folder', className: 'library-view-choice', disabled: true }, 'New folder');
  create.addEventListener('click', () => {
    const trigger = surface.querySelector('[data-collection-create]');
    if (trigger) {
      trigger.click();
      document.querySelector('dialog[open]')?.addEventListener('close', () => create.focus(), { once: true });
    }
  });

  menu.append(create);
  tools.append(view);

  const filters = document.getElementById('library-filters-toggle');
  const filterPanel = document.getElementById('library-filter-panel');
  const filterGroup = filters.closest('.library-filters');
  filters.hidden = false;
  function setFilters(open, focus) {
    filterPanel.hidden = !open;
    filters.setAttribute('aria-expanded', String(open));
    if (!open && focus) filters.focus();
  }
  setFilters(false);
  filters.addEventListener('click', () => setFilters(filterPanel.hidden));

  function sizeMenu() {
    if (menu.hidden) return;
    const viewport = window.visualViewport;
    const bottom = viewport ? viewport.offsetTop + viewport.height : window.innerHeight;
    menu.style.maxHeight = Math.max(0, bottom - menu.getBoundingClientRect().top - 12) + 'px';
  }

  function setMenu(open, focus) {
    menu.hidden = !open;
    viewToggle.setAttribute('aria-expanded', String(open));
    if (open) sizeMenu();
    if (!open && focus) viewToggle.focus();
  }

  viewToggle.addEventListener('click', () => setMenu(menu.hidden));
  document.addEventListener('click', event => {
    if (event.target.closest('dialog') || document.querySelector('dialog[open]')) return;
    if (!menu.hidden && !view.contains(event.target)) setMenu(false);
    if (!filterPanel.hidden && !filterGroup.contains(event.target)) setFilters(false);
  });
  document.addEventListener('keydown', event => {
    if (event.key !== 'Escape' || (menu.hidden && filterPanel.hidden) || document.querySelector('dialog[open]')) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    if (!menu.hidden) setMenu(false, true);
    else setFilters(false, true);
  }, true);
  view.addEventListener('focusout', event => {
    if (!menu.hidden && event.relatedTarget && !view.contains(event.relatedTarget) && !document.querySelector('dialog[open]')) setMenu(false);
  });
  filterGroup.addEventListener('focusout', event => {
    if (!filterPanel.hidden && event.relatedTarget && !filterGroup.contains(event.relatedTarget) && !document.querySelector('dialog[open]')) setFilters(false);
  });
  window.visualViewport?.addEventListener('resize', sizeMenu);
  window.addEventListener('resize', sizeMenu);

  const chips = el('div', { id: 'library-active-filters', className: 'library-active-filters', hidden: true });
  chips.setAttribute('role', 'group');
  chips.setAttribute('aria-label', 'Active filters');
  wrapper.after(chips);
  chips.append(reset);

  const controls = {
    q: [search, '', 'input'],
    category: [category, 'all', 'change'],
    sort: [sort, 'recent', 'change']
  };
  let chipSignature = '';
  function renderChips(p) {
    const entries = [];
    if (p.q?.trim()) entries.push(['q', 'Search: ' + p.q.trim()]);
    if (p.category !== 'all') {
      const label = category.selectedOptions[0]?.textContent.replace(/ \(\d+\)$/, '');
      entries.push(['category', 'Category: ' + label]);
    }
    if (p.sort !== 'recent') entries.push(['sort', 'Sort: ' + sort.selectedOptions[0]?.textContent]);
    const signature = JSON.stringify(entries);
    if (chipSignature === signature) return;
    chipSignature = signature;
    chips.querySelectorAll('[data-filter-chip]').forEach(button => button.remove());
    for (const [field, label] of entries) {
      const button = el('button', { type: 'button' }, label);
      button.dataset.filterChip = field;
      const close = el('span', null, '×');
      close.setAttribute('aria-hidden', 'true');
      button.append(close);
      button.setAttribute('aria-label', 'Remove ' + label + ' filter');
      button.addEventListener('click', () => {
        const [control, value, eventName] = controls[field];
        control.value = value;
        control.dispatchEvent(new Event(eventName, { bubbles: true }));
        (chips.querySelector('[data-filter-chip]') || search)?.focus();
      });
      reset.before(button);
    }
    // Clearing result filters leaves the organization and destination selected.
    reset.hidden = entries.length < 2;
    chips.hidden = entries.length === 0;
  }

  let enhancementWrites = 0;
  function sync() {
    const collections = window.ArtifactCollections;
    const c = collections?.getState();
    const p = window.ArtifactPortal.getLibraryState();
    const activeView = c?.view || 'all';
    const prefs = c?.preferences || {};
    folderGroup.querySelectorAll('[data-library-view]').forEach(button => {
      button.setAttribute('aria-pressed', String(button.dataset.libraryView === activeView));
    });
    if (unfiledCount) {
      const ready = c && (!org || c.org === p.org) && !surface.hasAttribute('aria-busy') && !surface.querySelector('.collection-retry');
      const next = ready ? String(c.uncollectedCount) : '';
      if (unfiledCount.textContent !== next) unfiledCount.textContent = next;
    }
    size.querySelectorAll('[data-preview-size]').forEach(button => {
      button.setAttribute('aria-pressed', String(button.dataset.previewSize === (prefs.previewSize || 'compact')));
    });
    sizeRow.hidden = Boolean(c?.selected) || !['reel', 'ribbons'].includes(activeView);
    const shelf = surface.querySelector('.collection-grid');
    create.hidden = activeView === 'reel' && !c?.selected && !!shelf?.querySelector('[data-collection-create]') && shelf.scrollWidth <= shelf.clientWidth + 1;
    create.disabled = !surface.querySelector('[data-collection-create]');
    renderChips(p);

    // Bookmarked searches can arrive before collection names are loaded onto the canonical cards.
    const writes = collections?.getPerformanceStats()?.canonicalEnhancementWrites || 0;
    if (writes !== enhancementWrites) {
      enhancementWrites = writes;
      if (p.q) window.ArtifactPortal.applyFilters();
    }
  }

  document.addEventListener('collections:rendered', sync);
  document.addEventListener('collections:filters-changed', sync);
  layout.addEventListener('click', event => {
    const button = event.target.closest('[data-layout]');
    if (button && event.isTrusted) window.ArtifactCollections?.setLayout(button.dataset.layout);
  });
  org?.addEventListener('change', event => {
    if (event.isTrusted) org.closest('dialog[open]')?.close();
  });
  reset.addEventListener('click', () => search?.focus());
  window.CollectionToolbar = Object.freeze({ sync, wrapper });
  sync();
}());
