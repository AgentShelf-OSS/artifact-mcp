// Both signed-in comparison panes forward unhandled Escape. The older revision
// gets only this helper, without the current viewer's reader and state bridges.
(function () {
  'use strict';
  if (window.parent === window) return;
  window.addEventListener('keydown', function (event) {
    if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing) return;
    var target = event.target;
    if (target && (target.isContentEditable || target.matches?.('input, textarea, select'))) return;
    if (document.querySelector('dialog[open]') ||
        ('popover' in document.documentElement && document.querySelector('[popover]:popover-open'))) return;
    window.parent.postMessage({ type: 'view:escape' }, '*');
  });
})();
