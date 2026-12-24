
  // The list this artifact was opened from; see rememberViewerSet in the gallery. A shared link
  // has none, so the arrows follow the organization and the strip shows recent artifacts.
  function parseViewerSet(text,id){
    var set=null;
    try{set=JSON.parse(text||'null');}catch(_){}
    if(!set||typeof set.label!=='string'||!set.label||!Array.isArray(set.items))return null;
    var items=set.items.slice(0,1000).filter(function(row){return row&&typeof row.id==='string'&&/^[A-Za-z0-9_-]{1,64}$/.test(row.id);});
    var index=items.findIndex(function(row){return row.id===id;});
    if(index<0)return null;
    return {label:set.label.slice(0,80),folder:typeof set.folder==='string'?set.folder.slice(0,80):'',items:items,index:index};
  }
  var viewerSet=null;
  try{viewerSet=parseViewerSet(sessionStorage.getItem('artifact-viewer-set'),artifactId);}catch(_){}
  (function(){
    if(!viewerSet)return;
    var home=document.querySelector('.vhome');
    if(home&&viewerSet.folder){home.querySelector('span').textContent=viewerSet.folder;home.title='Back to '+viewerSet.folder;}
    var total=viewerSet.items.length;
    if(total<2){viewerSet=null;return;}
    prevId=viewerSet.items[(viewerSet.index+total-1)%total].id;
    nextId=viewerSet.items[(viewerSet.index+1)%total].id;
    document.querySelectorAll('.vwork-nav a').forEach(function(link){
      var previous=link.rel==='prev';
      link.setAttribute('href','/'+encodeURIComponent(previous?prevId:nextId)+(new URLSearchParams(location.search).get('view')==='expanded'?'?view=expanded':''));
      link.setAttribute('aria-label',(previous?'Previous':'Next')+' artifact in '+viewerSet.label);
    });
    var position=document.querySelector('.vwork-pos');
    if(position)position.textContent=(viewerSet.index+1)+' / '+total+' · '+viewerSet.label;
  })();
