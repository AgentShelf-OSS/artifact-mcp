// The Listen player. `reader-parts.txt` lists the parts of this script, which the viewer loads
// from the shared asset cache after the artifact is up. See `14-reader-start.js`.
// The trusted shell owns audio; the sandbox supplies bounded text snapshots.
window.createArtifactReader = function createNativeReader(shell) {
    // `commentMode` and `currentPage` change while the viewer is open: read them from `shell`.
    const {frame, moreMenu, moreToggle, commentToggle, closeMore, configLiteral, shellConfig, artifactId,
      isBundle, historicalView, postToFrame, nativeBroker, viewerRetryDelay, paintViewerDevices,
      reviewEnterWorkspace, VOICE_GAIN_DB} = shell;
    const mount = document.querySelector('[data-workspace-slot="player"]');
    const triggerMount = document.querySelector('[data-workspace-slot="review-listen"]');
    if (!frame || !mount || !triggerMount || !moreMenu) return;
    const box = document.createElement('section');
    box.className = 'vreader'; box.hidden = true;
    box.setAttribute('aria-label', 'Read aloud');
    box.innerHTML = `
      <section id="vreader-panel" class="vreader-panel" aria-labelledby="vreader-title" hidden>
        <div class="vreader-heading">
          <button id="vreader-minimize" type="button" class="vreader-control vreader-minimize">← &nbsp; Back to artifact</button>
          <span class="vreader-kicker" id="vreader-artifact"></span>
          <h2 id="vreader-title">Listen</h2>
          <div class="vreader-tabs"><strong>Listen</strong><button type="button" id="vreader-devices" class="vreader-control" aria-controls="viewer-devices">Device permissions</button></div>
          <div class="vreader-intro">
            <span>Follow along, jump between sections, and come back to your saved place later.</span>
            <div class="vreader-intro-actions"></div>
          </div>
        </div>
        <div class="vreader-playback">
          <div class="vreader-progress device-studio"><span id="vreader-lead">Start from the beginning</span> <span id="vreader-progress"></span></div>
          <div class="vreader-head">
            <div><span class="vreader-kicker" id="vreader-source">Read aloud</span><h3 id="vreader-part" hidden></h3></div>
            <div class="vreader-place-actions"><span id="vreader-saved-at" class="vreader-saved-at" hidden></span><button id="vreader-save" type="button" class="vreader-control" disabled>Save place</button></div>
          </div>
          <div class="vreader-wave" aria-hidden="true"></div>
          <div class="vreader-actions" role="group" aria-label="Playback controls">
            <button id="vreader-stop" type="button" class="vreader-control vreader-stop" aria-label="Stop reading">■</button>
            <button id="vreader-rewind" type="button" class="vreader-control" aria-label="Rewind 15 seconds">↶ 15</button>
            <button id="vreader-prev" type="button" class="vreader-control vreader-skip" aria-label="Previous chapter">‹</button>
            <button id="vreader-play" type="button" class="vreader-control vreader-play">Play</button>
            <button id="vreader-next" type="button" class="vreader-control vreader-skip" aria-label="Next chapter">›</button>
            <button id="vreader-forward" type="button" class="vreader-control" aria-label="Forward 30 seconds">30 ↷</button>
            <label>Speed <select id="vreader-rate"><option value="0.75">0.75×</option><option value="0.8">0.8×</option><option value="0.9">0.9×</option><option value="1" selected>1×</option><option value="1.1">1.1×</option><option value="1.25">1.25×</option><option value="1.5">1.5×</option><option value="1.75">1.75×</option><option value="2">2×</option><option value="2.5">2.5×</option><option value="3">3×</option></select></label>
          </div>
          <div class="vreader-block-actions" role="group" aria-label="Audio block controls"><button id="vreader-prev-block" type="button" class="vreader-control">Previous block</button><button id="vreader-next-block" type="button" class="vreader-control">Next block</button></div>
          <div class="vreader-foot"><span id="vreader-status" role="status" aria-live="polite">Ready</span><button id="vreader-replay" type="button" class="vreader-control" disabled>Replay sentence</button></div>
        </div>
        <div class="vreader-navigator">
          <span class="vreader-kicker" id="vreader-count">Reading order</span>
          <div class="vreader-chapter-heading"><h3><span class="device-library">In this artifact</span><span class="device-studio">Chapters</span></h3><button id="vreader-resume" type="button" class="vreader-control" hidden>Resume saved place</button></div>
          <div id="vreader-chapters"></div>
          <label for="vreader-outline">Jump to</label><div class="vreader-navigator-row"><select id="vreader-outline" disabled><option value="">Loading sections…</option></select><button id="vreader-jump" type="button" class="vreader-control" aria-label="Start reading from selected section or chapter" disabled>Read</button></div><p class="vreader-pick-hint">Click text in the artifact to choose where to read.</p><div id="vreader-target" class="vreader-target" hidden><span id="vreader-target-label"></span><button id="vreader-target-read" type="button" class="vreader-control">Read from here</button><button id="vreader-target-details" type="button" class="vreader-control" hidden>Read details</button><button id="vreader-target-dismiss" type="button" class="vreader-control vreader-dismiss" aria-label="Dismiss reading suggestion">×</button></div>
          <div class="vreader-options"><label class="vreader-scope">Read from <select id="vreader-mode"><option value="page">Document / chapter</option><option value="view">Current view</option><option value="detail" hidden>Selected details</option><option value="selection">Selection</option><option value="here">From here</option><option value="section">This section</option></select></label><label class="vreader-sleep">Sleep timer<select id="vreader-sleep"><option value="off">Off</option><option value="15">15 minutes</option><option value="30">30 minutes</option><option value="60">60 minutes</option><option value="section">End of section</option><option value="chapter" hidden disabled>End of chapter</option></select><span id="vreader-sleep-hint"></span></label></div>
        </div>
        <div class="vreader-side">
          <section class="vreader-continue">
            <h3 id="vreader-continue-title">Listen to this artifact</h3>
            <p>Follow along in the artifact. Choose a chapter or let it read the page.</p>
            <button type="button" id="vreader-continue" class="vreader-control" disabled>Start listening</button>
          </section>
          <div class="vreader-preferences">
            <span class="vreader-kicker">Make it yours</span>
            <h3 id="vreader-preferences-title">Reading voice</h3>
            <div class="vreader-settings"><label>Voice <select id="vreader-voice"></select></label><button type="button" id="vreader-voice-save" class="vreader-save" aria-pressed="false">Save this voice</button></div>
            <button type="button" id="vreader-browse-voices" class="vreader-control vreader-browse-voices" hidden>Browse voices</button>
          <dialog id="vreader-voice-dialog" class="vreader-voice-dialog" aria-labelledby="vreader-voice-dialog-title" closedby="any">
            <div class="vreader-voice-dialog-head"><h3 id="vreader-voice-dialog-title">Find a reading voice</h3><button type="button" id="vreader-voice-dialog-close" class="vreader-control" aria-label="Close voice browser">×</button></div>
            <p>Choose a voice for this artifact.</p>
            <div id="vreader-finder" class="vreader-finder">
              <input id="vreader-voice-search" type="search" placeholder="Search voices" aria-label="Search voices" autocomplete="off">
              <div class="vreader-voice-filters">
                <label>Voice type<select id="vreader-voice-type"><option value="">All</option><option value="female">Female</option><option value="male">Male</option></select></label>
                <label>Accent<select id="vreader-voice-accent"><option value="">All accents</option></select></label>
                <label><input type="checkbox" id="vreader-voice-saved"> Saved voices only</label>
              </div>
              <div class="vreader-voice-current"><span id="vreader-voice-name"></span></div>
              <p id="vreader-voice-count" class="vreader-voice-count" aria-live="polite"></p>
            </div>
            <div id="vreader-voice-list" class="vreader-voice-list"></div>
          </dialog>
            <div id="vreader-style-panel" class="vreader-style-panel" hidden><div class="vreader-style-row"><label for="vreader-style">Reading style<select id="vreader-style"><option value="calm">Calm audiobook</option><option value="neutral">Neutral</option><option value="expressive">Expressive</option><option value="default">Model default</option><option value="custom">Custom instructions</option></select></label></div><label id="vreader-custom-label" class="vreader-custom" hidden>Delivery instructions<textarea id="vreader-custom" rows="3" maxlength="500" placeholder="Describe the pacing, tone, and emphasis you want."></textarea></label><p id="vreader-style-hint" class="vreader-style-hint">Steady pacing, restrained emotion, gentle emphasis.</p></div>
            <div class="vreader-preview-row"><button id="vreader-voice-preview" aria-pressed="false" type="button" class="vreader-control">Preview voice</button><span>Short sample · no effect on playback</span><button id="vreader-preview" type="button" class="vreader-control">Preview block</button><span id="vreader-voice-preview-status" role="status" aria-live="polite"></span></div>
          </div>
          <button type="button" class="vreader-control vreader-permissions" aria-controls="viewer-devices"><span class="device-library">Privacy &amp; permissions</span><span class="device-studio">Listening permissions &amp; downloads</span> →</button>
        </div>
        <audio id="vreader-audio" preload="auto"></audio>
      </section>
      <div id="vreader-mini" class="vreader-mini" hidden role="region" aria-label="Compact audio player"><div id="vreader-mini-target" class="vreader-target" hidden><span id="vreader-mini-target-label"></span><button id="vreader-mini-target-read" type="button" class="vreader-control">Read from here</button><button id="vreader-mini-target-dismiss" type="button" class="vreader-control vreader-dismiss" aria-label="Dismiss reading suggestion">×</button></div>
      <div class="vreader-mini-row"><div class="vreader-mini-info"><span id="vreader-mini-meta" class="vreader-kicker">Listen</span><span id="vreader-mini-status" role="status" aria-live="polite">Ready</span></div><button id="vreader-mini-play" type="button" class="vreader-control vreader-play">Play</button><button id="vreader-mini-rewind" type="button" class="vreader-control" aria-label="Rewind 15 seconds">↶ 15</button><button id="vreader-mini-forward" type="button" class="vreader-control" aria-label="Forward 30 seconds">30 ↷</button><button id="vreader-expand" type="button" class="vreader-control" aria-label="Reader settings" title="Voice, speed, and reading settings"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M4 7h9m4 0h3M4 17h3m4 0h9"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="17" r="2"/></svg>Settings</button><button id="vreader-mini-close" type="button" class="vreader-control vreader-dismiss" aria-label="Stop and close audio player">×</button></div></div>
    `;
    const resumeButton = box.querySelector('#vreader-resume');
    const permissionsButton = box.querySelector('.vreader-permissions');
    const introActions = box.querySelector('.vreader-intro-actions');
    const chapterHeading = box.querySelector('.vreader-chapter-heading');
    const side = box.querySelector('.vreader-side');
    const readingOptions = box.querySelector('.vreader-options');
    const readingOptionsHome = readingOptions.parentElement;
    function placeLayoutActions() {
      if (document.documentElement.dataset.workspaceLayout === 'studio') {
        chapterHeading.append(resumeButton);
        side.append(readingOptions, permissionsButton);
      } else {
        introActions.append(resumeButton, permissionsButton);
        readingOptionsHome.append(readingOptions);
      }
    }
    placeLayoutActions();
    document.addEventListener('workspace-layout-change', placeLayoutActions);
    const mini = box.querySelector('#vreader-mini');
    box.querySelector('#vreader-mini-status').insertAdjacentHTML('beforebegin', '<strong id="vreader-mini-chapter" hidden></strong>');
    box.insertAdjacentHTML('beforeend', '<span id="vreader-narration-status" class="sr-only" role="status"></span>');
    mini.insertAdjacentHTML('beforeend', `<div class="vreader-seek" hidden>
        <output id="vreader-seek-time" aria-hidden="true"></output>
        <input id="vreader-seek" type="range" min="0" step="0.1" aria-label="Position in current audio block" disabled>
        <span id="vreader-seek-end" aria-hidden="true"></span>
      </div>
      <div class="vreader-mini-more">
        <details id="vreader-sections"><summary>Read from a section</summary><div id="vreader-mini-chapters" class="vreader-mini-chapters"></div><button id="vreader-mini-next" type="button" class="vreader-control">Next block</button></details>
        <button id="vreader-mini-replay" type="button" class="vreader-control" hidden>Replay sentence</button>
        <button id="vreader-mini-resume" type="button" class="vreader-mini-resume" hidden>Resume saved place</button>
      </div>`);
    // Tabler Icons player-play and player-pause, MIT, https://github.com/tabler/tabler-icons.
    box.insertAdjacentHTML('beforeend', '<button id="vreader-inline-read" class="vreader-inline-read" type="button" aria-label="Read from here" title="Read from here" hidden><svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M7 4v16l13 -8l-13 -8" /></svg><span>Read from here</span></button>');
    box.querySelector('#vreader-style-panel').insertAdjacentHTML('afterend', '<section id="vreader-cast" class="vreader-cast" hidden><div class="vreader-cast-head"><strong>Voices</strong><label><input id="vreader-character-voices" type="checkbox" checked> Character voices</label></div><div id="vreader-cast-roles"></div></section>');
    const readerPanel = box.querySelector('.vreader-panel');
    const listeningSettings = box.querySelector('.vreader-settings');
    const scrubber = box.querySelector('.vreader-seek');
    const wave = box.querySelector('.vreader-wave');
    for (let i = 0; i < 46; i++) {
      const bar = document.createElement('i');
      bar.style.setProperty('--index', i);
      bar.style.height = (42 + 28 * Math.sin(i * 1.7)) + '%';
      wave.append(bar);
    }
    box.querySelector('#vreader-artifact').textContent = configLiteral('title');
    const toggle = document.createElement('button');
    toggle.id = 'vreader-toggle';
    toggle.type = 'button';
    toggle.className = 'vtool vreader-toggle';
    toggle.hidden = true;
    toggle.setAttribute('aria-controls', 'vreader-mini vreader-panel');
    toggle.setAttribute('aria-expanded', 'false');
    toggle.innerHTML = `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 14v-2a9 9 0 0 1 18 0v2M3 14v3a2 2 0 0 0 2 2h2v-7H5a2 2 0 0 0-2 2ZM21 14v3a2 2 0 0 1-2 2h-2v-7h2a2 2 0 0 1 2 2Z"></path></svg><span>Listen</span>`;
    triggerMount.append(toggle);
    const menuGroup = moreMenu.querySelector('.vaction-reader');
    mount.append(box);
    box.addEventListener('click', event => {
      if (event.target.closest('[aria-controls="viewer-devices"]')) cancelVoicePreview();
    });
    const get = name => name === 'toggle' ? toggle : box.querySelector('#vreader-' + name), audio = get('audio');
    const pauseLabel = document.createElement('label'); pauseLabel.textContent = 'Pauses ';
    const pauseSelect = document.createElement('select'); pauseSelect.id = 'vreader-pauses'; pauseSelect.innerHTML = '<option value="natural">Natural</option><option value="short">Short</option><option value="off">Off</option>';
    pauseLabel.appendChild(pauseSelect); box.querySelector('.vreader-settings').appendChild(pauseLabel);
    const readerMeasurements = [];
    window.artifactReaderDiagnostics = () => readerMeasurements.map(item => ({...item}));
    let previousAudioEnd = null;
    let ready = false, enabled = false, captureActive = false, epoch = 0, serial = 0, extraction = '', extractionTimer;
    let queue = [], sourceBlocks = [], position = 0, wants = false, loading = false, currentUrl = null, loaded = -1, chapter = null;
    let controller = new AbortController(), cache = new Map(), voice = '', mode = 'page';
    let audioContext = null, stream = null, limiter = null, pauseTimer = null, continuationPause = false;
    const streamRequests = new Map();
    let playbackConfig = null;
    let contentFingerprint = '', readerScopeKey = '', restartScopeKey = '', queueKey = '', scopeStart = 0, scopeEnd = 0, restoring = null, pendingSeek = 0;
    const durations = new Map();
    // ADR-0022: native progress (position, chapters, failure reason) for hosts with media.progress.
    let nativeProgress = false, failure = '', chapterOrder = [], progressCache = null;
    let sleepDeadline = 0, sleepBoundary = null;
    let compact = false, settingsOpener = null, outlineRequest = '', outlineTimer, outlineFingerprint = '', detailTargets = [], clickedTarget = null, targetGeometry = null;
    function readerVisible() { return document.documentElement.dataset.viewerView !== 'present' && (!get('panel').hidden || compact); }
    function pickMode() { send('reader:pick-mode', {enabled:enabled && ready && readerVisible() && !shell.commentMode}); }
    function refreshOutline() {
      if (!enabled || !ready || !(readerVisible() || nativeProgress)) return;
      clearTimeout(outlineTimer); outlineRequest = 'outline-' + (++serial);
      get('outline').disabled = true; get('jump').disabled = true; get('chapters').inert = get('mini-chapters').inert = true;
      send('reader:outline', {requestId:outlineRequest});
      outlineTimer = setTimeout(() => {
        if (!outlineRequest) return;
        outlineRequest = ''; get('outline').replaceChildren(new Option('Sections unavailable', '')); renderChapters(get('outline'));
      }, 5000);
    }
    function clearTarget() {
      clickedTarget = null; targetGeometry = null;
      get('target').hidden = get('mini-target').hidden = get('inline-read').hidden = get('target-details').hidden = true;
      send('reader:clear-target');
    }
    function placeTargetAction() {
      const action = get('inline-read'); action.hidden = true;
      if (!clickedTarget || !targetGeometry || !readerVisible() || shell.commentMode) return;
      const bounds = frame.getBoundingClientRect(), g = targetGeometry;
      const sx = bounds.width / g.viewport.width, sy = bounds.height / g.viewport.height;
      const left = bounds.left + g.rect.left * sx, right = bounds.left + g.rect.right * sx;
      const top = bounds.top + g.rect.top * sy, bottom = bounds.top + g.rect.bottom * sy;
      const minY = Math.max(bounds.top, document.querySelector('.vbar').getBoundingClientRect().bottom) + 6;
      const maxY = Math.min(bounds.bottom, innerHeight) - 50;
      if (bottom <= minY || top >= maxY + 44 || right <= bounds.left || left >= bounds.right || maxY < minY) return;
      const y = Math.max(minY, Math.min(top, maxY)), above = Math.max(minY, Math.min(top - 50, maxY));
      const panel = (compact ? get('mini') : get('panel')).getBoundingClientRect();
      const candidates = [[right+4,y],[left>=bounds.left+38 ? Math.max(bounds.left,left-44) : -100,y],[Math.min(right-44,innerWidth-50),above],[Math.max(left,6),above]];
      const candidate = candidates.find(([x,cy]) => x>=Math.max(0,bounds.left) && x+44<=Math.min(innerWidth-6,bounds.right-6) && !(x<panel.right && x+44>panel.left && cy<panel.bottom && cy+44>panel.top));
      if (!candidate) return;
      const [x, cy] = candidate;
      action.querySelector('span').style.left = x < innerWidth / 2 ? '0' : 'auto';
      action.querySelector('span').style.right = x < innerWidth / 2 ? 'auto' : '0';
      action.style.left = x + 'px'; action.style.top = cy + 'px'; action.hidden = false;
    }
    function setPlayerView(view) {
      if (view !== 'full') cancelVoicePreview();
      // Both sizes use the same frame and validated outline. Re-fetching on a
      // resize disables the chapter buttons until the next frame message.
      const needsOutline = !readerVisible() || get('outline').disabled && !outlineRequest;
      compact = view === 'compact'; get('panel').hidden = view !== 'full'; get('mini').hidden = !compact;
      get('toggle').setAttribute('aria-expanded', String(view !== 'closed'));
      if (compact) {
        mini.querySelector('.vreader-mini-more').before(scrubber);
      } else {
        wave.after(scrubber);
        get('sections').open = false;
      }
      paintSeek();
      if (view === 'closed') clearTarget();
      pickMode(); placeTargetAction();
      if (view !== 'closed' && needsOutline) refreshOutline();
    }
    function openSettings(opener) {
      reviewEnterWorkspace();
      settingsOpener = opener;
      setPlayerView('full'); get('minimize').focus({preventScroll:true});
      mount.closest('.artifact-workspace-main').scrollTop = 0;
    }
    function closeSettings() {
      setPlayerView('compact');
      (settingsOpener?.getClientRects().length ? settingsOpener : get('expand')).focus();
      settingsOpener = null;
    }
    function jumpTo(fields) {
      if (captureActive || !enabled || !ready || (supportsStyle() && get('style').value === 'custom' && !instructions())) return;
      stop('Opening reading position…'); outlineRequest = ''; clearTimeout(outlineTimer); get('outline').disabled = true;
      mode = Number.isInteger(fields.chapterIndex) ? 'page' : 'here'; get('mode').value = mode;
      sleepBoundary = null; clearTarget(); wants = true;
      const context = streamingVoice() ? ensureAudioContext() : null;
      if (context?.state === 'suspended') context.resume().catch(() => {});
      extraction = 'read-' + (++serial); send('reader:jump', Object.assign({requestId:extraction,mode}, fields));
      extractionTimer = setTimeout(() => { if (extraction) stop('Could not open that position. Choose it again.', false, 'Could not open that position'); }, 5000); paint();
    }

    function checkpointKey() { if (isBundle && !shell.currentPage) return ''; return placeKey(isBundle ? shell.currentPage : ''); }
    function placeKey(page) { return 'artifact-reader-place:' + JSON.stringify([artifactId, configLiteral('viewerId'), page]); }
    function pageOfKey(key) { try { const parts = JSON.parse(key.slice('artifact-reader-place:'.length)); return typeof parts[2] === 'string' ? parts[2] : null; } catch (_) { return null; } }
