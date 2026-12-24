  // Version history drawer
  var histList=document.getElementById('vhist-list');
  var historyPreview=document.getElementById('vh-preview'),historyPreviewFrame=document.getElementById('vh-preview-frame'),historyPreviewTitle=document.getElementById('vh-preview-title'),historyPreviewBack=document.getElementById('vh-preview-back'),historyPreviewReturn=null;
  var histLoaded=false,curTitle=configLiteral('title'),curBytes=Number(shellConfig.bytes)||0;
  function kb(b){return (Math.round((b||0)/102.4)/10)+' KB';}
  function histRow(r,isCurrent){
    var saved=serverTime(r.created_at),when=Number.isFinite(saved)?new Date(saved).toLocaleString(undefined,{dateStyle:'medium',timeStyle:'short'}):'';
    var view='/raw/'+artifactId+'/rev/'+r.revision+(isBundle?'/':'');
    return '<div class="vhist-item'+(isCurrent?' current':'')+'">'+
      '<div class="vh-m"><strong>v'+r.revision+'</strong>'+(isCurrent?'<span class="vh-cur">current</span>':'<span class="vh-when">'+fesc(when)+'</span>')+'</div>'+
      '<div class="vh-t">'+fesc(r.title)+'<span class="vh-size">'+kb(r.bytes)+'</span></div>'+
      '<div class="vh-actions">'+(isCurrent?'':'<button class="vh-view" type="button" data-rev="'+r.revision+'">View</button><button class="vh-compare" type="button" data-rev="'+r.revision+'">Compare</button><button class="vh-restore" type="button" data-rev="'+r.revision+'">Restore</button>')+'</div>'+
    '</div>';
  }
  function openHistoryPreview(button,revision){
    if(!historyPreview||!historyPreviewFrame){options.onPreview?.(button,revision);return;}
    historyPreviewReturn=button;
    historyPreviewTitle.textContent='Version '+revision;
    historyPreviewFrame.src='/raw/'+encodeURIComponent(artifactId)+'/rev/'+revision+(isBundle?'/':'');
    historyPreview.showModal();
    historyPreviewBack.focus({preventScroll:true});
  }
  function clearHistoryPreviewUrl(){
    var params=new URLSearchParams(location.search);
    if(!params.has('preview'))return;
    params.delete('preview');var query=params.toString();
    history.replaceState(history.state,'',location.pathname+(query?'?'+query:'')+location.hash);
  }
  function closeHistoryPreview(){
    if(!historyPreview?.open)return;
    var returnTarget=historyPreviewReturn;
    historyPreview.close();
    historyPreviewFrame.removeAttribute('src');
    historyPreviewFrame.src='about:blank';
    if(returnTarget?.isConnected)returnTarget.focus({preventScroll:true});
    clearHistoryPreviewUrl();
  }
  historyPreviewBack?.addEventListener('click',closeHistoryPreview);
  historyPreview?.addEventListener('close',function(){
    historyPreviewFrame.removeAttribute('src');historyPreviewFrame.src='about:blank';
    clearHistoryPreviewUrl();
    if(historyPreviewReturn?.isConnected)historyPreviewReturn.focus({preventScroll:true});
    historyPreviewReturn=null;
  });
  function histLoad(){
    histList.innerHTML='<div class="vfb-empty">Loading…</div>';
    fetch('/'+artifactId+'/history').then(function(r){if(!r.ok)throw new Error();return r.json();}).then(function(d){
      histLoaded=true;
      var cur=d.current||1,revs=d.revisions||[];
      var html=histRow({revision:cur,title:curTitle,bytes:curBytes},true);
      if(!revs.length){html+='<div class="vfb-empty" style="border:0;margin-top:.4rem">No earlier versions yet. Each update adds one here.</div>';}
      revs.forEach(function(r){html+=histRow(r,false);});
      histList.innerHTML=html;
      var previewRevision=Number(new URLSearchParams(location.search).get('preview'));
      if(Number.isSafeInteger(previewRevision)&&previewRevision>0){var button=histList.querySelector('.vh-view[data-rev="'+previewRevision+'"]');if(button)openHistoryPreview(button,previewRevision);}
    }).catch(function(){histLoaded=false;histList.innerHTML='<div class="vfb-empty">Could not load history.</div>';});
  }
  if(histList){histList.addEventListener('click',async function(e){
    var preview=e.target.closest('.vh-view');if(preview){openHistoryPreview(preview,Number(preview.getAttribute('data-rev')));return;}
    var compare=e.target.closest('.vh-compare');if(compare){options.onCompare(compare,Number(compare.getAttribute('data-rev')));return;}
    var b=e.target.closest('.vh-restore');if(!b)return;
    var rev=b.getAttribute('data-rev');
    if(!await window.ArtifactDialogs.confirm({title:'Restore revision',subject:'Version '+rev,message:'This creates a new revision at the same URL. All existing revisions will remain available.',action:'Restore revision'}))return;
    b.disabled=true;b.textContent='Restoring…';
    fetch('/'+artifactId+'/restore',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({revision:Number(rev)})})
      .then(function(r){return r.json().then(function(d){if(!r.ok)throw new Error(d.error||'Restore failed');return d;});})
      .then(function(){location.reload();})
      .catch(function(err){b.disabled=false;b.textContent='Restore';window.ArtifactDialogs.notice(err.message||'Restore failed. Try again.');});
  });}
  return {
    open(mode){
      if(mode==='history'&&!histLoaded)histLoad();
      if(mode==='details'){loadDiscussion();loadDetailFolders();}
      if(mode==='feedback')resetFeedbackView();
    },
    serverTime,feedbackRows,feedbackThreads,feedbackItems,fbCounts,fbHint,openFeedbackThread,authorLabel,
    sendFeedback,appendFeedback,copyAnchorPrompt,buildAnchorPrompt,feedbackPayload,loadDiscussion,
    reviewJson,reviewFolderRows,filedHere,
  };
  }
