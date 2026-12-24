    // ADR-0019: inside the Android app, mirror the player so Android Auto and the media
    // notification show it, and route their buttons back to these controls.
    function mirrorNative(clear) {
      if (typeof nativeBroker === 'undefined' || !nativeBroker || !nativeBroker.mirrorMedia) return;
      if (wants) failure = '';
      if (clear) { nativeBroker.mirrorMedia({state:'none', error:failure}); return; }
      const entry = queue[position], voiceName = recordedMode() ? 'Audiobook' : availableVoices.find(item => item.id === voiceFor(entry))?.name || voiceFor(entry) || 'Listen';
      const role = !recordedMode() && cast && entry?.role ? cast.roles.find(item => item.id === entry.role)?.label : '';
      // ADR-0022: "buffering" while Listen wants to play but waits for text, audio, or a reconnect.
      const state = wants ? (loading || extraction || restoring ? 'buffering' : 'playing') : 'paused';
      nativeBroker.mirrorMedia(Object.assign({state, title:chapter?.label || entry?.sectionLabel || document.title || 'Listen', artist:role ? role + ' · ' + voiceName : voiceName, album:document.title || '', rate:get('rate').value, error:failure,
        handlers:{play:()=>{if(!wants)get('play').click();}, pause:()=>{if(wants)get('play').click();}, next:()=>skip(1), previous:()=>skip(-1), stop:()=>get('stop').click(),
          rewind:()=>{const button = get('rewind'); if (button && !button.disabled) button.click();},
          forward:()=>forward(30),
          chapter:index=>{const target = chapterOrder[index]; if (Number.isInteger(target)) jumpTo({chapterIndex:target});},
          speed:()=>{const select = get('rate'), steps = ['1','1.25','1.5','1.75','2'], at = steps.indexOf(select.value); select.value = steps[(at + 1) % steps.length]; select.dispatchEvent(new Event('change', {bubbles:true})); paint();}}}, nativeProgress ? progressFields() : {}));
    }
    // `?listen=autoplay` starts reading once, but only inside the native host: the Android app uses
    // it when an artifact is picked from the car's media library (ADR-0019).
    let autoplayDone = false;
    // Hosts with media.progress also get the chapter list, so ask the bridge for the outline even
    // while the player is closed (for example a car-started narration).
    function watchNativeProgress() {
      if (nativeProgress || typeof nativeBroker === 'undefined' || !nativeBroker || !nativeBroker.hostHas) return;
      nativeBroker.hostHas('media.progress').then(ok => { if (!ok || nativeProgress) return; nativeProgress = true; refreshOutline(); paint(); });
    }
    function maybeAutoplay() {
      if (autoplayDone || !enabled || !ready || wants || new URLSearchParams(window.location.search).get('listen') !== 'autoplay') return;
      if (typeof nativeBroker === 'undefined' || !nativeBroker || !nativeBroker.hostHas) return;
      Promise.all([nativeBroker.hostHas('media.mirror'), placeSync.ready]).then(([ok]) => { if (!ok || autoplayDone || wants) return; autoplayDone = true; const automatic = savedPlace(); if (automatic) resumeSaved(automatic); else get('play').click(); });
    }
    function updateMediaSession(clear) {
      mirrorNative(clear);
      const session = navigator.mediaSession; if (!session) return;
      try {
        if (clear) { session.metadata = null; session.playbackState = 'none'; ['play','pause','stop','seekbackward','seekforward','previoustrack','nexttrack'].forEach(action => { try { session.setActionHandler(action, null); } catch (_) {} }); return; }
        const entry = queue[position], voiceName = recordedMode() ? 'Audiobook' : availableVoices.find(item => item.id === voiceFor(entry))?.name || voiceFor(entry) || 'Listen';
        const role = !recordedMode() && cast && entry?.role ? cast.roles.find(item => item.id === entry.role)?.label : '';
        session.metadata = new MediaMetadata({title:chapter?.label || entry?.sectionLabel || document.title,artist:role ? role + ' · ' + voiceName : voiceName,album:document.title,artwork:[{src:'/icons/app-192.png',sizes:'192x192',type:'image/png'},{src:'/icons/app-512.png',sizes:'512x512',type:'image/png'}]});
        session.playbackState = wants ? 'playing' : 'paused';
        const handlers={play:()=>get('play').click(),pause:()=>{if(wants)get('play').click();},stop:()=>get('stop').click(),seekbackward:()=>get('rewind').click(),seekforward:()=>forward(30),previoustrack:()=>skip(-1),nexttrack:()=>skip(1)};
        Object.entries(handlers).forEach(([action,handler]) => { try { session.setActionHandler(action,handler); } catch (_) {} });
      } catch (_) {}
    }
    function paint() { if (recordingRoot) showNarration(); updateMediaSession(!queue.length && !loading); get('replay').disabled = replaySentenceStart() === null; get('rewind').disabled = loaded < 0; get('forward').disabled = loaded < 0 || !!extraction; refreshSaved(); box.classList.toggle('is-playing', wants); box.classList.toggle('is-loading', loading); get('play').textContent = wants ? 'Pause' : loaded >= 0 || loading ? 'Resume' : 'Play'; get('play').setAttribute('aria-label', wants ? 'Pause reading' : loaded >= 0 || loading ? 'Resume reading' : 'Start reading');
      const invalidStyle = supportsStyle() && get('style').value === 'custom' && !instructions();
      get('play').disabled = !enabled || !ready || (!wants && invalidStyle);
      get('preview').disabled = !enabled || !ready || wants || invalidStyle;
      sampleButton.disabled = !enabled || !ready || captureActive || recordedMode() || !availableVoices.length || invalidStyle;
      get('stop').disabled = !queue.length && !extraction;
      get('mini-play').textContent = wants ? 'Pause' : 'Play';
      get('source').textContent = recordedMode() ? 'Read aloud · Audiobook' : 'Read aloud · Live';
      get('part').textContent = chapter?.label || queue[position]?.sectionLabel || '';
      get('part').hidden = !get('part').textContent;
      get('preferences-title').textContent = recordedMode() ? 'Audio source' : 'Reading voice';
      const continues = loaded >= 0 || loading || playContinues();
      get('continue').textContent = wants ? 'Pause listening' : continues ? 'Resume listening' : 'Start listening';
      get('continue-title').textContent = wants ? 'Now listening' : continues ? 'Continue listening' : 'Listen to this artifact';
      get('lead').textContent = wants ? 'Now reading' : continues ? 'Pick up where you left off' : 'Start from the beginning';
      get('continue').disabled = get('play').disabled;
      const chapterAt = chapter && Number.isInteger(chapter.index) ? chapterOrder.indexOf(chapter.index) : -1;
      const chapterBaseDisabled = !queue.length || !!extraction;
      get('prev-block').parentElement.hidden = !chapterOrder.length;
      get('prev').setAttribute('aria-label',chapterOrder.length ? 'Previous chapter' : 'Previous block');
      get('next').setAttribute('aria-label',chapterOrder.length ? 'Next chapter' : 'Next block');
      if (chapterOrder.length) {
        get('prev').disabled = chapterBaseDisabled || chapterAt <= 0;
        get('next').disabled = chapterBaseDisabled || chapterAt < 0 || chapterAt >= chapterOrder.length - 1;
      } else {
        get('prev').disabled = get('next').disabled = chapterBaseDisabled;
      }
      get('prev-block').disabled = get('next-block').disabled = !queue.length || !!extraction;
      const voiceName = recordedMode() ? 'Audiobook' : get('voice').selectedOptions[0]?.textContent.split(' · ')[0] || 'Listen';
      const scopeName = {page:'Document',view:'Current view',detail:'Details',section:'Section',selection:'Selection',here:'From here'}[mode] || 'Listen';
      const sourceName = recordedMode() ? 'Audiobook' : recordingRoot ? 'Live' : scopeName + ' · ' + voiceName;
      get('mini-meta').textContent = sourceName + ' · ' + get('rate').value + '×';
      get('mini-chapter').hidden = !recordedMode() || !chapter;
      get('mini-chapter').textContent = chapter?.label || '';
      updateMiniSectionsLabel();
      get('mini-replay').hidden = !recording || get('replay').disabled;
      get('mini-play').title = get('play').getAttribute('aria-label');
      get('mini-play').disabled = get('play').disabled;
      get('mini-play').setAttribute('aria-label', get('play').getAttribute('aria-label'));
      get('mini-rewind').disabled = get('rewind').disabled;
      get('mini-forward').disabled = get('forward').disabled;
      paintSeek();
      get('mini-next').disabled = !queue.length || !!extraction;
      const canJump = enabled && ready && !shell.commentMode && !extraction && !(supportsStyle() && get('style').value === 'custom' && !instructions());
      get('jump').disabled = !canJump || !get('outline').value || get('outline').disabled;
      const chapters = get('chapters');
      chapters.inert = get('mini-chapters').inert = !canJump || get('outline').disabled;
      const active = chapter ? 'chapter:' + chapter.index : 'section:' + queue[position]?.ordinal;
      const currentChapter = Array.from(chapters.children).findIndex(button => button.value === active);
      get('progress').textContent = currentChapter < 0 ? get('count').textContent :
        (chapter ? 'Chapter ' : 'Section ') + (currentChapter + 1) + ' of ' + chapters.childElementCount;
      if (chapters.dataset.current !== active) {
        chapters.dataset.current = active;
        for (const button of chapters.children) button.setAttribute('aria-current', String(button.value === active));
      }
      get('target-read').disabled = get('mini-target-read').disabled = get('inline-read').disabled = !canJump;
      placeTargetAction();
    }
    function updateMiniSectionsLabel() {
      const summary = get('sections').firstElementChild;
      if (!summary) return;
      summary.textContent = document.documentElement.dataset.viewerDeck === '1'
        ? 'Read from a slide'
        : recordedMode() && chapterOrder.length ? 'Chapters' : 'Read from a section';
    }
    new MutationObserver(updateMiniSectionsLabel).observe(document.documentElement, {
      attributes: true, attributeFilter: ['data-viewer-deck'],
    });
    function replaySentenceStart() {
      const entry = queue[position];
      if (!entry || loaded !== position || typeof Intl.Segmenter !== 'function') return null;
      const words = recording ? recording.cues[position].words?.map(([ms,textStart]) => ({start:ms/1000,textStart})) :
        stream?.wordMapping && stream.words;
      if (!words?.length) return null;
      const time = mediaOffset();
      const word = words.findLast(w => w.start <= time);
      if (!word) return null;
      const sentence = Array.from(new Intl.Segmenter('en', {granularity:'sentence'}).segment(entry.text))
        .find(s => word.textStart >= s.index && word.textStart < s.index + s.segment.length);
      if (!sentence) return null;
      const first = words.find(w => w.textStart >= sentence.index);
      // A stream resumed partway through a sentence may not retain its start.
      return first && first.start >= (stream?.baseOffset || 0) ? first.start : null;
    }
    function clearStream() {
      if (!stream) return;
      cancelAnimationFrame(stream.highlightFrame);
      if (stream.reader) stream.reader.cancel().catch(() => {});
      stream.sources.forEach(source => { try { source.onended = null; source.stop(); } catch (_) {} });
      stream.pitch?.disconnect(); if (stream.silence) { stream.silence.stop(); stream.silence.disconnect(); }
      stream.sources.clear(); if (stream.finish) stream.finish.resolve(); stream = null; loaded = -1;
      box.removeAttribute('data-stream-state'); box.removeAttribute('data-played-samples'); box.removeAttribute('data-buffered-samples');
    }
    let pitchModule = null, pitchReady = false;
    function ensurePitchModule(context) {
      if (!context.audioWorklet || !window.AudioWorkletNode) return Promise.resolve(false);
      if (!pitchModule) pitchModule = context.audioWorklet.addModule('/reader-audio/pitch-v1.js')
        .then(() => pitchReady = true).catch(() => false);
      return pitchModule;
    }
    function ensureAudioContext() {
      if (!window.AudioContext && !window.webkitAudioContext) return null;
      if (!audioContext) { try { audioContext = new (window.AudioContext || window.webkitAudioContext)(); limiter = audioContext.createDynamicsCompressor(); limiter.threshold.value=-3; limiter.knee.value=0; limiter.ratio.value=20; limiter.attack.value=.003; limiter.release.value=.25; limiter.connect(audioContext.destination); } catch (_) { return null; } }
      return audioContext;
    }
    function stop(message, preserve, reason) {
      cancelVoicePreview();
      savePlace(true); placeSync.flush(); pendingSeek = 0; restoring = null; failure = reason || ''; clearAhead();
      epoch++; wants = false; loading = false; extraction = ''; previewEnd = null; previewRequested = false; clearTimeout(extractionTimer);
      controller.abort(); controller = new AbortController(); clearTimeout(pauseTimer); pauseTimer = null; cache.clear();
      streamRequests.forEach(work => { work.then(response => response.body?.cancel()).catch(() => {}); });
      streamRequests.clear();
      clearStream(); clearRecording();
      audio.onended = null; audio.pause(); audio.removeAttribute('src'); audio.load(); loaded = -1;
      if (currentUrl) URL.revokeObjectURL(currentUrl); currentUrl = null;
      if (!preserve) { previousAudioEnd = null; queue = []; sourceBlocks = []; position = 0; chapter = null; durations.clear(); contentFingerprint = ''; readerScopeKey = ''; queueKey = ''; const option = get('sleep').querySelector('[value=chapter]'); option.hidden = option.disabled = true; }
      send('reader:highlight', { id: null }); updateMediaSession(!preserve); status(message || 'Ready'); paint();
    }
    function pauseBefore(entry, previous, chapterContinuation) {
      const base = naturalPause(entry, previous, chapterContinuation);
      const setting = get('pauses').value;
      return (setting === 'off' ? 0 : setting === 'short' ? base / 2 : base) / Number(get('rate').value);
    }
    function voiceGain(voiceId) {
      const supplied = voiceGains.get(voiceId);
      const gain = Number.isFinite(supplied) ? supplied : Number(VOICE_GAIN_DB[voiceId] || 0);
      return Math.max(-12, Math.min(12, gain));
    }
    function delay(ms, signal) {
      return new Promise((resolve, reject) => {
        if (signal.aborted) return reject(new DOMException('Cancelled', 'AbortError'));
        const cancel = () => { clearTimeout(timer); reject(new DOMException('Cancelled', 'AbortError')); };
        const timer = setTimeout(() => { signal.removeEventListener('abort', cancel); resolve(); }, ms);
        signal.addEventListener('abort', cancel, { once: true });
      });
    }
