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

  const from = window.navigation?.activation?.from?.url || document.referrer;
  if (!from || (location.search && !expanded)) return;
  const previous = new URL(from);
  if (previous.origin !== location.origin || previous.pathname === location.pathname) return;

  const root = document.documentElement;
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
