// Both signed-in comparison panes forward unhandled Escape. The older revision
// gets only this helper, without the current viewer's reader and state bridges.
(function () {
  'use strict';
  if (window.parent === window) return;
  function openModal() {
    return Array.from(document.querySelectorAll('[aria-modal="true"]')).some(function (modal) {
      return modal.getClientRects().length && getComputedStyle(modal).visibility !== 'hidden';
    });
  }
  // An earlier bundle version opens its own pages in this pane; keep this helper on them.
  document.addEventListener('click', function (event) {
    var link = event.target.closest && event.target.closest('a[href]');
    if (!link || link.target && link.target !== '_self') return;
    try {
      var url = new URL(link.href), base = location.pathname.match(/^\/raw\/[^/]+\/rev\/[^/]+\//);
      if (base && url.origin === location.origin && url.pathname.startsWith(base[0]) && !url.search) {
        url.search = '?compare=1'; link.href = url.href;
      }
    } catch (_) {}
  }, true);
  window.addEventListener('keydown', function (event) {
    if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing) return;
    // Inside an open shadow root, event.target names only the host.
    var target = event.composedPath()[0];
    if (target && (target.isContentEditable || target.matches?.('input, textarea, select'))) return;
    if (openModal() || document.querySelector('dialog[open]') ||
        ('popover' in document.documentElement && document.querySelector('[popover]:popover-open'))) return;
    window.parent.postMessage({ type: 'view:escape' }, '*');
  });
})();
