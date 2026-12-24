    const seek = get('seek');
    let seekBlock = null;
    function seekLimit() {
      if (captureActive || loaded !== position || loaded < 0 || extraction) return 0;
      if (recording) return recording.duration;
      if (stream) return Math.max(0, stream.received / 24000 - 0.05);
      return Number.isFinite(audio.duration) ? Math.max(0, audio.duration - 0.05) : 0;
    }
    function timeLabel(seconds) {
      const value = Math.floor(Math.max(0, seconds));
      return Math.floor(value / 60) + ':' + String(value % 60).padStart(2, '0');
    }
    function paintSeek() {
      if (!readerVisible()) return;
      const limit = seekLimit();
      const start = recording ? recording.cues[0].startMs / 1000 : stream?.baseOffset || 0;
      seek.disabled = limit - start < 0.1;
      seek.parentElement.hidden = seek.disabled;
      if (seek.disabled) {
        if (!compact) wave.style.setProperty('--progress', '0%');
        return;
      }
      seek.setAttribute('aria-label', recording ? 'Position in chapter' : 'Position in current audio block');
      seek.min = start;
      seek.max = limit;
      if (!currentSeek(seekBlock)) seek.value = Math.min(limit, recording ? audio.currentTime : mediaOffset());
      seek.setAttribute('aria-valuetext', timeLabel(Number(seek.value)) + (recording ? ' of ' + timeLabel(limit) : ''));
      if (!compact) wave.style.setProperty('--progress', (100 * Number(seek.value) / limit) + '%');
      get('seek-time').textContent = timeLabel(Number(seek.value));
      get('seek-end').textContent = timeLabel(limit);
    }
    function seekTarget() { return {epoch, recording, position}; }
    function currentSeek(target) {
      return target && target.epoch === epoch && target.recording === recording && (recording || target.position === position);
    }
    seek.addEventListener('pointerdown', () => { seekBlock = {...seekTarget(), startValue:seek.value}; });
    seek.addEventListener('pointerup', () => {
      // An unchanged drag may emit no change event. A changed drag can commit after pointerup.
      if (seekBlock?.startValue !== seek.value) return;
      seekBlock = null;
      paintSeek();
    });
    seek.addEventListener('input', () => {
      seekBlock ??= seekTarget();
      paintSeek();
    });
    seek.addEventListener('change', () => {
      const block = seekBlock;
      seekBlock = null;
      const limit = seekLimit();
      const value = seek.value;
      if (!currentSeek(block) || !limit || block.startValue === value) { paintSeek(); return; }
      const offset = Math.min(limit, Number(value));
      if (seekRecording(offset)) return;
      if (stream) {
        if (!stream.seekTo(offset)) { paintSeek(); return; }
        stream.highlightedWord = -1;
      } else {
        audio.currentTime = offset;
      }
      savePlace(); placeSync.flush(); paint();
    });
    for (const event of ['blur','pointercancel']) seek.addEventListener(event, () => { seekBlock = null; paintSeek(); });
    get('mini-forward').onclick = () => get('forward').click();
    get('save').onclick = () => {
      if (atBookmark(bookmarkPlace())) {
        const cleared = clearPlace(checkpointKey(), true);
        status(cleared ? 'Bookmark cleared. Listening progress is still saved.' : 'Could not clear this place.');
        return;
      }
      const saved = saveBookmark();
      if (saved) placeSync.flush();
      status(saved ? 'Place saved' : 'Could not save this place.');
    };
    function jumpFromValue(value) {
      if (get('outline').disabled || extraction || shell.commentMode) return;
      const detailMatch = /^detail:(\d+)$/.exec(value || ''), match = /^(section|chapter|detail):(\d+)$/.exec(value || '');
      if (detailMatch) { readDetails(detailTargets[Number(detailMatch[1])]); return; }
      if (!match) return;
      jumpTo(match[1] === 'chapter' ? {chapterIndex:Number(match[2])} : {ordinal:Number(match[2]),fingerprint:outlineFingerprint});
    }
    // The compact buttons and full picker share the validated outline action.
    get('chapters').onclick = event => {
      const button = event.target.closest('button');
      if (!button || get('outline').disabled) return;
      get('outline').value = button.value;
      paint();
      jumpFromValue(button.value);
    };
    function renderChapters(select) {
      const list = get('chapters');
      list.replaceChildren();
      delete list.dataset.current;
      const choices = select.querySelector('optgroup')?.children || [];
      get('count').textContent = choices.length ? choices.length + (chapterOrder.length ? ' chapter' : ' section') + (choices.length === 1 ? '' : 's') : 'Reading order';
      for (const option of choices) {
        const row = document.createElement('button');
        row.type = 'button';
        row.value = option.value;
        row.textContent = option.textContent;
        list.append(row);
      }
      const mini = get('mini-chapters');
      mini.replaceChildren();
      for (const group of select.querySelectorAll('optgroup')) {
        if (!group.children.length) continue;
        const section = document.createElement('section');
        const heading = document.createElement('span');
        heading.className = 'vreader-mini-chapter-group'; heading.textContent = group.label;
        section.append(heading);
        for (const option of group.children) {
          const button = document.createElement('button');
          button.type = 'button'; button.value = option.value; button.textContent = option.textContent;
          button.setAttribute('aria-label', group.label + ': ' + option.textContent);
          section.append(button);
        }
        mini.append(section);
      }
      mini.hidden = !mini.querySelector('button');
    }
    get('mini-chapters').addEventListener('click', event => {
      const button = event.target.closest('button[value]');
      if (!button || get('outline').disabled) return;
      jumpFromValue(button.value);
    });
    get('mini-close').addEventListener('click', () => {
      if (!toggle.getClientRects().length) moreToggle.focus();
    });
    menuGroup.addEventListener('click', event => {
      const view = event.target.closest('[data-reader-menu]')?.dataset.readerMenu;
      if (!view || !enabled || captureActive) return;
      closeMore(false);
      if (view === 'full') { openSettings(moreToggle); return; }
      setPlayerView(view);
      const control = get('mini-play');
      (control.disabled ? get('expand') : control).focus();
    });
    // Escape closes only the topmost reader surface.
    readerPanel.addEventListener('keydown', event => {
      if (event.key !== 'Escape') return;
      if (event.target.closest('dialog[open]')) return;
      event.preventDefault(); event.stopPropagation();
      get('minimize').click();
    });
    let restoreSettings = false;
    new MutationObserver(() => {
      if (document.documentElement.dataset.viewerView === 'present') {
        restoreSettings ||= !readerPanel.hidden;
        readerPanel.hidden = true;
      } else if (restoreSettings) {
        restoreSettings = false;
        readerPanel.hidden = false;
      }
      pickMode(); placeTargetAction(); paintSeek();
    }).observe(document.documentElement, {attributes:true, attributeFilter:['data-viewer-view']});
    new ResizeObserver(placeTargetAction).observe(frame);
    // HTML audio reports timeupdate; Web Audio streams use the reader's existing clock.
    audio.addEventListener('timeupdate', paintSeek);
    audio.addEventListener('loadedmetadata', paintSeek);
    const seekClock = setInterval(() => { if (stream && wants) paintSeek(); }, 500);
    window.addEventListener('pagehide', event => { if (!event.persisted) clearInterval(seekClock); });

    // Mirror of rewind: seek within the current block when its audio is there, otherwise carry the
    // remainder into the following blocks (known durations first, then text-length estimates).
    function forward(seconds) {
      if (captureActive || !queue.length || extraction || position >= queue.length) return;
      if (seekRecording(audio.currentTime + seconds)) return;
      let target = position, offset = mediaOffset() + seconds;
      if (stream && loaded === position) {
        const received = stream.received / 24000;
        if (offset < received - 0.05 && stream.seekTo(offset)) { stream.highlightedWord = -1; savePlace(); paint(); return; }
        if (!stream.done) { const playing = wants; stop('Skipping ahead…', true); position = target; pendingSeek = Math.min(offset, 3599); wants = playing; loadCurrent(); return; }
        offset -= received; target++;
      } else if (!stream && loaded === position && Number.isFinite(audio.duration) && audio.duration > 0) {
        if (offset < audio.duration - 0.05) { audio.currentTime = offset; savePlace(); paint(); return; }
        offset -= audio.duration; target++;
      }
      const cps = charsPerSecond();
      while (target < queue.length && offset >= blockSeconds(target, cps)) offset -= blockSeconds(target++, cps);
      if (target >= queue.length) { if (wants) skip(1); return; }
      const playing = wants; stop('Skipping ahead…', true); position = target; pendingSeek = Math.max(0, Math.min(offset, 3599)); wants = playing; loadCurrent();
    }
    get('forward').onclick = () => forward(30);
    function resumeSaved(saved = resumePlace()) {
      if (!saved) return;
      stop('Restoring saved place…'); restoring = saved;
      voice = saved.voice; get('voice').value = voice; get('rate').value = saved.rate; mode = saved.mode; get('mode').value = mode;
      if (!recordableScope(mode) && recordingRoot) announceNarration('This scope uses live voices.');
      if (['calm','neutral','expressive','default','custom'].includes(saved.style)) get('style').value = saved.style;
      if (typeof saved.custom === 'string') get('custom').value = saved.custom.slice(0,500);
      updateStyle(); wants = true;
      const context = streamingVoice() ? ensureAudioContext() : null; if (context?.state === 'suspended') context.resume().catch(() => {});
      extraction = 'read-' + (++serial); const resume = {requestId:extraction, mode, fingerprint:saved.fingerprint, chapterIndex:saved.chapterIndex};
      if (['view','detail','section'].includes(mode) && saved.scopeKey) resume.scopeKey = saved.scopeKey;
      send('reader:resume', resume);
      extractionTimer = setTimeout(() => { if (extraction) stop('Could not restore this place. Start reading again.', false, 'Could not restore the saved place'); }, 5000); paint();
    }
    get('resume').onclick = () => {
      if (placeSync.settled() || wants || queue.length) { resumeSaved(); return; }
      // Another device may have a newer place; wait for it briefly, as Play does (ADR-0022).
      wants = true; status('Checking your saved place…'); paint();
      const context = streamingVoice() ? ensureAudioContext() : null; if (context?.state === 'suspended') context.resume().catch(() => {});
      placeSync.ready.then(() => { if (!wants || queue.length || extraction || loading) return; if (resumePlace()) resumeSaved(); else startFromSaved(); });
    };
    function skip(direction) {
      if (streamingVoice()) { const context = ensureAudioContext(); if (context && context.state === 'suspended') context.resume().catch(() => {}); }
      if (!queue.length) { wants = true; requestContent(false); return; }
      const block = queue[position] && queue[position].block;
      let target = position;
      if (direction > 0) { while (target < queue.length && queue[target].block === block) target++; }
      else { target = Math.max(0, position - 1); while (target > 0 && queue[target - 1].block === queue[target].block) target--; }
      if (recording && target < queue.length && previewEnd === null && mayContinue(target) &&
          seekRecording(recording.cues[target].startMs / 1000)) {
        if (!wants) get('play').click();
        return;
      }
      stop('Preparing audio…', true); position = target; wants = true; loadCurrent();
    }
    get('prev-block').onclick = () => skip(-1);
    get('next-block').onclick = () => skip(1);
    function chapterStep(direction) {
      const at = chapter && Number.isInteger(chapter.index) ? chapterOrder.indexOf(chapter.index) : -1;
      const target = at + direction;
      if (at >= 0 && target >= 0 && target < chapterOrder.length) { jumpTo({chapterIndex:chapterOrder[target]}); return; }
      if (at < 0 && !chapterOrder.length) skip(direction);
    }
    get('prev').onclick = () => chapterStep(-1); get('next').onclick = () => chapterStep(1);
    get('mode').onchange = () => {
      const nextMode = get('mode').value;
      if (!availableVoices.length && !recordableScope(nextMode)) { get('mode').value = mode; return; }
      const wasRecorded = recordedMode();
      stop();
      restartScopeKey = ''; mode = nextMode;
      if (wasRecorded !== recordedMode()) {
        const message = recordedMode() ? 'This scope uses the recorded audiobook.' : 'This scope uses live voices.';
        status(message); announceNarration(message);
      }
      updateStyle();
    };
    get('voice').onchange = () => { voice = get('voice').value; savePreferences(); stop('Voice changed'); updateStyle(); const save = get('voice-save'); if (save) { const saved = favoriteVoices().includes(voice); save.textContent = saved ? 'Saved voice' : 'Save this voice'; save.setAttribute('aria-pressed', String(saved)); } };
    get('style').onchange = styleChanged;
    get('custom').oninput = styleChanged;
    // Voice samples have no queue entry. Their request, audio and lifetime are
    // independent of the narration stream and its saved position.
    const sampleButton = get('voice-preview'), sampleStatus = get('voice-preview-status');
    let sampleRequest = null;
    function cancelVoicePreview(message = '') {
      sampleRequest?.abort();
      sampleRequest = null;
      sampleButton.setAttribute('aria-pressed', 'false');
      sampleButton.textContent = 'Preview voice';
      sampleStatus.textContent = message;
    }
    sampleButton.onclick = async () => {
      if (sampleRequest) { cancelVoicePreview(); return; }
      sampleRequest = new AbortController();
      const { signal } = sampleRequest;
      sampleButton.setAttribute('aria-pressed', 'true');
      sampleButton.textContent = 'Stop preview';
      sampleStatus.textContent = 'Preparing short sample…';
      try {
        const response = await fetch('/' + encodeURIComponent(artifactId) + '/speech', {
          method: 'POST', headers: { 'content-type': 'application/json' },
          body: speechBody('The light changed as the first stars appeared above the quiet harbor.', voice),
          signal
        });
        if (!response.ok || !response.headers.get('content-type')?.startsWith('audio/wav')) {
          throw new Error('Invalid voice sample');
        }
        const blob = await response.blob();
        if (signal.aborted) return;
        const url = URL.createObjectURL(blob);
        const sample = new Audio();
        signal.addEventListener('abort', () => {
          sample.pause();
          sample.removeAttribute('src');
          sample.load();
          URL.revokeObjectURL(url);
        }, { once: true });
        sample.addEventListener('ended', () => cancelVoicePreview('Sample finished.'), { signal });
        sample.addEventListener('error', () => cancelVoicePreview('Voice preview is unavailable.'), { signal });
        sample.src = url;
        await sample.play();
        if (!signal.aborted) sampleStatus.textContent = 'Playing short sample…';
      } catch (_) {
        if (!signal.aborted) cancelVoicePreview('Voice preview is unavailable.');
      }
    };
    get('preview').onclick = () => {
      if (wants) return;
      const context = streamingVoice() ? ensureAudioContext() : null; if (context && context.state === 'suspended') context.resume().catch(() => {});
      if (queue.length && position < queue.length) {
        stop('Preparing preview…', true); preparePreview(); wants = true; loadCurrent();
      } else { wants = true; requestContent(false, true); }
    };
    get('pauses').onchange = () => savePreferences();
    get('rate').onchange = () => { savePreferences(); const value = Number(get('rate').value); audio.playbackRate = value; if (stream && !pitchReady && value !== 1) {
        const offset = mediaOffset(), playing = wants; stop('Preparing audio…', true); pendingSeek = offset; wants = playing; loadCurrent();
      } else if (stream && stream.changeRate) stream.changeRate(value); paint(); };
    audio.onerror = () => { if (recording) { recordingFailed(); return; } if (audio.getAttribute('src')) stop('Could not play audio. Press Play to retry.', false, 'Audio playback failed'); };
    frame.addEventListener('load', () => { stop(); restartScopeKey = ''; clearTarget(); outlineRequest = ''; clearTimeout(outlineTimer); get('outline').replaceChildren(new Option('Loading sections…','')); renderChapters(get('outline')); get('outline').disabled = true; ready = false; send('reader:hello'); paint(); });
    window.addEventListener('message', event => {
      if (event.source !== frame.contentWindow || !event.data || typeof event.data !== 'object') return;
      const data = event.data;
      if (data.type === 'anchor:ready') setTimeout(() => { if (queue.length && !queueKey) queueKey = checkpointKey(); refreshSaved(); }, 0);
      if (data.type === 'reader:ready') { ready = true; pickMode(); refreshOutline(); paint(); maybeAutoplay(); watchNativeProgress(); return; }
      if (data.type === 'reader:changed') {
        const changedScope = typeof data.scopeKey === 'string' ? data.scopeKey : '';
        if ((!changedScope && !readerScopeKey) || (changedScope && changedScope === readerScopeKey)) { stop(queue.length || wants ? 'Page changed. Press Play to read it.' : ''); clearTarget(); refreshOutline(); }
        return;
      }
      if (data.type === 'reader:error' && outlineRequest && data.requestId === outlineRequest) { clearTimeout(outlineTimer); outlineRequest = ''; get('outline').replaceChildren(new Option('Sections unavailable','')); renderChapters(get('outline')); get('outline').disabled = true; paint(); return; }
      if (data.type === 'reader:target-position') {
        const rect = data.rect, viewport = data.viewport;
        if (!rect) { targetGeometry = null; get('inline-read').hidden = true; return; }
        if (!clickedTarget || !viewport || ![rect.left,rect.right,rect.top,rect.bottom,viewport.width,viewport.height].every(n=>Number.isFinite(n) && Math.abs(n)<10000000) || viewport.width<=0 || viewport.height<=0 || rect.right<rect.left || rect.bottom<rect.top) return;
        targetGeometry = {rect,viewport}; placeTargetAction(); return;
      }
      if (data.type === 'reader:target') {
        if (!readerVisible() || shell.commentMode || !Number.isInteger(data.ordinal) || data.ordinal < 0 || data.ordinal >= 5000 || typeof data.fingerprint !== 'string' || data.fingerprint.length > 100 || typeof data.label !== 'string' || typeof data.scopeKey !== 'string' || data.scopeKey.length > 500) return;
        targetGeometry = null; clickedTarget = {ordinal:data.ordinal,fingerprint:data.fingerprint,scopeKey:data.scopeKey,detailAvailable:data.detailAvailable === true};
        get('target-label').textContent = get('mini-target-label').textContent = data.label.slice(0,160);
        get('target').hidden = get('mini-target').hidden = false; get('target-details').hidden = !clickedTarget.detailAvailable || !availableVoices.length; paint(); return;
      }
      if (data.type === 'reader:outline' && outlineRequest && data.requestId === outlineRequest) {
        clearTimeout(outlineTimer); outlineRequest = '';
        const valid = (items, key) => Array.isArray(items) && items.length <= 500 && items.every(item => item && Number.isInteger(item[key]) && item[key] >= 0 && typeof item.label === 'string' && item.label.length <= 120);
        const validDetails = items => Array.isArray(items) && items.length <= 100 && items.every(item => item && typeof item.label === 'string' && item.label.length <= 120 && typeof item.scopeKey === 'string' && item.scopeKey.length <= 500);
        if (typeof data.fingerprint !== 'string' || data.fingerprint.length > 100 || !valid(data.sections,'ordinal') || !valid(data.chapters,'index') || !validDetails(data.details || [])) return;
        outlineFingerprint = data.fingerprint;
        renderCast(data.cast);
        chapterOrder = data.chapters.map(item => item.index);
        if (typeof nativeBroker !== 'undefined' && nativeBroker && nativeBroker.mirrorChapters) nativeBroker.mirrorChapters(data.chapters.map(item => item.label));
        detailTargets = availableVoices.length ? data.details || [] : [];
        const select = get('outline'); select.replaceChildren(new Option('Choose a section…',''));
        for (const [items, prefix, label, key] of [[data.chapters,'chapter','Chapters','index'],[data.sections,'section',data.chapters.length ? 'On this page' : 'Sections','ordinal']]) {
          if (!items.length) continue;
          const group = document.createElement('optgroup'); group.label = label;
          for (const item of items) group.appendChild(new Option(item.label, prefix + ':' + item[key]));
          select.appendChild(group);
        }
        if (detailTargets.length) {
          const group = document.createElement('optgroup'); group.label = 'Details';
          detailTargets.forEach((item, index) => group.appendChild(new Option(item.label, 'detail:' + index)));
          select.appendChild(group);
        }
        renderChapters(select);
        select.disabled = select.options.length < 2;
        if (select.disabled) select.options[0].textContent = 'No readable sections';
        paint(); return;
      }
      if ((data.type !== 'reader:content' && data.type !== 'reader:error') || !extraction || data.requestId !== extraction) return;
      extraction = ''; clearTimeout(extractionTimer);
      if (data.type === 'reader:error') { stop(typeof data.message === 'string' ? data.message.slice(0,200) : 'Could not read this page.', false, 'Could not read this page'); clearTarget(); refreshOutline(); return; }
      let total = 0;
      if (!Array.isArray(data.blocks) || data.blocks.length > 5000 || data.blocks.some(b => !b || typeof b.id !== 'string' || b.id.length > 80 || typeof b.text !== 'string' || (total += b.text.length) > 500000)) { stop('This page returned too much text.', false, 'This page is too long to read'); return; }
      renderCast(data.cast);
      const saved = restoring; restoring = null;
      sourceBlocks = data.blocks;
      queue = narrationQueue(sourceBlocks);
      if (queue.reduce((size,entry)=>size+entry.text.length,0) > 500000) { stop('This page returned too much spoken text.', false, 'This page is too long to read'); return; }
      if (typeof data.scopeKey !== 'string' || data.scopeKey.length > 500) { stop('This reading scope is invalid.', false, 'Could not read this page'); return; }
      readerScopeKey = restartScopeKey = data.scopeKey; contentFingerprint = typeof data.fingerprint === 'string' && data.fingerprint.length <= 100 ? data.fingerprint : ''; queueKey = checkpointKey();
      if (saved) {
        if (contentFingerprint !== saved.fingerprint || saved.version === 2 && saved.scopeKey !== readerScopeKey) { stop('Content changed or this place belongs to a different view. Start reading again.', false, 'The saved place has changed'); return; }
        queue = queue.filter(entry => entry.ordinal >= saved.start && entry.ordinal <= saved.end);
        position = queue.findIndex(entry => entry.ordinal === saved.ordinal && entry.chunk === saved.chunk);
        if (position < 0) { stop('Saved place is no longer available. Start reading again.', false, 'The saved place is unavailable'); return; }
        pendingSeek = saved.offset;
      } else position = 0;
      scopeStart = queue[0]?.ordinal || 0; scopeEnd = queue[queue.length - 1]?.ordinal || 0;
      chapter = data.chapter && typeof data.chapter.label === 'string' ? { index: Number.isInteger(data.chapter.index) ? data.chapter.index : undefined, label: data.chapter.label.slice(0,120), hasNext: data.chapter.hasNext === true } : null;
      const chapterOption = get('sleep').querySelector('[value=chapter]'); chapterOption.hidden = chapterOption.disabled = !chapter;
      if (!chapter && get('sleep').value === 'chapter') cancelSleep();
      if (!queue.length) { stop(mode === 'selection' ? 'Select text in the artifact first.' : 'No readable text found.', false, mode === 'selection' ? 'No text is selected' : 'No readable text found'); return; }
      if (previewRequested) { previewRequested = false; preparePreview(); }
      status(data.truncated ? 'Long page shortened to the reading limit.' : chapter ? chapter.label + (['page','here'].includes(mode) ? ' · continues across chapters' : ' · this section') : 'Ready'); paint();
      clearTarget(); refreshOutline(); if (wants) loadCurrent();
    });
