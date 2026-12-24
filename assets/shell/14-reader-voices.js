    // ADR-0020: with many voices, search and filter the list by catalog tags; saved voices are
    // kept in this browser for every artifact.
    const FAVORITES_KEY = 'artifact-reader-favorite-voices';
    function favoriteVoices() { try { const list = JSON.parse(localStorage.getItem(FAVORITES_KEY) || '[]'); return Array.isArray(list) ? list.filter(v => typeof v === 'string').slice(0, 200) : []; } catch (_) { return []; } }
    function setFavorites(list) { try { localStorage.setItem(FAVORITES_KEY, JSON.stringify(list.slice(0, 200))); } catch (_) {} }
    // One builder for every voice menu (main voice and character roles), so they always offer the
    // same voices, grouped and labelled the same way: saved voices first, then each engine, with
    // the Pocket list alphabetical.
    function voiceGroupLabel(item) { return item.provider || (/pocket/i.test(item.id + ' ' + item.name) ? 'Pocket TTS' : /^raven_/.test(item.id) ? 'RAVEN trial' : /qwen/i.test(item.id + ' ' + item.name) ? 'Qwen3-TTS' : /^moss_/.test(item.id) ? 'MOSS-TTS-Nano' : 'Kokoro'); }
    function voiceName(item) { return item.name.replace(/ · (Kokoro|Pocket|RAVEN|Qwen|MOSS(?:-TTS Nano)?)(?: TTS)?/i, ''); }
    function voiceOptionLabel(item) { const tags = item.tags || {}, details = [tags.accent, tags.style].filter(Boolean).join(', '); return voiceName(item) + (details ? ' (' + details + ')' : ''); }
    function appendVoiceOptions(select) {
      const favorites = favoriteVoices(), groups = new Map(), saved = [];
      for (const item of availableVoices) {
        if (favorites.includes(item.id)) { saved.push(item); continue; }
        const label = voiceGroupLabel(item); if (!groups.has(label)) groups.set(label, []); groups.get(label).push(item);
      }
      const add = (label, items) => { if (!items.length) return; const group = document.createElement('optgroup'); group.label = label; items.forEach(item => group.appendChild(new Option(voiceOptionLabel(item), item.id))); select.appendChild(group); };
      add('Saved voices', saved.sort((a, b) => favorites.indexOf(a.id) - favorites.indexOf(b.id)));
      groups.forEach((items, label) => add(label, label === 'Pocket TTS' ? items.slice().sort((a, b) => voiceOptionLabel(a).localeCompare(voiceOptionLabel(b))) : items));
    }
    function renderVoiceOptions(keep) {
      const select = get('voice'), current = keep || select.value;
      select.textContent = '';
      appendVoiceOptions(select);
      if (current && Array.from(select.options).some(option => option.value === current)) select.value = current;
      const save = get('voice-save'); if (save) { const savedNow = favoriteVoices().includes(select.value); save.textContent = savedNow ? 'Saved voice' : 'Save this voice'; save.setAttribute('aria-pressed', String(savedNow)); }
      refreshRoleOptions();
    }
    // Character role menus follow the same list; rebuilt when saved voices change.
    function refreshRoleOptions() {
      const rows = get('cast-roles'); if (!rows) return;
      rows.querySelectorAll('select[data-role]').forEach(select => { const value = select.value; select.textContent = ''; select.appendChild(new Option('Main voice', '')); appendVoiceOptions(select); select.value = value; });
    }
    function setupFinder() {
      const dialog = get('voice-dialog'), browse = get('browse-voices'), select = get('voice');
      const search = get('voice-search'), gender = get('voice-type'), accent = get('voice-accent'), saved = get('voice-saved');
      const list = get('voice-list');
      // Built-in Kokoro names carry the accent and their voice codes encode the
      // voice type. Prefer explicit catalog metadata whenever supplied.
      const choices = availableVoices.map(item => {
        const kokoro = / · Kokoro \(([^)]+)\)$/.exec(item.name);
        const code = kokoro && /^[ab]([fm])_/.exec(item.id);
        const tags = item.tags || {};
        const gender = tags.gender || (code ? (code[1] === 'f' ? 'female' : 'male') : '');
        const accent = tags.accent || kokoro?.[1];
        const name = kokoro ? item.name.slice(0, kokoro.index) : voiceName(item);
        const details = [tags.style, accent, gender, item.provider].filter(Boolean).join(' · ');
        return {id:item.id, name, gender, accent, details, searchText:(item.name + ' ' + details).toLowerCase()};
      });
      const accents = Array.from(new Set(choices.map(v => v.accent).filter(Boolean))).sort();
      accent.closest('label').hidden = !accents.length;
      gender.closest('label').hidden = !choices.some(v => v.gender);
      accents.forEach(value => accent.add(new Option(value, value)));

      // Filtering the dialog must never change the player's voice or the character menus.
      function renderRows() {
        const favorites = favoriteVoices(), query = search.value.trim().toLowerCase();
        const rows = document.createDocumentFragment();
        for (const item of choices) {
          const selected = item.id === select.value;
          if (selected) get('voice-name').textContent = item.name;
          if (gender.value && item.gender !== gender.value) continue;
          if (accent.value && item.accent !== accent.value) continue;
          if (saved.checked && !favorites.includes(item.id)) continue;
          if (query && !item.searchText.includes(query)) continue;
          const row = document.createElement('button');
          row.type = 'button';
          row.value = item.id;
          row.setAttribute('aria-pressed', String(selected));
          row.innerHTML = '<span aria-hidden="true"></span><span><strong></strong><small></small></span>';
          row.firstChild.textContent = item.name.trim()[0] || '♪';
          row.querySelector('strong').textContent = item.name;
          row.querySelector('small').textContent = item.details;
          if (selected) row.append('Selected');
          rows.append(row);
        }
        const count = rows.childElementCount;
        get('voice-count').textContent = count ? count + ' of ' + availableVoices.length + ' voices' : 'No voices match these filters.';
        list.replaceChildren(rows);
        list.scrollTop = 0;
      }
      get('finder').addEventListener('input', renderRows);
      get('voice-save').addEventListener('click', () => {
        const favorites = favoriteVoices(), at = favorites.indexOf(select.value);
        if (at >= 0) favorites.splice(at, 1);
        else favorites.unshift(select.value);
        setFavorites(favorites);
        renderVoiceOptions();
        renderRows();
      });
      browse.hidden = availableVoices.length === 0;
      browse.onclick = () => {
        cancelVoicePreview();
        search.value = gender.value = accent.value = '';
        saved.checked = false;
        renderRows();
        // Native dialog restoration is synchronous. A delayed close handler
        // could steal focus after the user has already left the reader.
        browse.focus({preventScroll:true});
        dialog.showModal();
        search.focus();
      };
      list.addEventListener('click', event => {
        const row = event.target.closest('button');
        if (!row) return;
        if (row.value !== select.value) {
          select.value = row.value;
          select.dispatchEvent(new Event('change', {bubbles:true}));
        }
        dialog.close();
      });
      get('voice-dialog-close').onclick = () => dialog.close();
    }
    // Keep the one reader-ready promise pending through a single retry. The
    // rest of the viewer can be used while the catalog is unavailable.
    async function voiceCatalog() {
      const url = '/' + encodeURIComponent(artifactId) + '/speech/voices';
      let response = await fetch(url);
      const delay = viewerRetryDelay(response);
      if (delay) {
        await new Promise(resolve => setTimeout(resolve, delay));
        response = await fetch(url);
      }
      return response.ok ? response.json() : null;
    }
    function loadVoices() { return voiceCatalog().then(data => {
      availableVoices = data?.enabled && Array.isArray(data.voices) ? data.voices.filter(item => item && typeof item.id === 'string' && typeof item.name === 'string') : [];
      offerRecording(data?.audiobookRevision);
      if (!availableVoices.length && !recordingRoot) { box.hidden = true; return; }
      if (!availableVoices.length) {
        for (const option of get('mode').options) option.disabled = !['page','here'].includes(option.value);
      }
      voiceGains = new Map(availableVoices.filter(item => Number.isFinite(item.gainDb)).map(item => [item.id, item.gainDb]));
      if (pendingCast) renderCast(pendingCast);
      renderVoiceOptions(savedVoice); setupFinder();
      if (Array.from(get('voice').options).some(option => option.value === savedVoice)) get('voice').value = savedVoice;
      voice = get('voice').value; enabled = true; toggle.disabled = false; toggle.hidden = menuGroup.hidden = false; menuGroup.querySelectorAll('button').forEach(button => { button.hidden = false; }); placeSync.load(); updateStyle(); send('reader:hello'); paint();
    }).catch(() => { box.hidden = true; }); }
    get('toggle').disabled = true; box.hidden = false; get('status').textContent = 'Loading voices…';
    paint();
    function setCaptureActive(active) {
      active = active === true;
      if (captureActive === active) return;
      captureActive = active;
      paintViewerDevices();
      if (active) {
        stop('Reading paused while casting. Your place is saved.', true);
        box.inert = toggle.inert = true; menuGroup.querySelectorAll('button').forEach(button => { button.disabled = true; });
      } else {
        box.inert = toggle.inert = false; menuGroup.querySelectorAll('button').forEach(button => { button.disabled = false; });
        paint();
      }
    }
    return { setCaptureActive, loadVoices, canListen: () => enabled && !captureActive };
  }
  nativeReader=createNativeReader();
  function scheduleOptionalViewerWork(callback){
    if(typeof window.requestIdleCallback==='function'){window.requestIdleCallback(callback,{timeout:2000});return;}
    setTimeout(callback,0);
  }
  const readerReady = new Promise(resolve => {
    scheduleOptionalViewerWork(() => resolve(nativeReader?.loadVoices()));
  });
  // A manual navigation supersedes the URL even if the new panel has
  // already been closed by the time the optional voice request finishes.
  const initialPanel = new URLSearchParams(window.location.search).get('panel');
  let pendingReader = initialPanel === 'listen' || initialPanel === 'reader';
  function cancelReaderEntry(event) {
    if (event.isTrusted && event.target.closest?.('a[href],button,select,input,[role="menuitem"]')) pendingReader = false;
  }
  if (pendingReader) document.addEventListener('click', cancelReaderEntry, true);
  readerReady.then(function(){
    document.removeEventListener('click', cancelReaderEntry, true);
    if (!nativeReader) return;
    paintViewerDevices();
    if (!pendingReader || new URLSearchParams(window.location.search).get('panel') !== initialPanel) return;
    if (activeInspector || document.querySelector('#viewer-devices:not([hidden]), [data-ui="personal-settings"]:not([hidden]), dialog[open]')) return;
    if (!nativeReader.canListen()) { announce('Listening is unavailable for this artifact.', true); return; }
    moreMenu.querySelector(initialPanel === 'listen' ? '[data-reader-menu="compact"]' : '[data-reader-menu="full"]').click();
  });
