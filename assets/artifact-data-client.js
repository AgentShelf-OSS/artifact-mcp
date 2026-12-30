// Trusted viewer-shell bridge for named artifact data sources.
(function (root) {
  'use strict';
  var parentWindow = root.parent;
  var enabled = false, bindings = {}, nextId = 0, settled = false;
  var pending = new Map(), activeSubscriptions = new Map(), pendingLocalErrors = new Set(), readyResolve;
  var ready = new Promise(function (resolve) { readyResolve = resolve; });
  function id() { nextId += 1; return 'data-' + nextId; }
  function post(message) { try { parentWindow.postMessage(message, '*'); } catch (_) {} }
  function validName(value) { return typeof value === 'string' && /^[A-Za-z0-9._-]{1,64}$/.test(value); }
  function finishReady(value) { if (settled) return; settled = true; enabled = value.enabled === true; bindings = value.bindings && typeof value.bindings === 'object' ? value.bindings : {}; readyResolve({ enabled: enabled, bindings: bindings }); }
  function failPending(requestId, reason) { var item = pending.get(requestId); if (!item) return; pending.delete(requestId); clearTimeout(item.timer); if (item.signal && item.abort) item.signal.removeEventListener('abort', item.abort); var error = new Error(typeof reason === 'string' ? reason : 'data_unavailable'); if (reason === 'aborted') error.name = 'AbortError'; item.reject(error); }
  function approvedSubscriptionReason(reason) { return reason === 'bad_params' || reason === 'not_found' || reason === 'data_unavailable' ? reason : 'data_unavailable'; }
  function deliverSubscriptionError(entry, reason) { try { entry.callback({ binding: entry.binding, subscription: entry.subscription, event: 'data:status', id: '', data: { state: 'unavailable', reason: approvedSubscriptionReason(reason) } }); } catch (_) {} }
  function failSubscription(requestId, reason) { var entry = activeSubscriptions.get(requestId); if (!entry) return; activeSubscriptions.delete(requestId); entry.active = false; deliverSubscriptionError(entry, reason); }
  function localSubscriptionError(binding, subscription, callback, reason) { var cancelled = false; function cancel() { if (!cancelled) { cancelled = true; pendingLocalErrors.delete(cancel); } } pendingLocalErrors.add(cancel); Promise.resolve().then(function () { pendingLocalErrors.delete(cancel); if (!cancelled) deliverSubscriptionError({ binding: binding, subscription: subscription, callback: callback }, reason); }); return cancel; }
  function receive(event) {
    if (event.source !== parentWindow || !event.data || typeof event.data !== 'object') return;
    var data = event.data;
    if (data.type === 'data:ready') { finishReady(data); return; }
    if (data.type === 'data:result' || data.type === 'data:error') {
      var item = pending.get(data.requestId);
      if (item) { pending.delete(data.requestId); clearTimeout(item.timer); if (item.signal && item.abort) item.signal.removeEventListener('abort', item.abort); if (data.type === 'data:error') item.reject(new Error(typeof data.reason === 'string' ? data.reason : 'data_unavailable')); else item.resolve(data.data); return; }
      if (data.type === 'data:error') failSubscription(data.requestId, data.reason);
      return;
    }
    if (data.type === 'data:chunk') {
      var streamItem = pending.get(data.requestId); if (streamItem && streamItem.onChunk) { try { streamItem.onChunk(data.data); } catch (_) {} } return;
    }
    if (data.type === 'data:event') {
      var key = String(data.binding || '') + ':' + String(data.subscription || ''), envelope = { binding: data.binding, subscription: data.subscription, event: data.event, id: data.id, data: data.data };
      var subscription = activeSubscriptions.get(data.requestId); if (subscription && subscription.key === key) { try { subscription.callback(envelope); } catch (_) {} }
    }
  }
  root.addEventListener('message', receive);
  function query(binding, operation, params, options) {
    options = options || {}; params = params || {};
    return ready.then(function (state) {
      if (!state.enabled) throw new Error('data_unavailable');
      if (pending.size >= 32) throw new Error('data_unavailable');
      if (!validName(binding) || !validName(operation) || !params || typeof params !== 'object' || Array.isArray(params)) throw new Error('bad_params');
      var requestId = id();
      return new Promise(function (resolve, reject) {
        var streaming = options.stream === true, timer = setTimeout(function () { post({ type: 'data:cancel', requestId: requestId }); failPending(requestId, 'data_unavailable'); }, streaming ? 125000 : 32000), abort;
        pending.set(requestId, { resolve: resolve, reject: reject, timer: timer, signal: options.signal, abort: abort, onChunk: typeof options.onChunk === 'function' ? options.onChunk : null });
        if (options.signal) { if (options.signal.aborted) { failPending(requestId, 'aborted'); return; } abort = function () { if (pending.has(requestId)) { failPending(requestId, 'aborted'); post({ type: 'data:cancel', requestId: requestId }); } }; pending.get(requestId).abort = abort; options.signal.addEventListener('abort', abort, { once: true }); }
        var message = { type: 'data:query', requestId: requestId, binding: binding, operation: operation, params: params };
        if (streaming) message.stream = true;
        post(message);
      });
    });
  }
  function subscribe(binding, subscription, callback) {
    if (typeof callback !== 'function') throw new TypeError('subscribe callback must be a function');
    if (!validName(binding) || !validName(subscription)) return localSubscriptionError(binding, subscription, callback, 'bad_params');
    if (activeSubscriptions.size >= 64) return localSubscriptionError(binding, subscription, callback, 'data_unavailable');
    var requestId = id(), entry = { binding: binding, subscription: subscription, key: binding + ':' + subscription, callback: callback, active: true };
    activeSubscriptions.set(requestId, entry);
    ready.then(function (state) { if (!entry.active) return; if (!state.enabled) { failSubscription(requestId, 'data_unavailable'); return; } post({ type: 'data:subscribe', requestId: requestId, binding: binding, subscription: subscription }); });
    return function () { if (!entry.active) return; entry.active = false; activeSubscriptions.delete(requestId); if (settled && enabled) post({ type: 'data:unsubscribe', requestId: requestId, binding: binding, subscription: subscription }); };
  }
  // ADR-0017: calls onChunk for every line of a streaming operation and resolves with the last one.
  function stream(binding, operation, params, onChunk, options) { return query(binding, operation, params, Object.assign({}, options || {}, { stream: true, onChunk: onChunk })); }
  root.artifact = root.artifact || {}; root.artifact.data = { ready: ready, query: query, stream: stream, subscribe: subscribe };
  root.addEventListener('pagehide', function () { pendingLocalErrors.forEach(function (cancel) { cancel(); }); pendingLocalErrors.clear(); pending.forEach(function (_, requestId) { failPending(requestId, 'aborted'); post({ type: 'data:cancel', requestId: requestId }); }); activeSubscriptions.forEach(function (value, requestId) { value.active = false; post({ type: 'data:unsubscribe', requestId: requestId, binding: value.binding, subscription: value.subscription }); }); activeSubscriptions.clear(); });
  function retryHello() { if (settled) return; post({ type: 'data:hello' }); setTimeout(retryHello, 100); }
  retryHello();
  setTimeout(function () { finishReady({ enabled: false, bindings: {} }); }, 1100);
})(window);
