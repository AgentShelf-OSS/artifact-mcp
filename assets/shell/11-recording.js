    // A recording uses the same text queue and saved places as live speech.
    // Only the trusted shell chooses the URL. No URL or file name comes from the frame.
    let recordingRoot = '', recordingRevision = null, recordingManifest = null, recording = null;
    let narrationSource = 'recorded';
    function recordableScope(scope) { return scope === 'page' || scope === 'here'; }
    function recordedMode() {
      return !!recordingRoot && narrationSource === 'recorded' && recordableScope(mode);
    }
    function showNarration() {
      box.classList.toggle('is-recorded', recordedMode());
      const select = get('narration');
      select.parentElement.hidden = !availableVoices.length || !recordableScope(mode);
      select.value = recordedMode() ? 'recorded' : 'live';
    }
    function offerRecording(revision) {
      if (historicalView || !Number.isSafeInteger(revision) || revision < 1 || revision !== Number(shellConfig.revision)) return;
      recordingRoot = '/' + encodeURIComponent(artifactId) + '/speech/audiobook/' + revision + '/';
      recordingRevision = revision;
      const label = document.createElement('label');
      label.textContent = 'Narration ';
      const select = document.createElement('select');
      select.id = 'vreader-narration';
      select.append(new Option('Recorded audiobook', 'recorded'));
      select.append(new Option('Live voices', 'live'));
      label.append(select);
      listeningSettings.prepend(label);
      get('voice').parentElement.classList.add('vreader-live-setting');
      get('pauses').parentElement.classList.add('vreader-live-setting');
      select.onchange = () => {
        if (select.value === narrationSource || !availableVoices.length || !recordableScope(mode)) return;
        const source = select.value;
        const name = source === 'live' ? 'Live voices' : 'Recorded audiobook';
        switchNarration(source, name + ' selected. Press Play to restart this passage.', false);
      };
      showNarration();
    }
    function narrationQueue(blocks) {
      return readingQueue(blocks, cast, recordedMode() ? () => 'pocket_recorded' : voiceFor);
    }
    function switchNarration(source, message, playing) {
      const entry = queue[position];
      stop(message, !!entry);
      narrationSource = source;
      if (entry) {
        queue = narrationQueue(sourceBlocks).filter(item => item.ordinal >= scopeStart && item.ordinal <= scopeEnd);
        position = queue.findIndex(item => item.ordinal === entry.ordinal);
        if (position < 0) position = 0;
        durations.clear(); progressCache = null;
        if (queue[position]) send('reader:highlight', {id:queue[position].id});
      }
      announceNarration(message);
      wants = playing;
      updateStyle();
      if (wants) {
        const context = streamingVoice() ? ensureAudioContext() : null;
        if (context?.state === 'suspended') context.resume().catch(() => {});
        loadCurrent();
      }
    }
    function matchRecording(track, fingerprint, entries) {
      if (!track || !fingerprint || track.fingerprint !== fingerprint || !Array.isArray(track.cues) ||
          !Number.isSafeInteger(track.durationMs) || track.durationMs <= 0 || track.durationMs > 86400000 || !entries.length) return null;
      const first = track.cues.findIndex(c => c?.ordinal === entries[0].ordinal && c.chunk === entries[0].chunk);
      if (first < 0 || track.cues.length !== first + entries.length) return null;
      const cues = track.cues.slice(first);
      for (const [i, entry] of entries.entries()) {
        const cue = cues[i];
        if (!cue || cue.ordinal !== entry.ordinal || cue.chunk !== entry.chunk ||
            !Number.isSafeInteger(cue.startMs) || cue.startMs < 0 || cue.startMs >= track.durationMs ||
            (i && cue.startMs <= cues[i - 1].startMs)) return null;
        if (cue.words !== undefined && (!Array.isArray(cue.words) || cue.words.length > 2000 ||
            !cue.words.every(w => Array.isArray(w) && w.length === 3 && w.every(Number.isSafeInteger) &&
              w[0] >= 0 && w[1] >= 0 && w[1] < w[2] && w[2] <= entry.text.length))) return null;
      }
      return cues;
    }
    function clearRecording() {
      if (recording) cancelAnimationFrame(recording.frame);
      recording = null;
      audio.ontimeupdate = audio.onseeked = audio.onloadedmetadata = null;
    }
    function recordingFailed() {
      recordingManifest = null;
      if (availableVoices.length) {
        switchNarration('live', wants ? 'Recording unavailable. Continuing this passage with live voices.' :
          'Recording unavailable. Press Play to restart this passage with live voices.', wants);
      } else {
        const offset = mediaOffset();
        stop('Recording unavailable. Press Play to retry.', true, 'Recording unavailable');
        pendingSeek = offset;
      }
    }
    function seekRecording(seconds) {
      if (!recording || loaded < 0) return false;
      audio.currentTime = Math.max(recording.cues[0].startMs / 1000, Math.min(seconds, recording.duration));
      recording.word = -1;
      send('reader:highlight', {id:queue[position].id});
      audio.ontimeupdate();
      savePlace(); placeSync.flush(); paint();
      return true;
    }
    async function loadRecording(token, index) {
      if (!recordingManifest) {
        const result = await fetch(recordingRoot + 'manifest.json', {signal:controller.signal, cache:'no-store', redirect:'error'});
        if (!result.ok) throw new Error('Recording unavailable');
        const manifest = await result.json();
        if (epoch !== token) return;
        if (manifest?.version !== 1 || !Array.isArray(manifest.chapters) || manifest.chapters.length > 500) throw new Error('Invalid recording');
        recordingManifest = manifest;
      }
      const track = recordingManifest.chapters[chapter?.index];
      const cues = matchRecording(track, contentFingerprint, queue);
      if (!cues) throw new Error('Recording does not match this chapter');
      const state = recording = {cues, duration:track.durationMs / 1000, frame:0, word:-1};
      const start = cues[index].startMs / 1000;
      cues.forEach((cue, i) => durations.set(i, ((cues[i+1]?.startMs ?? track.durationMs) - cue.startMs) / 1000));
      progressCache = null;
      function sync() {
        if (recording !== state || loaded < 0 || epoch !== token) return;
        const time = audio.currentTime * 1000;
        let next = position;
        while (next + 1 < cues.length && cues[next + 1].startMs <= time) next++;
        while (next > 0 && cues[next].startMs > time) next--;
        if (next !== position) {
          if (!mayContinue(next) || (previewEnd !== null && next >= previewEnd)) {
            audio.pause(); savePlace(); position = next; loadCurrent(); return;
          }
          position = loaded = next; state.word = -1;
          send('reader:highlight', {id:queue[next].id});
          status(readingMessage()); paint();
        }
        const cue = cues[next], words = cue.words;
        if (!Array.isArray(words)) return;
        const word = words.findLastIndex(w => w[0] <= time - cue.startMs);
        if (word < 0) { if (state.word >= 0) send('reader:highlight', {id:queue[next].id}); state.word = -1; return; }
        if (word === state.word) return;
        state.word = word;
        if (get('replay').disabled) get('mini-replay').hidden = get('replay').disabled = replaySentenceStart() === null;
        const [, from, to] = words[word];
        highlightSpokenWord(queue[next], from, to);
      }
      function animate() {
        if (recording !== state) return;
        if (!audio.paused) sync();
        if (recording === state) state.frame = requestAnimationFrame(animate);
      }
      audio.onloadedmetadata = () => {
        if (epoch !== token || recording !== state) return;
        if (!Number.isFinite(audio.duration) || Math.abs(audio.duration - track.durationMs / 1000) > 0.5) return recordingFailed();
        state.duration = Math.min(state.duration, audio.duration);
        audio.currentTime = Math.min(start + pendingSeek, start + durations.get(index) - 0.001, state.duration);
        pendingSeek = 0; loading = false; loaded = index;
        audio.playbackRate = Number(get('rate').value);
        audio.ontimeupdate = audio.onseeked = sync;
        animate(); status(readingMessage()); paint();
        if (wants) playLoaded();
      };
      audio.onended = () => {
        if (epoch !== token || recording !== state) return;
        savePlace(); position = queue.length; loaded = -1;
        clearRecording();
        if (wants) loadCurrent();
      };
      audio.src = recordingRoot + chapter.index + '.mp3';
    }
