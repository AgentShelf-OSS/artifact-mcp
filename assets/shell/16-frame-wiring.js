  var geoBroker=createViewerGeoBroker({enabled:!historicalView,artifactId:artifactId,geolocation:navigator.geolocation||null,now:function(){return Date.now();},storage:{getItem:function(key){return localStorage.getItem(key);},setItem:function(key,value){localStorage.setItem(key,value);},removeItem:function(key){localStorage.removeItem(key);}},post:function(message){postToFrame(message.type,message);},frame:function(){return frame&&frame.contentWindow;},ask:function(){return askGeoConsent();}});
  var NATIVE_CONSENT={location:['Use your location in the background?','This artifact asks the app to follow your location, even with the screen off, for example to play stories near places you pass. The app shows a notification while it does.'],notify:['Allow notifications?','This artifact asks to show notifications from the app.']};
  var nativeBroker=createNativeBroker({enabled:!historicalView,artifactId:artifactId,origin:window.location.origin,host:function(){return window.ArtifactNative||null;},storage:{getItem:function(key){return localStorage.getItem(key);},setItem:function(key,value){localStorage.setItem(key,value);},removeItem:function(key){localStorage.removeItem(key);}},post:function(message){postToFrame(message.type,message);},frame:function(){return frame&&frame.contentWindow;},setTimer:function(callback,ms){return window.setTimeout(callback,ms);},onStatus:paintViewerDevices,ask:function(kind){var c=NATIVE_CONSENT[kind]||NATIVE_CONSENT.location;return askGeoConsent(c[0],c[1]);}});
  nativeBroker.start();
  var csvBroker=frame&&!historicalView&&shellConfig.stateEnabled==='1'&&configLiteral('viewerEmail')?createViewerCsvBroker(frame):null;
  function viewerDeviceLabels({geo, geoPermission, push, native, csv, cast}) {
    const permission = {granted:'Allowed', denied:'Blocked', prompt:'Ask when requested', default:'Ask when requested',
      unsupported:'Unavailable', unknown:'Status unavailable', checking:'Checking…'};
    const capability = (name, remembered) => !native.capabilities.includes(name) ? 'Unavailable'
      : remembered === undefined ? 'Available in the app'
      : remembered ? 'Remembered for this artifact' : 'Ask when requested';
    return {
      geo: !geo.available ? 'Unavailable' : geo.remembered ? 'Remembered for this artifact' : 'Ask when requested',
      'geo-browser': geo.available ? permission[geoPermission] || permission.unknown : 'Unavailable',
      push: push.optedIn ? 'Opted in' : push.needsInstall && !push.enabled ? 'Requires Home Screen installation'
        : push.enabled ? 'Off for this artifact' : 'Unavailable',
      'push-browser': permission[push.permission] || permission.unknown,
      native: native.available ? 'Connected to the Android app' : native.discovering ? 'Checking app connection…' : 'Android app unavailable',
      car: capability('media.mirror'),
      background: capability('geo.watch', native.location),
      geotrigger: capability('audio.geotrigger', native.location),
      notify: capability('notify', native.notifications),
      csv: !csv ? 'Unavailable' : csv.pending ? 'Waiting for your download confirmation' : 'No download requested',
      cast: cast?.detail || 'Unavailable for this artifact',
    };
  }

  var devicesPage = document.getElementById('viewer-devices');
  let geoPermission = null;
  let geoPermissionLabel = 'unknown';
  let permissionGeneration = 0;
  function paintViewerDevices() {
    if (!devicesPage || devicesPage.hidden) return;
    const push = reminderBroker.status(), cast = castBridge?.getStatus();
    const labels = viewerDeviceLabels({
      geo:geoBroker.status(), geoPermission:geoPermissionLabel,
      push, native:nativeBroker.status(), csv:csvBroker?.status(), cast,
    });
    const listen = devicesPage.querySelector('#viewer-devices-listen');
    listen.disabled = !nativeReader?.canListen();
    listen.title = listen.disabled ? 'Listening is unavailable for this artifact.' : '';
    devicesPage.querySelector('#device-forget').hidden = !geoBroker.status().remembered;
    devicesPage.querySelector('[data-device-guidance="geo"]').textContent = geoPermissionLabel === 'denied'
      ? 'Location is blocked. Allow it in your browser settings to share your location.'
      : 'When asked, you can share once or allow future requests for this artifact only.';
    const reminder = devicesPage.querySelector('#device-reminders');
    const state = reminderBellState(push);
    reminder.hidden = !push.enabled || state === 'blocked';
    reminder.textContent = state === 'on' ? 'Turn off reminders' : 'Turn on reminders';
    devicesPage.querySelector('[data-device-guidance="push"]').textContent =
      state === 'install' ? reminderMessages.needs_install : state === 'blocked' ? reminderMessages.permission_denied :
      !push.enabled ? reminderMessages.disabled : '';
    devicesPage.querySelector('[data-device-guidance="cast"]').hidden =
      !cast || ['unsupported', 'unavailable'].includes(cast.state);
    for (const field of devicesPage.querySelectorAll('[data-device-status]')) {
      field.textContent = labels[field.dataset.deviceStatus];
    }
  }
  function paintGeoPermission() {
    geoPermissionLabel = geoPermission?.state || 'unknown';
    paintViewerDevices();
  }
  async function readGeoPermission(generation) {
    geoPermissionLabel = navigator.permissions && geoBroker.status().available ? 'checking' : 'unknown';
    paintViewerDevices();
    if (geoPermissionLabel !== 'checking') return;
    let status;
    try { status = await navigator.permissions.query({name:'geolocation'}); } catch (_) {}
    if (generation !== permissionGeneration) return;
    geoPermission = status;
    geoPermission?.addEventListener('change', paintGeoPermission);
    paintGeoPermission();
  }
  if (devicesPage && moreMenu) {
    const main = devicesPage.closest('.artifact-workspace-main');
    const back = devicesPage.querySelector('#viewer-devices-back');
    const art = devicesPage.querySelector('#viewer-devices-art');
    let opener, previousScroll;
    function openDevices(event) {
      opener = event?.currentTarget.closest('#vreader-panel') ? event.currentTarget : moreToggle;
      reviewEnterWorkspace();
      previousScroll = main.scrollTop;
      closeMore(true);
      devicesPage.hidden = false;
      main.scrollTop = 0;
      back.focus({preventScroll:true});
      if (!historicalView && !art.hasAttribute('src') && document.documentElement.dataset.workspaceLayout === 'studio') {
        art.onload = () => { art.hidden = false; };
        art.src = art.dataset.src;
      }
      void readGeoPermission(++permissionGeneration);
      reminderBroker.load().then(paintViewerDevices);
    }
    function leaveDevices(destination) {
      permissionGeneration++;
      geoPermission?.removeEventListener('change', paintGeoPermission);
      geoPermission = null;
      devicesPage.hidden = true;
      main.scrollTop = destination === 'return' ? previousScroll : 0;
      const fromReader = opener !== moreToggle;
      if (destination === 'listen') {
        if (fromReader) document.getElementById('vreader-minimize').focus();
        else moreMenu.querySelector('[data-reader-menu="full"]').click();
      } else if (destination === 'artifact' && fromReader) {
        document.getElementById('vreader-minimize').click();
      } else {
        opener.focus({preventScroll:true});
        if (destination === 'artifact' && nativeReader) {
          // A direct Devices link can be closed before the voice request finishes.
          const generation = permissionGeneration;
          readerReady.then(() => {
            if (generation === permissionGeneration && document.activeElement === opener && nativeReader.canListen()) {
              moreMenu.querySelector('[data-reader-menu="compact"]').click();
            }
          });
        }
      }
    }
    document.querySelectorAll('[aria-controls="viewer-devices"]').forEach(trigger => trigger.addEventListener('click', openDevices));
    devicesPage.querySelector('#viewer-devices-listen').addEventListener('click', () => leaveDevices('listen'));
    back.addEventListener('click', () => leaveDevices('artifact'));
    devicesPage.querySelector('#device-reminders').addEventListener('click', reminderToggle);
    devicesPage.querySelector('#device-forget').addEventListener('click', () => {
      geoBroker.forget();
      paintViewerDevices();
    });
    devicesPage.addEventListener('keydown', event => {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      event.stopPropagation();
      leaveDevices('return');
    });
    if (requestedPanel === 'devices') openDevices();
  }
  window.addEventListener('message',function(event){
    if(!frame||event.source!==frame.contentWindow)return;var data=event.data;if(!data||typeof data!=='object')return;
    if(reviewHandleFrame(data))return;
    if(castBridge&&castBridge.handle(event))return;
    if(data.type==='tts:hello'){ttsHello();return;}
    if(data.type==='tts:request'){ttsRequest(data);return;}
    if(data.type==='tts:cancel'){ttsCancel(data);return;}
    if(dataBroker.handle(event))return;
    if(stateBroker.handle(event))return;
    if(reminderBroker.handle(event))return;
    if(nativeBroker.handle(event))return;
    if(geoBroker.handle(event))return;
    if(csvBroker&&csvBroker.handle(event))return;
    if(data.type!=='anchor:ready'&&data.type!=='anchor:picked'&&data.type!=='anchor:positions'&&data.type!=='anchor:navigate')return;
    if(data.type==='anchor:navigate'){var url=parseOutboundHref(data.href);if(!url)return;if(url.origin===window.location.origin){var opened=window.open(url.href,'_blank');if(opened){try{opened.opener=null;}catch(_){}return;}}showOutbound(url);return;}
    if(data.type==='anchor:ready'){var nextPage=isBundle&&typeof data.page==='string'?data.page:null;if(draftAnchor&&composerBody&&composerBody.value.trim()&&draftAnchor.page!==nextPage&&!window.confirm('Move away from this selected anchor? Your draft comment will remain.')){if(isBundle&&draftAnchor.page)frame.src=bundleRawPrefix+draftAnchor.page.split('/').map(encodeURIComponent).join('/')+'?anchor=1&reader=1'+versionQuery;return;}currentPage=nextPage;bridgeReady=true;invalidateAnchorPayload();hideAllMarkers();if(commentMode){overlay.classList.remove('fallback');postToFrame('anchor:pick-on');}requestRepaint();return;}
    if(data.type==='anchor:picked'){startAnchoredComment(data);return;}if(!Array.isArray(data.anchors))return;
    data.anchors.slice(0,200).forEach(function(pos){if(!pos||typeof pos!=='object'||typeof pos.id!=='string')return;if(pos.id==='__draft__'){if(pos.lost===true){showDraftPosition(0,0,0,0,true);return;}if(typeof pos.x!=='number'||typeof pos.y!=='number'||!Number.isFinite(pos.x)||!Number.isFinite(pos.y))return;if(draftAnchor&&draftAnchor.w!==undefined&&(!Number.isFinite(pos.w)||!Number.isFinite(pos.h)||pos.w<=0||pos.h<=0))return;showDraftPosition(pos.x,pos.y,pos.w||0,pos.h||0,false);return;}var pin=pinById[pos.id];if(!pin||pin.stale||!pinOnCurrentPage(pin))return;if(pos.lost===true){paintPosition(pin,0,0,0,0,true);return;}if(typeof pos.x!=='number'||typeof pos.y!=='number'||!Number.isFinite(pos.x)||!Number.isFinite(pos.y))return;if(pin.w!==null&&pin.h!==null){if(typeof pos.w!=='number'||typeof pos.h!=='number'||!Number.isFinite(pos.w)||!Number.isFinite(pos.h)||pos.w<=0||pos.h<=0)return;paintPosition(pin,pos.x,pos.y,pos.w,pos.h,false);}else paintPosition(pin,pos.x,pos.y,0,0,false);});
  });
  if(pendingStateHello&&frame)stateBroker.handle({source:frame.contentWindow,data:pendingStateHello});
  // The iframe can finish before deferred application scripts bind their listeners.
  postToFrame('anchor:hello');
  window.addEventListener('pagehide',function(){dataBroker.close();});
  function promptField(label,value){return label+': '+(value==null||value===''?'(none)':String(value));}
  function buildAnchorPrompt(input){var source=input||{},anchor=source.anchor||{},draft=!!source.draft,artifact=String(source.artifactId||''),currentRevision=Number(source.currentRevision)||1,bundle=!!source.isBundle,revision=Number(anchor.artifact_revision||currentRevision)||1,bundlePage=anchor.anchor_page!=null?anchor.anchor_page:anchor.page,kind=anchor.anchor_kind||anchor.kind||(anchor.w!=null?'region':'point'),nodeId=anchor.anchor_node_id||anchor.nodeId,quote=anchor.anchor_quote||anchor.quote,version=Number(anchor.anchor_version||anchor.version)||((nodeId||quote||kind)?2:1),approx=anchor.anchor_approx||anchor.approx,stale=!!anchor.anchor_page_stale||(!draft&&revision!==currentRevision),filePath=bundle?(bundlePage?'/files/'+String(bundlePage):'/files/(bundle entry page)'):'';var read=stale?'Do not switch this stale feedback to the latest revision. Read the exact revision below.':'Read the canonical current revision below.';return ['Artifact MCP review handoff ('+(draft?'draft':'saved')+' anchored feedback)',promptField('Connector','Artifact MCP'),promptField('State',draft?'draft':'saved'),'',promptField('Artifact ID',artifact),promptField('Canonical artifact revision',revision),draft?'Feedback ID: (draft; not persisted yet)':promptField('Feedback ID',anchor.id),promptField('Bundle page',bundlePage),promptField('Bundle file path',filePath),promptField('Selector/path',anchor.anchor_path||anchor.path),promptField('Node ID',nodeId),promptField('Quote',quote),promptField('Anchor kind',kind),promptField('Anchor version',version),promptField('Normalized bounds','x='+((anchor.anchor_x!=null?anchor.anchor_x:anchor.x))+' y='+((anchor.anchor_y!=null?anchor.anchor_y:anchor.y))+' w='+((anchor.anchor_w!=null?anchor.anchor_w:anchor.w))+' h='+((anchor.anchor_h!=null?anchor.anchor_h:anchor.h))),promptField('Approximate',approx?'yes':'no'),promptField('Stale',stale?'yes':'no'),'',draft?promptField('Draft comment',source.body):promptField('Saved comment',source.body),'',draft?'1. Call Artifact MCP list_feedback for artifact '+artifact+' to compare this draft against active feedback.':'1. Call Artifact MCP list_feedback for artifact '+artifact+' and locate feedback '+anchor.id+'.','2. '+read,'3. Prefer resources/read with URI artifact://'+artifact+'/revisions/'+revision+filePath+'.','4. If resources/read is unavailable, use paged read_artifact. A single 65,536-byte read may be incomplete; request subsequent pages before drawing conclusions.'].join('\n');}
  function copyText(text,done,failed){if(navigator.clipboard&&navigator.clipboard.writeText){navigator.clipboard.writeText(text).then(done).catch(function(){fallbackCopy(text,done,failed);});}else fallbackCopy(text,done,failed);}
  function fallbackCopy(text,done,failed){var area=document.createElement('textarea');area.value=text;area.setAttribute('readonly','');area.style.position='fixed';area.style.opacity='0';(composer&&composer.open?composer:document.body).appendChild(area);area.select();try{if(document.execCommand&&document.execCommand('copy')){area.remove();done();return;}}catch(_){}area.remove();failed();}
  function copyAnchorPrompt(row,draft,button){var anchor=row||draftAnchor||{},text=buildAnchorPrompt({anchor:anchor,draft:draft,body:draft?(composerBody&&composerBody.value):anchor.body,artifactId:artifactId,currentRevision:Number(shellConfig.revision),isBundle:isBundle});copyText(text,function(){if(button){var old=button.textContent;button.textContent='Copied';setTimeout(function(){button.textContent=old;},1400);}},function(){if(draft&&composerStatus){composerStatus.textContent='Could not copy the prompt. Your draft is still here; select and copy it manually.';composerStatus.classList.add('error');}else if(fbHint){fbHint.textContent='Could not copy prompt.';fbHint.classList.add('error');}});return text;}
  if(window.__artifactMcpTestHooks){window.__artifactMcpTestHooks.buildAnchorPrompt=buildAnchorPrompt;window.__artifactMcpTestHooks.markerPreviewPlacement=markerPreviewPlacement;window.__artifactMcpTestHooks.relativeAge=relativeAge;window.__artifactMcpTestHooks.draftAnchorFromSelection=draftAnchorFromSelection;window.__artifactMcpTestHooks.feedbackPayload=feedbackPayload;window.__artifactMcpTestHooks.requestRepaint=requestRepaint;window.__artifactMcpTestHooks.loadDiscussion=loadDiscussion;}
  function updateCount(delta){var n=Math.max(0,(parseInt((fbCounts[0]||{}).textContent,10)||0)+delta);fbCounts.forEach(function(count){count.textContent=n;count.hidden=!n;});}
  function appendFeedback(row){
    var empty=fbList.querySelector('.vfb-empty');if(empty)empty.remove();var item,thread;
    if(row.parent_id){thread=feedbackThreads[row.parent_id];if(!thread)return;var replies=thread.querySelector('.vfb-replies');var holder=document.createElement('div');holder.innerHTML=itemHtml(row,true);item=holder.firstChild;replies.appendChild(item);}
    else{thread=document.createElement('section');thread.className='vfb-thread';thread.setAttribute('data-thread-id',row.id);thread.innerHTML=itemHtml(row,true)+'<button class="vfb-thread-open" type="button" data-feedback-thread-open="'+fesc(row.id)+'">Open conversation</button><div class="vfb-replies"></div>'+replyFormHtml(row.id);fbList.appendChild(thread);feedbackThreads[row.id]=thread;item=thread.querySelector('.vfb-item');}
    feedbackItems[row.id]=item;feedbackRows.push(row);
    var pin=pinFromRow(row);if(pin){pins.push(pin);pinById[pin.id]=pin;invalidateAnchorPayload();requestRepaint();}
    updateCount(1);fbList.scrollTop=fbList.scrollHeight;
  }
  function feedbackPayload(text,parentId,anchor){return {body:text,parent_id:parentId||undefined,anchor:parentId?undefined:(anchor||undefined),anchor_page:anchor&&anchor.page};}
  function sendFeedback(text,parentId,anchor){return fetch('/'+artifactId+'/feedback',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(feedbackPayload(text,parentId,anchor))}).then(function(r){return r.json().then(function(d){if(!r.ok)throw new Error(d.error||'Could not send feedback');return d;});});}
  if(composerDismiss)composerDismiss.addEventListener('click',function(){closeComposer(true);});
  if(composer)composer.addEventListener('cancel',function(event){event.preventDefault();closeComposer(true);});
  if(composer)composer.addEventListener('click',function(event){
    if(event.target!==composer)return;
    const bounds=composer.getBoundingClientRect();
    if(event.clientX<bounds.left||event.clientX>bounds.right||event.clientY<bounds.top||event.clientY>bounds.bottom)closeComposer(true);
  });
  if(composerReselect)composerReselect.addEventListener('click',function(){
    if(!draftAnchor||!composerBody||composerSave.disabled)return;
    closeComposer(false);
    setCommentMode(true);
    commentToggle.focus({preventScroll:true});
  });
  if(composerCopy)composerCopy.addEventListener('click',function(){copyAnchorPrompt(composerSavedRow,!!(!composerSavedRow),composerCopy);});
  document.addEventListener('keydown',function(event){if(event.key!=='Escape')return;var active=document.activeElement;if(active&&active.classList&&active.classList.contains('vanchor-marker')){event.preventDefault();active.setAttribute('data-preview-dismissed','1');active.focus();}});
  if(composerSave)composerSave.addEventListener('click',function(){var text=(composerBody&&composerBody.value||'').trim();if(!text||!draftAnchor||composerSavedRow){if(!composerSavedRow&&composerStatus){composerStatus.textContent='Write a comment before saving.';composerStatus.classList.add('error');}return;}composerSave.disabled=true;composerReselect.disabled=true;composerBody.readOnly=true;composerStatus.classList.remove('error');composerStatus.textContent='Saving…';sendFeedback(text,null,draftAnchor).then(function(row){var saved=Object.assign({},draftAnchor,row,{artifact_revision:Number(row.artifact_revision||shellConfig.revision)});composerSavedRow=saved;draftAnchor=null;showDraftPosition(0,0,0,0,true);appendFeedback(saved);composerSummary.textContent='Saved feedback · '+saved.id+' · v'+saved.artifact_revision;composerStatus.textContent='Saved. Copy prompt now includes the feedback ID and exact revision.';composerSave.textContent='Saved';composerReselect.hidden=true;requestRepaint();}).catch(function(error){composerStatus.textContent=error.message||'Could not save anchored feedback.';composerStatus.classList.add('error');composerSave.disabled=false;composerReselect.disabled=false;composerBody.readOnly=false;});});
  if(fbForm)fbForm.addEventListener('submit',function(e){e.preventDefault();var text=(fbBody.value||'').trim();if(!text){fbHint.textContent='Write something first.';fbHint.classList.add('error');return;}var btn=fbForm.querySelector('.vfb-send');btn.disabled=true;fbHint.classList.remove('error');fbHint.textContent='Sending…';sendFeedback(text,null,null).then(function(d){appendFeedback(d);if(fbBody.value.trim()===text)fbBody.value='';fbHint.textContent='Sent to the author.';if(fbBody.getClientRects().length&&!fbBody.value)openFeedbackThread(d.id);}).catch(function(err){fbHint.textContent=err.message||'Could not send feedback.';fbHint.classList.add('error');}).finally(function(){btn.disabled=false;});});
  fbList.addEventListener('submit',function(e){var form=e.target.closest('.vfb-reply-form');if(!form)return;e.preventDefault();var input=form.querySelector('textarea'),text=(input.value||'').trim(),button=form.querySelector('button'),hint=form.querySelector('.vfb-reply-hint');if(!text){if(hint)hint.textContent='Write a reply first.';return;}button.disabled=true;if(hint){hint.classList.remove('error');hint.textContent='Sending…';}sendFeedback(text,form.getAttribute('data-parent-id')).then(function(d){appendFeedback(d);input.value='';if(hint)hint.textContent='Reply sent.';}).catch(function(err){if(hint){hint.textContent=err.message||'Could not send reply.';hint.classList.add('error');}}).finally(function(){button.disabled=false;});});
  function forgetPin(id){var marker=document.getElementById('vanchor-'+id);if(marker)marker.remove();delete pinById[id];pins=pins.filter(function(pin){return pin.id!==id;});invalidateAnchorPayload();}
  fbList.addEventListener('click',async function(e){var copy=e.target.closest('[data-copy-prompt]');if(copy){var copyId=copy.getAttribute('data-copy-prompt'),copyRow=feedbackRows.find(function(row){return String(row.id)===copyId;});if(copyRow)copyAnchorPrompt(copyRow,false,copy);return;}var button=e.target.closest('[data-feedback-action]');if(!button)return;var item=button.closest('.vfb-item[data-id]'),id=item&&item.getAttribute('data-id'),action=button.getAttribute('data-feedback-action');if(!id)return;
    if(action==='delete'){
      const thread = item.closest('.vfb-thread');
      const withReplies = thread && thread.dataset.threadId === id && thread.querySelector('.vfb-replies .vfb-item');
      const confirmed = await window.ArtifactDialogs.confirm({
        title:'Delete this comment?', subject:withReplies ? 'This comment and its replies' : 'This comment',
        message:'This action cannot be undone.', action:'Delete comment', danger:true,
      });
      if(!confirmed || !item.isConnected)return;
    }
    button.disabled=true;var url='/'+artifactId+'/feedback/'+encodeURIComponent(id)+(action==='resolve'?'/resolve':'');fetch(url,{method:action==='resolve'?'POST':'DELETE'}).then(function(r){return r.json().then(function(d){if(!r.ok)throw new Error(d.error||'Could not update feedback');return d;});}).then(function(){if(action==='resolve'){if(!item.classList.contains('resolved')){item.classList.add('resolved');updateCount(-1);}var resolve=item.querySelector('.vfb-resolve');if(resolve)resolve.remove();var stamp=item.querySelector('.vfb-m span:last-child');if(stamp&&!stamp.querySelector('.vfb-res'))stamp.insertAdjacentHTML('beforeend',' &middot; <span class="vfb-res">Resolved</span>');return;}var thread=item.closest('.vfb-thread');var isTop=!!(thread&&item===feedbackItems[thread.getAttribute('data-thread-id')]);var items=isTop?[].slice.call(thread.querySelectorAll('.vfb-item[data-id]')):[item];items.forEach(function(node){var nodeId=node.getAttribute('data-id');if(!node.classList.contains('resolved'))updateCount(-1);forgetPin(nodeId);delete feedbackItems[nodeId];});if(isTop&&thread){delete feedbackThreads[thread.getAttribute('data-thread-id')];thread.remove();if(fbList.dataset.selectedThread===id)resetFeedbackView();}else item.remove();if(!fbList.querySelector('.vfb-thread'))fbList.innerHTML='<div class="vfb-empty">No feedback yet. Leave the first note for the author.</div>';requestRepaint();}).catch(function(err){fbHint.textContent=err.message||'Could not update feedback.';fbHint.classList.add('error');button.disabled=false;});});

