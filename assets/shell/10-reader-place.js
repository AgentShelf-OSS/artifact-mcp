    // ADR-0022: the saved place follows a signed-in viewer across devices. The checkpoint is copied to
    // viewer-scope state key "listen-place" ({version:1, pages:{<bundle page or "">:{savedAt, place}}});
    // localStorage stays the offline cache and the newer copy (by savedAt) wins on load. Writes go at
    // most every 30 s while playing, and at once on pause, stop, hide or page exit. Any failure, or
    // state being unavailable, leaves Listen on its local copy.
    const placeSync = (() => {
      const url = '/' + encodeURIComponent(artifactId) + '/state/listen-place?scope=viewer', MAX_BYTES = 48 * 1024, MAX_PAGES = 16, FUTURE_SLACK = 5 * 60_000;
      const pages = Object.create(null);
      const clearKey = 'artifact-reader-cleared:' + JSON.stringify([artifactId, configLiteral('viewerId')]);
      // Hydrate before any save or clear, so an offline session extends the clears of earlier ones.
      let clearedPages = storedClears();
      let disabled = shellConfig.stateEnabled !== '1' || historicalView || !configLiteral('viewerEmail');
      let started = false, settled = disabled, verified = disabled, revision = 0, dirty = false, busy = false, timer = null, readRetry = null, readFailures = 0, writeFailures = 0, lastWrite = 0, blockedUntil = 0, settle;
      const ready = disabled ? Promise.resolve() : new Promise(resolve => { settle = () => { settled = true; resolve(); }; });
      const bytes = text => new TextEncoder().encode(text).length;
      function validEntry(entry) { return !!(entry && typeof entry === 'object' && Number.isFinite(entry.savedAt) && entry.savedAt > 0 && entry.place && typeof entry.place === 'object' && entry.place.version === 2 && (entry.place.current && typeof entry.place.current === 'object' || entry.place.bookmark && typeof entry.place.bookmark === 'object')); }
      function readLocal(page) { try { const value = JSON.parse(localStorage.getItem(placeKey(page)) || 'null'); return validEntry({savedAt:value?.savedAt, place:value}) ? value : null; } catch (_) { return null; } }
      function entryOf(stored) { return {savedAt:Number(stored.savedAt), place:{version:2, current:stored.current || null, scopes:stored.scopes && typeof stored.scopes === 'object' ? stored.scopes : {}, bookmark:stored.bookmark}}; }
      function validRemote(body) {
        return body && Number.isSafeInteger(body.revision) && body.revision >= 0 &&
          (body.value === null && body.revision === 0 || body.value?.version === 1 && body.value.pages &&
            typeof body.value.pages === 'object' && !Array.isArray(body.value.pages));
      }
      // Timestamps come from client clocks. One far ahead of this clock would win every later
      // comparison, so treat it as written now.
      function stamp(at) { return at > Date.now() + FUTURE_SLACK ? Date.now() : at; }
      // A cleared page has no checkpoint. Retain its timestamp independently so
      // another browser can distinguish completion from a new offline page. A plain
      // number removes older entries entirely; a completion ({at, done:true}) keeps an
      // older bookmark, which survives the end of playback.
      function clearOf(value) {
        if (Number.isFinite(value)) return {at:value, done:false};
        if (value && typeof value === 'object' && Number.isFinite(value.at)) return {at:value.at, done:value.done === true};
        return null;
      }
      function encodeClear(clear) { return clear.done ? {at:clear.at, done:true} : clear.at; }
      function rememberClear(target, page, value) {
        const next = clearOf(value);
        if (!next || page.length > 512 || next.at <= 0) return;
        next.at = stamp(next.at);
        const prior = target.get(page);
        if (!prior || next.at > prior.at || next.at === prior.at && prior.done && !next.done) target.set(page, next);
      }
      function storedClears() {
        const stored = new Map();
        try {
          const value = JSON.parse(localStorage.getItem(clearKey) || 'null');
          if (value && typeof value === 'object') for (const [page, at] of Object.entries(value).slice(0, 4 * MAX_PAGES)) rememberClear(stored, page, at);
        } catch (_) {}
        return stored;
      }
      function clearsObject() { return Object.fromEntries([...clearedPages].map(([page, clear]) => [page, encodeClear(clear)])); }
      // Merge with clears another tab or an earlier session stored, and drop any that a
      // newer save supersedes, instead of overwriting the stored map with this tab's view.
      function cacheClears() {
        for (const [page, clear] of storedClears()) rememberClear(clearedPages, page, encodeClear(clear));
        for (const [page, clear] of [...clearedPages]) {
          if (Math.max(pages[page]?.savedAt || 0, readLocal(page)?.savedAt || 0) > clear.at) clearedPages.delete(page);
        }
        clearedPages = new Map([...clearedPages].sort((a,b) => b[1].at - a[1].at).slice(0, MAX_PAGES));
        try {
          if (clearedPages.size) localStorage.setItem(clearKey, JSON.stringify(clearsObject()));
          else localStorage.removeItem(clearKey);
        } catch (_) {}
      }
      function bundleCandidates(candidates) {
        // Only discover keys belonging to this exact artifact and viewer. A
        // previous offline session may have ended before the first upload.
        try {
          for (let i = 0; i < localStorage.length; i++) {
            const key = localStorage.key(i);
            if (!key || !key.startsWith('artifact-reader-place:')) continue;
            const page = pageOfKey(key);
            if (page && page.length <= 512 && key === placeKey(page)) candidates.add(page);
          }
        } catch (_) {}
      }
      function legacyCompletion(body) {
        return !isBundle && body.revision > 0 && !body.value.cleared && !Object.keys(body.value.pages).length;
      }
      function sameEntries(left, right) {
        return Object.keys(left).length === Object.keys(right).length &&
          Object.entries(left).every(([key, value]) => JSON.stringify(value) === JSON.stringify(right[key]));
      }
      function acceptRemote(body) {
        revision = body.revision;
        const remote = body.value?.pages || {}, cleared = body.value?.cleared || {};
        const merged = Object.create(null);
        for (const [page, entry] of Object.entries(remote).slice(0, MAX_PAGES)) {
          if (page.length <= 512 && validEntry(entry)) merged[page] = entry.savedAt === stamp(entry.savedAt) ? entry : {...entry, savedAt:Date.now()};
        }
        for (const [page, at] of Object.entries(cleared).slice(0, MAX_PAGES)) rememberClear(clearedPages, page, at);
        for (const [page, clear] of storedClears()) rememberClear(clearedPages, page, encodeClear(clear));
        // Older clients wrote just an empty pages map. Only a single-page
        // artifact has an unambiguous page when that happens.
        const legacyClear = legacyCompletion(body) && typeof body.updated_at === 'string'
          ? Date.parse(body.updated_at.replace(' ', 'T') + 'Z') : 0;
        const candidates = new Set([...Object.keys(merged), ...Object.keys(pages), ...clearedPages.keys()]);
        if (isBundle) bundleCandidates(candidates);
        else candidates.add('');
        for (const page of candidates) {
          const local = readLocal(page);
          if (local && local.savedAt > (merged[page]?.savedAt || 0)) merged[page] = entryOf(local);
          const clear = clearedPages.get(page), legacyAt = page === '' ? legacyClear || 0 : 0;
          const at = Math.max(clear?.at || 0, legacyAt);
          if (!merged[page]) continue;
          if (at >= merged[page].savedAt) {
            // Completion ends playback, not an explicit bookmark this browser never saw.
            const bookmark = clear?.done && clear.at >= legacyAt ? merged[page].place.bookmark : null;
            if (bookmark && typeof bookmark === 'object') {
              const entry = merged[page] = {savedAt:merged[page].savedAt, place:{version:2, current:null, scopes:{}, bookmark}};
              try { localStorage.setItem(placeKey(page), JSON.stringify({...entry.place, savedAt:entry.savedAt})); } catch (_) {}
            } else {
              delete merged[page];
              try { localStorage.removeItem(placeKey(page)); } catch (_) {}
            }
          } else {
            clearedPages.delete(page);
            const entry = merged[page];
            try { localStorage.setItem(placeKey(page), JSON.stringify({...entry.place, savedAt:entry.savedAt})); } catch (_) {}
          }
        }
        cacheClears();
        for (const page of Object.keys(pages)) delete pages[page];
        Object.assign(pages, merged);
        const text = payload();
        const bounded = text && JSON.parse(text);
        // Ignore key ordering and local pages outside the upload budget.
        dirty = !!bounded && (!sameEntries(bounded.pages, remote) || !sameEntries(bounded.cleared || {}, cleared));
        verified = true;
      }
      function retryAfter(response) {
        const value = response?.headers?.get?.('retry-after');
        if (!value) return 0;
        const seconds = Number(value);
        const delay = Number.isFinite(seconds) ? seconds * 1000 : Date.parse(value) - Date.now();
        return Number.isFinite(delay) && delay > 0 ? Math.min(delay, 5 * 60_000) : 0;
      }
      function retryRead(minimum = 0) {
        if (disabled || verified || readRetry || started) return;
        const backoff = Math.min(5000 * (2 ** Math.min(readFailures++, 6)), 5 * 60_000);
        readRetry = setTimeout(() => { readRetry = null; load(); }, Math.max(backoff, minimum));
      }
      function load() {
        if (disabled || verified || started) return ready;
        started = true;
        if (!settled) setTimeout(() => { if (!settled) { settle(); refreshSaved(); } }, 2500);
        let retryDelay = 0;
        fetch(url, {cache:'no-store', credentials:'same-origin'}).then(async response => {
          if (response.status === 404) return {revision:0, value:null};
          if (!response.ok) {
            if ([400, 401, 403].includes(response.status)) disabled = true;
            retryDelay = retryAfter(response);
            throw new Error('state read unavailable');
          }
          const body = await response.json();
          if (!validRemote(body)) throw new Error('invalid state response');
          return body;
        }).then(body => {
          started = false; readFailures = 0;
          acceptRemote(body);
          if (!settled) settle();
          refreshSaved();
          if (dirty) schedule();
        }).catch(() => { started = false; retryRead(retryDelay); }).finally(() => { if (!settled) { settle(); refreshSaved(); } });
        return ready;
      }
      function payload() {
        const list = Object.entries(pages).sort((a, b) => b[1].savedAt - a[1].savedAt).slice(0, MAX_PAGES);
        const cleared = clearedPages.size ? clearsObject() : undefined;
        const encode = () => JSON.stringify({version:1, pages:Object.fromEntries(list), cleared});
        let text = encode();
        while (bytes(text) > MAX_BYTES && list.length > 1) { list.pop(); text = encode(); }
        if (bytes(text) > MAX_BYTES && list.length) {
          const [page, entry] = list[0];
          text = JSON.stringify({version:1, pages:{[page]:{savedAt:entry.savedAt, place:{version:2, current:entry.place.current || null, scopes:{}, bookmark:entry.place.bookmark}}}, cleared});
        }
        return bytes(text) > MAX_BYTES ? null : text;
      }
      function write(keepalive) {
        clearTimeout(timer); timer = null;
        if (disabled || !dirty) return;
        if (!verified) { retryRead(); return; }
        if (busy) { timer = setTimeout(() => { timer = null; write(keepalive); }, 1000); return; }
        const wait = blockedUntil - Date.now(); if (wait > 0) { timer = setTimeout(() => write(false), wait); return; }
        const text = payload();
        if (!text) return;
        dirty = false;
        busy = true; lastWrite = Date.now();
        const init = {method:'PUT', headers:{'content-type':'application/json'}, body:'{"value":' + text + ',"if_revision":' + revision + '}', keepalive};
        fetch(url, init).then(async response => {
          if (response.status === 409) {
            const body = await response.json().catch(() => null);
            if (body?.error === 'too_many_keys') { disabled = true; dirty = false; }
            // A legacy completion needs the GET timestamp, absent from a conflict.
            else if (validRemote(body) && !legacyCompletion(body)) { writeFailures = 0; acceptRemote(body); refreshSaved(); }
            else { verified = false; dirty = true; retryRead(); }
          } else if ([400, 401, 403, 404, 413].includes(response.status)) disabled = true;
          else if (!response.ok) {
            const backoff = Math.min(5000 * (2 ** Math.min(writeFailures++, 6)), 5 * 60_000);
            blockedUntil = Date.now() + Math.max(backoff, retryAfter(response)); dirty = true;
          }
          else {
            const body = await response.json().catch(() => null);
            if (body && Number.isSafeInteger(body.revision)) { revision = body.revision; writeFailures = 0; }
            else { verified = false; dirty = true; retryRead(); }
          }
        }).catch(() => { dirty = true; }).finally(() => { busy = false; if (dirty) schedule(); });
      }
      function schedule() {
        if (disabled || timer) return;
        timer = setTimeout(() => { timer = null; write(false); }, Math.max(500, lastWrite + 30000 - Date.now(), blockedUntil - Date.now()));
      }
      return {
        ready, load, settled: () => settled,
        save(page, stored) {
          if (disabled || page === null || !stored || !Number.isFinite(stored.savedAt)) return;
          // A new save outranks every clear this browser knows, even if this clock runs behind
          // the one that finished the page.
          const known = clearedPages.get(page)?.at || 0;
          if (known >= stored.savedAt) {
            stored.savedAt = known + 1;
            try { localStorage.setItem(placeKey(page), JSON.stringify(stored)); } catch (_) {}
          }
          const next = entryOf(stored);
          if (pages[page] && JSON.stringify(pages[page].place) === JSON.stringify(next.place) && pages[page].savedAt === next.savedAt) return;
          pages[page] = next;
          if (clearedPages.has(page)) cacheClears();
          dirty = true; schedule();
        },
        // `done` marks the end of playback. It keeps an older bookmark from another browser;
        // an explicit clear does not.
        clear(page, done) {
          if (disabled || page === null) return;
          delete pages[page];
          rememberClear(clearedPages, page, done ? {at:Date.now(), done:true} : Date.now());
          cacheClears();
          dirty = true; write(true);
        },
        flush(force) {
          if (!dirty || disabled) return;
          // Pause and stop write at once, but never more than one write every 2 s; hiding or
          // leaving the page always writes, since the page may not run again.
          const gap = lastWrite + 2000 - Date.now();
          if (gap > 0 && !force) { clearTimeout(timer); timer = setTimeout(() => { timer = null; write(false); }, gap); return; }
          write(true);
        }
      };
    })();
    function validCheckpoint(value) {
      return value && (value.version === 1 || value.version === 2) && (value.chapterIndex === undefined || Number.isInteger(value.chapterIndex) && value.chapterIndex >= 0) && typeof value.fingerprint === 'string' && value.fingerprint.length <= 100 &&
        ['page','view','selection','here','section','detail'].includes(value.mode) && Number.isInteger(value.ordinal) && value.ordinal >= 0 &&
        Number.isInteger(value.chunk) && value.chunk >= 0 && Number.isFinite(value.offset) && value.offset >= 0 && value.offset < 3600 &&
        Number.isInteger(value.start) && Number.isInteger(value.end) && value.start <= value.ordinal && value.end >= value.ordinal &&
        typeof value.voice === 'string' && Array.from(get('rate').options).some(o => o.value === value.rate) && (value.version === 1 || typeof value.scopeKey === 'string' && value.scopeKey.length <= 500);
    }
    function savedRecord() {
      const key = checkpointKey();
      if (!key) return null;
      try {
        const stored = JSON.parse(localStorage.getItem(key) || 'null');
        if (stored && stored.version === 2 && (stored.current || stored.bookmark)) return stored;
        if (validCheckpoint(stored)) return stored;
      } catch (_) {}
      return null;
    }
    function compatiblePlace(value) {
      if (!validCheckpoint(value)) return null;
      value = {...value};
      if (recordingRoot && narrationSource === 'recorded' && recordableScope(value.mode)) {
        if (value.recordingRevision !== recordingRevision) { value.chunk = 0; value.offset = 0; }
        value.voice = voice;
      } else if (!availableVoices.length) {
        return null;
      } else if (value.recorded || value.recordingRevision !== undefined) {
        value.voice = voice; value.chunk = 0; value.offset = 0;
      } else if (!Array.from(get('voice').options).some(o => o.value === value.voice)) {
        const fallback = Array.from(get('voice').options).find(o => o.value === 'pocket_alba');
        if (!fallback) return null;
        value.voice = fallback.value; value.chunk = 0; value.offset = 0;
      }
      return value;
    }
    function savedPlace() {
      try {
        const stored = savedRecord();
        let value = stored;
        if (stored && stored.version === 2 && stored.current) {
          value = stored.current;
          if (readerScopeKey && stored.scopes) {
            const scoped = stored.scopes[mode + '\u0000' + readerScopeKey];
            if (scoped) value = scoped;
          }
        }
        return compatiblePlace(value);
      } catch (_) {} return null;
    }
    function bookmarkPlace() {
      try {
        const stored = savedRecord();
        const pinned = stored?.bookmark;
        return compatiblePlace(pinned);
      } catch (_) {}
      return null;
    }
    function resumePlace() { return bookmarkPlace() || savedPlace(); }
    function atBookmark(pinned) {
      if (!pinned) return false;
      const current = checkpointAtCurrent();
      if (!current) return true;
      return current.mode === pinned.mode && current.scopeKey === pinned.scopeKey &&
        current.chapterIndex === pinned.chapterIndex && current.ordinal === pinned.ordinal &&
        current.chunk === pinned.chunk && Math.floor(current.offset) === Math.floor(pinned.offset);
    }
    // Seconds from the start of the saved chapter or page, or null when only the block is known.
    function placeSeconds(place) {
      if (place.recorded && place.recordingRevision === recordingRevision && Number.isFinite(place.chapterTime)) return place.chapterTime;
      return place.ordinal === 0 && place.chunk === 0 ? place.offset : null;
    }
    // Opening the player can store a place before anything has been heard.
    function placeHasProgress(place) {
      if (!place) return false;
      const seconds = placeSeconds(place), first = chapterOrder.length ? chapterOrder[0] : 0;
      return seconds === null || seconds >= 1 || Number.isInteger(place.chapterIndex) && place.chapterIndex !== first;
    }
    // Play continues an automatic place only for the same kind of reading; see startFromSaved().
    function playContinues() {
      const place = ['page','section'].includes(mode) ? savedPlace() : null;
      return place?.mode === mode && placeHasProgress(place);
    }
    function refreshSaved() {
      const pinned = bookmarkPlace(), place = pinned || savedPlace(), saved = !!place;
      get('resume').hidden = false;
      get('resume').disabled = !saved || !ready || !enabled || !!extraction;
      get('mini-resume').hidden = !saved || !!queue.length || !!extraction;
      get('mini-resume').disabled = get('resume').disabled;
      get('save').disabled = (pinned ? !placeSync.settled() : loaded !== position || !queueKey || !contentFingerprint) ||
        mode === 'selection' || previewEnd !== null || previewRequested || !!restoring;
      get('save').textContent = atBookmark(pinned) ? 'Clear saved place' : 'Save place';
      const stamp = get('saved-at');
      stamp.hidden = !pinned && !placeHasProgress(place);
      if (stamp.hidden) { stamp.textContent = ''; return; }
      const chapterTime = place.recorded && place.recordingRevision === recordingRevision && Number.isFinite(place.chapterTime);
      const seconds = placeSeconds(place);
      stamp.textContent = seconds !== null && seconds < 1 ? 'Saved at the start' : chapterTime ? 'Saved at ' + timeLabel(place.chapterTime) :
        'Saved at block ' + (place.ordinal + 1) + ' · ' + timeLabel(place.offset);
    }
    function mediaOffset() {
      if (recording && loaded === position) return Math.max(0, audio.currentTime - recording.cues[position].startMs / 1000);
      if (!stream) return loaded === position ? audio.currentTime || 0 : pendingSeek;
      let offset = stream.baseOffset;
      for (const f of stream.frames) offset += f.played ? f.buffer.duration : Math.min(f.buffer.duration, f.offset + (f.source ? Math.max(0, audioContext.currentTime - f.start - (stream.latency || 0)) * f.rate : 0));
      return offset;
    }
    // Synthesized durations are media seconds at 1×. Unplayed blocks are estimated from their text,
    // calibrated against blocks already heard (about 15 characters a second before any are known).
    function charsPerSecond() {
      let chars = 0, secs = 0;
      durations.forEach((seconds, index) => { if (queue[index] && seconds > 0) { chars += queue[index].text.length; secs += seconds; } });
      return secs >= 5 && chars > 0 ? chars / secs : 15;
    }
    function blockSeconds(index, cps = charsPerSecond()) { return durations.get(index) ?? (queue[index] ? queue[index].text.length / cps : 0); }
    function progressFields() {
      if (!queue.length) return {};
      if (!progressCache || progressCache.queue !== queue || progressCache.known !== durations.size) {
        const cps = charsPerSecond(), starts = [0]; queue.forEach((_, index) => starts.push(starts[index] + blockSeconds(index, cps)));
        progressCache = {queue, known:durations.size, starts};
      }
      const at = Math.min(position, queue.length), starts = progressCache.starts, total = starts[queue.length];
      const within = at < queue.length ? Math.min(Math.max(0, mediaOffset()), Math.max(0, starts[at + 1] - starts[at])) : 0;
      const result = recording ? {position:Math.min(recording.duration, audio.currentTime), duration:recording.duration} :
        {position:Math.min(total, starts[at] + within), duration:total};
      const chapterAt = chapter && Number.isInteger(chapter.index) ? chapterOrder.indexOf(chapter.index) : -1;
      if (chapterAt >= 0) result.chapterIndex = chapterAt;
      return result;
    }
    function failureReason(error) {
      const text = String(error && error.message || '');
      if ((typeof navigator !== 'undefined' && navigator.onLine === false) || error?.name === 'TypeError' || /interrupted/i.test(text)) return 'No connection';
      if (/busy/i.test(text)) return 'Speech is busy';
      if (/Audio playback failed/i.test(text)) return 'Audio playback failed';
      return 'Speech is unavailable';
    }
    function checkpointAtCurrent() {
      const entry = queue[position];
      if (!entry || !queueKey || !contentFingerprint || (playbackConfig?.mode || mode) === 'selection' || previewEnd !== null || previewRequested || restoring || loaded !== position) return null;
      const checkpoint = {version:2, fingerprint:contentFingerprint, ordinal:entry.ordinal, chunk:entry.chunk, offset:mediaOffset(), start:scopeStart, end:scopeEnd, chapterIndex:chapter?.index, voice:playbackConfig?.voice || voice, rate:get('rate').value, mode:playbackConfig?.mode || mode, scopeKey:readerScopeKey, style:playbackConfig?.style || get('style').value, custom:playbackConfig?.custom ?? get('custom').value};
      if (recording) { checkpoint.recorded = true; checkpoint.recordingRevision = recordingRevision; checkpoint.chapterTime = audio.currentTime; }
      return checkpoint;
    }
    function updateStoredPlace(checkpoint, field) {
      if (!checkpoint || !queueKey) return false;
      try {
        let stored = null; try { stored = JSON.parse(localStorage.getItem(queueKey) || 'null'); } catch (_) {}
        if (!stored || stored.version !== 2) stored = {version:2, current:null, scopes:{}};
        if (!stored.scopes || typeof stored.scopes !== 'object') stored.scopes = {};
        const scopeId = checkpoint.mode + '\u0000' + checkpoint.scopeKey;
        if (field === 'bookmark') { stored.bookmark = checkpoint; stored.savedAt = Date.now(); }
        else {
          if (JSON.stringify(stored.current) !== JSON.stringify(checkpoint) || !Number.isFinite(stored.savedAt)) stored.savedAt = Date.now();
          stored.current = checkpoint; stored.scopes[scopeId] = checkpoint;
          const keys = Object.keys(stored.scopes); while (keys.length > 12) delete stored.scopes[keys.shift()];
        }
        localStorage.setItem(queueKey, JSON.stringify(stored));
        placeSync.save(pageOfKey(queueKey), stored);
      } catch (_) { return false; }
      refreshSaved();
      return true;
    }
    // Pause and explicit seeks already save. A timer or page exit must not
    // stamp this paused player over a later save from a different tab.
    let savedEpoch = -1, savedPosition = -1;
    function savePlace(passive = false) {
      if (passive && !wants && savedEpoch === epoch && savedPosition === position) return false;
      if (!updateStoredPlace(checkpointAtCurrent(), 'current')) return false;
      savedEpoch = epoch; savedPosition = position;
      return true;
    }
    function saveBookmark() { return updateStoredPlace(checkpointAtCurrent(), 'bookmark'); }
    // One explicit bookmark per page survives progress updates and the end of playback.
    function clearPlace(key, manual) {
      if (!key) return false;
      try {
        const record = JSON.parse(localStorage.getItem(key) || 'null');
        if (record?.version !== 2) return false;
        if (manual) delete record.bookmark;
        else { record.current = null; record.scopes = {}; }
        if (record.current || record.bookmark) {
          record.savedAt = Date.now();
          localStorage.setItem(key, JSON.stringify(record));
          placeSync.save(pageOfKey(key), record);
          placeSync.flush();
        } else {
          localStorage.removeItem(key);
          placeSync.clear(pageOfKey(key), !manual);
        }
      } catch (_) { return false; }
      refreshSaved();
      return true;
    }
    function cancelSleep() { sleepDeadline = 0; sleepBoundary = null; get('sleep').value = 'off'; get('sleep-hint').textContent = ''; }
    function armSleep() {
      const choice = get('sleep').value;
      if (/^\d+$/.test(choice) && !sleepDeadline) sleepDeadline = Date.now() + Number(choice) * 60000;
      if (choice === 'section' && sleepBoundary === null && queue[position]) sleepBoundary = queue[position].sectionEndOrdinal;
    }
    function mayContinue(index) { return !(get('sleep').value === 'section' && sleepBoundary !== null && queue[index]?.ordinal > sleepBoundary); }
    function checkSleep() {
      if (sleepDeadline && Date.now() >= sleepDeadline) { stop('Sleep timer ended. Your place is saved.'); cancelSleep(); return true; }
      get('sleep-hint').textContent = sleepDeadline ? Math.ceil((sleepDeadline - Date.now()) / 60000) + ' min remaining' : '';
      return false;
    }
    setInterval(() => { checkSleep(); savePlace(true); if (nativeProgress && wants) mirrorNative(); }, 2000);
    window.addEventListener('pagehide', () => { stop('Paused', true); placeSync.flush(true); });
    document.addEventListener('visibilitychange', () => { checkSleep(); savePlace(true); if (document.visibilityState === 'hidden') placeSync.flush(true); });

    const readingStyles = {
      calm: 'Read as a calm audiobook narrator. Use consistent pacing, restrained emotion, and natural sentence endings. Avoid exaggerated emphasis and dramatic pitch changes.',
      neutral: 'Read clearly with an even, neutral delivery, consistent pacing, and natural pauses. Keep emotional expression minimal.',
      expressive: 'Read expressively with natural emotional variation appropriate to the text, clear phrasing, and varied emphasis.'
    };
    let previewEnd = null, previewStart = 0, previewRequested = false;
    let cast = null, roleVoices = {}, characterVoices = true, availableVoices = [], voiceGains = new Map(), preferences = {}, pendingCast;
    function supportsStyle(chosenVoice = voice) { return !recordedMode() && (chosenVoice === 'qwen_ryan' || chosenVoice === 'qwen_aiden'); }
    function instructions(chosenVoice = voice) { return supportsStyle(chosenVoice) ? (get('style').value === 'custom' ? get('custom').value.trim() : readingStyles[get('style').value] || '') : ''; }
    function speechBody(text, chosenVoice) {
      const body = { text, voice: chosenVoice };
      if (supportsStyle(chosenVoice) && instructions(chosenVoice)) body.instructions = instructions(chosenVoice);
      return JSON.stringify(body);
    }
    function updateStyle() {
      get('style-panel').hidden = !supportsStyle();
      get('custom-label').hidden = get('style').value !== 'custom';
      get('style-hint').textContent = ({ calm: 'Steady pacing, restrained emotion, gentle emphasis.', neutral: 'Clear, even delivery with minimal emotion.', expressive: 'More variation in tone and emphasis.', default: 'Uses the model’s own delivery, without style instructions.', custom: 'Up to 500 characters. Style guides delivery; results can vary.' })[get('style').value];
      paint();
    }
    try {
      const saved = JSON.parse(localStorage.getItem('artifact-reader-style') || 'null');
      if (saved && ['calm','neutral','expressive','default','custom'].includes(saved.style)) get('style').value = saved.style;
      if (saved && typeof saved.custom === 'string') get('custom').value = saved.custom.slice(0,500);
    } catch (_) {}
    let savedVoice = '';
    try {
      const saved = JSON.parse(localStorage.getItem('artifact-reader-preferences') || 'null');
      if (saved && typeof saved === 'object') preferences = saved;
      if (preferences && typeof preferences.voice === 'string') savedVoice = preferences.voice;
      if (saved && Array.from(get('rate').options).some(option => option.value === saved.rate)) get('rate').value = saved.rate;
      if (saved && ['natural','short','off'].includes(saved.pauses)) get('pauses').value = saved.pauses;
    } catch (_) {}
    function savePreferences() {
      try { localStorage.setItem('artifact-reader-preferences', JSON.stringify({...preferences, voice:voice || savedVoice, rate: get('rate').value, pauses:get('pauses').value})); } catch (_) {}
    }
    function defaultRoleVoices(nextCast, voices, mainVoice) {
      const ids = voices.map(item => typeof item === 'string' ? item : item.id).filter(Boolean), result = {};
      const family = String(mainVoice || '').split('_')[0], used = new Set();
      for (const role of nextCast.roles) {
        if (role.id === nextCast.default) { result[role.id] = ''; continue; }
        const suggested = (role.suggest || []).find(id => ids.includes(id));
        if (suggested) { result[role.id] = suggested; used.add(suggested); continue; }
        const candidates = ids.filter(id => id !== mainVoice && !used.has(id));
        const chosen = candidates.find(id => id.split('_')[0] === family) || candidates[0] || '';
        result[role.id] = chosen; if (chosen) used.add(chosen);
      }
      return result;
    }
    function validCast(value) {
      if (!value || value.version !== 1 || !Array.isArray(value.roles) || value.roles.length < 1 || value.roles.length > 24 || typeof value.default !== 'string') return null;
      const ids = new Set(), roles = [];
      for (const role of value.roles) {
        if (!role || !/^[a-z][a-z0-9_-]{0,31}$/.test(role.id) || ids.has(role.id) || typeof role.label !== 'string' || !role.label.trim() || role.label.length > 60 || typeof role.description !== 'string' || role.description.length > 160 || !Array.isArray(role.suggest) || role.suggest.length > 4 || role.suggest.some(id => typeof id !== 'string' || id.length > 64 || !/^[a-z0-9_]+$/.test(id))) return null;
        ids.add(role.id); roles.push({id:role.id,label:role.label,description:role.description,suggest:role.suggest});
      }
      return ids.has(value.default) ? {version:1,default:value.default,roles} : null;
    }
    function voiceFor(entry) { return characterVoices && cast && entry?.role && roleVoices[entry.role] ? roleVoices[entry.role] : voice; }
    function discardFutureVoiceAudio() {
      for (const index of cache.keys()) if (index > position) cache.delete(index);
      for (const [index, work] of streamRequests) if (index > position) { work.then(response => response.body?.cancel()).catch(() => {}); streamRequests.delete(index); }
      for (const index of [...aheadJobs.keys()]) if (index > position) forgetAhead(index);
      fillAhead();
    }
    function saveCastPreferences() {
      if (!cast) return;
      const casts = preferences.casts && typeof preferences.casts === 'object' ? preferences.casts : {};
      casts[artifactId] = {roles:cast.roles.map(role => role.id), enabled:characterVoices, voices:roleVoices};
      preferences = {...preferences, casts}; savePreferences();
    }
    function previewRole(role) {
      const chosenVoice = voiceFor({role:role.id});
      fetch('/' + encodeURIComponent(artifactId) + '/speech', {method:'POST',headers:{'content-type':'application/json'},body:speechBody(role.description || ('This is ' + role.label + '.'), chosenVoice)})
        .then(response => response.ok ? response.arrayBuffer() : Promise.reject()).then(buffer => { const sample = new Audio(URL.createObjectURL(new Blob([buffer],{type:'audio/wav'}))); sample.addEventListener('ended',()=>URL.revokeObjectURL(sample.src),{once:true}); return sample.play(); }).catch(() => status('Voice preview is unavailable.'));
    }
    function renderCast(nextCast) {
      // Role defaults depend on the voice list; wait for it rather than saving empty choices.
      if (nextCast && !availableVoices.length && !recordingRoot) { pendingCast = nextCast; return; }
      pendingCast = undefined;
      const signatureOf = value => value ? JSON.stringify(value) : '';
      if (cast && signatureOf(validCast(nextCast)) === signatureOf(cast)) return;
      cast = validCast(nextCast); const section = get('cast'), rows = get('cast-roles');
      rows.replaceChildren(); section.hidden = !cast;
      if (!cast) { roleVoices = {}; characterVoices = true; return; }
      const saved = preferences.casts?.[artifactId];
      const defaults = defaultRoleVoices(cast, availableVoices, voice);
      roleVoices = {...defaults};
      if (saved && Array.isArray(saved.roles) && saved.roles.join('\u0000') === cast.roles.map(role => role.id).join('\u0000')) {
        characterVoices = saved.enabled !== false;
        for (const role of cast.roles) if (saved.voices && (saved.voices[role.id] === '' || availableVoices.some(item => item.id === saved.voices[role.id]))) roleVoices[role.id] = saved.voices[role.id];
      } else characterVoices = true;
      get('character-voices').checked = characterVoices;
      for (const role of cast.roles) {
        const row = document.createElement('div'); row.className = 'vreader-cast-role';
        const title = document.createElement('strong'); title.textContent = role.label;
        const description = document.createElement('p'); description.textContent = role.description || ('This is ' + role.label + '.');
        const select = document.createElement('select'); select.setAttribute('aria-label', role.label + ' voice'); select.dataset.role = role.id; select.appendChild(new Option('Main voice',''));
        appendVoiceOptions(select); select.value = roleVoices[role.id] || '';
        select.addEventListener('change', () => { roleVoices[role.id] = select.value; discardFutureVoiceAudio(); saveCastPreferences(); paint(); });
        const preview = document.createElement('button'); preview.type = 'button'; preview.className = 'vreader-control'; preview.textContent = 'Preview'; preview.addEventListener('click', () => previewRole(role));
        row.append(title, description, select, preview); rows.appendChild(row);
      }
      get('character-voices').onchange = () => { characterVoices = get('character-voices').checked; discardFutureVoiceAudio(); saveCastPreferences(); paint(); };
    }
    function styleChanged() {
      stop('Style changed. Play or preview this paragraph.', true);
      try { localStorage.setItem('artifact-reader-style', JSON.stringify({ style: get('style').value, custom: get('custom').value })); } catch (_) {}
      updateStyle();
    }
    function preparePreview() {
      previewStart = position;
      const block = queue[position]?.block;
      while (position > 0 && queue[position - 1].block === block) position--;
      previewEnd = position;
      while (previewEnd < queue.length && queue[previewEnd].block === block) previewEnd++;
    }
    const send = (type, fields) => postToFrame(type, fields);
    function status(text) {
      get('status').textContent = text;
      const chapterSuffix = recording && chapter ? ' · ' + chapter.label : '';
      const compactStatus = chapterSuffix && text.endsWith(chapterSuffix) ? text.slice(0, -chapterSuffix.length) : text;
      get('mini-status').textContent = compactStatus;
      get('mini-status').title = compactStatus;
    }
    function announceNarration(text) { get('narration-status').textContent = text; }
    function readingMessage() {
      const entry = queue[position];
      const label = chapter?.label || entry?.sectionLabel || (entry ? 'block ' + (entry.ordinal + 1) : '');
      const role = cast && entry?.role ? cast.roles.find(item => item.id === entry.role) : null;
      if (recording) return (wants ? 'Playing' : 'Paused') + (label ? ' · ' + label : '');
      const roleText = role ? role.label + ' · ' + (availableVoices.find(item => item.id === voiceFor(entry))?.name || voiceFor(entry)) : '';
      return (wants ? 'Reading' : 'Paused') + (roleText ? ' · ' + roleText : label ? ' · ' + label : '');
    }
