// Keep only the initial state handshake until the trusted shell is ready.
(function () {
  var pending = null;
  function receive(event) {
    var frame = document.getElementById('vframe'), data = event.data;
    if (frame && event.source === frame.contentWindow && data && typeof data === 'object' && !Array.isArray(data) && data.type === 'state:hello') pending = { type: 'state:hello' };
  }
  window.addEventListener('message', receive);
  window.__artifactMcpStateBoot = {
    take: function () {
      window.removeEventListener('message', receive);
      delete window.__artifactMcpStateBoot;
      var value = pending; pending = null;
      return value;
    }
  };
})();

// Animate the new content once, after its sandboxed frame is ready. Normal
// links still own navigation, including Back, modified clicks and redirects.
(function () {
  if (window.top !== window) return;
  const expanded = new URLSearchParams(location.search).get('view') === 'expanded';
  if (expanded) document.documentElement.dataset.viewerView = 'expanded';

  const root = document.documentElement;
  const currentPath = location.pathname;
  // Save before frame loading so a stalled or slow artifact still has a valid
  // return path when the viewer navigates to Browse, Starters or Administration.
  // Save in every layout: a viewer can switch to Studio after browsing in Library,
  // and the link must lead to the last artifact opened, not the last one opened in Studio.
  if (/^\/[A-Za-z0-9_-]+$/.test(currentPath)) {
    try { sessionStorage.setItem('artifact-studio-return', currentPath); } catch (_) {}
  }

  let previousPath = null;
  try {
    const from = window.navigation?.activation?.from?.url || document.referrer;
    if (from) {
      const previous = new URL(from, location.origin);
      if (previous.origin === location.origin) previousPath = previous.pathname;
    }
  } catch (_) {}
  try {
    const raw = sessionStorage.getItem('artifact-viewer-transition');
    sessionStorage.removeItem('artifact-viewer-transition');
    const transition = raw && JSON.parse(raw);
    const safeSource = transition && (transition.from === '/' || /^\/[A-Za-z0-9_-]+$/.test(transition.from)) &&
      !/^\/(settings|starters|api|cdn-cgi)$/.test(transition.from);
    if (transition && safeSource && transition.to === currentPath && transition.from !== currentPath &&
        Date.now() - transition.at <= 10000 && Date.now() >= transition.at) {
      previousPath = transition.from;
    }
  } catch (_) {}

  if (!previousPath || (location.search && !expanded)) return;

  if (previousPath === currentPath) return;
  root.dataset.viewerArrival = 'waiting';
  // Release the frame even if a third-party subresource stalls its load event.
  const timeout = setTimeout(reveal, 1200);
  document.addEventListener('load', loaded, true);
  function loaded(event) {
    if (event.target === document.getElementById('vframe')) reveal();
  }
  function reveal() {
    clearTimeout(timeout);
    document.removeEventListener('load', loaded, true);
    delete root.dataset.viewerArrival;
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const arrival = [{opacity: .2, transform: 'translateY(6px)'}, {opacity: 1, transform: 'none'}];
    document.getElementById('vstage')?.animate(arrival, {duration: 320, easing: 'cubic-bezier(.16,.76,.44,1)'});
    document.getElementById('vguide')?.animate(arrival, {duration: 280, easing: 'ease-out'});
  }
})();
