  document.addEventListener('keydown',function(e){
    if(e.defaultPrevented||e.altKey||e.ctrlKey||e.metaKey) return;
    if(e.target.closest&&e.target.closest('input,textarea,select,[contenteditable],[role="menu"],dialog,[role="dialog"]')) return;
    if(document.querySelector('#workspace-rail:popover-open')) return;
    if(document.querySelector('dialog[open],#vanchor-composer:not([hidden]),#vinspector.open,#vreader-panel:not([hidden]),#viewer-devices:not([hidden]),[data-ui="personal-settings"]:not([hidden])')||document.body.classList.contains('vpinning')) return;
    if(e.key==='/'&&reviewView!=='present'){
      if(document.querySelector('#vreader-mini:not([hidden])')) return;
      e.preventDefault();
      try{sessionStorage.setItem('artifact-focus-search','1');}catch(_){}
      location.assign('/');
      return;
    }
    if(e.key==='Escape'&&reviewView==='review'){
      if(document.querySelector('#vreader-mini:not([hidden])')) return;
      var libraryLink=document.querySelector('.vhome');
      if(libraryLink&&libraryLink.getClientRects().length){e.preventDefault();location.assign(libraryLink.href);return;}
    }
    // A connected slide deck or Present decides first; see reviewArrowDecision in 19-viewer-review.js.
    var decision=reviewArrowDecision({view:reviewView,deck:deckMain.ready},e.key);
    if(decision==='deck'){e.preventDefault();reviewDeckKey(e.key);return;}
    if(decision!=='artifact') return;
    var direction=e.key==='ArrowLeft'?'prev':'next';
    var link=document.querySelector('.vwork-nav a[rel="'+direction+'"]');
    if(link){e.preventDefault();link.click();}
  });

  var status=document.getElementById('reaction-status');
  var statusTimer;
  function announce(message,isError){
    clearTimeout(statusTimer);status.textContent=message;status.classList.toggle('error',!!isError);status.classList.add('show');
    statusTimer=setTimeout(function(){status.classList.remove('show');},1800);
  }
  // One controller owns every inspector mode. The artifact frame remains outside this
  // focus boundary and is never inspected directly by the shell.
  var shareRoot=document.querySelector('[data-artifact-share-panel]');
  var sharePanel=shareRoot&&window.ArtifactSharePanel.mount(shareRoot,{publicBaseUrl:shellConfig.publicBaseUrl,fetch:window.fetch});
  var inspector=document.getElementById('vinspector'),inspectorClose=document.getElementById('vinspector-close'),inspectorTitle=document.getElementById('inspector-title'),lastInspectorFocus=null,activeInspector=null;
  var inspectorTitles={feedback:'Feedback',details:'Details',share:'Share',history:'Version history',audience:'Audience'};
  var inspectorUrlManaged=false;
  var inspectorBackdrop=document.querySelector('.vinspector-backdrop');
  function inspectorSheet(show,edge){
    if(!inspectorBackdrop)return;
    inspectorBackdrop.hidden=!show;
    inspector.classList.toggle('is-sheet',show);
    inspector.classList.toggle('is-edge',!!show&&!!edge);
    document.querySelector('.artifact-workspace-main').inert=show;
    if(show){
      inspector.setAttribute('role','dialog');
      inspector.setAttribute('aria-modal','true');
      // Open from the dialog's own start position. The closed panel waits off screen, and
      // a click that lands while the dialog crosses the page is lost.
      if(!inspector.classList.contains('open')){
        inspector.style.transition='none';
        void inspector.offsetWidth;
        inspector.style.transition='';
      }
    }else{
      inspector.removeAttribute('role');
      inspector.removeAttribute('aria-modal');
    }
  }
  if(inspectorBackdrop)inspectorBackdrop.addEventListener('click',inspectorClosePanel);
  function syncInspectorLocation(){
    if(!inspectorUrlManaged)return;
    window.ArtifactWorkspace.syncViewerLocation();
  }
  function inspectorOpen(mode,source,docked){
    if(!inspector||!document.getElementById('inspector-'+mode))return;
    var wasOpen=inspector.classList.contains('open');
    closeShellMenus();
    if(sharePanel&&activeInspector==='share'&&mode!=='share')sharePanel.close();
    if(sharePanel&&activeInspector!=='share'&&mode==='share')sharePanel.open(artifactId,shellConfig.canManage==='1');
    if(!wasOpen)lastInspectorFocus=source||document.activeElement;
    var view=document.documentElement.dataset.viewerView;
    var modal=view==='expanded'||(view==='review' && !(docked ?? (wasOpen && !inspector.classList.contains('is-sheet'))));
    inspectorSheet(modal,modal&&view==='expanded'&&mode==='feedback');
    activeInspector=mode;inspector.removeAttribute('inert');inspector.classList.add('open');inspector.setAttribute('aria-hidden','false');
    // Direct links keep the docked inspector. Menu actions are self-contained dialogs.
    var heading=inspectorTitles[mode],title=configLiteral('title');
    if(modal){
      if(mode==='details')heading=title;
      if(mode==='share')heading='Share '+title;
      if(mode==='feedback')heading=title+' feedback';
    }
    inspectorTitle.textContent=heading;
    inspector.querySelector('.inspector-tabs').hidden=modal;
    inspector.querySelector('.inspector-body').scrollTop=0;
    [].slice.call(document.querySelectorAll('[data-inspector-tab]')).forEach(function(tab){var selected=tab.getAttribute('data-inspector-tab')===mode;tab.setAttribute('aria-selected',selected?'true':'false');tab.tabIndex=selected?0:-1;});
    [].slice.call(document.querySelectorAll('.inspector-pane')).forEach(function(panel){var selected=panel.id==='inspector-'+mode;panel.hidden=!selected;panel.setAttribute('role',modal?'group':'tabpanel');panel.setAttribute('aria-labelledby',modal?'inspector-title':'tab-'+panel.id.slice(10));panel.setAttribute('aria-hidden',selected?'false':'true');});
    [].slice.call(document.querySelectorAll('[data-inspector-open]')).forEach(function(trigger){trigger.setAttribute('aria-expanded',trigger.getAttribute('data-inspector-open')===mode?'true':'false');});
    if(wasOpen)syncInspectorLocation();
    inspectorContent.open(mode);
    var target=modal?inspectorClose:document.getElementById('tab-'+mode);
    target.focus({preventScroll:true});
  }
  function inspectorClosePanel(options){if(!inspector||!inspector.classList.contains('open'))return;if(sharePanel&&activeInspector==='share')sharePanel.close();inspectorSheet(false);inspector.classList.remove('open');inspector.setAttribute('aria-hidden','true');inspector.setAttribute('inert','');activeInspector=null;[].slice.call(document.querySelectorAll('[data-inspector-open]')).forEach(function(trigger){trigger.setAttribute('aria-expanded','false');});if(options?.temporary)return;
    syncInspectorLocation();
    inspectorUrlManaged=false;
    if(lastInspectorFocus&&lastInspectorFocus.focus){if(lastInspectorFocus.closest('#vmore-dialog'))focusControl(lastInspectorFocus);else lastInspectorFocus.focus();}
  }
  function inspectorSource(trigger){return trigger&&trigger.closest&&trigger.closest('#vmore-dialog')?moreToggle:trigger;}
  [].slice.call(document.querySelectorAll('[data-inspector-open]')).forEach(function(trigger){trigger.addEventListener('click',function(){var mode=trigger.getAttribute('data-inspector-open'),source=inspectorSource(trigger);closeShellMenus();if(inspector&&inspector.classList.contains('open')&&activeInspector===mode)inspectorClosePanel();else inspectorOpen(mode,source);});});
  [].slice.call(document.querySelectorAll('[data-inspector-tab]')).forEach(function(tab){tab.addEventListener('click',function(){inspectorOpen(tab.getAttribute('data-inspector-tab'),tab);});tab.addEventListener('keydown',function(e){if(e.key!=='ArrowLeft'&&e.key!=='ArrowRight')return;var tabs=[].slice.call(document.querySelectorAll('[data-inspector-tab]')),next=(tabs.indexOf(tab)+(e.key==='ArrowRight'?1:tabs.length-1))%tabs.length;e.preventDefault();tabs[next].focus();inspectorOpen(tabs[next].getAttribute('data-inspector-tab'),tabs[next]);});});
  document.querySelector('.vshare-done')?.addEventListener('click',inspectorClosePanel);
  if(inspectorClose)inspectorClose.addEventListener('click',inspectorClosePanel);
  // Native Escape dismisses the confirmation before document-level reader shortcuts run.
  document.addEventListener('keydown',function(e){
    if(e.key==='Escape'&&e.target.closest&&e.target.closest('dialog.artifact-confirm-dialog'))e.stopPropagation();
  },true);
  document.addEventListener('keydown',function(e){if(e.defaultPrevented||document.querySelector('dialog[open]'))return;if(e.key==='Escape'&&inspector&&inspector.classList.contains('open')){e.preventDefault();inspectorClosePanel();return;}if(e.key==='Tab'&&inspector?.classList.contains('is-sheet')){var items=[].slice.call(inspector.querySelectorAll('button:not([disabled]),a[href],input:not([disabled]),select:not([disabled]),textarea:not([disabled]),summary,[tabindex="0"]')).filter(function(item){return item.tabIndex>=0&&item.getClientRects().length;});if(!items.length)return;var first=items[0],last=items[items.length-1];if(e.shiftKey&&document.activeElement===first){e.preventDefault();last.focus();}else if(!e.shiftKey&&document.activeElement===last){e.preventDefault();first.focus();}}});
  var moreToggle=document.getElementById('vmore-toggle'),moreMenu=document.getElementById('vmore-menu');
  function closeMenu(menu,trigger,restore){
    if(!menu||menu.hidden)return;
    const dialog=menu.closest('dialog');
    menu.hidden=true;
    trigger.setAttribute('aria-expanded','false');
    if(dialog.open)dialog.close();
    if(restore&&trigger.isConnected)trigger.focus({preventScroll:true});
  }
  function closeMore(restore){closeMenu(moreMenu,moreToggle,restore);}
  function closeShellMenus(restore){closeMore(restore);}
  // Controls that live in the closed More sheet on small screens cannot take focus.
  function focusControl(node){(reviewVisible(node)?node:moreToggle).focus({preventScroll:true});}
  function bindMenu(trigger,menu){
    if(!trigger||!menu)return;
    const dialog=menu.closest('dialog');
    function focusItem(key){
      const items=Array.from(menu.querySelectorAll('[role^="menuitem"]')).filter(item=>!item.disabled&&item.getClientRects().length);
      const index=items.indexOf(document.activeElement);
      const last=items.length-1;
      const forward=key==='ArrowDown'||key==='ArrowRight';
      const next=key==='Home'?0:key==='End'?last:index<0?(forward?0:last):(index+(forward?1:-1)+items.length)%items.length;
      items[next]?.focus();
    }
    function open(){
      if(dialog.open)return;
      closeShellMenus();
      inspectorClosePanel();
      menu.hidden=false;
      trigger.setAttribute('aria-expanded','true');
      dialog.showModal();
      dialog.scrollTop=0;
    }
    function dismiss(){closeMenu(menu,trigger,true);}
    trigger.addEventListener('click',open);
    trigger.addEventListener('keydown',function(event){
      if(!['ArrowDown','ArrowUp','Home','End'].includes(event.key))return;
      event.preventDefault();
      open();
      focusItem(event.key==='ArrowUp'||event.key==='End'?'End':'Home');
    });
    dialog.addEventListener('keydown',function(event){
      if(event.key==='Escape'){event.preventDefault();event.stopPropagation();dismiss();return;}
      if(['ArrowDown','ArrowUp','ArrowLeft','ArrowRight','Home','End'].includes(event.key)){
        event.preventDefault();event.stopPropagation();focusItem(event.key);
      }
    });
    dialog.addEventListener('cancel',function(event){event.preventDefault();dismiss();});
    dialog.querySelector('[data-close-actions]').addEventListener('click',dismiss);
    dialog.addEventListener('click',function(event){
      if(event.target.closest('a[href],.vsheet-quick button,.vsheet-controls button')){dismiss();return;}
      if(event.target!==dialog)return;
      const rect=dialog.getBoundingClientRect();
      if(event.clientX<rect.left||event.clientX>rect.right||event.clientY<rect.top||event.clientY>rect.bottom)dismiss();
    });
  }
  bindMenu(moreToggle,moreMenu);
  moreMenu?.querySelector('[data-action-settings]')?.addEventListener('click',function(){
    closeMore(true);
    window.ArtifactWorkspace?.openPersonal?.();
  });
  moreMenu?.querySelector('[data-open-navigation]')?.addEventListener('click',function(){
    closeMore(true);
    document.getElementById('workspace-nav-toggle').click();
  });
  var deleteTrigger=document.getElementById('vdelete-trigger'),deleteDialog=document.getElementById('delete-dialog'),deleteConfirm=document.getElementById('delete-confirm'),deleteError=document.getElementById('delete-error');
  if(deleteTrigger&&deleteDialog){
    deleteTrigger.addEventListener('click',function(){
      closeMore();deleteError.textContent='';deleteDialog.showModal();
      var cancel=deleteDialog.querySelector('.delete-cancel');setTimeout(function(){if(cancel)cancel.focus();},0);
    });
    deleteDialog.addEventListener('close',function(){
      deleteError.textContent='';deleteConfirm.disabled=false;deleteConfirm.textContent='Delete artifact';
      if(moreToggle.isConnected)moreToggle.focus();
    });
  }
  if(deleteConfirm&&deleteDialog){
    deleteConfirm.addEventListener('click',function(){
      deleteConfirm.disabled=true;deleteConfirm.textContent='Deleting…';deleteError.textContent='';
      fetch('/'+artifactId,{method:'DELETE',headers:{accept:'application/json'}})
        .then(function(r){return r.json().catch(function(){return {};}).then(function(d){if(!r.ok)throw new Error(d.error||'Could not delete artifact');return d;});})
        .then(function(){location.href='/?deleted=1';})
        .catch(function(error){deleteConfirm.disabled=false;deleteConfirm.textContent='Delete artifact';deleteError.textContent=error.message||'Could not delete artifact';deleteConfirm.focus();});
    });
  }
