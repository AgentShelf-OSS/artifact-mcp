  // The rail and drawer share one navigation tree. Load its gallery data only
  // when the tree is shown, so switching artifacts does not wait for it.
  function viewerScopeTotals(orgs, scope) {
    const totals = {all:0, favorites:0, review:0, hidden:0};
    for (const row of orgs) {
      if (scope !== 'all' && row.org !== scope) continue;
      for (const key of Object.keys(totals)) totals[key] += row[key];
    }
    return totals;
  }
  function viewerLibraryHref(href, org) {
    const target = new URL(href);
    target.searchParams.set('browse', '1');
    if (org === 'all') target.searchParams.delete('org');
    else target.searchParams.set('org', org);
    return target.pathname + target.search;
  }
  function setupViewerLibrary(nav) {
    const filter = nav.querySelector('#org-filter');
    const links = nav.querySelector('.viewer-library');
    const rows = nav.querySelector('#collection-rail-rows');
    const create = nav.querySelector('#collection-rail-create');
    const unfiled = nav.querySelector('[data-library-total="uncollected"]');
    const dialog = document.getElementById('viewer-new-folder');
    const form = dialog.querySelector('form');
    const fields = form.elements;
    let orgs = [], generation = 0, visible = false;
    // Only carry the organization from the gallery. The Library back link owns
    // the full return snapshot, while Browse and All artifacts start a fresh view.
    let selectedOrg = 'all';
    if (filter) {
      try {
        if (sessionStorage.getItem('artifact-library-return') === '1') {
          const state = JSON.parse(sessionStorage.getItem('artifact-library-state'));
          if (typeof state?.org === 'string') selectedOrg = state.org;
        }
      } catch (_) {}
    }
    const studio = document.getElementById('studio-organization');
    const inStudio = () => studio && reviewRoot.dataset.workspaceLayout === 'studio';
    const scope = () => filter && !inStudio() ? selectedOrg : reviewOrg;
    function scopeLinks() {
      for (const link of document.querySelectorAll('.viewer-library a, .artifact-workspace-header .workspace-browse, .vrecent-head a')) {
        link.setAttribute('href', viewerLibraryHref(link.href, filter ? scope() : 'all'));
      }
    }
    scopeLinks();
    document.addEventListener('workspace-layout-change', scopeLinks);
    function updateScope() {
      const org = scope();
      const totals = viewerScopeTotals(orgs, org);
      // The member rail has no Hidden destination.
      for (const count of links.querySelectorAll('[data-library-total]')) {
        const key = count.dataset.libraryTotal;
        if (Object.hasOwn(totals, key)) count.textContent = totals[key];
      }
      rows.replaceChildren();
      unfiled.textContent = '';
      const request = ++generation;
      reviewJson('/collections?org=' + encodeURIComponent(org) + '&include=projection').then(body => {
        if (request !== generation) return;
        unfiled.textContent = body.uncollectedCount;
        for (const folder of body.collections) {
          const link = unfiled.closest('a').cloneNode(true);
          const target = new URL(link.href);
          target.searchParams.delete('collectionStatus');
          target.searchParams.set('collection', folder.id);
          link.href = target.href;
          link.removeAttribute('data-filter-view');
          link.dataset.railFolder = folder.id;
          link.classList.add('collection-rail-folder');
          link.querySelector('span').textContent = folder.name;
          const count = link.querySelector('small');
          count.removeAttribute('data-library-total');
          count.textContent = folder.artifactCount;
          if (/^#[0-9a-f]{6}$/i.test(folder.color)) link.style.setProperty('--collection-color', folder.color);
          if (org === 'all') {
            const owner = document.createElement('span');
            owner.className = 'collection-rail-org';
            owner.textContent = folder.org;
            link.querySelector('span').append(owner);
          }
          rows.append(link);
        }
      }).catch(() => { if (request === generation) rows.textContent = 'Folders unavailable'; });
    }
    function refresh() {
      if (!visible) return;
      const request = ++generation;
      reviewJson('/api/library?view=navigation').then(body => {
        if (request !== generation) return;
        orgs = body.orgs;
        if (filter) {
          filter.replaceChildren(filter.options[0], ...orgs.map(row => new Option(row.org, row.org)));
          if (selectedOrg !== 'all' && !orgs.some(row => row.org === selectedOrg)) {
            selectedOrg = 'all';
            scopeLinks();
          }
          filter.value = scope();
          filter.disabled = false;
        }
        create.hidden = !orgs.length;
        updateScope();
      }).catch(() => {
        if (request !== generation) return;
        for (const count of links.querySelectorAll('[data-library-total]')) count.textContent = '';
      });
    }
    let switchRequest = 0;
    async function switchOrganization(event) {
      const request = ++switchRequest;
      const org = event.currentTarget.value;
      const all = links.querySelector('[data-filter-view="all"]');
      let destination = viewerLibraryHref(all.href, org);
      if (inStudio() && org !== 'all') {
        // Work can be published or hidden while Studio is open. The library
        // returns visible artifacts newest first. If unavailable, use Browse.
        const library = await reviewJson('/api/library').catch(() => null);
        if (request !== switchRequest || !inStudio()) return;
        const id = library?.orgs?.find(row => row.org === org)?.artifacts?.[0]?.id;
        if (id) destination = '/' + encodeURIComponent(id);
      }
      // The back/forward cache must keep the original artifact's organization.
      if (inStudio()) studio.value = filter.value = reviewOrg;
      window.ArtifactWorkspace.rememberViewerTransition(destination);
      location.assign(destination);
    }
    studio?.addEventListener('change', switchOrganization);
    filter?.addEventListener('change', switchOrganization);
    new IntersectionObserver(([entry]) => {
      visible = entry.isIntersecting;
      if (visible) refresh();
    }).observe(nav);

    // Creating a folder from navigation must not file the open artifact.
    // Only a deliberately selected cover becomes a member.
    let covers = [], draft = 0, updatePreview;
    const folderOrg = () => fields.org ? fields.org.value : reviewOrg;
    function updateCovers() {
      const org = covers.find(row => row.org === folderOrg());
      fields.coverArtifactId.replaceChildren(new Option('Automatic', ''));
      for (const item of org?.artifacts || []) {
        const option = new Option(item.title, item.id);
        option.dataset.thumbnail = '/thumbnails/' + encodeURIComponent(item.id) + '?view=gallery720';
        fields.coverArtifactId.add(option);
      }
      fields.coverArtifactId.disabled = !org?.artifacts.length;
      updatePreview();
    }
    fields.org?.addEventListener('change', updateCovers);
    const error = dialog.querySelector('[role=alert]');
    const submit = dialog.querySelector('[type=submit]');
    create.addEventListener('click', () => {
      const request = ++draft;
      form.reset();
      error.textContent = '';
      if (fields.org) {
        fields.org.replaceChildren(new Option('Choose an organization…', ''), ...orgs.map(row => new Option(row.org, row.org)));
        fields.org.value = scope() === 'all' ? '' : scope();
        fields.org.disabled = Boolean(fields.org.value);
        fields.org.closest('label').hidden = fields.org.disabled;
      }
      updatePreview = window.ArtifactWorkspace.setupFolderEditor(form, reviewOrg, '#c8d8cf', []);
      covers = [];
      updateCovers();
      dialog.showModal();
      reviewJson('/api/library').then(body => {
        if (request !== draft) return;
        covers = body.orgs;
        updateCovers();
      }).catch(() => { if (request === draft) error.textContent = 'Cover choices unavailable. You can still create a folder.'; });
    });
    for (const cancel of dialog.querySelectorAll('[data-dialog-close]')) cancel.onclick = () => dialog.close();
    dialog.addEventListener('close', () => {
      draft++;
      if (!reviewVisible(create) && reviewVisible(viewerNavigationToggle)) viewerNavigationToggle.focus();
    });
    form.addEventListener('submit', async event => {
      event.preventDefault();
      if (submit.disabled) return;
      const request = draft;
      const name = fields.name.value.trim();
      if (!name) { fields.name.focus(); return; }
      const cover = fields.coverArtifactId.value;
      const body = {org:folderOrg(), name, description:fields.description.value.trim(), color:fields.color.value,
        coverArtifactId:cover || undefined, artifactIds:cover ? [cover] : []};
      submit.disabled = true;
      try {
        await reviewJson('/collections', {method:'POST', body:JSON.stringify(body)});
        if (draft === request) dialog.close();
        updateScope();
      } catch (reason) {
        if (draft === request) error.textContent = reason.message;
      } finally {
        submit.disabled = false;
      }
    });
    return refresh;
  }
  const viewerLibrary = document.querySelector('#workspace-nav .viewer-library');
  const refreshViewerLibrary = viewerLibrary ? setupViewerLibrary(viewerLibrary.closest('#workspace-nav')) : () => {};
