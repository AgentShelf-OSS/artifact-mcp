
  // Viewer review layout: Expand, Present, zoom, slide decks, compare, guidance and filing.
  // Every view is host state on this page. The artifact frame never moves, reloads or receives
  // new access: each view only changes the trusted chrome around #vstage.
  // Viewer review protocol.
  var REVIEW_DECK_VERSION=1,REVIEW_DECK_MAX=1000;
  function parseDeckMessage(data,instance){
    if(!data||typeof data!=='object'||Array.isArray(data)||data.version!==REVIEW_DECK_VERSION)return null;
    if(data.type==='artifact-deck:ready')return {kind:'ready'};
    if(data.type!=='artifact-deck:state'||typeof instance!=='string'||!instance||data.instance!==instance)return null;
    var count=data.count,index=data.index;
    if(!Number.isInteger(count)||count<1||count>REVIEW_DECK_MAX||!Number.isInteger(index)||index<0||index>=count)return null;
    return {kind:'state',index:index,count:count};
  }
  function deckGoMessage(instance,index,count){
    if(typeof instance!=='string'||!instance||!Number.isInteger(count)||count<1||count>REVIEW_DECK_MAX||typeof index!=='number'||!Number.isFinite(index))return null;
    return {type:'artifact-deck:go',version:REVIEW_DECK_VERSION,instance:instance,index:Math.max(0,Math.min(count-1,Math.trunc(index)))};
  }
  function parseViewPosition(data){
    if(!data||typeof data!=='object'||data.type!=='view:position'||typeof data.requestId!=='string'||!/^[A-Za-z0-9_-]{1,40}$/.test(data.requestId))return null;
    if(typeof data.y!=='number'||!Number.isFinite(data.y)||typeof data.section!=='string'||data.section.length>128)return null;
    return {requestId:data.requestId,y:data.y,section:data.section,restored:data.restored===true};
  }
  function reviewCompareEscape(event,source,open,view,trustedDialogOpen){
    return !!(open&&view!=='present'&&!trustedDialogOpen&&event&&event.source===source&&event.data&&typeof event.data==='object'&&!Array.isArray(event.data)&&event.data.type==='view:escape');
  }
  // One keyboard decision for the shell's arrow listener. A deck that completed the handshake
  // owns arrows, Home and End; Present never leaves the artifact; otherwise arrows browse.
  function reviewArrowDecision(state,key){
    var arrow=key==='ArrowLeft'||key==='ArrowRight';
    if(!arrow&&key!=='Home'&&key!=='End')return 'none';
    if(state&&state.deck)return 'deck';
    if(state&&state.view==='present')return 'none';
    return arrow?'artifact':'none';
  }
  function reviewDeckTarget(key,index,count){
    if(key==='Home')return 0;
    if(key==='End')return count-1;
    return index+(key==='ArrowLeft'?-1:1);
  }
  // End viewer review protocol.

  var reviewRoot=document.documentElement,reviewView=reviewRoot.dataset.viewerView==='expanded'?'expanded':'review',reviewZoom=100,reviewSaved=null,reviewPending=null,reviewLastPosition=null,reviewSequence=0,reviewInerted=[];
  var REVIEW_ZOOMS=[100,125,150,200];
  // Keep both widths equal to the compact viewer rules in viewer-review.css.
  var reviewCompact=matchMedia('(max-width: 900px)'),reviewPhone=matchMedia('(max-width: 600px)');
  var reviewStage=document.getElementById('vstage'),reviewExpand=document.getElementById('vexpand'),reviewPresentButton=document.getElementById('vpresent'),reviewCollapse=document.getElementById('vcollapse'),reviewExit=document.getElementById('vpresent-exit'),reviewShowTools=document.getElementById('vshow-tools');
  var reviewZoomTools=document.getElementById('vzoom-tools'),reviewZoomLevel=document.getElementById('vzoom-level');
  var reviewDeckNavs=[].slice.call(document.querySelectorAll('.vdeck-nav')),deckMain={instance:'',index:0,count:0,ready:false},deckCompare={instance:'',index:0,count:0,ready:false};
  var compareBar=document.getElementById('vcompare-bar'),compareLayer=document.getElementById('vcompare-layer'),compareFrame=document.getElementById('vcompare-frame'),compareSelect=document.getElementById('vcompare-revision'),compareReveal=document.getElementById('vcompare-reveal'),compareStatus=document.getElementById('vcompare-status'),compareClose=document.getElementById('vcompare-close'),compareOpen=false,compareRevisions=null;
  var reviewGuide=document.getElementById('vguide'),reviewGuideTitle=document.getElementById('vguide-title'),reviewGuideCopy=document.getElementById('vguide-copy'),reviewGuideActions=document.getElementById('vguide-actions'),reviewGuideDismiss=document.getElementById('vguide-dismiss');
  var reviewRecent=document.getElementById('vrecent'),reviewRecentList=document.getElementById('vrecent-list'),reviewRecentLoaded=false;
  var reviewDialog=document.getElementById('vreview-dialog'),reviewDialogTitle=document.getElementById('vreview-dialog-title'),reviewDialogBody=document.getElementById('vreview-dialog-body'),reviewDialogStatus=document.getElementById('vreview-dialog-status'),reviewDialogReturn=null;
  var reviewOrg=reviewRecent?reviewRecent.getAttribute('data-org')||'':'',reviewRevision=Number(shellConfig.revision)||1;
  var REVIEW_PRIVATE='#workspace-rail,.artifact-workspace-header,.vbar,.studio-discovery,[data-workspace-slot="player"],[data-workspace-slot="devices"],#vstory,#vrecent,#vinspector,#vanchor-overlay,#vanchor-composer,#vpush-banner,#vcompare-bar,#vcompare-layer,#vzoom-tools,#reaction-status,.appearance-save-notice';

  // The shared drawer moves this navigation subtree when Library crosses the drawer breakpoint.
  // Close the desktop popover after that move. It must not reappear when the viewport grows again.
  var viewerNavigation=document.querySelector('.viewer-nav-popover');
  var viewerNavigationToggle=document.getElementById('viewer-nav-toggle');
  matchMedia('(max-width: 910px)').addEventListener('change',function(event){
    if(event.matches)requestAnimationFrame(function(){viewerNavigation.hidePopover?.();});
  });
  [viewerNavigation,viewerNavigationToggle].forEach(function(node){
    node.addEventListener('keydown',function(event){
      // Let the browser close the popover before the inspector's Escape handler.
      if(event.key==='Escape'&&viewerNavigation.hidePopover&&viewerNavigation.matches(':popover-open'))event.stopPropagation();
    });
  });

  function reviewToken(){
    var bytes=new Uint8Array(12);
    if(window.crypto&&window.crypto.getRandomValues)window.crypto.getRandomValues(bytes);else for(var i=0;i<bytes.length;i++)bytes[i]=Math.floor(Math.random()*256);
    return [].map.call(bytes,function(b){return ('0'+b.toString(16)).slice(-2);}).join('');
  }
  function reviewTrustedDialogOpen(){return !!document.querySelector('dialog[open],.vmodal.open');}
  function reviewVisible(node){return !!(node&&node.isConnected&&node.getClientRects().length&&!node.closest('[inert]'));}
  // Keep real links for modified clicks, refresh and history. Presentation
  // is temporary and must never be restored by following an artifact link.
  function reviewNavigationView(view){
    if(view==='present')return;
    var expanded=view==='expanded',current=new URL(location.href);
    if(expanded !== (current.searchParams.get('view')==='expanded')){
      if(expanded)current.searchParams.set('view','expanded');
      else current.searchParams.delete('view');
      history.replaceState(history.state,'',current);
    }
    document.querySelectorAll('.vwork-nav a').forEach(function(link){
      var id=link.rel==='prev'?prevId:nextId;
      link.setAttribute('href','/'+encodeURIComponent(id)+(expanded?'?view=expanded':''));
    });
  }
  function reviewCanCollapse(){
    return reviewView==='expanded'&&!reviewTrustedDialogOpen()&&!commentMode&&!compareOpen&&
      (!composer||composer.hidden)&&!(inspector&&inspector.classList.contains('open'));
  }

  // Keep an ordinary document's reading place while the frame changes size. The view helper
  // answers within a frame or two; an artifact without it simply keeps its own scroll offset.
  function reviewHold(){
    return new Promise(function(resolve){
      var id='v'+(++reviewSequence),timer=setTimeout(function(){if(reviewPending&&reviewPending.id===id)reviewPending=null;resolve(null);},160);
      reviewPending={id:id,done:function(position){clearTimeout(timer);reviewPending=null;resolve(position);}};
      postToFrame('view:hold',{requestId:id});
    });
  }
  function reviewRelease(){
    var later=typeof window.requestAnimationFrame==='function'?window.requestAnimationFrame:function(callback){return setTimeout(callback,16);};
    later(function(){later(function(){postToFrame('view:restore',{requestId:'v'+(++reviewSequence)});requestRepaint();});});
  }
  function reviewChromeInert(on){
    if(on){reviewInerted=[].slice.call(document.querySelectorAll(REVIEW_PRIVATE)).filter(function(node){return !node.hasAttribute('inert');});reviewInerted.forEach(function(node){node.setAttribute('inert','');});return;}
    reviewInerted.forEach(function(node){node.removeAttribute('inert');});reviewInerted=[];
  }
  function reviewApply(next){
    var wasPresent=reviewView==='present';
    if(next!=='review')viewerNavigation.hidePopover?.();
    // A phone can be scrolled down to guidance or recent items. Return the
    // outer workspace to the canvas without changing the frame's own scroll.
    if(next!==reviewView)document.getElementById('vdesk').scrollTop=0;
    reviewView=next;reviewRoot.dataset.viewerView=next;
    reviewNavigationView(next);
    if(reviewExpand)reviewExpand.setAttribute('aria-pressed',next==='expanded'?'true':'false');
    if(reviewCollapse)reviewCollapse.hidden=next!=='expanded';
    if(reviewShowTools)reviewShowTools.hidden=next!=='present';
    if(next==='present'&&!wasPresent)reviewChromeInert(true);else if(next!=='present'&&wasPresent)reviewChromeInert(false);
    if(next!=='expanded'&&reviewZoom!==100)reviewSetZoom(100);
    reviewPaintZoom();paintDeck();paintGuide();scheduleViewportUpdate();
  }
  function reviewChange(next,after){
    if(next===reviewView){if(after)after();return Promise.resolve();}
    return reviewHold().then(function(){
      // A full page can open while the frame is still reporting its position.
      if(next==='expanded' && document.querySelector('#vreader-panel:not([hidden]), #viewer-devices:not([hidden])'))return;
      reviewApply(next);if(after)after();reviewRelease();
    });
  }
  // Listen and Devices are workspace pages. Leave Expanded before moving
  // focus so its toolbar cannot intercept Back or cover the new heading.
  function reviewEnterWorkspace(){
    if(reviewView==='expanded')reviewApply('review');
  }
  function reviewToggleExpand(){
    closeShellMenus();
    if(reviewView==='expanded')reviewChange('review',function(){focusControl(reviewExpand);});
    else if(reviewView==='review')reviewChange('expanded',function(){if(reviewVisible(reviewCollapse))reviewCollapse.focus({preventScroll:true});});
  }
  function reviewPresent(){
    closeShellMenus(true);
    if(reviewView==='present'||reviewTrustedDialogOpen())return;
    var openMode=inspector&&inspector.classList.contains('open')?activeInspector:null;
    reviewSaved={view:reviewView,inspector:openMode,inspectorDocked:!!(openMode&&!inspector.classList.contains('is-sheet')),inspectorFocus:lastInspectorFocus,focus:document.activeElement,pan:reviewStage?reviewStage.scrollLeft:0,zoom:reviewZoom};
    if(commentMode)setCommentMode(false);
    if(openMode)inspectorClosePanel({temporary:true});
    reviewChange('present',function(){if(reviewExit)reviewExit.focus({preventScroll:true});});
  }
  function reviewEndPresent(){
    if(reviewView!=='present')return;
    var saved=reviewSaved||{view:'review',zoom:100,pan:0};reviewSaved=null;
    reviewChange(saved.view==='expanded'?'expanded':'review',function(){
      reviewSetZoom(saved.zoom||100);if(reviewStage)reviewStage.scrollLeft=saved.pan||0;
      if(saved.inspector)inspectorOpen(saved.inspector,saved.inspectorFocus,saved.inspectorDocked);
      var target=saved.focus;
      setTimeout(function(){
        if(target&&target!==document.body&&reviewVisible(target)){target.focus({preventScroll:true});if(document.activeElement===target)return;}
        focusControl(reviewPresentButton);
      },0);
    });
  }

  // Zoom and pan stay inside Expand on narrow screens so landscape content can keep its layout.
  function reviewSetZoom(value){
    reviewZoom=REVIEW_ZOOMS.indexOf(value)>=0?value:100;
    if(reviewStage)reviewStage.style.setProperty('--vzoom',String(reviewZoom/100));
    reviewPaintZoom();requestRepaint();
  }
  function reviewPaintZoom(){
    if(!reviewZoomTools)return;
    reviewZoomTools.hidden=reviewView!=='expanded';
    if(reviewZoomLevel)reviewZoomLevel.textContent=reviewZoom+'%';
    [].slice.call(reviewZoomTools.querySelectorAll('[data-zoom-step]')).forEach(function(button){var step=Number(button.getAttribute('data-zoom-step')),at=REVIEW_ZOOMS.indexOf(reviewZoom);button.disabled=step<0?at<=0:step>0?at>=REVIEW_ZOOMS.length-1:reviewZoom===100;});
  }
  if(reviewZoomTools)reviewZoomTools.addEventListener('click',function(event){var button=event.target.closest('[data-zoom-step]');if(!button)return;var step=Number(button.getAttribute('data-zoom-step')),at=REVIEW_ZOOMS.indexOf(reviewZoom);reviewSetZoom(step===0?100:REVIEW_ZOOMS[Math.max(0,Math.min(REVIEW_ZOOMS.length-1,at+step))]);});

  // Slide decks opt in explicitly. Each frame load gets a new instance value, and only a state
  // reply that echoes it, from that frame, can show host slide controls.
  function deckHello(state,target){
    state.instance=reviewToken();state.ready=false;state.index=0;state.count=0;
    if(target)try{target.postMessage({type:'artifact-deck:hello',version:REVIEW_DECK_VERSION,instance:state.instance},'*');}catch(_){}
  }
  function deckResend(state,target){
    if(!state.instance){deckHello(state,target);return;}
    if(target)try{target.postMessage({type:'artifact-deck:hello',version:REVIEW_DECK_VERSION,instance:state.instance},'*');}catch(_){}
  }
  function deckGo(state,target,index){
    var message=state.ready?deckGoMessage(state.instance,index,state.count):null;
    if(message&&target)try{target.postMessage(message,'*');}catch(_){}
  }
  function paintDeck(){
    reviewRoot.dataset.viewerDeck=deckMain.ready?'1':'0';
    reviewDeckNavs.forEach(function(nav){
      nav.hidden=!deckMain.ready;
      var position=nav.querySelector('#vdeck-position,.vdeck-position');
      if(position)position.textContent='Slide '+(deckMain.index+1)+' / '+Math.max(1,deckMain.count);
      [].slice.call(nav.querySelectorAll('[data-deck-step]')).forEach(function(button){var step=Number(button.getAttribute('data-deck-step'));button.disabled=!deckMain.ready||(step<0?deckMain.index<=0:deckMain.index>=deckMain.count-1);});
    });
  }
  function reviewDeckKey(key){deckGo(deckMain,frame&&frame.contentWindow,reviewDeckTarget(key,deckMain.index,deckMain.count));}
  reviewDeckNavs.forEach(function(nav){nav.addEventListener('click',function(event){var button=event.target.closest('[data-deck-step]');if(!button||button.disabled)return;deckGo(deckMain,frame&&frame.contentWindow,deckMain.index+Number(button.getAttribute('data-deck-step')));});});
  function syncCompareDeck(){if(compareOpen&&deckCompare.ready&&deckMain.ready&&deckCompare.index!==Math.min(deckMain.index,deckCompare.count-1))deckGo(deckCompare,compareFrame.contentWindow,deckMain.index);}
  if(frame)frame.addEventListener('load',function(){deckHello(deckMain,frame.contentWindow);paintDeck();paintGuide();});
  if(frame)deckHello(deckMain,frame.contentWindow);

  // The frame dispatcher calls this after its active-frame source guard.
  function reviewHandleFrame(data){
    var type=data&&data.type;
    if(typeof type!=='string')return false;
    if(type==='view:escape'){
      if(reviewTrustedDialogOpen())return true;
      if(reviewView==='present')reviewEndPresent();
      else if(compareOpen){reviewCompareClose();reviewCompareReturnFocus();}
      else if(reviewCanCollapse())reviewToggleExpand();
      return true;
    }
    if(type==='view:position'){var position=parseViewPosition(data);if(!position)return true;reviewLastPosition=position;reviewRoot.dataset.viewerSection=position.section;if(reviewPending&&reviewPending.id===position.requestId)reviewPending.done(position);return true;}
    if(type.indexOf('artifact-deck:')!==0)return false;
    var parsed=parseDeckMessage(data,deckMain.instance);
    if(!parsed)return true;
    if(parsed.kind==='ready'){deckResend(deckMain,frame&&frame.contentWindow);return true;}
    deckMain.ready=true;deckMain.index=parsed.index;deckMain.count=parsed.count;
    paintDeck();syncCompareDeck();paintGuide();return true;
  }
  // The comparison frame may send only Escape and its own deck handshake.
  window.addEventListener('message',function(event){
    if(!compareFrame||!compareOpen||event.source!==compareFrame.contentWindow)return;
    if(reviewCompareEscape(event,compareFrame.contentWindow,compareOpen,reviewView,reviewTrustedDialogOpen())){
      reviewCompareClose();reviewCompareReturnFocus();return;
    }
    var parsed=parseDeckMessage(event.data,deckCompare.instance);
    if(!parsed)return;
    if(parsed.kind==='ready'){deckResend(deckCompare,compareFrame.contentWindow);return;}
    deckCompare.ready=true;deckCompare.index=parsed.index;deckCompare.count=parsed.count;syncCompareDeck();
  });

  // Compare an earlier revision in a separate sandboxed frame from the authorized history route.
  function compareSource(revision){return '/raw/'+encodeURIComponent(artifactId)+'/rev/'+revision+(isBundle?'/':'')+'?compare=1';}
  var compareRequest=null,compareSequence=0;
  function compareLoadRevisions(){
    if(compareRevisions)return Promise.resolve(compareRevisions);
    if(compareRequest)return compareRequest;
    var request=fetch('/'+artifactId+'/history',{headers:{accept:'application/json'}}).then(function(response){return response.json().then(function(body){if(!response.ok)throw new Error(body&&body.error||'Could not load versions.');return body;});}).then(function(body){
      compareRevisions=(Array.isArray(body.revisions)?body.revisions:[]).filter(function(row){return row&&Number.isInteger(row.revision)&&row.revision>0&&row.revision!==reviewRevision;});
      return compareRevisions;
    });
    compareRequest=request;
    // A failure leaves no cache and no pending request, so the next choice retries.
    var forget=function(){if(compareRequest===request)compareRequest=null;};
    request.then(forget,forget);
    return request;
  }
  function compareShow(revision){
    var source=compareSource(revision);
    if(compareFrame.getAttribute('src')!==source){deckCompare.ready=false;deckCompare.instance='';compareFrame.src=source;}
    compareStatus.textContent='v'+revision+' is on the left. Drag the divider to compare with the current version.';
    paintGuide();
  }
  function compareSetReveal(value){
    compareReveal.value=value;
    var cut=compareReveal.value;
    compareLayer.style.setProperty('--vcut',cut+'%');
    compareReveal.setAttribute('aria-valuetext','Earlier version covers '+cut+'%');
  }
  var compareReturnFocus=null,compareReturnInspector=false,compareReturnInspectorMode=null,compareReturnInspectorThread=null,compareReturnInspectorSource=null,compareReturnDocked=false;
  function compareResetReturn(){
    compareReturnFocus=null;compareReturnInspector=false;compareReturnInspectorMode=null;compareReturnInspectorThread=null;compareReturnInspectorSource=null;compareReturnDocked=false;
  }
  function reviewCompareOpen(source,initialRevision){
    if(!compareFrame)return;
    // Only the last choice may act on the answer; an earlier choice's continuation must not
    // close the inspector or announce a failure that a newer choice has already superseded.
    var sequence=++compareSequence;
    compareReturnFocus=source||document.activeElement;
    compareReturnInspector=!!(inspector&&inspector.classList.contains('open')&&(activeInspector==='history'||activeInspector==='feedback'));
    compareReturnInspectorMode=compareReturnInspector?activeInspector:null;
    compareReturnInspectorThread=compareReturnInspectorMode==='feedback'?source?.closest?.('.vfb-thread')?.dataset.threadId:null;
    compareReturnInspectorSource=compareReturnInspector?lastInspectorFocus:null;
    compareReturnDocked=compareReturnInspector&&!inspector.classList.contains('is-sheet');
    closeShellMenus();
    compareLoadRevisions().then(function(rows){
      if(sequence!==compareSequence)return;
      if(!rows.length){announce('No earlier versions yet. Each update adds one.',false);compareResetReturn();return;}
      if(compareReturnInspector){
        if(activeInspector!==compareReturnInspectorMode||!inspector.classList.contains('open')){compareResetReturn();return;}
        inspectorClosePanel({temporary:true});
      }
      compareSelect.textContent='';
      rows.forEach(function(row){var option=document.createElement('option');option.value=String(row.revision);option.textContent='v'+row.revision+(row.title?' · '+row.title:'');compareSelect.appendChild(option);});
      if(initialRevision&&rows.some(function(row){return row.revision===Number(initialRevision);}))compareSelect.value=String(initialRevision);
      compareOpen=true;reviewRoot.dataset.viewerCompare='1';compareBar.hidden=false;compareLayer.hidden=false;
      compareSetReveal(compareReveal.value);compareShow(Number(compareSelect.value));
      compareReveal.focus({preventScroll:true});
    }).catch(function(error){
      if(sequence!==compareSequence)return;
      announce(error.message||'Could not load versions.',true);
      if(compareReturnFocus&&compareReturnFocus.focus)compareReturnFocus.focus();
      compareResetReturn();
    });
  }
  function reviewCompareClose(){
    if(!compareOpen)return;
    compareOpen=false;delete reviewRoot.dataset.viewerCompare;compareBar.hidden=true;compareLayer.hidden=true;
    deckCompare.ready=false;deckCompare.instance='';compareFrame.removeAttribute('src');compareFrame.src='about:blank';
    var current=new URL(location.href);if(current.searchParams.has('compare')){current.searchParams.delete('compare');history.replaceState(history.state,'',current);}
    paintGuide();
  }
  if(compareFrame)compareFrame.addEventListener('load',function(){if(!compareOpen||compareFrame.getAttribute('src')==='about:blank')return;deckHello(deckCompare,compareFrame.contentWindow);});
  if(compareSelect)compareSelect.addEventListener('change',function(){compareShow(Number(compareSelect.value));});
  if(compareReveal)compareReveal.addEventListener('input',function(){compareSetReveal(compareReveal.value);});
  compareBar?.querySelectorAll('[data-compare-snap]').forEach(function(button){
    button.addEventListener('click',function(){
      compareSetReveal(button.dataset.compareSnap);
      compareReveal.focus({preventScroll:true});
    });
  });
  // Capture keeps the drag in the shell even when the pointer crosses either iframe.
  var compareDivider=compareLayer?.querySelector('.vcompare-divider');
  compareDivider?.addEventListener('pointerdown',function(event){
    if(!event.isPrimary||event.button!==0)return;
    event.preventDefault();
    compareDivider.setPointerCapture(event.pointerId);
    compareReveal.focus({preventScroll:true});
  });
  compareDivider?.addEventListener('pointermove',function(event){
    if(!compareOpen||!event.isPrimary||!compareDivider.hasPointerCapture(event.pointerId))return;
    var bounds=compareLayer.getBoundingClientRect();
    if(bounds.width)compareSetReveal(100*(event.clientX-bounds.left)/bounds.width);
  });
  function reviewCompareReturnFocus(){
    var target=compareReturnFocus,returnMode=compareReturnInspectorMode,returnThread=compareReturnInspectorThread;
    if(compareReturnInspector){
      inspectorOpen(returnMode||'history',compareReturnInspectorSource,compareReturnDocked);
      if(returnMode==='feedback'&&returnThread)inspectorContent.openFeedbackThread(returnThread);
      setTimeout(function(){if(activeInspector===returnMode&&reviewVisible(target))target.focus({preventScroll:true});},0);
    }else if(reviewVisible(target))target.focus({preventScroll:true});
    else focusControl(reviewPresentButton);
    compareResetReturn();
  }
  if(compareClose)compareClose.addEventListener('click',function(){reviewCompareClose();reviewCompareReturnFocus();});
  document.addEventListener('keydown',function(event){if(event.key==='Escape'&&compareOpen&&!event.defaultPrevented&&event.target&&event.target.closest&&event.target.closest('#vcompare-bar')){event.preventDefault();reviewCompareClose();reviewCompareReturnFocus();}});

  // Contextual guidance follows the review state. Dismissing it is a per-browser convenience.
  var REVIEW_GUIDE_KEY='artifact-mcp:review-guidance';
  function reviewOpenCount(){return parseInt((fbCounts[0]||{}).textContent,10)||0;}
  function guideNote(){
    return inspectorContent?.feedbackRows?.find(row =>
      !row.resolved_at && inspectorContent.feedbackItems[row.id] &&
      inspectorContent.feedbackThreads[row.parent_id || row.id]);
  }
  function reviewGuideState(){
    if(commentMode)return {title:'Point to the detail',copy:'Select a passage or an area in the artifact. Your note stays with that spot, and you can read it before posting.',actions:[['cancel-pin','Cancel']]};
    if(compareOpen)return {title:'What changed?',copy:'Move the reveal control to compare '+(compareSelect&&compareSelect.value?'v'+compareSelect.value:'an earlier version')+' with v'+reviewRevision+'. Nothing is restored.',actions:[['compare-close','Back to current'],['history','History']]};
    var open=reviewOpenCount();
    if(open>0){var note=guideNote();if(note)return {title:inspectorContent.authorLabel(note)+' left a note',copy:String(note.body||'').slice(0,240),actions:[['reply','Reply'],['feedback','All feedback']]};return {title:open+(open===1?' open note':' open notes'),copy:'Read the notes, reply in each thread, and resolve a note when its change is made.',actions:[['feedback','Open feedback'],['pin','Pin a note']]};}
    if(deckMain.ready)return {title:'Slide '+(deckMain.index+1)+' of '+deckMain.count,copy:'Notes pin to the slide you are on. Present shows the slides and slide controls only.',actions:[['present','Present'],['pin','Pin a note']]};
    return {title:'Review this artifact',copy:'Pin a note to any passage, leave general feedback, or share it when you are ready.',actions:[['pin','Pin a note'],reviewRevision>1?['compare','Compare versions']:['share','Review access']]};
  }
  function paintGuide(){
    if(!reviewGuide||reviewGuide.hidden)return;
    var state=reviewGuideState();
    if(reviewGuideTitle.textContent!==state.title)reviewGuideTitle.textContent=state.title;
    if(reviewGuideCopy.textContent!==state.copy)reviewGuideCopy.textContent=state.copy;
    var signature=state.actions.map(function(action){return action.join(':');}).join('|');
    if(reviewGuideActions.getAttribute('data-actions')===signature)return;
    reviewGuideActions.setAttribute('data-actions',signature);reviewGuideActions.textContent='';
    state.actions.forEach(function(action,index){var button=document.createElement('button');button.type='button';button.className=index?'vtool':'vtool vguide-primary';button.setAttribute('data-guide-action',action[0]);button.textContent=action[1];reviewGuideActions.appendChild(button);});
  }
  try{if(localStorage.getItem(REVIEW_GUIDE_KEY)==='dismissed'&&reviewGuide)reviewGuide.hidden=true;}catch(_){}
  if(reviewGuideDismiss)reviewGuideDismiss.addEventListener('click',function(){
    reviewGuide.hidden=true;
    try{localStorage.setItem(REVIEW_GUIDE_KEY,'dismissed');}catch(_){}
    // Favorite moves to the toolbar outside mobile Studio.
    Array.from(document.querySelectorAll('.vstory-actions button:enabled')).find(reviewVisible)?.focus();
  });
  if(reviewGuideActions)reviewGuideActions.addEventListener('click',function(event){
    var button=event.target.closest('[data-guide-action]');if(!button)return;
    var action=button.getAttribute('data-guide-action');
    if(action==='pin'){if(commentToggle)commentToggle.click();}
    else if(action==='cancel-pin'){setCommentMode(false);}
    else if(action==='feedback'||action==='history'||action==='share'){inspectorOpen(action,button);}
    else if(action==='reply'){
      const note = guideNote();
      if (note) {
        const threadId = note.parent_id || note.id;
        inspectorOpen('feedback',button);
        inspectorContent.openFeedbackThread(threadId,true);
      }
    }
    else if(action==='compare'){reviewCompareOpen(button);}
    else if(action==='compare-close'){reviewCompareClose();reviewCompareReturnFocus();}
    else if(action==='present'){reviewPresent();}
    paintGuide();
  });
  if(typeof MutationObserver==='function'){
    var reviewObserver=new MutationObserver(function(){paintGuide();});
    if(commentToggle)reviewObserver.observe(commentToggle,{attributes:true,attributeFilter:['aria-pressed']});
    if(fbCounts[0])reviewObserver.observe(fbCounts[0],{childList:true,characterData:true,subtree:true});
  }

  // Studio lists the organization's recent artifacts from the same authorized library API.
  var recentError=document.getElementById('vrecent-error'),recentRetryTimer;
  recentError?.querySelector('button').addEventListener('click',function(){reviewLoadRecent();});
  // Six artifacts at a time. The page is kept while it holds the open artifact, so opening one
  // of its artifacts returns to the same place; any other artifact starts from the newest.
  var RECENT_SIZE=6,RECENT_LIMIT=200,recentRows=[],recentPage=0,recentPager=document.getElementById('vrecent-pager'),recentPageKey='artifact-recent-page:'+reviewOrg;
  function recentStartPage(){
    if(viewerSet)return Math.floor(viewerSet.index/RECENT_SIZE);
    var page=0;
    try{page=Number(sessionStorage.getItem(recentPageKey))||0;}catch(_){}
    var index=recentRows.findIndex(function(row){return row.id===artifactId;});
    return index>=0&&Math.floor(index/RECENT_SIZE)===page?page:0;
  }
  function reviewPaintRecent(){
    var start=recentPage*RECENT_SIZE,rows=recentRows.slice(start,start+RECENT_SIZE);
    reviewRecentList.textContent='';
    rows.forEach(function(row){
      var item=document.createElement('li'),link=document.createElement('a'),image=document.createElement('img'),label=document.createElement('span'),kind=document.createElement('small');
      link.href='/'+encodeURIComponent(row.id);
      if(row.id===artifactId&&!historicalView){
        link.setAttribute('aria-current','page');
        link.addEventListener('click',function(event){
          if(!event.ctrlKey&&!event.metaKey&&!event.shiftKey&&!event.altKey&&event.button===0)event.preventDefault();
        });
      }
      image.src=/^\/thumbnails\//.test(row.thumbnail||'')?row.thumbnail:'/thumbnails/'+encodeURIComponent(row.id)+'?v='+encodeURIComponent(row.content_digest||'')+'&view=gallery720';image.alt='';image.loading='lazy';image.decoding='async';image.addEventListener('error',function(){image.hidden=true;});
      label.textContent=String(row.title||'Untitled artifact');kind.textContent=String(row.category||'');
      link.appendChild(image);link.appendChild(label);if(row.category)label.appendChild(kind);item.appendChild(link);reviewRecentList.appendChild(item);
    });
    if(!recentPager)return;
    recentPager.hidden=recentRows.length<=RECENT_SIZE;
    recentPager.querySelector('[role=status]').textContent=(start+1)+'–'+(start+rows.length)+' of '+recentRows.length+(!viewerSet&&recentRows.length===RECENT_LIMIT?'+':'');
    recentPager.querySelector('[data-recent-step="-1"]').disabled=recentPage===0;
    recentPager.querySelector('[data-recent-step="1"]').disabled=start+RECENT_SIZE>=recentRows.length;
  }
  recentPager?.addEventListener('click',function(event){
    var button=event.target.closest('[data-recent-step]');
    if(!button)return;
    recentPage+=Number(button.dataset.recentStep);
    try{sessionStorage.setItem(recentPageKey,String(recentPage));}catch(_){}
    reviewPaintRecent();
    // A disabled button drops keyboard focus; hand it to the other arrow.
    if(button.disabled)recentPager.querySelector('button:enabled').focus();
  });
  function reviewLoadRecent(retry=true){
    if(reviewRecentLoaded||!reviewRecent||reviewCompact.matches)return;
    if(viewerSet){
      reviewRecentLoaded=true;recentRows=viewerSet.items;recentPage=recentStartPage();
      document.getElementById('vrecent-title').textContent=viewerSet.label;
      reviewPaintRecent();reviewRecent.removeAttribute('data-loading');reviewRecent.hidden=false;
      return;
    }
    clearTimeout(recentRetryTimer);
    reviewRecentLoaded=true;
    var delay=0;
    if(recentError)recentError.hidden=true;
    reviewRecent.setAttribute('data-loading','');
    reviewRecent.hidden=false;
    fetch('/api/library?view=gallery720',{headers:{accept:'application/json'}}).then(function(response){
      if(!response.ok){
        if(retry)delay=viewerRetryDelay(response);
        throw new Error('library');
      }
      return response.json();
    }).then(function(body){
      var orgs=Array.isArray(body&&body.orgs)?body.orgs:[];
      var section=orgs.find(function(row){return row&&row.org===reviewOrg;}),rows=section&&Array.isArray(section.artifacts)?section.artifacts:[];
      recentRows=rows.filter(function(row){return row&&typeof row.id==='string'&&row.id;});
      recentPage=recentStartPage();
      reviewPaintRecent();
      reviewRecent.hidden=!recentRows.length;
    }).catch(function(){
      reviewRecentLoaded=false;
      recentError.querySelector('[role=status]').textContent=delay
        ? 'Recent artifacts are temporarily unavailable. Retrying shortly.'
        : 'Could not load recent artifacts.';
      recentError.hidden=false;
      if(delay)recentRetryTimer=setTimeout(function(){reviewLoadRecent(false);},delay);
    }).finally(function(){
      reviewRecent.removeAttribute('data-loading');
    });
  }
  reviewLoadRecent();

  // Small screens give the artifact the whole page under one bar. The same controls move
  // between the bar and the More sheet, so their state, ids and listeners have one owner.
  function reviewPlaceControls(){
    var compact=reviewCompact.matches,phone=reviewPhone.matches,focused=document.activeElement;
    REVIEW_PLACES.forEach(function(row){
      var sheet=document.getElementById(row.sheet),inSheet=row.phone?phone:compact;
      row.nodes.forEach(function(node,index){
        if(inSheet)sheet.append(node);
        else if(sheet.contains(node))row.homes[index].after(node);
      });
    });
    if(reviewExpand)reviewExpand.querySelector('span').textContent=compact?'Zoom':'Expand';
    if(focused!==document.activeElement&&!moreToggle.closest('dialog[open]'))focusControl(focused);
    reviewLoadRecent();
  }
  var REVIEW_PLACES=[
    {sheet:'vsheet-quick',phone:true,select:'.vreview-tools .vreact.fav,#vcomment-toggle,#vshare-toggle,#vpresent'},
    {sheet:'vsheet-browse',select:'.vwork-nav,.vwork-name'},
    {sheet:'vsheet-controls',select:'#vpush-toggle,#vexpand'},
  ].map(function(row){
    row.nodes=[].slice.call(document.querySelectorAll(row.select));
    // An empty comment marks the place in the toolbar that each control returns to.
    row.homes=row.nodes.map(function(node){var home=document.createComment('');node.before(home);return home;});
    return row;
  });
  [reviewCompact,reviewPhone].forEach(function(query){query.addEventListener('change',reviewPlaceControls);});
  reviewPlaceControls();

  // Filing, visibility and organization moves use the same routes as the library.
  function reviewDialogOpen(title,trigger){
    if(!reviewDialog)return false;
    closeShellMenus();reviewDialogReturn=trigger&&trigger.closest&&trigger.closest('#vmore-dialog')?moreToggle:trigger;
    reviewDialogTitle.textContent=title;reviewDialogBody.textContent='';reviewDialogStatus.textContent='';reviewDialogStatus.classList.remove('error');
    if(!reviewDialog.open)reviewDialog.showModal();return true;
  }
  function reviewDialogMessage(text,bad){reviewDialogStatus.textContent=text||'';reviewDialogStatus.classList.toggle('error',!!bad);}
  if(reviewDialog)reviewDialog.addEventListener('close',function(){var target=reviewDialogReturn;reviewDialogReturn=null;if(reviewVisible(target))target.focus({preventScroll:true});});
  function reviewFolders(trigger){
    if(!reviewDialogOpen('Organize',trigger))return;
    var note=document.createElement('p');note.className='vreview-dialog-note';note.textContent='Loading folders in '+reviewOrg+'…';reviewDialogBody.appendChild(note);
    reviewFolderRows().then(function(rows){
      function renderPicker(){
        reviewDialogBody.textContent='';
        var intro=document.createElement('p');intro.className='vreview-dialog-note';intro.textContent=rows.length?'Filing keeps this artifact, its link and its permissions in place.':'No folders in '+reviewOrg+' yet. Create one here to file this artifact.';reviewDialogBody.appendChild(intro);
        var list=document.createElement('div');list.className='vreview-folders';reviewDialogBody.appendChild(list);
        rows.forEach(function(row){
          var label=document.createElement('label'),input=document.createElement('input'),name=document.createElement('span');
          input.type='checkbox';input.checked=filedHere(row);input.disabled=row.editable===false;input.setAttribute('data-folder-id',row.id);
          name.textContent=String(row.name||'Untitled folder');label.appendChild(input);label.appendChild(name);list.appendChild(label);
          input.addEventListener('change',function(){
            var checked=input.checked;input.disabled=true;reviewDialogMessage('Saving…');
            reviewJson('/collections/'+encodeURIComponent(row.id)+'/memberships?org='+encodeURIComponent(row.org||reviewOrg),{method:checked?'POST':'DELETE',body:JSON.stringify({artifactIds:[artifactId]})})
              .then(function(){refreshViewerLibrary();reviewDialogMessage((checked?'Added to ':'Removed from ')+name.textContent+'.');})
              .catch(function(error){input.checked=!checked;reviewDialogMessage(error.message||'Could not update the folder.',true);})
              .finally(function(){input.disabled=false;});
          });
        });
        var actions=document.createElement('div');actions.className='vreview-dialog-actions';
        var create=document.createElement('button');create.type='button';create.className='vtool';create.textContent='New folder';
        var done=document.createElement('button');done.type='button';done.className='vtool vguide-primary';done.textContent='Done';
        create.addEventListener('click',showCreate);done.addEventListener('click',function(){reviewDialog.close('done');});
        actions.appendChild(create);actions.appendChild(done);reviewDialogBody.appendChild(actions);create.focus();
      }
      function showCreate(){
        reviewDialogBody.textContent='';
        var intro=document.createElement('p');intro.className='vreview-dialog-note';intro.textContent='Create a folder in '+reviewOrg+' and add this artifact to it.';reviewDialogBody.appendChild(intro);
        var form=document.createElement('div');form.className='vreview-folder-create';
        var label=document.createElement('label'),input=document.createElement('input'),actions=document.createElement('div'),cancel=document.createElement('button'),create=document.createElement('button');
        label.textContent='Folder name';input.type='text';input.name='name';input.maxLength=80;input.required=true;input.autocomplete='off';input.placeholder='e.g. Interface experiments';label.appendChild(input);
        actions.className='vreview-dialog-actions';cancel.type='button';cancel.className='vtool';cancel.textContent='Cancel';create.type='button';create.className='vtool vguide-primary';create.textContent='Create & file';actions.appendChild(cancel);actions.appendChild(create);form.appendChild(label);form.appendChild(actions);reviewDialogBody.appendChild(form);
        cancel.addEventListener('click',renderPicker);
        function saveFolder(){var name=input.value.trim();if(!name){input.focus();return;}create.disabled=true;reviewDialogMessage('Creating folder…');
          reviewJson('/collections',{method:'POST',body:JSON.stringify({org:reviewOrg,name:name,artifactIds:[artifactId]})})
            .then(function(){return reviewFolderRows();})
            .then(function(result){rows=result;refreshViewerLibrary();reviewDialogMessage('Folder created and artifact filed.');renderPicker();})
            .catch(function(error){create.disabled=false;reviewDialogMessage(error.message||'Could not create folder.',true);});
        }
        create.addEventListener('click',saveFolder);input.addEventListener('keydown',function(event){if(event.key==='Enter'){event.preventDefault();saveFolder();}});input.focus();
      }
      renderPicker();
    }).catch(function(error){reviewDialogBody.textContent='';reviewDialogMessage(error.message||'Could not load folders.',true);});
  }
  function reviewVisibility(button){
    var nextHidden=button.getAttribute('data-hidden')!=='1';
    function save(){button.disabled=true;reviewJson('/'+artifactId+'/visibility',{method:'POST',body:JSON.stringify({hidden:nextHidden})}).then(function(body){
      var hidden=!!body.hidden;button.setAttribute('data-hidden',hidden?'1':'0');button.querySelector('span').textContent=hidden?'Unhide':'Hide';
      if(hidden)location.href='/?view=hidden';else {refreshViewerLibrary();announce('Artifact shown in Gallery',false);}
    }).catch(function(error){announce(error.message||'Could not change visibility',true);}).finally(function(){button.disabled=false;});}
    if(!nextHidden){save();return;}
    if(!reviewDialogOpen('Hide artifact?',button))return;
    var copy=document.createElement('p');copy.className='vreview-dialog-note';copy.textContent='It stays accessible from Hidden. Existing public links keep working.';reviewDialogBody.appendChild(copy);
    var actions=document.createElement('div');actions.className='vreview-dialog-actions';var cancel=document.createElement('button'),confirm=document.createElement('button');
    cancel.type='button';cancel.className='vtool';cancel.textContent='Cancel';confirm.type='button';confirm.className='vtool vguide-primary';confirm.textContent='Hide artifact';
    cancel.addEventListener('click',function(){reviewDialog.close('cancel');});confirm.addEventListener('click',function(){reviewDialog.close('confirm');save();});actions.appendChild(cancel);actions.appendChild(confirm);reviewDialogBody.appendChild(actions);cancel.focus();
  }
  function reviewArchive(button){
    var notice=document.getElementById('varchived'),archived=notice.hidden;
    // Restore removes the notice that holds its button, so keyboard focus needs another place.
    var refocus=notice.contains(button)&&document.activeElement===button;
    button.disabled=true;
    reviewJson('/api/archive',{method:'POST',body:JSON.stringify({artifactIds:[artifactId],action:archived?'archive':'keep'})}).then(function(){
      notice.hidden=!archived;
      document.getElementById('varchive-label').textContent=archived?'Restore from archive':'Archive';
      if(refocus)moreToggle.focus();else closeShellMenus();
      refreshViewerLibrary();announce(archived?'Artifact archived':'Artifact back in the library',false);
    }).catch(function(error){announce(error.message||'Could not change the archive',true);}).finally(function(){button.disabled=false;});
  }
  function reviewMove(trigger){
    if(!reviewDialogOpen('Move to organization',trigger))return;
    var warning=document.createElement('p');warning.className='vreview-dialog-note';warning.textContent='Moving clears the publishing key, removes folder memberships and revokes active public links.';reviewDialogBody.appendChild(warning);
    reviewJson('/api/library').then(function(body){
      var orgs=(Array.isArray(body.orgs)?body.orgs:[]).map(function(row){return row&&row.org;}).filter(function(org){return typeof org==='string'&&org&&org!==reviewOrg;});
      if(!orgs.length){reviewDialogMessage('No other organization is available.');return;}
      var label=document.createElement('label'),select=document.createElement('select'),move=document.createElement('button'),category=document.getElementById('vcat');
      label.className='vreview-field';label.textContent='Destination organization';orgs.forEach(function(org){select.appendChild(new Option(org,org));});label.appendChild(select);
      move.type='button';move.className='vtool vguide-primary';move.textContent='Move artifact';reviewDialogBody.appendChild(label);reviewDialogBody.appendChild(move);select.focus();
      move.addEventListener('click',function(){move.disabled=true;reviewDialogMessage('Moving…');reviewJson('/'+artifactId+'/move',{method:'POST',body:JSON.stringify({org:select.value,category:category?category.value:''})}).then(function(){location.href=reviewRoot.dataset.workspaceLayout==='studio'?'/':'/?browse=1';}).catch(function(error){move.disabled=false;reviewDialogMessage(error.message||'Could not move the artifact.',true);});});
    }).catch(function(error){reviewDialogMessage(error.message||'Could not load organizations.',true);});
  }
  [].slice.call(document.querySelectorAll('[data-review-action]')).forEach(function(button){
    button.addEventListener('click',function(){
      var action=button.getAttribute('data-review-action');
      if(action==='compare'){closeShellMenus();reviewCompareOpen(moreToggle);}
      else if(action==='folders')reviewFolders(button);
      else if(action==='visibility')reviewVisibility(button);
      else if(action==='archive')reviewArchive(button);
      else if(action==='move')reviewMove(button);
    });
  });

  if(reviewExpand)reviewExpand.addEventListener('click',reviewToggleExpand);
  if(reviewCollapse)reviewCollapse.addEventListener('click',reviewToggleExpand);
  if(reviewPresentButton)reviewPresentButton.addEventListener('click',reviewPresent);
  if(reviewExit)reviewExit.addEventListener('click',reviewEndPresent);
  // Present owns Escape unless a trusted dialog is open; that dialog closes first.
  document.addEventListener('keydown',function(event){
    if(event.key!=='Escape'||reviewView!=='present'||reviewTrustedDialogOpen())return;
    event.preventDefault();event.stopImmediatePropagation();reviewEndPresent();
  },true);
  document.addEventListener('keydown',function(event){
    if(event.key!=='Escape'||event.defaultPrevented||!reviewCanCollapse())return;
    event.preventDefault();reviewToggleExpand();
  });
  if(reviewView==='expanded')reviewApply(reviewView);
  else {paintDeck();paintGuide();reviewPaintZoom();}
  if(window.__artifactMcpTestHooks){window.__artifactMcpTestHooks.reviewState=function(){return {view:reviewView,zoom:reviewZoom,deck:{ready:deckMain.ready,index:deckMain.index,count:deckMain.count},compare:{open:compareOpen,ready:deckCompare.ready,index:deckCompare.index,count:deckCompare.count},position:reviewLastPosition};};}
