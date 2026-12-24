  // The Listen player is a separate script, so opening an artifact does not download it again.
  // The frame brokers stay in this inline script: a sandboxed page can call them while it loads.
  function loadReaderScript(){
    return new Promise(function(resolve,reject){
      const script=document.createElement('script');
      script.src=shellConfig.readerSrc;
      script.onload=resolve;
      script.onerror=function(){script.remove();reject(new Error('reader unavailable'));};
      document.head.append(script);
    });
  }
  async function startReader(){
    try{
      // A deployment can briefly answer with the previous version, which lacks this file.
      await loadReaderScript().catch(async function(){
        await new Promise(function(resolve){setTimeout(resolve,1000);});
        await loadReaderScript();
      });
    }catch(_){return;}
    nativeReader=window.createArtifactReader({
      frame,moreMenu,moreToggle,commentToggle,closeMore,configLiteral,shellConfig,artifactId,isBundle,historicalView,
      postToFrame,nativeBroker,viewerRetryDelay,paintViewerDevices,reviewEnterWorkspace,VOICE_GAIN_DB,
      get commentMode(){return commentMode;},
      get currentPage(){return currentPage;},
    });
    if(!nativeReader)return;
    if(ttsCapturePaused)nativeReader.setCaptureActive(true);
    document.dispatchEvent(new Event('artifact-reader-created'));
    return nativeReader.loadVoices();
  }
  function scheduleOptionalViewerWork(callback){
    if(typeof window.requestIdleCallback==='function'){window.requestIdleCallback(callback,{timeout:2000});return;}
    setTimeout(callback,0);
  }
  const readerReady = new Promise(resolve => {
    scheduleOptionalViewerWork(() => resolve(startReader()));
  });
  // A manual navigation supersedes the URL even if the new panel has
  // already been closed by the time the optional voice request finishes.
  const initialPanel = new URLSearchParams(window.location.search).get('panel');
  let pendingReader = initialPanel === 'listen' || initialPanel === 'reader';
  // Reacting, changing the theme or dismissing a tip leaves the reader on its way.
  const keepsReaderEntry = '.vreact,#vtheme,#vguide-dismiss,#vpush-dismiss,[data-dismiss-studio]';
  function cancelReaderEntry(event) {
    if (!event.isTrusted) return;
    const control = event.target.closest?.('a[href],button,select,input,[role="menuitem"]');
    if (control && !control.matches(keepsReaderEntry)) pendingReader = false;
  }
  if (pendingReader) document.addEventListener('click', cancelReaderEntry, true);
  readerReady.then(function(){
    document.removeEventListener('click', cancelReaderEntry, true);
    paintViewerDevices();
    if (!pendingReader || new URLSearchParams(window.location.search).get('panel') !== initialPanel) return;
    if (activeInspector || document.querySelector('#viewer-devices:not([hidden]), [data-ui="personal-settings"]:not([hidden]), dialog[open]')) return;
    if (!nativeReader?.canListen()) { announce('Listening is unavailable for this artifact.', true); return; }
    moreMenu.querySelector(initialPanel === 'listen' ? '[data-reader-menu="compact"]' : '[data-reader-menu="full"]').click();
  });
