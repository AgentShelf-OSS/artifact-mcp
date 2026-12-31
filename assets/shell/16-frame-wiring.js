  // The body digest prefix that also busts the frame cache; the revision number when it is absent.
  var consentVersion=String(versionQuery||'').replace(/^&v=/,'')||('revision-'+shellConfig.revision);
  var geoBroker=createViewerGeoBroker({enabled:!historicalView,artifactId:artifactId,consentVersion:consentVersion,geolocation:navigator.geolocation||null,now:function(){return Date.now();},storage:{getItem:function(key){return localStorage.getItem(key);},setItem:function(key,value){localStorage.setItem(key,value);},removeItem:function(key){localStorage.removeItem(key);}},post:function(message){postToFrame(message.type,message);},frame:function(){return frame&&frame.contentWindow;},ask:function(){return askGeoConsent();}});
  var NATIVE_CONSENT={location:['Use your location in the background?','This artifact asks the app to follow your location, even with the screen off, for example to play stories near places you pass. The app shows a notification while it does.'],notify:['Allow notifications?','This artifact asks to show notifications from the app.']};
  var nativeBroker=createNativeBroker({enabled:!historicalView,artifactId:artifactId,consentVersion:consentVersion,origin:window.location.origin,host:function(){return window.ArtifactNative||null;},storage:{getItem:function(key){return localStorage.getItem(key);},setItem:function(key,value){localStorage.setItem(key,value);},removeItem:function(key){localStorage.removeItem(key);}},post:function(message){postToFrame(message.type,message);},frame:function(){return frame&&frame.contentWindow;},setTimer:function(callback,ms){return window.setTimeout(callback,ms);},onStatus:paintViewerDevices,ask:function(kind){var c=NATIVE_CONSENT[kind]||NATIVE_CONSENT.location;return askGeoConsent(c[0],c[1]);}});
  nativeBroker.start();
  var downloadBroker=frame&&!historicalView&&shellConfig.stateEnabled==='1'&&configLiteral('viewerEmail')?createViewerDownloadBroker(frame,paintViewerDevices):null;
  function viewerDeviceLabels({geo, geoPermission, push, native, download, cast}) {
    const permission = {granted:'Allowed', denied:'Blocked', prompt:'Ask when requested', default:'Ask when requested',
      unsupported:'Unavailable', unknown:'Status unavailable', checking:'Checking…'};
    const capability = (name, remembered) => !native.capabilities.includes(name) ? 'Unavailable'
      : remembered === undefined ? 'Available in the app'
      : remembered ? 'Remembered for this version' : 'Ask when requested';
    return {
      geo: !geo.available ? 'Unavailable' : geo.remembered ? 'Remembered for this version' : 'Ask when requested',
      'geo-browser': geo.available ? permission[geoPermission] || permission.unknown : 'Unavailable',
      push: push.optedIn ? 'Opted in' : push.needsInstall && !push.enabled ? 'Requires Home Screen installation'
        : push.enabled ? 'Off for this artifact' : 'Unavailable',
      'push-browser': permission[push.permission] || permission.unknown,
      native: native.available ? 'Connected to the Android app' : native.discovering ? 'Checking app connection…' : 'Android app unavailable',
      car: capability('media.mirror'),
      background: capability('geo.watch', native.location),
      geotrigger: capability('audio.geotrigger', native.location),
      notify: capability('notify', native.notifications),
      download: !download ? 'Unavailable' : download.pending ? 'Waiting for your download confirmation' : 'No download requested',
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
      push, native:nativeBroker.status(), download:downloadBroker?.status(), cast,
    });
    const listen = devicesPage.querySelector('#viewer-devices-listen');
    listen.disabled = !nativeReader?.canListen();
    listen.title = listen.disabled ? 'Listening is unavailable for this artifact.' : '';
    devicesPage.querySelector('#device-forget').hidden = !geoBroker.status().remembered;
    devicesPage.querySelector('[data-device-guidance="geo"]').textContent = geoPermissionLabel === 'denied'
      ? 'Location is blocked. Allow it in your browser settings to share your location.'
      : 'When asked, you can share once or allow future requests for this version of the artifact only.';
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
      if (!historicalView && !art.hasAttribute('src')) {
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
    // Adding the same listener twice has no effect, so this can run again for the player's buttons.
    const wireDeviceTriggers = () => document.querySelectorAll('[aria-controls="viewer-devices"]')
      .forEach(trigger => trigger.addEventListener('click', openDevices));
    wireDeviceTriggers();
    document.addEventListener('artifact-reader-created', wireDeviceTriggers);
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
    if(downloadBroker&&downloadBroker.handle(event))return;
    if(data.type!=='anchor:ready'&&data.type!=='anchor:picked'&&data.type!=='anchor:positions'&&data.type!=='anchor:navigate')return;
    if(data.type==='anchor:navigate'){var url=parseOutboundHref(data.href);if(!url)return;if(url.origin===window.location.origin){var opened=window.open(url.href,'_blank');if(opened){try{opened.opener=null;}catch(_){}return;}}showOutbound(url);return;}
    if(data.type==='anchor:ready'){var nextPage=isBundle&&typeof data.page==='string'?data.page:null;if(draftAnchor&&composerBody&&composerBody.value.trim()&&draftAnchor.page!==nextPage&&!window.confirm('Move away from this selected anchor? Your draft comment will remain.')){if(isBundle&&draftAnchor.page)frame.src=bundleRawPrefix+draftAnchor.page.split('/').map(encodeURIComponent).join('/')+'?anchor=1&reader=1'+versionQuery;return;}currentPage=nextPage;bridgeReady=true;invalidateAnchorPayload();hideAllMarkers();if(commentMode){overlay.classList.remove('fallback');postToFrame('anchor:pick-on');}requestRepaint();return;}
    if(data.type==='anchor:picked'){startAnchoredComment(data);return;}if(!Array.isArray(data.anchors))return;
    data.anchors.slice(0,200).forEach(function(pos){if(!pos||typeof pos!=='object'||typeof pos.id!=='string')return;if(pos.id==='__draft__'){if(pos.lost===true){showDraftPosition(0,0,0,0,true);return;}if(typeof pos.x!=='number'||typeof pos.y!=='number'||!Number.isFinite(pos.x)||!Number.isFinite(pos.y))return;if(draftAnchor&&draftAnchor.w!==undefined&&(!Number.isFinite(pos.w)||!Number.isFinite(pos.h)||pos.w<=0||pos.h<=0))return;showDraftPosition(pos.x,pos.y,pos.w||0,pos.h||0,false);return;}var pin=pinById[pos.id];if(!pin||pin.stale||!pinOnCurrentPage(pin))return;if(pos.lost===true){paintPosition(pin,0,0,0,0,true);return;}if(typeof pos.x!=='number'||typeof pos.y!=='number'||!Number.isFinite(pos.x)||!Number.isFinite(pos.y))return;if(pin.w!==null&&pin.h!==null){if(typeof pos.w!=='number'||typeof pos.h!=='number'||!Number.isFinite(pos.w)||!Number.isFinite(pos.h)||pos.w<=0||pos.h<=0)return;paintPosition(pin,pos.x,pos.y,pos.w,pos.h,false);}else paintPosition(pin,pos.x,pos.y,0,0,false);});
  });
  if(pendingStateHello&&frame)stateBroker.handle({source:frame.contentWindow,data:pendingStateHello});
  // The iframe can finish before deferred application scripts bind their listeners.
  postToFrame('anchor:hello');
  // A page that opens in a background tab is hidden from the start and sends no visibilitychange.
  function followVisibility(){if(document.visibilityState==='hidden')dataBroker.hide();else dataBroker.show();}
  document.addEventListener('visibilitychange',followVisibility);
  followVisibility();
  window.addEventListener('pagehide',function(event){if(event.persisted)dataBroker.pause();else dataBroker.close();});
  window.addEventListener('pageshow',function(event){if(event.persisted)followVisibility();});
  if(window.__artifactMcpTestHooks){window.__artifactMcpTestHooks.buildAnchorPrompt=buildAnchorPrompt;window.__artifactMcpTestHooks.markerPreviewPlacement=markerPreviewPlacement;window.__artifactMcpTestHooks.relativeAge=relativeAge;window.__artifactMcpTestHooks.draftAnchorFromSelection=draftAnchorFromSelection;window.__artifactMcpTestHooks.feedbackPayload=feedbackPayload;window.__artifactMcpTestHooks.requestRepaint=requestRepaint;window.__artifactMcpTestHooks.loadDiscussion=loadDiscussion;}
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
    focusControl(reviewVisible(pinCancel)?pinCancel:commentToggle);
  });
  if(composerCopy)composerCopy.addEventListener('click',function(){copyAnchorPrompt(composerSavedRow,!!(!composerSavedRow),composerCopy);});
  document.addEventListener('keydown',function(event){if(event.key!=='Escape')return;var active=document.activeElement;if(active&&active.classList&&active.classList.contains('vanchor-marker')){event.preventDefault();active.setAttribute('data-preview-dismissed','1');active.focus();}});
  if(composerSave)composerSave.addEventListener('click',function(){var text=(composerBody&&composerBody.value||'').trim();if(!text||!draftAnchor||composerSavedRow){if(!composerSavedRow&&composerStatus){composerStatus.textContent='Write a comment before saving.';composerStatus.classList.add('error');}return;}composerSave.disabled=true;composerReselect.disabled=true;composerBody.readOnly=true;composerStatus.classList.remove('error');composerStatus.textContent='Saving…';sendFeedback(text,null,draftAnchor).then(function(row){var saved=Object.assign({},draftAnchor,row,{artifact_revision:Number(row.artifact_revision||shellConfig.revision)});composerSavedRow=saved;draftAnchor=null;showDraftPosition(0,0,0,0,true);appendFeedback(saved);composerSummary.textContent='Saved feedback · '+saved.id+' · v'+saved.artifact_revision;composerStatus.textContent='Saved. Copy prompt now includes the feedback ID and exact revision.';composerSave.textContent='Saved';composerReselect.hidden=true;requestRepaint();}).catch(function(error){composerStatus.textContent=error.message||'Could not save anchored feedback.';composerStatus.classList.add('error');composerSave.disabled=false;composerReselect.disabled=false;composerBody.readOnly=false;});});
  function forgetPin(id){var marker=document.getElementById('vanchor-'+id);if(marker)marker.remove();delete pinById[id];pins=pins.filter(function(pin){return pin.id!==id;});invalidateAnchorPayload();}
