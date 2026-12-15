// Viewer view helper. The server adds it only to the signed-in viewer representation
// (`?reader=1`), never to raw, history or public delivery. It keeps an ordinary document's
// reading place while the trusted viewer resizes the frame, and reports an Escape key that the
// document itself left unhandled. It never moves slides: decks opt in through their own
// `artifact-deck:*` handshake (docs/viewer-deck.md).
//
// A sandboxed frame can run in its own process, so its new size may arrive after the viewer's
// `view:restore`. After a restore the helper therefore keeps the same place across later
// resizes, and reports each correction, until the reader moves the document themselves. A
// browser runs resize steps before scroll steps, so a resize can arrive before the scroll event
// of a move the reader already made; the helper compares the scroll offset it last left with
// the current one to tell a reflow (offset unchanged) from such a move.
(function () {
  'use strict';
  if (window.parent === window) return;
  var held = null;
  var kept = null;
  function post(message) { try { window.parent.postMessage(message, '*'); } catch (_) {} }
  function blockAt(x, y) {
    var node = document.elementFromPoint ? document.elementFromPoint(x, y) : null;
    while (node && node !== document.body && node !== document.documentElement) {
      var style = window.getComputedStyle(node);
      if (style.display !== 'inline' && style.display !== 'contents' && node.getBoundingClientRect().height > 0) return node;
      node = node.parentElement;
    }
    return null;
  }
  function section(node) {
    for (var cursor = node; cursor && cursor !== document.documentElement; cursor = cursor.parentElement) {
      if (cursor.id && cursor.tagName !== 'BODY') return String(cursor.id).slice(0, 128);
    }
    return '';
  }
  // Report the block now at the top of the viewport, so the viewer records the real place.
  function position(requestId, restored) {
    var top = blockAt(Math.round(window.innerWidth / 2), 2);
    var message = { type: 'view:position', requestId: requestId, y: Math.round(window.scrollY || 0), section: top ? section(top) : '' };
    if (restored) message.restored = true;
    post(message);
  }
  function hold() {
    held = null;
    kept = null;
    if ((window.scrollY || 0) < 2) return;
    var node = blockAt(Math.round(window.innerWidth / 2), 2);
    if (!node) return;
    var box = node.getBoundingClientRect();
    held = { node: node, y: window.scrollY, ratio: box.height > 0 ? Math.max(0, Math.min(1, -box.top / box.height)) : 0 };
  }
  // Distance in pixels between the kept place and the top of the viewport.
  function offset(place) {
    var box = place.node.getBoundingClientRect();
    return box.top + box.height * place.ratio;
  }
  function settle(place) {
    if (!place || !place.node.isConnected) return false;
    var delta = offset(place);
    if (Math.abs(delta) >= 1) window.scrollBy(0, delta);
    place.y = window.scrollY || 0;
    return true;
  }
  // True when something other than this helper scrolled the document away from the kept place.
  function movedAway(place) {
    if (!place.node.isConnected) return true;
    return Math.abs((window.scrollY || 0) - place.y) > 2 && Math.abs(offset(place)) > 48;
  }
  function release() { kept = null; }
  window.addEventListener('message', function (event) {
    var data = event.data;
    if (event.source !== window.parent || !data || typeof data !== 'object' || Array.isArray(data)) return;
    if (data.type !== 'view:hold' && data.type !== 'view:restore') return;
    if (typeof data.requestId !== 'string' || !/^[A-Za-z0-9_-]{1,40}$/.test(data.requestId)) return;
    if (data.type === 'view:hold') { hold(); position(data.requestId, false); return; }
    var place = held;
    held = null;
    // The reader may already have moved between the hold and the first
    // restore, before the browser delivers a scroll event.
    kept = place && !movedAway(place) && settle(place) ? place : null;
    position(data.requestId, true);
  });
  window.addEventListener('resize', function () {
    if (!kept) return;
    if (movedAway(kept) || !settle(kept)) { kept = null; return; }
    position('resize', true);
  });
  // Any other scroll away from the kept place (a scrollbar drag, a find-in-page jump, a script)
  // means the reader has moved on; the helper stops correcting.
  window.addEventListener('scroll', function () {
    if (!kept) return;
    if (movedAway(kept) || Math.abs(offset(kept)) > 4) kept = null;
    else kept.y = window.scrollY || 0;
  }, { passive: true });
  ['wheel', 'touchstart', 'pointerdown'].forEach(function (type) {
    window.addEventListener(type, release, { passive: true, capture: true });
  });
  window.addEventListener('keydown', function (event) {
    if (event.key !== 'Escape') kept = null;
    if (event.key === 'Escape' && !event.defaultPrevented) post({ type: 'view:escape' });
  });
})();
