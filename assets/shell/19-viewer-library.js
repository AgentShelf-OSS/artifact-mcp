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
    const scope = () => filter ? filter.value : reviewOrg;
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
      for (const link of links.querySelectorAll('a')) {
        const target = new URL(link.href);
        target.searchParams.set('browse', '1');
        if (filter && org !== 'all') target.searchParams.set('org', org);
        else target.searchParams.delete('org');
        link.setAttribute('href', target.pathname + target.search);
      }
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
          const previous = filter.value;
          filter.replaceChildren(filter.options[0], ...orgs.map(row => new Option(row.org, row.org)));
          filter.value = orgs.some(row => row.org === previous) ? previous : 'all';
          filter.disabled = false;
        }
        create.hidden = !orgs.length;
        updateScope();
      }).catch(() => {
        if (request !== generation) return;
        for (const count of links.querySelectorAll('[data-library-total]')) count.textContent = '';
      });
    }
    filter?.addEventListener('change', updateScope);
    new IntersectionObserver(([entry]) => {
      visible = entry.isIntersecting;
      if (visible) refresh();
    }).observe(nav);

    // Creating a folder from navigation must not file the open artifact.
    // Only a deliberately selected cover becomes a member.
    let covers = [], draft = 0;
    const folderOrg = () => fields.org ? fields.org.value : reviewOrg;
    function updateCovers() {
      const org = covers.find(row => row.org === folderOrg());
      fields.cover.replaceChildren(new Option('First artifact', ''));
      for (const item of org?.artifacts || []) fields.cover.add(new Option(item.title, item.id));
      fields.cover.disabled = !org?.artifacts.length;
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
      }
      covers = [];
      updateCovers();
      dialog.showModal();
      reviewJson('/api/library').then(body => {
        if (request !== draft) return;
        covers = body.orgs;
        updateCovers();
      }).catch(() => { if (request === draft) error.textContent = 'Cover choices unavailable. You can still create a folder.'; });
    });
    for (const cancel of dialog.querySelectorAll('[data-cancel]')) cancel.onclick = () => dialog.close();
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
      const cover = fields.cover.value;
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
