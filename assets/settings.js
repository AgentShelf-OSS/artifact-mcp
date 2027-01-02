(function(){
  // See `assets/portal.js`: portal mutations use a non-simple header as a stateless CSRF signal.
  var nativeFetch=window.fetch;
  window.fetch=function portalFetch(input,init){var options=init||{},method=String(options.method||(input&&input.method)||'GET').toUpperCase();if(method==='POST'||method==='PUT'||method==='PATCH'||method==='DELETE'){var headers=new Headers(options.headers||(input&&input.headers));headers.set('x-artifact-mutation','1');options=Object.assign({},options,{headers:headers});}return nativeFetch.call(window,input,options);};
  function esc(v){return String(v==null?'':v).replace(/[&<>"']/g,function(c){return {'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c];});}
  function color(name){var h=2166136261,v=String(name||'');for(var i=0;i<v.length;i++){h^=v.charCodeAt(i);h=Math.imul(h,16777619);}return 'hsl('+((h>>>0)%360)+' 68% 52%)';}
  function json(res){return res.json().then(function(data){return {ok:res.ok,status:res.status,data:data};});}
  function request(url,options){return fetch(url,options).then(json);}
  function message(node,text,isError){if(!node)return;node.textContent=text||'';node.style.color=isError?'var(--danger)':'';}
  // Write a saved value back only if the field still holds the value that was
  // submitted; newer typing must survive a slow save. Returns whether it wrote.
  function setIfUnchanged(field, before, value) {
    if (!field) return false;
    if (field.type === 'checkbox') { if (field.checked !== before) return false; field.checked = value; return true; }
    if (field.value !== before) return false;
    field.value = value; return true;
  }
  const byId = id => document.getElementById(id);
  const icon = name => '<svg class="settings-icon" aria-hidden="true"><use href="#settings-icon-'+name+'"></use></svg>';
  const all = selector => [...document.querySelectorAll(selector)];
  function safeWorkspaceReturn(value, origin) {
    try {
      const candidate = new URL(value, origin);
      if (candidate.origin !== origin) return null;
      // The explicit catalog flag disambiguates a legacy artifact named "starters".
      const starter = (candidate.pathname === '/starters' && candidate.searchParams.get('catalog') === '1') ||
        /^\/starters\/[a-z0-9-]+$/.test(candidate.pathname);
      if (!starter && candidate.pathname !== '/' &&
          (!/^\/[A-Za-z0-9_-]+$/.test(candidate.pathname) ||
           /^\/(settings|starters|api|cdn-cgi)$/.test(candidate.pathname))) return null;
      return candidate.pathname + candidate.search + candidate.hash;
    } catch (_error) {
      return null;
    }
  }
  const backToWork = document.querySelector('.settings-back');
  if (backToWork) {
    const requested = new URLSearchParams(location.search).get('return');
    const destination = safeWorkspaceReturn(requested || document.referrer, location.origin);
    if (destination) backToWork.href = destination;
  }
  const main = byId('settings-content');
  const accountName = document.querySelector('.workspace-identity strong');
  if (accountName) accountName.title = accountName.textContent;
  const tabs = all('[data-admin-tab]');
  const panelsByTab = all('[data-workspace]');
  const orgDialog = byId('settings-org-dialog');
  const directory = byId('settings-org-directory');
  const directorySlot = byId('settings-directory-slot');
  const orgList = byId('org-list');
  const details = byId('org-details');
  const search = byId('org-search');
  const newDetail = byId('new-org-detail');
  const orgCreateDialog = byId('org-create-dialog');
  const noDetail = byId('no-org-detail');
  const orgNew = byId('org-new');
  let accessSyncStatus, pickerLauncher;
  let active = {tab:'', org:''};
  let contextVersion = 0;

  function adjustWebhookTotal(delta, org) {
    const total = byId('webhook-total');
    total.textContent = String(Number(total.textContent) + delta);
    const count = detail(org)?.querySelector('[data-org-webhook-count]');
    if (count) {
      count.textContent = String(Number(count.textContent) + delta);
      const label = count.textContent + (count.textContent === '1' ? ' webhook' : ' webhooks');
      orgButton(org).querySelector('b').textContent = label;
    }
  }

  function hashState() {
    const params = new URLSearchParams(location.hash.slice(1));
    return {
      tab: params.get('tab') || (location.pathname === '/settings/connections' ? 'connections' : 'organizations'),
      org: params.get('org') || ''
    };
  }
  function write(next) {
    const params = new URLSearchParams({tab:next.tab});
    if (next.org) params.set('org', next.org);
    history.replaceState(null, '', '#' + params);
  }
  function orgButton(org) {
    return all('[data-org-select]').find(button => button.dataset.orgSelect === org);
  }
  function detail(name) {
    return document.querySelector('[data-org-detail="'+CSS.escape(name)+'"]');
  }
  function showOrg() {
    all('[data-org-detail]').forEach(card => { card.hidden = card.dataset.orgDetail !== active.org; });
    newDetail.hidden = true;
    noDetail.hidden = Boolean(active.org);
    const sync = detail(active.org)?.querySelector('[data-org-access-sync]');
    if (sync && accessSyncStatus) sync.append(accessSyncStatus);
  }
  function showSavedValues(dialog) {
    const summary = dialog.previousElementSibling.querySelector('[data-values-summary]');
    const labels = [...dialog.querySelectorAll('.chip-value')];
    summary.replaceChildren(...labels.map(label => {
      const chip = document.createElement('span');
      chip.className = 'chip';
      chip.textContent = label.textContent;
      return chip;
    }));
    summary.hidden = !labels.length;
  }
  all('.org-values-dialog').forEach(showSavedValues);
  function showTab(tab, requestedOrg, updateHash = true) {
    const selectedTab = tabs.find(button => button.dataset.adminTab === tab) || tabs[0];
    const selectedOrg = orgButton(requestedOrg) || orgList.querySelector('[data-org-select]');
    const next = {tab:selectedTab.dataset.adminTab, org:selectedOrg?.dataset.orgSelect || ''};
    const orgChanged = active.org !== next.org;
    const changed = orgChanged || active.tab !== next.tab;
    if (changed) {
      contextVersion++;
      if (orgCreateDialog?.open) orgCreateDialog.close();
      all('.artifact-confirm-dialog[open]').forEach(dialog => dialog.close('cancel'));
      const oldDetail = detail(active.org);
      oldDetail?.querySelectorAll('form').forEach(form => form.reset());
      oldDetail?.querySelectorAll('details[open]').forEach(item => { item.open = false; });
      oldDetail?.querySelectorAll('dialog[open]').forEach(item => item.close());
      oldDetail?.querySelectorAll('.inline-status').forEach(status => message(status, ''));
      orgNew.reset();
      message(byId('o-err'), '');
      resetKeyContext(orgChanged, next.org);
      clearNotificationContext(active.org);
    }
    active = next;
    main.dataset.settingsOrg = next.org;
    main.dataset.settingsTab = next.tab;
    byId('settings-heading').textContent = selectedTab.textContent.trim();
    if (!orgDialog.open) placeDirectory();
    all('[data-delivery-scope],[data-delivery-boundary]').forEach(node => { node.hidden = !next.org; });
    const label = selectedOrg?.dataset.orgLabel || '';
    all('[data-settings-org-name]').forEach(node => { node.textContent = label || 'No organizations'; });
    refreshScopeColor(next.org);
    all('[data-org-select]').forEach(button => button.setAttribute('aria-current', String(button === selectedOrg)));
    tabs.forEach(button => {
      button.setAttribute('aria-selected', String(button === selectedTab));
      button.tabIndex = button === selectedTab ? 0 : -1;
    });
    panelsByTab.forEach(panel => { panel.hidden = panel.dataset.workspace !== next.tab; });
    showOrg();
    selectNotification(next.org, changed && next.tab === 'notifications');
    filterKeys();
    issueButton.disabled = !next.org;
    if (changed) main.dispatchEvent(new Event('settings-context-change'));
    if (updateHash) write(next);
  }
  function activateTab(button) {
    showTab(button.dataset.adminTab, active.org);
  }
  tabs.forEach(button => {
    button.addEventListener('click', () => activateTab(button));
    button.addEventListener('keydown', event => {
      const index = tabs.indexOf(button);
      const target = {
        ArrowLeft:(index + tabs.length - 1) % tabs.length,
        ArrowRight:(index + 1) % tabs.length,
        Home:0,
        End:tabs.length - 1
      }[event.key];
      if (typeof target !== 'number') return;
      event.preventDefault();
      tabs[target].focus();
      activateTab(tabs[target]);
    });
  });
  function applyHash() {
    if (location.hash === '#settings-content') return;
    const next = hashState();
    showTab(next.tab, next.org);
  }
  window.addEventListener('hashchange', applyHash);

  function filterOrganizations() {
    const query = search.value.trim().toLowerCase();
    const buttons = all('[data-org-select]');
    buttons.forEach(button => { button.hidden = !button.textContent.toLowerCase().includes(query); });
    byId('org-no-match').hidden = !buttons.length || buttons.some(button => !button.hidden);
  }
  function placeDirectory() {
    const parent = active.tab === 'organizations' ? directorySlot : orgDialog;
    if (directory.parentElement === parent) return;
    if (parent === directorySlot) parent.append(directory);
    else parent.querySelector('.settings-dialog-header').after(directory);
  }
  search.addEventListener('input', filterOrganizations);
  all('[data-settings-org-picker]').forEach(button => button.addEventListener('click', () => {
    const drawer = byId('workspace-drawer');
    pickerLauncher = drawer?.open ? byId('workspace-nav-toggle') : button;
    if (drawer?.open) drawer.close();
    search.value = '';
    filterOrganizations();
    orgDialog.querySelector('.settings-dialog-header').after(directory);
    orgDialog.showModal();
    search.focus();
  }));
  orgDialog.addEventListener('keydown', event => {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    orgDialog.close();
  });
  orgDialog.addEventListener('close', () => {
    if (orgDialog.open) return;
    placeDirectory();
    if (!newDetail.contains(document.activeElement)) pickerLauncher?.focus({preventScroll:true});
  });
  orgList.addEventListener('click', event => {
    const button = event.target.closest('[data-org-select]');
    if (!button) return;
    showTab(active.tab, button.dataset.orgSelect);
    if (orgDialog.open) orgDialog.close();
  });
  function openNew() {
    if (orgDialog.open) orgDialog.close();
    showTab('organizations', active.org);
    all('[data-org-detail]').forEach(card => { card.hidden = true; });
    noDetail.hidden = true;
    newDetail.hidden = false;
    orgCreateDialog.showModal();
    byId('o-name').focus();
  }
  byId('new-org-trigger').addEventListener('click', openNew);
  all('[data-open-new-org]').forEach(button => button.addEventListener('click', openNew));
  function closeNewOrganization() {
    orgNew.reset();
    message(byId('o-err'), '');
    newDetail.hidden = true;
    if (orgCreateDialog.open) orgCreateDialog.close();
    showOrg();
    byId('settings-tab-organizations').focus();
  }
  byId('org-new-cancel').addEventListener('click', closeNewOrganization);
  byId('org-new-close').addEventListener('click', closeNewOrganization);
  orgCreateDialog.addEventListener('cancel', event => { event.preventDefault(); closeNewOrganization(); });
  function accessSyncNode(){if(!details)return null;if(accessSyncStatus&&accessSyncStatus.isConnected)return accessSyncStatus;accessSyncStatus=document.createElement('p');accessSyncStatus.className='inline-status';accessSyncStatus.id='access-sync-status';accessSyncStatus.setAttribute('role','status');accessSyncStatus.setAttribute('aria-live','polite');(detail(active.org)?.querySelector('[data-org-access-sync]') || details).prepend(accessSyncStatus);return accessSyncStatus;}
  function renderAccessSync(value,bad){var node=accessSyncNode();if(!node)return;var data=value||{},state=data.state||'error',serverMessage=String(data.message||'');if(!serverMessage)serverMessage=state==='disabled'?'Cloudflare email sync is off. Update Cloudflare Access policies yourself when you change organization membership.':state==='pending'?'Email changes are waiting to sync to Cloudflare.':state==='synced'?'Email access is in sync with Cloudflare.':'Cloudflare email sync status is unavailable.';node.dataset.state=state;node.textContent=(/^(explicit email|cloudflare|email|membership)/i.test(serverMessage)?'':'Email sync: ')+serverMessage+' Other Access policies may still grant access to removed members.';node.style.color=(bad||state==='error')?'var(--danger)':'';}
  function refreshAccessSync(){if(document.visibilityState&&document.visibilityState!=='visible'&&accessSyncStatus)return;fetch('/settings/access-sync').then(function(res){if(res.status===404)return {ok:false,status:404,data:{}};return json(res);}).then(function(r){if(r.ok){renderAccessSync(r.data,false);return;}if(r.status===404){renderAccessSync({state:'disabled',message:'This server does not provide automatic Cloudflare email sync; manage access manually.'},false);return;}renderAccessSync({state:'error',message:'The automatic Cloudflare email sync status is unavailable right now.'},true);}).catch(function(){renderAccessSync({state:'error',message:'The automatic Cloudflare email sync status is unavailable right now.'},true);});}
  function accessSyncAfterEmailMutation(data,localStatus){var sync=data&&data.access_sync;if(sync){renderAccessSync(sync,false);message(localStatus,'Saved. '+String(sync.message||''));}else{message(localStatus,'Saved.');refreshAccessSync();}}
  refreshAccessSync();setInterval(function(){if(!document.visibilityState||document.visibilityState==='visible')refreshAccessSync();},10000);document.addEventListener('visibilitychange',function(){if(document.visibilityState==='visible')refreshAccessSync();});
  function chip(kind,value){return '<span class="chip" data-kind="'+kind+'" data-val="'+esc(value)+'"><span class="chip-value">'+esc(value)+'</span><button class="chip-x" type="button" aria-label="Remove '+esc(value)+'">×</button></span>';}
  orgNew.addEventListener('submit', async event => {
    event.preventDefault();
    const button = byId('org-gen'), error = byId('o-err');
    const version = contextVersion;
    const body = {
      name: byId('o-name').value.trim(),
      domain: byId('o-domain').value.trim(),
      label: byId('o-label').value.trim()
    };
    button.disabled = true;
    message(error, '');
    try {
      const result = await request('/settings/orgs', {
        method:'POST', headers:{'content-type':'application/json'}, body:JSON.stringify(body)
      });
      if (!result.ok) {
        message(error, result.data.error || 'Could not create organization', true);
        return;
      }
      // Reload the server-owned registry, which also renders the new notification editors.
      if (version === contextVersion && !newDetail.hidden) write({tab:'organizations', org:result.data.name});
      location.reload();
    } catch (_error) {
      message(error, 'Network error — the organization was not created.', true);
    } finally {
      button.disabled = false;
    }
  });
  function currentDetail(target){return target.closest('[data-org-detail]');}
  if(details)details.addEventListener('click',function(e){
    var editLabel=e.target.closest('.org-label-edit');
    if(editLabel){var card=currentDetail(editLabel),dialog=card.querySelector('.org-label-dialog');dialog.querySelector('form').reset();message(dialog.querySelector('[role=status]'),'');dialog.showModal();dialog.querySelector('[name="label"]').focus();return;}
    var openValues=e.target.closest('.org-values-open');
    if(openValues){var values=currentDetail(openValues).querySelector('#'+CSS.escape(openValues.getAttribute('aria-controls')));values.showModal();values.querySelector('.chip-add input')?.focus();return;}
    var closeValues=e.target.closest('.org-values-close');
    if(closeValues){closeValues.closest('dialog').close();return;}
    var closeLabel=e.target.closest('.org-label-close,.org-label-cancel');
    if(closeLabel){closeLabel.closest('dialog').close();return;}
  });
  if(details)details.addEventListener('submit',async function(e){
    var form=e.target.closest('.org-label-form');if(!form)return;e.preventDefault();
    var card=currentDetail(form),dialog=form.closest('dialog'),input=form.elements.label,status=form.querySelector('[role="status"]'),button=form.querySelector('[type="submit"]'),org=card.dataset.orgDetail,before=input.value,submitted=input.value.trim();
    button.disabled=true;message(status,'Saving…');
    try{
      var result=await request('/settings/orgs/'+encodeURIComponent(org),{method:'PATCH',headers:{'content-type':'application/json'},body:JSON.stringify({label:submitted})});
      if(!result.ok){message(status,result.data.error||'Could not save organization details.',true);return;}
      var label=result.data.label||org;
      card.querySelector('[data-org-display-label]').textContent=label;
      var entry=orgButton(org);entry.dataset.orgLabel=label;entry.querySelector('.directory-name strong').textContent=label;
      input.defaultValue=result.data.label;
      if (setIfUnchanged(input, before, result.data.label)) dialog.close();
      card.querySelectorAll('.org-values-dialog .detail-kicker').forEach(node => { node.textContent = label; });
      if (active.org === org) all('[data-settings-org-name]').forEach(node => { node.textContent = label; });
      filterOrganizations();
      message(card.querySelector('.org-settings-forms > .inline-status'),'Organization details saved.');
    }catch(_error){message(status,'Network error. Organization details were not saved.',true);}
    finally{button.disabled=false;}
  });
  if(details)details.addEventListener('submit',function(e){var add=e.target.closest('.chip-add');if(add){e.preventDefault();var card=currentDetail(add),kind=add.dataset.kind,input=add.querySelector('input'),before=input.value,value=input.value.trim(),status=add.closest('dialog').querySelector('[role=status]');if(!value)return;var suffix=kind==='domain'?'/domains':kind==='email'?'/emails':'/categories',body=kind==='domain'?{domain:value}:kind==='email'?{email:value}:{name:value},button=add.querySelector('button');button.disabled=true;request('/settings/orgs/'+encodeURIComponent(card.dataset.orgDetail)+suffix,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(body)}).then(function(r){button.disabled=false;if(!r.ok){message(status,r.data.error||'Could not add value',true);return;}var value2=kind==='domain'?r.data.domain:kind==='email'?r.data.email:r.data.name;if(![...add.parentElement.querySelectorAll('.chip')].some(function(ch){return ch.dataset.val===String(value2);}))add.insertAdjacentHTML('beforebegin',chip(kind,value2));showSavedValues(add.closest('dialog'));if(input.value===before)input.value='';if(!card.hidden&&active.tab==='organizations')input.focus();if(kind==='email')accessSyncAfterEmailMutation(r.data,status);else message(status,'Saved.');}).catch(function(){button.disabled=false;message(status,'Network error.',true);});return;}var colorForm=e.target.closest('.org-color');if(colorForm){e.preventDefault();saveColor(currentDetail(colorForm),colorForm.querySelector('.oc-hex').value.trim());}});
  if(details)details.addEventListener('click',async function(e){
    const preset = e.target.closest('.org-preset');
    if (preset) {
      saveColor(currentDetail(preset), preset.dataset.orgColor);
      return;
    }
    var reset=e.target.closest('.oc-reset');if(reset){var card=currentDetail(reset);saveColor(card,'');return;}var x=e.target.closest('.chip-x');if(x){var dialog=x.closest('dialog'),ch=x.closest('.chip'),card=currentDetail(x),kind=ch.dataset.kind,value=ch.dataset.val,url='/settings/orgs/'+encodeURIComponent(card.dataset.orgDetail),options={method:'DELETE'};if(kind==='domain')url+='/domains/'+encodeURIComponent(value);else if(kind==='email')url+='/emails/'+encodeURIComponent(value);else{url+='/categories';options.headers={'content-type':'application/json'};options.body=JSON.stringify({name:value});}x.disabled=true;request(url,options).then(function(r){if(r.ok&&(kind==='email'||r.data.removed!==false)){ch.remove();showSavedValues(dialog);if(kind==='email')accessSyncAfterEmailMutation(r.data,dialog.querySelector('[role=status]'));else message(dialog.querySelector('[role=status]'),'Saved.');}else{x.disabled=false;message(dialog.querySelector('[role=status]'),r.data.error||'Could not remove value',true);}}).catch(function(){x.disabled=false;message(dialog.querySelector('[role=status]'),'Network error.',true);});return;}var del=e.target.closest('.org-del');if(del){
    const card = currentDetail(del), name = card.dataset.orgDetail, version = contextVersion;
    if (!await window.ArtifactDialogs.confirm({title:'Delete organization',subject:name,message:'Organizations with artifacts cannot be deleted. Otherwise, deletion removes its mappings and categories and revokes active API keys.',action:'Delete organization',danger:true}) || version !== contextVersion) return;
    del.disabled = true;
    try {
      const result = await request('/settings/orgs/'+encodeURIComponent(name), {method:'DELETE'});
      if (!result.ok || !result.data.removed) {
        message(card.querySelector('.org-settings-forms > .inline-status'), result.data.error || 'Could not delete organization', true);
        return;
      }
      if (active.org === name) write({tab:active.tab, org:''});
      location.reload();
    } catch (_error) {
      message(card.querySelector('.org-settings-forms > .inline-status'), 'Network error.', true);
    } finally {
      del.disabled = false;
    }
  }});
  if(details)details.addEventListener('input',function(e){var card=currentDetail(e.target);if(!card)return;if(e.target.classList.contains('oc-swatch'))card.querySelector('.oc-hex').value=e.target.value;else if(e.target.classList.contains('oc-hex')&&/^#[0-9a-f]{6}$/i.test(e.target.value.trim()))card.querySelector('.oc-swatch').value=e.target.value.trim();});
  function refreshScopeColor(org) {
    const accent = detail(org)?.querySelector('.org-profile-mark')?.style.getPropertyValue('--profile-color');
    all('.settings-scope').forEach(button => {
      button.style.setProperty('--settings-scope-color', accent || 'var(--workspace-accent)');
    });
  }
  async function saveColor(card, value) {
    const buttons = [...card.querySelectorAll('.profile-color button')];
    const status = card.querySelector('.profile-color-status');
    const version = contextVersion;
    buttons.forEach(button => { button.disabled = true; });
    try {
      const org = card.dataset.orgDetail;
      const result = await request('/settings/orgs/'+encodeURIComponent(org)+'/color', {
        method:'POST', headers:{'content-type':'application/json'}, body:JSON.stringify({color:value})
      });
      if (!result.ok) {
        if (version === contextVersion) message(status,result.data.error||'Could not save color',true);
        return;
      }
      const saved = result.data.color || '';
      const mark = card.querySelector('.org-profile-mark');
      const accent = saved || mark.dataset.autoColor;
      mark.style.setProperty('--profile-color',accent);
      orgButton(org).querySelector('.directory-mark').style.setProperty('--profile-color',accent);
      all('.org-tag[data-org="'+CSS.escape(org)+'"]').forEach(tag => tag.style.setProperty('--org-k',accent));
      for (const preset of card.querySelectorAll('.org-preset')) {
        preset.setAttribute('aria-pressed',String(preset.dataset.orgColor === saved.toLowerCase()));
      }
      const hex = card.querySelector('.oc-hex'), picker = card.querySelector('.oc-swatch');
      hex.defaultValue = saved;
      picker.defaultValue = saved || '#356b9f';
      if (hex.value.trim() === value.trim()) hex.value = saved;
      if (picker.value.trim() === value.trim()) picker.value = saved || '#356b9f';
      else if (picker.value !== hex.value) picker.value = hex.value;
      if (active.org === org) refreshScopeColor(org);
      if (version === contextVersion) message(status,'Color saved.');
    } catch (_error) {
      if (version === contextVersion) message(status,'Network error.',true);
    } finally {
      buttons.forEach(button => { button.disabled = false; });
    }
  }
  var ownerHook=document.getElementById('verified-owner-hook');if(ownerHook){ownerHook.hidden=false;ownerHook.className='field';ownerHook.innerHTML='<label for="owner-email">Artifact owner <span>(optional)</span></label><input id="owner-email" type="email" inputmode="email" placeholder="person@example.com" autocomplete="off"><small>Use a verified organization member’s email. Leave blank for a service key with no owner.</small>';}
  const keySearch = byId('key-search'), keyStatus = byId('key-status-filter');
  const keyAll = byId('key-all-organizations'), keys = byId('keys');
  const ownerRecords = byId('key-owner-records'), keyWorkspace = byId('keys-workspace');
  const issue = byId('key-issue'), issueDialog = byId('key-issue-dialog'), issueButton = byId('open-key-issue');
  const keyForm = byId('key-form');
  function keyVisible(row) {
    const query = keySearch.value.trim().toLowerCase();
    return (keyAll.checked || row.dataset.org === active.org) &&
      (keyStatus.value === 'all' || row.dataset.status === keyStatus.value) &&
      row.dataset.search.toLowerCase().includes(query);
  }
  function filterKeys() {
    const rows = [...keys.querySelectorAll('tr[data-id]')];
    let visible = 0;
    rows.forEach(row => {
      row.hidden = !keyVisible(row);
      if (!row.hidden) visible++;
      if (row.hidden && document.querySelector('.key-edit-dialog')?._keyRow === row) closeKeyEditor(false);
    });
    byId('key-empty').hidden = visible > 0;
    const count = byId('key-result-count');
    if (count) count.textContent = visible+' shown';
  }
  function refreshKeyCounts(org) {
    const rows = all('#keys tr[data-id][data-status="active"]');
    const count = rows.filter(row => row.dataset.org === org).length;
    const profileCount = detail(org)?.querySelector('[data-org-key-count]');
    if (profileCount) {
      profileCount.textContent = count;
      orgButton(org).querySelector('[data-directory-key-count]').textContent = count + (count === 1 ? ' key' : ' keys');
    }
    byId('active-key-total').textContent = rows.length;
    byId('revoked-key-total').textContent = keys.querySelectorAll('[data-status="revoked"]').length;
  }
  function showIssue(show) {
    issue.hidden = !show;
    if (show && !issueDialog.open) issueDialog.showModal();
    else if (!show && issueDialog.open) issueDialog.close();
    issueButton.setAttribute('aria-expanded', String(show));
    if (show) byId('name').focus();
  }
  issueButton.addEventListener('click', () => {
    if (issueDialog.open) { clearSecret(); showIssue(false); }
    else showIssue(true);
  });
  byId('key-issue-close').addEventListener('click', () => { clearSecret(); showIssue(false); issueButton.focus(); });
  issueDialog.addEventListener('cancel', event => { event.preventDefault(); clearSecret(); showIssue(false); });
  let revealVersion = 0;
  function clearSecret() {
    revealVersion++;
    byId('reveal').classList.remove('show');
    byId('secret').textContent = '';
    byId('copy-guidance').hidden = true;
  }
  function resetKeyContext(orgChanged, nextOrg) {
    closeKeyEditor(false);
    all('[data-key-owner-id]').forEach(card => {
      card.querySelector('.owner-form').reset();
      clearBackfill(card);
    });
    keyForm.reset();
    byId('org').value = nextOrg;
    message(byId('err'), '');
    clearSecret();
    showIssue(false);
    if (orgChanged) {
      keyAll.checked = false;
      keySearch.value = '';
      keyStatus.value = 'all';
    }
  }
  [keySearch,keyStatus,keyAll].forEach(control => {
    control.addEventListener(control === keySearch ? 'input' : 'change', filterKeys);
  });
  keyForm.addEventListener('submit',function(e){e.preventDefault();var gen=document.getElementById('gen'),err=document.getElementById('err'),name=document.getElementById('name'),org=document.getElementById('org'),label=document.getElementById('label'),role=document.getElementById('role');clearSecret();const version=revealVersion,before={name:name.value,org:org.value,label:label.value,role:role.value,ownerEmail:(document.getElementById('owner-email')||{}).value||''};message(err,'');gen.disabled=true;request('/settings/keys',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({clientId:before.name,org:before.org,label:before.label,role:before.role,ownerEmail:before.ownerEmail})}).then(function(r){gen.disabled=false;if(!r.ok){if(version===revealVersion)message(err,r.data.error||'Could not create key',true);return;}var d=r.data,secret=document.getElementById('secret'),reveal=document.getElementById('reveal');if(version===revealVersion){secret.textContent=d.secret;reveal.classList.add('show');reveal.focus();}var tr=document.createElement('tr'),owner=d.ownerEmail||'';tr.dataset.id=d.clientId;tr.dataset.org=d.org;tr.dataset.owner=owner;tr.dataset.status='active';tr.dataset.search=[d.clientId,d.label,d.org,d.role,owner].join(' ').toLowerCase();tr.dataset.created=(d.created_at||'').slice(0,10);tr.innerHTML=
      '<td><div class="registry-identity"><span class="settings-stamp">'+icon('key')+'</span><div><strong class="key-label">'+(d.label?esc(d.label):'<span class="dim">Not labeled</span>')+'</strong><small><span class="key-role">'+esc(d.role)+'</span> · <code>'+esc(d.clientId)+'</code></small></div></div></td>'+
      '<td data-label="Organization" class="key-org"><span class="org-tag registry-org" data-org="'+esc(d.org)+'" style="--org-k:'+(detail(d.org)?.querySelector('.org-profile-mark').style.getPropertyValue('--profile-color')||color(d.org))+'"><span class="org-keyline"></span>'+esc(d.org)+'</span></td>'+
      '<td data-label="Owner" class="key-owner"><span class="key-owner-value">'+(owner?esc(owner):'<span class="dim">Not assigned</span>')+'</span><small>Artifact owner</small></td>'+
      '<td data-label="Status" class="status"><span class="pill on"><span></span>Active</span></td><td class="right"><button class="key-edit" type="button" aria-expanded="false">Manage</button><button class="revoke" type="button">Revoke</button></td>';keys.insertBefore(tr,keys.firstChild);
    ownerRecords.insertAdjacentHTML('beforeend', ownerRecord(d));
    refreshKeyCounts(d.org);
    filterKeys();
    if (version===revealVersion) {
      setIfUnchanged(name,before.name,'');
      setIfUnchanged(org,before.org,active.org);
      setIfUnchanged(label,before.label,'');
      setIfUnchanged(role,before.role,'author');
      setIfUnchanged(document.getElementById('owner-email'),before.ownerEmail,'');
    }
  }).catch(function(){gen.disabled=false;if(version===revealVersion)message(err,'Network error — the key was not created.',true);});});
  var copy=document.getElementById('copy');if(copy)copy.addEventListener('click',function(){var secret=document.getElementById('secret'),guidance=document.getElementById('copy-guidance'),b=this;if(!navigator.clipboard){guidance.hidden=false;secret.focus();return;}navigator.clipboard.writeText(secret.textContent).then(function(){b.textContent='Copied';setTimeout(function(){b.textContent='Copy secret';},1400);}).catch(function(){guidance.hidden=false;secret.focus();});});
  function keyLabel(row){return row.querySelector('.key-label .dim')?'':row.querySelector('.key-label').textContent.trim();}
  function refreshKeyOwner(row){var cell=row.querySelector('.key-owner-value'),owner=row.dataset.owner||'';if(cell)cell.innerHTML=owner?esc(owner):'<span class="dim">Not assigned</span>';}
  function refreshKeySearch(row){refreshKeyOwner(row);row.dataset.search=[row.dataset.id,keyLabel(row),row.dataset.org,row.querySelector('.key-role').textContent.trim(),row.dataset.owner||''].join(' ').toLowerCase();}
  function closeKeyEditor(focus) {
    const editor = document.querySelector('.key-edit-dialog');
    if (!editor) return;
    const trigger = editor._keyRow?.querySelector('.key-edit');
    trigger?.setAttribute('aria-expanded','false');
    trigger?.removeAttribute('aria-controls');
    const record = editor.querySelector('.owner-record');
    if (record) {
      clearBackfill(record);
      record.querySelector('.owner-form').reset();
      ownerRecords.append(record);
    }
    if (editor.open) editor.close();
    editor.remove();
    if (focus) trigger?.focus();
  }
  function openKeyEditor(button) {
    const row = button.closest('tr[data-id]');
    const current = document.querySelector('.key-edit-dialog');
    if (current?._keyRow === row) {
      closeKeyEditor(true);
      return;
    }
    closeKeyEditor(false);
    const {id, org, created, status, owner} = row.dataset;
    const role = row.querySelector('.key-role').textContent.trim();
    const editor = document.createElement('dialog'), panelId = 'key-editor-'+id;
    const roleOptions = ['author','reader','collaborator'].map(value =>
      '<option value="'+value+'"'+(value===role?' selected':'')+'>'+value[0].toUpperCase()+value.slice(1)+'</option>').join('');
    editor.className = 'key-edit-dialog settings-editor-dialog';
    editor.setAttribute('aria-labelledby',panelId+'-title');
    editor._keyRow = row;
    editor._openedValues = {label: keyLabel(row), role: role, ownerEmail: owner || ''};
    editor.innerHTML = '<section class="key-edit-panel" id="'+esc(panelId)+'">'+
      '<div class="key-edit-head"><div><h3 id="'+esc(panelId)+'-title">'+esc(id)+'</h3><p><strong>Locked:</strong> key ID and organization <code>'+esc(org)+'</code></p><p>'+(status==='revoked'?'Revoked':'Active')+(created?' · Created '+esc(created):'')+'</p></div>'+
      '<button class="key-edit-close" type="button" aria-label="Close key editor">×</button></div>'+
      '<form class="key-edit-form"><div class="key-edit-grid">'+
      '<label><span>Publisher label</span><input name="label" maxlength="60" value="'+esc(keyLabel(row))+'" autocomplete="off"><small>Shown on future artifact cards.</small></label>'+
      '<label><span>Role</span><select name="role">'+roleOptions+'</select><small>Capability changes take effect immediately.</small></label>'+
      '<label><span>Artifact owner</span><input name="ownerEmail" type="email" value="'+esc(owner||'')+'" placeholder="person@example.com" autocomplete="off"><small>Must belong to '+esc(org)+'; blank means service key.</small></label>'+
      '</div><div class="key-edit-actions"><button class="primary-button" type="submit">Save changes</button><button class="secondary-button key-edit-cancel" type="button">Cancel</button><p class="key-edit-status" role="status" aria-live="polite"></p></div></form></section>';
    const record = ownerRecords.querySelector('[data-key-owner-id="'+CSS.escape(id)+'"]');
    if (record) {
      const ownership = document.createElement('details');
      ownership.className = 'key-ownership-disclosure';
      ownership.innerHTML = '<summary>Artifact ownership and backfill</summary><p>Use a verified organization member for future publications. Preview which existing artifacts have no owner before applying backfill.</p>';
      ownership.append(record);
      ownership.addEventListener('toggle', () => {
        if (!ownership.open && record.parentElement === ownership) clearBackfill(record);
      });
      editor.querySelector('.key-edit-panel').append(ownership);
    }
    keyWorkspace.append(editor);
    editor.addEventListener('cancel', event => { event.preventDefault(); closeKeyEditor(true); });
    editor.addEventListener('click', event => {
      if (event.target.closest('.key-edit-cancel,.key-edit-close')) closeKeyEditor(true);
    });
    editor.showModal();
    button.setAttribute('aria-expanded','true');
    button.setAttribute('aria-controls',panelId);
    editor.querySelector('input[name="label"]').focus();
  }
  keyWorkspace.addEventListener('keydown', event => {
    if (event.key === 'Escape' && event.target.closest('.key-edit-dialog')) {
      event.preventDefault(); closeKeyEditor(true);
    }
  });
  if(keys)keys.addEventListener('click',async function(e){var edit=e.target.closest('.key-edit');if(edit){openKeyEditor(edit);return;}if(e.target.closest('.key-edit-cancel')||e.target.closest('.key-edit-close')){closeKeyEditor(true);return;}var b=e.target.closest('.revoke');if(!b)return;var tr=b.closest('tr'),id=tr.dataset.id,version=contextVersion;if(!await window.ArtifactDialogs.confirm({title:'Revoke publisher key',subject:id,message:'This client will stop publishing within one minute. This key cannot be reactivated.',action:'Revoke key',danger:true})||version!==contextVersion)return;b.disabled=true;request('/settings/keys/'+encodeURIComponent(id)+'/revoke',{method:'POST',headers:{accept:'application/json'}}).then(function(r){if(r.data.revoked){if(version===contextVersion&&document.querySelector('.key-edit-dialog')?._keyRow===tr)closeKeyEditor(false);tr.querySelector('.key-edit').textContent='Details';tr.classList.add('revoked');tr.dataset.status='revoked';tr.querySelector('.status').innerHTML='<span class="pill off"><span></span>Revoked</span>';b.remove();refreshKeyCounts(tr.dataset.org);filterKeys();}else{b.disabled=false;if(version===contextVersion)window.ArtifactDialogs.notice(r.data.error||'Could not revoke key');}}).catch(function(){b.disabled=false;if(version===contextVersion)window.ArtifactDialogs.notice('Network error. The key was not revoked. Try again.');});});
  keyWorkspace.addEventListener('submit',function(e){var editorForm=e.target.closest('.key-edit-form');if(!editorForm)return;e.preventDefault();var editor=editorForm.closest('.key-edit-dialog'),row=editor._keyRow,id=row.dataset.id,save=editorForm.querySelector('button[type="submit"]'),status=editorForm.querySelector('.key-edit-status'),payload={label:editorForm.elements.label.value,role:editorForm.elements.role.value,ownerEmail:editorForm.elements.ownerEmail.value};var before={label:editorForm.elements.label.value,role:editorForm.elements.role.value,ownerEmail:editorForm.elements.ownerEmail.value};message(status,'');save.disabled=true;request('/settings/keys/'+encodeURIComponent(id),{method:'PATCH',headers:{'content-type':'application/json'},body:JSON.stringify(payload)}).then(function(r){save.disabled=false;if(!r.ok){message(status,r.data.error||'Could not save key',true);return;}var d=r.data;row.querySelector('.key-label').innerHTML=d.label?esc(d.label):'<span class="dim">Not labeled</span>';row.querySelector('.key-role').textContent=d.role;row.dataset.owner=d.ownerEmail||'';refreshKeySearch(row);function applyEdit(form,from){setIfUnchanged(form.elements.label,from.label,d.label||'');setIfUnchanged(form.elements.role,from.role,d.role);setIfUnchanged(form.elements.ownerEmail,from.ownerEmail,d.ownerEmail||'');}applyEdit(editorForm,before);var currentEditor=document.querySelector('.key-edit-dialog');if(currentEditor&&currentEditor!==editor&&currentEditor._keyRow===row)applyEdit(currentEditor.querySelector('.key-edit-form'),currentEditor._openedValues||before);var card=document.querySelector('[data-key-owner-id="'+CSS.escape(id)+'"]');if(card){var ownerInput=card.querySelector('.owner-form input');ownerInput.defaultValue=d.ownerEmail||'';if(ownerInput.value===before.ownerEmail)ownerInput.value=d.ownerEmail||'';card.querySelector('.owner-current').textContent=d.ownerEmail?'Human-owned author key: '+d.ownerEmail:'Intentionally unowned service key';if(editor.isConnected){clearBackfill(card);ownerRecordStatus(card,'Binding synchronized from the key editor. Future publishes only.');}}if(editor.isConnected||currentEditor)message(editor.isConnected?status:currentEditor.querySelector('.key-edit-status'),'Saved. New publisher metadata applies to future publishes.');}).catch(function(){save.disabled=false;message(status,'Network error — changes were not saved.',true);});});
  function ownerRecord(key){var owner=key.ownerEmail||'';return '<article class="owner-record" data-key-owner-id="'+esc(key.clientId)+'" data-key-org="'+esc(key.org)+'"><div><strong>'+esc(key.clientId)+'</strong><span>'+esc(key.org)+' · future publishes only</span></div><form class="owner-form"><label>Artifact owner email<input type="email" value="'+esc(owner)+'" placeholder="person@example.com" autocomplete="off"></label><button class="secondary-button" type="submit">Save owner</button></form><p class="owner-current">'+(owner?'Human-owned author key: '+esc(owner):'Intentionally unowned service key')+'</p><button class="backfill-preview secondary-button" type="button">Preview ownership update</button><div class="backfill-result" hidden><p>Only currently null owners matching this exact key and organization are eligible. Existing owners are never overwritten.</p><strong class="backfill-count"></strong><button class="backfill-confirm primary-button" type="button" hidden>Confirm backfill</button><button class="backfill-cancel secondary-button" type="button">Cancel preview</button></div><p class="inline-status" role="status" aria-live="polite"></p></article>';}
  function ownerRecordStatus(card,text,bad){message(card.querySelector('.inline-status'),text,bad);}
  function ownerValue(card){return card.querySelector('.owner-form input').value.trim();}
  const backfillRequests = new WeakMap();
  const backfillPreviews = new WeakMap();
  function clearBackfill(card) {
    backfillRequests.delete(card);
    backfillPreviews.delete(card);
    card.querySelector('.backfill-result').hidden = true;
    ownerRecordStatus(card, '');
  }
  keyWorkspace.addEventListener('input', event => {
    const card = event.target.closest('.owner-record');
    if (card) clearBackfill(card);
  });
  keyWorkspace.addEventListener('submit', async event => {
    const form = event.target.closest('.owner-form');
    if (!form) return;
    event.preventDefault();
    const card = form.closest('.owner-record');
    const button = form.querySelector('button');
    const input = form.querySelector('input');
    const before = input.value;
    const owner = ownerValue(card);
    const editor = card.closest('.key-edit-dialog');
    const editorField = editor?.querySelector('.key-edit-form input[name="ownerEmail"]');
    const editorBefore = editorField?.value;
    const current = () => editor.isConnected;
    button.disabled = true;
    clearBackfill(card);
    try {
      const result = await request('/settings/keys/'+encodeURIComponent(card.dataset.keyOwnerId)+'/owner',{
        method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({ownerEmail:owner})
      });
      if (!result.ok) {
        if (current()) ownerRecordStatus(card,result.data.error||'Could not save binding',true);
        return;
      }
      const saved = result.data.ownerEmail || '';
      const row = keys.querySelector('tr[data-id="'+CSS.escape(card.dataset.keyOwnerId)+'"]');
      row.dataset.owner = saved;
      input.defaultValue = saved;
      refreshKeySearch(row);
      card.querySelector('.owner-current').textContent = saved ? 'Human-owned author key: '+saved : 'Intentionally unowned service key';
      if (current()) {
        setIfUnchanged(input, before, saved);
        setIfUnchanged(editorField, editorBefore, saved);
        ownerRecordStatus(card, saved ? 'Verified author binding saved. This affects future publishes only.' : 'Service-key choice saved. Future publishes remain unowned.');
      }
    } catch (_error) {
      if (current()) ownerRecordStatus(card,'Network error.',true);
    } finally {
      button.disabled = false;
    }
  });
  keyWorkspace.addEventListener('click', async event => {
    const button = event.target.closest('.backfill-preview,.backfill-confirm,.backfill-cancel');
    if (!button) return;
    const card = button.closest('.owner-record');
    if (button.matches('.backfill-cancel')) {
      clearBackfill(card);
      card.querySelector('.backfill-preview').focus();
      return;
    }
    const owner = ownerValue(card);
    if (!owner) {
      ownerRecordStatus(card,'Assign a verified owner before previewing backfill.',true);
      return;
    }
    const confirm = button.matches('.backfill-confirm');
    if (confirm && backfillPreviews.get(card) !== owner) return;
    const version = contextVersion;
    const ticket = {};
    backfillRequests.set(card, ticket);
    button.disabled = true;
    try {
      if (confirm && !await window.ArtifactDialogs.confirm({
        title:'Confirm ownership backfill',
        subject:card.dataset.keyOwnerId,
        message:'Assign the verified owner to eligible artifacts with no existing owner in this organization?',
        action:'Confirm backfill'
      })) return;
      if (!current()) return;
      const result = await request('/settings/keys/'+encodeURIComponent(card.dataset.keyOwnerId)+'/owner/backfill',{
        method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({ownerEmail:owner,confirm})
      });
      if (!current()) return;
      if (!result.ok) {
        ownerRecordStatus(card,result.data.error||'Could not backfill owner',true);
        return;
      }
      const data = result.data;
      card.querySelector('.backfill-result').hidden = false;
      card.querySelector('.backfill-count').textContent = data.matched+' null-owner artifact'+(data.matched===1?'':'s')+' match this key and organization.';
      card.querySelector('.backfill-confirm').hidden = data.confirmed;
      if (data.confirmed) {
        backfillPreviews.delete(card);
        ownerRecordStatus(card,'Backfill complete: '+data.updated+' artifact owner'+(data.updated===1?'':'s')+' updated. Existing owners were not overwritten.');
      } else {
        backfillPreviews.set(card,owner);
        ownerRecordStatus(card,'Preview ready. Confirm to assign only the displayed null-owner artifacts.');
      }
    } catch (_error) {
      if (current()) ownerRecordStatus(card,'Network error.',true);
    } finally {
      button.disabled = false;
    }
    function current() {
      return contextVersion === version && backfillRequests.get(card) === ticket && Boolean(card.closest('.key-ownership-disclosure[open]'));
    }
  });
  const notificationAdd = byId('open-webhook-add');
  function notificationPanel(org) {
    return document.querySelector('[data-notification-org="'+CSS.escape(org)+'"]');
  }
  function clearNotificationContext(org) {
    const delivery = notificationPanel(org);
    const form = delivery?.querySelector('.webhook-add');
    if (form) {
      form.reset();
      form.hidden = true;
      const dialog = form.closest('dialog');
      if (dialog?.open) dialog.close();
    }
    delivery?.querySelectorAll('details[open]').forEach(details => { details.open = false; });
    message(delivery?.querySelector('.inline-status'), '');
    const panel = discussionPanel(org);
    if (!panel) return;
    panel.querySelector('.discussion-config').reset();
    panel.querySelector('.discussion-destination-config').reset();
    panel.querySelector('details[open]')?.removeAttribute('open');
    discussionStatus(panel,'');
  }
  function selectNotification(org, load) {
    all('[data-notification-org]').forEach(panel => { panel.hidden = panel.dataset.notificationOrg !== org; });
    all('[data-discussion-org]').forEach(panel => { panel.hidden = panel.dataset.discussionOrg !== org; });
    byId('no-notification-detail').hidden = Boolean(org);
    if (notificationAdd) {
      notificationAdd.disabled = !org;
      const form = notificationPanel(org)?.querySelector('.webhook-add');
      if (form) notificationAdd.setAttribute('aria-controls',form.id);
      else notificationAdd.removeAttribute('aria-controls');
      notificationAdd.setAttribute('aria-expanded',String(Boolean(form?.closest('dialog')?.open)));
    }
    if (load && org) loadDiscussionPanel(org);
  }
  // Keep request feedback in the active dialog so it is visible and announced.
  function openWebhookDialog(dialog) {
    const panel = dialog.closest('[data-notification-org]');
    const status = panel.querySelector('.webhook-status');
    message(status, '');
    dialog.append(status);
    dialog.addEventListener('close', () => panel.append(status), {once:true});
    dialog.showModal();
  }
  notificationAdd?.addEventListener('click', () => {
    const form = notificationPanel(active.org)?.querySelector('.webhook-add');
    if (!form) return;
    const dialog = form.closest('dialog');
    if (dialog.open) { dialog.close(); return; }
    form.hidden = false;
    openWebhookDialog(dialog);
    notificationAdd.setAttribute('aria-expanded','true');
    form.querySelector('[name="label"]').focus();
  });
  all('.webhook-add-dialog').forEach(dialog => {
    const form = dialog.querySelector('.webhook-add');
    dialog.addEventListener('click', event => {
      if (event.target.closest('.webhook-add-close')) dialog.close();
    });
    dialog.addEventListener('cancel', event => { event.preventDefault(); dialog.close(); });
    dialog.addEventListener('close', () => {
      if (!form._saving && !dialog.open) form.reset();
      if (!dialog.open) form.hidden = true;
      notificationAdd?.setAttribute('aria-expanded','false');
    });
  });
  function discussionPanel(org){return document.querySelector('[data-discussion-org="'+CSS.escape(org)+'"]');}
  function discussionStatus(panel,text,bad){var status=panel&&panel.querySelector('.discussion-status');message(status,text,bad);}
  const recoveryDescription = 'Recovery looks for the newest notification from the selected webhook that contains the exact canonical artifact URL.';
  function renderRecovery(panel, recovery = {}) {
    const status = panel.querySelector('[data-recovery-status]');
    const states = {
      recovering: 'Historical notification recovery is running.',
      ambiguous: 'Some older notifications have ambiguous matches.',
      not_found: 'Some older notifications could not be recovered. Their discussions stay local.',
      permission_denied: 'Discord denied access to notification history.',
      rate_limited: 'Discord limited requests for notification history.',
      degraded: 'Some notification history could not be checked.',
      unavailable: 'Discord notification history is unavailable.'
    };
    const pending = recovery.pending;
    const count = pending > 0 ? pending+' pending '+(pending === 1 ? 'artifact.' : 'artifacts.') : '';
    status.textContent = [states[recovery.state], count].filter(Boolean).join(' ') || recoveryDescription;
  }

  function updateRecoveryAvailability(panel) {
    panel.querySelector('.discussion-recover').disabled = panel.dataset.destinationVerified !== 'true';
  }

  function renderDiscussionConnection(panel, value, before) {
    const configured = value.credential === 'configured';
    const fallback = value.credential === 'fallback';
    const enabled = Boolean(value.enabled);
    const form = panel.querySelector('.discussion-config');
    const summary = panel.querySelector('[data-discussion-connection]');
    const threadStatus = panel.querySelector('[data-thread-status]');
    if (before === undefined) form.elements.enabled.checked = enabled;
    else setIfUnchanged(form.elements.enabled, before.enabled, enabled);
    threadStatus.textContent = enabled ? 'Enabled' : 'Off';
    threadStatus.className = 'pill '+(enabled ? 'on' : 'off');
    summary.textContent = configured ? 'Organization credential configured.' :
      fallback ? 'Deployment fallback is in use. Save an organization credential to retire it.' :
      'No organization credential is configured.';
    if (value.degraded) summary.textContent += ' Discord access needs attention.';
    form.querySelector('button[type="submit"]').textContent = configured ? 'Save policy / rotate credential' : 'Save credential and policy';
    panel.querySelector('.discussion-actions').hidden = !(configured || fallback);
    panel.querySelector('.discussion-remove').hidden = !configured;
    renderRecovery(panel, value.recovery);
    updateRecoveryAvailability(panel);
  }

  function renderDiscussionDestination(panel, value, before) {
    const form = panel.querySelector('.discussion-destination-config');
    const select = form.elements.webhookId;
    const remove = form.querySelector('.discussion-destination-remove');
    const status = form.querySelector('[data-discussion-destination]');
    const option = [...select.options].find(item => item.value === value.webhookId);
    const configured = Boolean(value.configured);
    const verified = configured && value.strategy === 'notification_thread' && Boolean(value.webhookId);
    if (before === undefined) {
      select.value = verified && option ? value.webhookId : '';
      form.elements.label.value = configured ? value.label || '' : '';
    } else {
      setIfUnchanged(select, before.webhookId, verified && option ? value.webhookId : '');
      setIfUnchanged(form.elements.label, before.label, configured ? value.label || '' : '');
    }
    remove.hidden = !configured;
    status.textContent = verified ?
      'Notification-thread destination: '+[option?.textContent || value.webhookId, value.destination].filter(Boolean).join(' · ') :
      configured ? 'A discussion destination is configured without a verified notification webhook. '+(value.destination || '') :
      'No notification-thread destination selected.';
    panel.dataset.destinationVerified = String(verified);
    updateRecoveryAvailability(panel);
  }
  async function loadDiscussionPanel(org) {
    const panel = discussionPanel(org), version = contextVersion;
    const base = '/settings/orgs/'+encodeURIComponent(org);
    const current = () => version === contextVersion;
    const controls = [...panel.querySelectorAll('form button[type="submit"]')];
    controls.forEach(button => { button.disabled = true; });
    panel.querySelector('[data-discussion-connection]').textContent = 'Checking credential status…';
    const threadStatus = panel.querySelector('[data-thread-status]');
    if (threadStatus) {
      threadStatus.textContent = 'Checking…';
      threadStatus.className = 'pill off';
    }
    panel.querySelector('.discussion-actions').hidden = true;
    renderDiscussionDestination(panel, {configured:false});
    panel.querySelector('[data-discussion-destination]').textContent = 'Checking notification-thread destination…';
    renderRecovery(panel);
    try {
      const [threading,destination] = await Promise.all([request(base+'/discord-threading'),request(base+'/discord-discussion')]);
      if (!current()) return;
      const errors = [];
      if (threading.ok) renderDiscussionConnection(panel,threading.data);
      else {
        threadStatus.textContent = 'Unavailable';
        panel.querySelector('[data-discussion-connection]').textContent = 'Credential status unavailable.';
        errors.push(threading.data.error||'Could not load Discord threading settings.');
      }
      if (destination.ok) renderDiscussionDestination(panel,destination.data);
      else {
        panel.querySelector('[data-discussion-destination]').textContent = 'Destination status unavailable.';
        errors.push(destination.data.error||'Could not load the Discord destination.');
      }
      discussionStatus(panel,errors.join(' '),errors.length>0);
    } catch (_error) {
      if (current()) {
        threadStatus.textContent = 'Unavailable';
        panel.querySelector('[data-discussion-connection]').textContent = 'Credential status unavailable.';
        panel.querySelector('[data-discussion-destination]').textContent = 'Destination status unavailable.';
        discussionStatus(panel,'Could not load Discord threading settings.',true);
      }
    } finally {
      if (current() || active.org !== org || active.tab !== 'notifications') controls.forEach(button => { button.disabled = false; });
    }
  }
  const discussionPanels = byId('notification-panels');
  const discussionPath = (org, resource) => '/settings/orgs/'+encodeURIComponent(org)+'/discord-'+resource;
  discussionPanels?.addEventListener('submit', async event => {
    const form = event.target.closest('.discussion-config,.discussion-destination-config');
    if (!form) return;
    event.preventDefault();
    const panel = form.closest('[data-discussion-org]'), org = panel.dataset.discussionOrg;
    const button = form.querySelector('button[type="submit"]');
    const token = form.querySelector('[name="botToken"]');
    const version = contextVersion, submittingCredential = Boolean(token);
    const resource = submittingCredential ? 'threading' : 'discussion';
    const before = token ? {enabled:form.elements.enabled.checked} :
      {webhookId:form.elements.webhookId.value, label:form.elements.label.value};
    const body = token ? {botToken:token.value, enabled:before.enabled} :
      {webhookId:before.webhookId, label:before.label};
    if (token) token.value = '';
    button.disabled = true;
    discussionStatus(panel,submittingCredential?'Validating credential and saving policy…':'Validating the exact Discord destination…');
    try {
      const result = await request(discussionPath(org,resource), {
        method:'PUT',headers:{'content-type':'application/json'},body:JSON.stringify(body)
      });
      if (version !== contextVersion) return;
      if (!result.ok) {
        discussionStatus(panel,result.data.error||'Could not save the Discord settings.',true);
        return;
      }
      if (submittingCredential) {
        renderDiscussionConnection(panel,result.data,before);
        discussionStatus(panel,body.enabled?'Organization threading enabled. Eligible artifacts use it by default.':'Organization threading disabled. Existing canonical feedback remains available.');
      } else {
        renderDiscussionDestination(panel,result.data,before);
        discussionStatus(panel,'Notification-thread destination verified and saved.');
      }
    } catch (_error) {
      if (version === contextVersion) discussionStatus(panel,'Network error. Could not confirm the Discord settings.',true);
    } finally {
      if (version === contextVersion || active.org !== org || active.tab !== 'notifications') button.disabled = false;
    }
  });
  discussionPanels?.addEventListener('click', async event => {
    const button = event.target.closest('.discussion-test,.discussion-remove,.discussion-recover,.discussion-destination-remove,.discussion-refresh');
    if (!button) return;
    const panel = button.closest('[data-discussion-org]'), org = panel.dataset.discussionOrg;
    const version = contextVersion;
    const destination = button.matches('.discussion-destination-remove');
    const remove = destination || button.matches('.discussion-remove');
    const recover = button.matches('.discussion-recover');
    const refresh = button.matches('.discussion-refresh');
    if (recover && !await window.ArtifactDialogs.confirm({
      title:'Recover historical notifications', subject:org,
      message:recoveryDescription+' Unmatched discussions stay local. Recovery leaves existing notification cards in place.',
      action:'Queue recovery'
    })) return;
    if (remove && !await window.ArtifactDialogs.confirm({
      title:destination?'Remove discussion destination':'Remove discussion credential',
      subject:org,
      message:destination?'Existing feedback will remain. New discussions will no longer use this destination.':'Existing discussion mappings and feedback will remain.',
      action:destination?'Remove destination':'Remove credential', danger:true
    })) return;
    if (version !== contextVersion) return;
    const resource = destination?'discussion':(remove||refresh)?'threading':recover?'threading/recovery':'threading/test';
    const options = refresh ? {method:'GET'} : remove ? {method:'DELETE'} :
      {method:'POST',headers:{'content-type':'application/json'},body:'{}'};
    button.disabled = true;
    try {
      const result = await request(discussionPath(org,resource),options);
      if (version !== contextVersion) return;
      if (!result.ok || (remove && !result.data.removed)) {
        discussionStatus(panel,result.data.error||'Could not complete the Discord action.',true);
      } else if (destination) {
        renderDiscussionDestination(panel,{configured:false});
        discussionStatus(panel,'Discord discussion destination removed.');
      } else if (remove) {
        renderDiscussionConnection(panel,{credential:'missing',enabled:false,recovery:{state:'idle',pending:0}});
        discussionStatus(panel,'Organization credential removed.');
        panel.querySelector('[name="botToken"]').focus();
      } else if (recover) {
        const queued = result.data.queued;
        discussionStatus(panel,queued === true ? 'Historical recovery queued. Refresh recovery status to check progress.' :
          'No additional artifacts queued for recovery.');
      } else if (refresh) {
        renderRecovery(panel, result.data.recovery);
        discussionStatus(panel,'Recovery status refreshed.');
      } else {
        discussionStatus(panel,'Credential test completed.');
      }
    } catch (_error) {
      if (version === contextVersion) discussionStatus(panel,'Network error. Could not confirm the Discord action.',true);
    } finally {
      button.disabled = false;
    }
  });
  function syncDiscussionWebhookOption(org,w){var select=discussionPanel(org)&&discussionPanel(org).querySelector('[name="webhookId"]');if(!select||!w)return;var option=[].slice.call(select.options).filter(function(item){return item.value===w.id;})[0],eligible=!w.paused&&(w.events||[]).indexOf('published')>=0;if(!eligible){if(option)option.remove();return;}if(!option){option=document.createElement('option');option.value=w.id;select.appendChild(option);}option.textContent=(w.label?w.label+' — ':'')+w.url;}
  function removeDiscussionWebhookOption(org,id){var select=discussionPanel(org)&&discussionPanel(org).querySelector('[name="webhookId"]');if(!select)return;var option=[].slice.call(select.options).filter(function(item){return item.value===id;})[0];if(option)option.remove();}
  function webhookElement(webhook) {
    const row = document.createElement('details');
    const events = ['published','updated','restored','deleted','feedback','resolved'];
    const eventButton = name => {
      const on = webhook.events.includes(name);
      return '<button class="wh-event'+(on?' on':'')+'" type="button" data-event="'+name+'" aria-pressed="'+on+'">'+name+'</button>';
    };
    row.className = 'webhook';
    row.dataset.id = webhook.id;
    row.dataset.paused = String(Boolean(webhook.paused));
    row.innerHTML = '<summary><span class="registry-identity"><span class="settings-stamp">'+icon('bell')+'</span><span><strong>'+esc(webhook.label||'Discord webhook')+'</strong><small><code>'+esc(webhook.url)+'</code></small><span class="webhook-event-summary" data-webhook-events></span></span></span>'+
      '<span class="pill" data-webhook-state></span><span class="secondary-button disclosure-action">Manage</span></summary>'+
      '<dialog class="settings-editor-dialog webhook-manage-dialog" aria-label="Manage webhook"><header class="settings-editor-header"><div><p class="detail-kicker">Delivery rule</p><h2>Manage webhook</h2></div><button class="secondary-button webhook-close" type="button" aria-label="Close webhook settings">×</button></header><div class="webhook-controls"><div class="wh-group"><small>Artifacts</small>'+events.slice(0,4).map(eventButton).join('')+'</div>'+
      '<div class="wh-group"><small>Feedback</small>'+events.slice(4).map(eventButton).join('')+'</div>'+
      '<div class="webhook-actions"><button class="wh-pause secondary-button" type="button">'+(webhook.paused?'Resume':'Pause')+'</button><button class="wh-test secondary-button" type="button">Test</button><button class="wh-remove secondary-button" type="button" aria-label="Remove webhook">Remove</button></div></div></dialog>';
    renderWebhookEvents(row, webhook.events, webhook.paused);
    return row;
  }
  function renderWebhookEvents(row, events, paused) {
    if (paused !== undefined) row.dataset.paused = String(Boolean(paused));
    const isPaused = row.dataset.paused === 'true';
    const subscribed = [];
    for (const button of row.querySelectorAll('.wh-event')) {
      const enabled = events.includes(button.dataset.event);
      button.classList.toggle('on', enabled);
      button.setAttribute('aria-pressed', String(enabled));
      if (enabled) {
        const chip = document.createElement('span');
        chip.textContent = button.dataset.event;
        subscribed.push(chip);
      }
    }
    row.querySelector('[data-webhook-events]').replaceChildren(...subscribed);
    const state = row.querySelector('[data-webhook-state]');
    state.className = 'pill '+(isPaused || !subscribed.length ? 'off' : 'on');
    state.replaceChildren(document.createElement('span'), isPaused ? 'Paused' : subscribed.length ? 'Enabled' : 'No events');
    const pause = row.querySelector('.wh-pause');
    if (pause) pause.textContent = isPaused ? 'Resume' : 'Pause';
  }
  discussionPanels?.addEventListener('submit', async event => {
    const form = event.target.closest('.webhook-add');
    if (!form) return;
    event.preventDefault();
    const panel = form.closest('[data-notification-org]'), org = panel.dataset.notificationOrg;
    const status = panel.querySelector('.webhook-status'), button = form.querySelector('button[type="submit"]');
    const version = contextVersion;
    const before = {url:form.elements.url.value, label:form.elements.label.value, events:[...form.querySelectorAll('input[type="checkbox"]:checked')].map(input => input.value)};
    const body = {url:before.url, label:before.label, events:before.events};
    form._saving = true;
    button.disabled = true;
    message(status,'Adding webhook…');
    try {
      const result = await request('/settings/orgs/'+encodeURIComponent(org)+'/webhooks',{
        method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(body)
      });
      if (!result.ok) {
        if (version === contextVersion) message(status,result.data.error||'Could not add webhook',true);
        return;
      }
      const empty = panel.querySelector('.webhook-empty');
      empty.before(webhookElement(result.data));
      empty.hidden = true;
      syncDiscussionWebhookOption(org,result.data);
      adjustWebhookTotal(1,org);
      if (version === contextVersion) {
        const fieldsUnchanged = setIfUnchanged(form.elements.url, before.url, '') && setIfUnchanged(form.elements.label, before.label, '');
        const eventsUnchanged = [...form.querySelectorAll('input[type="checkbox"]')].every(input => setIfUnchanged(input, before.events.includes(input.value), true));
        if (fieldsUnchanged && eventsUnchanged) {
          form.closest('dialog')?.close();
          notificationAdd.setAttribute('aria-expanded','false');
          notificationAdd.focus();
        }
        message(status,'Webhook added.');
      }
    } catch (_error) {
      if (version === contextVersion) message(status,'Network error.',true);
    } finally {
      form._saving = false;
      button.disabled = false;
    }
  });
  discussionPanels?.addEventListener('click', async event => {
    const summary = event.target.closest('.webhook > summary');
    if (summary) {
      event.preventDefault();
      const row = summary.closest('.webhook'), dialog = row.querySelector('.webhook-manage-dialog');
      row.open = true;
      openWebhookDialog(dialog);
      dialog.addEventListener('close', () => { row.open = false; summary.focus(); }, {once:true});
      return;
    }
    const closeDialog = event.target.closest('.webhook-close');
    if (closeDialog) { closeDialog.closest('dialog').close(); return; }
    const button = event.target.closest('.wh-event,.wh-test,.wh-remove,.wh-pause');
    if (!button) return;
    const panel = button.closest('[data-notification-org]'), org = panel.dataset.notificationOrg;
    const webhook = button.closest('.webhook'), status = panel.querySelector('.webhook-status');
    const version = contextVersion;
    const remove = button.matches('.wh-remove'), test = button.matches('.wh-test'), pause = button.matches('.wh-pause');
    if (remove && !await window.ArtifactDialogs.confirm({
      title:'Remove delivery rule',subject:org,message:'This webhook will stop receiving artifact events.',
      action:'Remove rule',danger:true
    })) return;
    if (version !== contextVersion) return;
    const path = '/settings/orgs/'+encodeURIComponent(org)+'/webhooks/'+encodeURIComponent(webhook.dataset.id);
    const events = [...webhook.querySelectorAll('.wh-event')];
    const next = events.filter(eventButton => eventButton.classList.contains('on') !== (button === eventButton));
    const options = remove?{method:'DELETE'}:test?{method:'POST'}:pause?{
      method:'POST',headers:{'content-type':'application/json'},
      body:JSON.stringify({paused:webhook.dataset.paused!=='true'})
    }:{
      method:'PATCH',headers:{'content-type':'application/json'},
      body:JSON.stringify({events:next.map(eventButton => eventButton.dataset.event)})
    };
    // Serialize changes to this row. Each event PATCH replaces the whole set.
    const controls = [...webhook.querySelectorAll('button')];
    controls.forEach(control => { control.disabled = true; });
    const say = (text,bad) => { if (version === contextVersion) message(status,text,bad); };
    try {
      const result = await request(path+(test?'/test':pause?'/pause':''),options);
      if (!result.ok || (remove && !result.data.removed)) {
        say(result.data.error||'Could not complete the webhook action.',true);
      } else if (remove) {
        removeDiscussionWebhookOption(org,webhook.dataset.id);
        panel.append(status);
        webhook.remove();
        panel.querySelector('.webhook-empty').hidden = Boolean(panel.querySelector('.webhook'));
        adjustWebhookTotal(-1,org);
        if (version === contextVersion) notificationAdd.focus();
        say('Webhook removed.');
      } else if (test) {
        say('Test sent to this webhook.');
      } else {
        renderWebhookEvents(webhook, result.data.events, Boolean(result.data.paused));
        syncDiscussionWebhookOption(org,result.data);
        say('Delivery events saved.');
      }
    } catch (_error) {
      say('Network error.',true);
    } finally {
      controls.forEach(control => { control.disabled = false; });
    }
  });
  const initial = hashState();
  showTab(initial.tab,initial.org,location.hash !== '#settings-content');
})();
