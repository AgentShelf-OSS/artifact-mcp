  // Shared by the viewer and the Library's native dialog. Capture this instance's
  // controls before any async work so late responses cannot update a different card.
  function mountInspectorContent(shellConfig,options){
  // The server stores UTC without a zone, which Date.parse would read as local time.
  function serverTime(value){var text=String(value||'').replace(' ','T');return Date.parse(/(?:[zZ]|[+-]\d{2}:?\d{2})$/.test(text)?text:text+'Z');}
  const {announce,composer,composerBody,composerStatus}=options;
  const configLiteral=name=>JSON.parse(shellConfig[name]);
  const artifactId=configLiteral('artifactId'),isBundle=shellConfig.isBundle==='1';
  const reviewOrg=shellConfig.org;
  const inspectorTitle=document.getElementById('inspector-title');
  var R={favorite:Number(shellConfig.favorite)||0,vote:Number(shellConfig.vote)||0};
  var buttons=[].slice.call(document.querySelectorAll('.vreact'));
  function paintR(){
    buttons.filter(button=>button.matches('.vreact.fav')).forEach(function(f){f.setAttribute('aria-pressed',R.favorite?'true':'false');f.setAttribute('aria-label',R.favorite?'Remove from favorites':'Save to favorites');});
    buttons.filter(button=>button.matches('.vreact.up')).forEach(function(u){u.setAttribute(u.hasAttribute('aria-pressed')?'aria-pressed':'aria-checked',R.vote>0?'true':'false');});
    buttons.filter(button=>button.matches('.vreact.down')).forEach(function(d){d.setAttribute(d.hasAttribute('aria-pressed')?'aria-pressed':'aria-checked',R.vote<0?'true':'false');});
  }
  buttons.forEach(function(b){
    b.addEventListener('click',function(){
      var act=b.dataset.act,body={};
      if(act==='fav')body.favorite=R.favorite?0:1;
      else if(act==='up')body.vote=R.vote>0?0:1;
      else body.vote=R.vote<0?0:-1;
      buttons.forEach(function(x){x.disabled=true;});
      fetch('/'+artifactId+'/react',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(body)})
        .then(function(r){return r.json().then(function(d){if(!r.ok)throw new Error(d.error||'Request failed');return d;});})
        .then(function(d){
          if(d&&typeof d.favorite!=='undefined'){R.favorite=d.favorite;R.vote=d.vote;paintR();options.onReaction(d);announce(act==='fav'?(R.favorite?'Saved to favorites':'Removed from favorites'):'Feedback saved',false);}
        })
        .catch(function(){announce('Could not save feedback',true);})
        .finally(function(){buttons.forEach(function(x){x.disabled=false;});});
    });
  });

  function fesc(s){return String(s==null?'':s).replace(/[&<>"']/g,function(c){return {'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c];});}
  var viewerEmail=configLiteral('viewerEmail'),viewerIsAdmin=shellConfig.viewerIsAdmin==='1';
  var fbList=document.getElementById('vfb-list'),fbForm=document.getElementById('vfb-form'),fbBody=document.getElementById('vfb-body'),fbHint=document.getElementById('vfb-hint'),fbCounts=[].slice.call(document.querySelectorAll('.vfb-count'));
  var fbListActions=document.getElementById('vfb-list-actions'),fbListView=document.getElementById('vfb-list-view'),fbThreadBack=document.getElementById('vfb-back-to-list'),fbThreadNav=document.getElementById('vfb-thread-navigation'),fbComposeView=document.getElementById('vfb-compose-view'),fbComposeOpen=document.getElementById('vfb-compose-open'),fbPinOpen=document.getElementById('vfb-pin-open'),fbSelectedTrigger=null;
  function resetFeedbackView(){
    if(!fbList)return;
    fbList.dataset.view='list';delete fbList.dataset.selectedThread;if(fbListView)fbListView.classList.remove('thread-selected');
    [].slice.call(fbList.querySelectorAll('.vfb-thread')).forEach(function(thread){thread.hidden=false;});
    fbList.hidden=false;if(fbListActions)fbListActions.hidden=false;if(fbThreadNav)fbThreadNav.hidden=true;if(fbComposeView)fbComposeView.hidden=true;
    if(inspectorTitle)inspectorTitle.textContent=configLiteral('title')+' feedback';
  }
  function openFeedbackThread(id,focusReply){
    if(!fbList)return;
    var thread=feedbackThreads[String(id)];if(!thread)return;
    fbSelectedTrigger=thread.querySelector('[data-feedback-thread-open]');
    fbList.dataset.view='thread';fbList.dataset.selectedThread=String(id);fbList.hidden=false;if(fbListView)fbListView.classList.add('thread-selected');
    [].slice.call(fbList.querySelectorAll('.vfb-thread')).forEach(function(row){row.hidden=row!==thread;});
    if(fbListActions)fbListActions.hidden=true;if(fbThreadNav)fbThreadNav.hidden=false;if(fbComposeView)fbComposeView.hidden=true;
    if(inspectorTitle)inspectorTitle.textContent='Feedback thread';
    var item=feedbackItems[String(id)]||thread.querySelector('.vfb-item[data-id]');
    var row=focusReply&&feedbackRows.find(function(entry){return String(entry.id)===String(id);});
    var reply=row&&!row.resolved_at&&thread.querySelector('.vfb-reply-form textarea');
    if(reply){reply.focus();return;}
    if(item){item.tabIndex=-1;item.focus({preventScroll:true});}
  }
  function composeFeedback(){
    if(!fbList)return;
    fbList.hidden=true;if(fbListActions)fbListActions.hidden=true;if(fbThreadNav)fbThreadNav.hidden=true;if(fbComposeView)fbComposeView.hidden=false;if(fbListView)fbListView.classList.remove('thread-selected');
    if(inspectorTitle)inspectorTitle.textContent='General feedback';
    if(fbBody)setTimeout(function(){fbBody.focus();},0);
  }
  if(fbList&&fbList.dataset.view!=='list')resetFeedbackView();
  if(fbThreadBack)fbThreadBack.addEventListener('click',function(){resetFeedbackView();if(fbSelectedTrigger?.isConnected)fbSelectedTrigger.focus();else if(fbComposeOpen)fbComposeOpen.focus();});
  document.getElementById('vfb-compose-back')?.addEventListener('click',function(){resetFeedbackView();if(fbComposeOpen)fbComposeOpen.focus();});
  if(fbComposeOpen)fbComposeOpen.addEventListener('click',composeFeedback);
  if(fbPinOpen)fbPinOpen.addEventListener('click',options.onPin);
  if(fbList)fbList.addEventListener('click',function(event){var trigger=event.target.closest('[data-feedback-thread-open]');if(trigger){event.preventDefault();openFeedbackThread(trigger.getAttribute('data-feedback-thread-open'),true);}var compare=event.target.closest('[data-feedback-compare]');if(compare)options.onCompare?.(compare,Number(compare.getAttribute('data-feedback-compare')));});
  function discordAuthor(row){return row&&(row.author_source==='discord'||row.author&&row.author.source==='discord');}
  function authorLabel(row){return discordAuthor(row)?String(row.external_author_display||row.author&&row.author.external_author_display||'Discord user')+' · Discord':row.viewer_email;}
  function canManage(row){return !!row&&(viewerIsAdmin||(!discordAuthor(row)&&row.viewer_email===viewerEmail));}
  function itemHtml(row,justNow){var resolved=!!row.resolved_at,anchored=row.anchor_x!=null&&row.anchor_y!=null,box=row.anchor_w!=null&&row.anchor_h!=null,manage=canManage(row);return '<div class="vfb-item '+(resolved?'resolved':'')+'" data-id="'+fesc(row.id)+'"><div class="vfb-m"><span>'+fesc(authorLabel(row))+'</span><span>'+fesc(justNow?'Just now':'')+(resolved?' &middot; <span class="vfb-res">Resolved</span>':'')+'</span></div><div class="vfb-b">'+fesc(row.body)+'</div>'+(anchored?'<span class="vfb-anchor-state">'+(box?'Pinned section':'Pinned comment')+'</span><button class="vfb-copy-prompt" type="button" data-copy-prompt="'+fesc(row.id)+'">Copy prompt</button>':'')+(manage?'<div class="vfb-manage"><button class="vfb-delete" type="button" data-feedback-action="delete">Delete</button>'+(resolved?'':'<button class="vfb-resolve" type="button" data-feedback-action="resolve">Resolve</button>')+'</div>':'')+'</div>';}
  function replyFormHtml(parentId){var row=feedbackRows.find(function(item){return String(item.id)===String(parentId);}),revision=Number(row&&row.artifact_revision)||Number(shellConfig.revision)||1,current=Number(shellConfig.revision)||1;return '<form class="vfb-reply-form" data-parent-id="'+fesc(parentId)+'"><textarea maxlength="4000" aria-label="Reply to feedback" placeholder="Reply to this thread…"></textarea><span class="vfb-reply-hint" role="status" aria-live="polite"></span><div class="vfb-reply-actions"><button type="submit">Reply</button>'+(canManage(row)&&!row.resolved_at?'<button type="submit" data-reply-resolve>Reply &amp; resolve</button>':'')+(revision<current?'<button type="button" data-feedback-compare="'+revision+'">Compare revisions</button>':'')+'</div></form>';}

  var feedbackRows=JSON.parse(configLiteral('feedback')),feedbackItems={},feedbackThreads={};
  [].slice.call(fbList.querySelectorAll('.vfb-item[data-id]')).forEach(function(item){feedbackItems[item.getAttribute('data-id')]=item;});
  [].slice.call(fbList.querySelectorAll('.vfb-thread[data-thread-id]')).forEach(function(thread){feedbackThreads[thread.getAttribute('data-thread-id')]=thread;});
  function decorateReplyForm(form,parentId){var row=feedbackRows.find(function(item){return String(item.id)===String(parentId);});if(!row)return;var current=Number(shellConfig.revision)||1,revision=Number(row.artifact_revision)||current,actions=form.querySelector('.vfb-reply-actions');if(!actions){actions=document.createElement('div');actions.className='vfb-reply-actions';var reply=form.querySelector('button[type="submit"]');if(reply)actions.appendChild(reply);form.appendChild(actions);}if(canManage(row)&&!row.resolved_at&&!actions.querySelector('[data-reply-resolve]')){var resolve=document.createElement('button');resolve.type='submit';resolve.setAttribute('data-reply-resolve','');resolve.textContent='Reply & resolve';actions.appendChild(resolve);}if(revision<current&&!actions.querySelector('[data-feedback-compare]')){var compare=document.createElement('button');compare.type='button';compare.setAttribute('data-feedback-compare',String(revision));compare.textContent='Compare revisions';actions.appendChild(compare);}}
  [].slice.call(fbList.querySelectorAll('.vfb-thread[data-thread-id]')).forEach(function(thread){var form=thread.querySelector('.vfb-reply-form');if(form)decorateReplyForm(form,thread.dataset.threadId);});
  function promptField(label,value){return label+': '+(value==null||value===''?'(none)':String(value));}
  function buildAnchorPrompt(input){var source=input||{},anchor=source.anchor||{},draft=!!source.draft,artifact=String(source.artifactId||''),currentRevision=Number(source.currentRevision)||1,bundle=!!source.isBundle,revision=Number(anchor.artifact_revision||currentRevision)||1,bundlePage=anchor.anchor_page!=null?anchor.anchor_page:anchor.page,kind=anchor.anchor_kind||anchor.kind||(anchor.w!=null?'region':'point'),nodeId=anchor.anchor_node_id||anchor.nodeId,quote=anchor.anchor_quote||anchor.quote,version=Number(anchor.anchor_version||anchor.version)||((nodeId||quote||kind)?2:1),approx=anchor.anchor_approx||anchor.approx,stale=!!anchor.anchor_page_stale||(!draft&&revision!==currentRevision),filePath=bundle?(bundlePage?'/files/'+String(bundlePage):'/files/(bundle entry page)'):'';var read=stale?'Do not switch this stale feedback to the latest revision. Read the exact revision below.':'Read the canonical current revision below.';return ['Artifact MCP review handoff ('+(draft?'draft':'saved')+' anchored feedback)',promptField('Connector','Artifact MCP'),promptField('State',draft?'draft':'saved'),'',promptField('Artifact ID',artifact),promptField('Canonical artifact revision',revision),draft?'Feedback ID: (draft; not persisted yet)':promptField('Feedback ID',anchor.id),promptField('Bundle page',bundlePage),promptField('Bundle file path',filePath),promptField('Selector/path',anchor.anchor_path||anchor.path),promptField('Node ID',nodeId),promptField('Quote',quote),promptField('Anchor kind',kind),promptField('Anchor version',version),promptField('Normalized bounds','x='+((anchor.anchor_x!=null?anchor.anchor_x:anchor.x))+' y='+((anchor.anchor_y!=null?anchor.anchor_y:anchor.y))+' w='+((anchor.anchor_w!=null?anchor.anchor_w:anchor.w))+' h='+((anchor.anchor_h!=null?anchor.anchor_h:anchor.h))),promptField('Approximate',approx?'yes':'no'),promptField('Stale',stale?'yes':'no'),'',draft?promptField('Draft comment',source.body):promptField('Saved comment',source.body),'',draft?'1. Call Artifact MCP list_feedback for artifact '+artifact+' to compare this draft against active feedback.':'1. Call Artifact MCP list_feedback for artifact '+artifact+' and locate feedback '+anchor.id+'.','2. '+read,'3. Prefer resources/read with URI artifact://'+artifact+'/revisions/'+revision+filePath+'.','4. If resources/read is unavailable, use paged read_artifact. A single 65,536-byte read may be incomplete; request subsequent pages before drawing conclusions.'].join('\n');}
  function copyText(text,done,failed){if(navigator.clipboard&&navigator.clipboard.writeText){navigator.clipboard.writeText(text).then(done).catch(function(){fallbackCopy(text,done,failed);});}else fallbackCopy(text,done,failed);}
  function fallbackCopy(text,done,failed){var area=document.createElement('textarea');area.value=text;area.setAttribute('readonly','');area.style.position='fixed';area.style.opacity='0';(composer&&composer.open?composer:fbList.closest("dialog")||document.body).appendChild(area);area.select();try{if(document.execCommand&&document.execCommand('copy')){area.remove();done();return;}}catch(_){}area.remove();failed();}
  function copyAnchorPrompt(row,draft,button){var anchor=row||options.draft?.()||{},text=buildAnchorPrompt({anchor:anchor,draft:draft,body:draft?(composerBody&&composerBody.value):anchor.body,artifactId:artifactId,currentRevision:Number(shellConfig.revision),isBundle:isBundle});copyText(text,function(){if(button){var old=button.textContent;button.textContent='Copied';setTimeout(function(){button.textContent=old;},1400);}},function(){if(draft&&composerStatus){composerStatus.textContent='Could not copy the prompt. Your draft is still here; select and copy it manually.';composerStatus.classList.add('error');}else if(fbHint){fbHint.textContent='Could not copy prompt.';fbHint.classList.add('error');}});return text;}
  function updateCount(delta){var n=Math.max(0,(parseInt((fbCounts[0]||{}).textContent,10)||0)+delta);fbCounts.forEach(function(count){count.textContent=n;count.hidden=!n;});options.onCount?.(n);}
  function appendFeedback(row){
    feedbackRows.push(row);var empty=fbList.querySelector('.vfb-empty');if(empty)empty.remove();var item,thread;
    if(row.parent_id){thread=feedbackThreads[row.parent_id];if(!thread)return;var replies=thread.querySelector('.vfb-replies');var holder=document.createElement('div');holder.innerHTML=itemHtml(row,true);item=holder.firstChild;replies.appendChild(item);}
    else{thread=document.createElement('section');thread.className='vfb-thread';thread.setAttribute('data-thread-id',row.id);thread.innerHTML=itemHtml(row,true)+'<button class="vfb-thread-open" type="button" data-feedback-thread-open="'+fesc(row.id)+'">Open conversation</button><div class="vfb-replies"></div>'+replyFormHtml(row.id);fbList.appendChild(thread);feedbackThreads[row.id]=thread;item=thread.querySelector('.vfb-item');}
    feedbackItems[row.id]=item;
    options.onAppend?.(row);
    updateCount(1);fbList.scrollTop=fbList.scrollHeight;
  }
  function feedbackPayload(text,parentId,anchor){return {body:text,parent_id:parentId||undefined,anchor:parentId?undefined:(anchor||undefined),anchor_page:anchor&&anchor.page};}
  function sendFeedback(text,parentId,anchor){return fetch('/'+artifactId+'/feedback',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(feedbackPayload(text,parentId,anchor))}).then(function(r){return r.json().then(function(d){if(!r.ok)throw new Error(d.error||'Could not send feedback');return d;});});}
  if(fbForm)fbForm.addEventListener('submit',function(e){e.preventDefault();var text=(fbBody.value||'').trim();if(!text){fbHint.textContent='Write something first.';fbHint.classList.add('error');return;}var btn=fbForm.querySelector('.vfb-send');btn.disabled=true;fbHint.classList.remove('error');fbHint.textContent='Sending…';sendFeedback(text,null,null).then(function(d){appendFeedback(d);if(fbBody.value.trim()===text)fbBody.value='';options.onDraftSent?.('',text);fbHint.textContent='Sent to the author.';if(fbBody.getClientRects().length&&!fbBody.value)openFeedbackThread(d.id);}).catch(function(err){fbHint.textContent=err.message||'Could not send feedback.';fbHint.classList.add('error');}).finally(function(){btn.disabled=false;});});
  function markResolved(id) {
    const item = feedbackItems[id];
    if (!item || item.classList.contains('resolved')) return;
    const row = feedbackRows.find(entry => String(entry.id) === id);
    if (row) row.resolved_at = new Date().toISOString();
    item.classList.add('resolved');
    item.querySelector('.vfb-resolve')?.remove();
    feedbackThreads[id]?.querySelector('[data-reply-resolve]')?.remove();
    item.querySelector('.vfb-m span:last-child')?.insertAdjacentHTML('beforeend',' &middot; <span class="vfb-res">Resolved</span>');
    updateCount(-1);
  }
  fbList.addEventListener('submit',function(e){
    var form=e.target.closest('.vfb-reply-form');if(!form)return;e.preventDefault();
    var input=form.querySelector('textarea'),text=(input.value||'').trim(),button=e.submitter||form.querySelector('button[type="submit"]'),buttons=[].slice.call(form.querySelectorAll('button[type="submit"]')),parentId=form.getAttribute('data-parent-id'),hint=form.querySelector('.vfb-reply-hint');
    if(!text){if(hint)hint.textContent='Write a reply first.';return;}
    buttons.forEach(function(item){item.disabled=true;});if(hint){hint.classList.remove('error');hint.textContent='Sending…';}
    sendFeedback(text,parentId).then(function(row){
      appendFeedback(row);if(input.value.trim()===text)input.value='';options.onDraftSent?.(parentId,text);if(hint)hint.textContent='Reply sent.';
      if(!button.hasAttribute('data-reply-resolve'))return;
      return fetch('/'+artifactId+'/feedback/'+encodeURIComponent(parentId)+'/resolve',{method:'POST'}).then(function(response){
        if(!response.ok)throw new Error('Reply sent, but the note could not be resolved.');
        markResolved(parentId);
        if(hint)hint.textContent='Reply sent and note resolved.';
      });
    }).catch(function(error){if(hint){hint.textContent=error.message||'Could not send reply.';hint.classList.add('error');}}).finally(function(){buttons.forEach(function(item){item.disabled=false;});});
  });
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
    button.disabled=true;var url='/'+artifactId+'/feedback/'+encodeURIComponent(id)+(action==='resolve'?'/resolve':'');fetch(url,{method:action==='resolve'?'POST':'DELETE'}).then(function(r){return r.json().then(function(d){if(!r.ok)throw new Error(d.error||'Could not update feedback');return d;});}).then(function(){if(action==='resolve'){markResolved(id);return;}var thread=item.closest('.vfb-thread');var isTop=!!(thread&&item===feedbackItems[thread.getAttribute('data-thread-id')]);var items=isTop?[].slice.call(thread.querySelectorAll('.vfb-item[data-id]')):[item];items.forEach(function(node){var nodeId=node.getAttribute('data-id');if(!node.classList.contains('resolved'))updateCount(-1);options.onRemove?.(nodeId);delete feedbackItems[nodeId];});if(isTop&&thread){delete feedbackThreads[thread.getAttribute('data-thread-id')];thread.remove();if(fbList.dataset.selectedThread===id)resetFeedbackView();}else item.remove();if(!fbList.querySelector('.vfb-thread'))fbList.innerHTML='<div class="vfb-empty">No feedback yet. Leave the first note for the author.</div>';options.onRepaint?.();}).catch(function(err){fbHint.textContent=err.message||'Could not update feedback.';fbHint.classList.add('error');button.disabled=false;});});
  function reviewJson(url,init){
    var options=Object.assign({},init||{}),headers=Object.assign({accept:'application/json'},options.headers||{});
    if(options.body)headers['content-type']='application/json';options.headers=headers;
    return fetch(url,options).then(function(response){return response.json().catch(function(){return {};}).then(function(body){if(!response.ok)throw new Error(body.message||body.error||'Request failed.');return body;});});
  }
  function reviewFolderRows(){
    return reviewJson('/collections?org='+encodeURIComponent(reviewOrg)+'&include=projection').then(function(body){
      return body.collections.filter(row=>row&&typeof row.id==='string'&&(!row.org||row.org===reviewOrg));
    });
  }
  function filedHere(row){return Array.isArray(row.artifactIds)&&row.artifactIds.includes(artifactId);}
  function loadDetailFolders(){
    const label=document.getElementById('vdetails-folders');
    label.textContent='Loading folders…';
    reviewFolderRows().then(rows=>{
      label.textContent=rows.filter(filedHere).map(row=>row.name).join(', ')||'Unfiled';
    }).catch(()=>{label.textContent='Folder information unavailable.';});
  }
