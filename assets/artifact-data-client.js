// Trusted viewer-shell bridge for named artifact data sources.
(function (root) {
  'use strict';
  var parentWindow = root.parent;
  var state = 'connecting', enabled = false, bindings = {}, nextId = 0, readySettled = false, pageHidden = false, helloDone = false, helloTimer, readyTimer;
  var pending = new Map(), activeSubscriptions = new Map(), pendingLocalErrors = new Set(), statusListeners = [], waitingQueries = new Set(), readyResolve;
  var ready = new Promise(function (resolve) { readyResolve = resolve; });
  function id() { nextId += 1; return 'data-' + nextId; }
  function post(message) { try { parentWindow.postMessage(message, '*'); } catch (_) {} }
  function validName(value) { return typeof value === 'string' && /^[A-Za-z0-9._-]{1,64}$/.test(value); }
  function currentStatus() { return { state: state, enabled: enabled, bindings: bindings }; }
  function drainStatus(record) {
    record.scheduled = false;
    if (pageHidden) { record.queue.length = 0; return; }
    while (record.active && record.queue.length) { try { record.callback(record.queue.shift()); } catch (_) {} }
  }
  function enqueueStatus(record, snapshot) {
    if (!record.active) return;
    record.queue.push(snapshot);
    if (!record.scheduled) { record.scheduled = true; Promise.resolve().then(function () { drainStatus(record); }); }
  }
  function notifyStatus() {
    if (pageHidden) return;
    var snapshot = currentStatus(), listeners = statusListeners.slice();
    listeners.forEach(function (record) { enqueueStatus(record, snapshot); });
  }
  function onStatus(callback) {
    if (typeof callback !== 'function') throw new TypeError('onStatus callback must be a function');
    var record = { callback: callback, active: true, queue: [], scheduled: false };
    statusListeners.push(record);
    enqueueStatus(record, currentStatus());
    return function () { if (!record.active) return; record.active = false; record.queue.length = 0; var index = statusListeners.indexOf(record); if (index >= 0) statusListeners.splice(index, 1); };
  }
  function stopHello() { helloDone = true; if (helloTimer !== undefined) { clearTimeout(helloTimer); helloTimer = undefined; } }
  function failPending(requestId, reason) { var item = pending.get(requestId); if (!item) return; pending.delete(requestId); clearTimeout(item.timer); if (item.signal && item.abort) item.signal.removeEventListener('abort', item.abort); var error = new Error(typeof reason === 'string' ? reason : 'data_unavailable'); if (reason === 'aborted') error.name = 'AbortError'; item.reject(error); }
  function approvedSubscriptionReason(reason) { return reason === 'bad_params' || reason === 'not_found' || reason === 'data_unavailable' ? reason : 'data_unavailable'; }
  function deliverSubscriptionError(entry, reason) { try { entry.callback({ binding: entry.binding, subscription: entry.subscription, event: 'data:status', id: '', data: { state: 'unavailable', reason: approvedSubscriptionReason(reason) } }); } catch (_) {} }
  function deliverReconnecting(entry) { try { entry.callback({ binding: entry.binding, subscription: entry.subscription, event: 'data:status', id: '', data: { state: 'reconnecting' } }); } catch (_) {} }
  function failSubscription(requestId, reason) { var entry = activeSubscriptions.get(requestId); if (!entry) return; activeSubscriptions.delete(requestId); entry.active = false; deliverSubscriptionError(entry, reason); }
  function localSubscriptionError(binding, subscription, callback, reason) { var cancelled = false; function cancel() { if (!cancelled) { cancelled = true; pendingLocalErrors.delete(cancel); } } pendingLocalErrors.add(cancel); Promise.resolve().then(function () { pendingLocalErrors.delete(cancel); if (!cancelled) deliverSubscriptionError({ binding: binding, subscription: subscription, callback: callback }, reason); }); return cancel; }
  function startSubscription(requestId, entry) { if (!entry.active || entry.started || state !== 'enabled') return; entry.started = true; post({ type: 'data:subscribe', requestId: requestId, binding: entry.binding, subscription: entry.subscription }); }
  function startPendingSubscriptions() { Array.from(activeSubscriptions).forEach(function (pair) { startSubscription(pair[0], pair[1]); }); }
  function failPendingSubscriptions(reason) { Array.from(activeSubscriptions).forEach(function (pair) { if (pair[1].active && !pair[1].started) failSubscription(pair[0], reason); }); }
  function reconnectPendingSubscriptions() { Array.from(activeSubscriptions).forEach(function (pair) { var entry = pair[1]; if (entry.active && !entry.started && !entry.reconnectingSent) { entry.reconnectingSent = true; deliverReconnecting(entry); } }); }
  function dispatchQuery(binding, operation, params, options, resolve, reject) {
    if (options.signal && options.signal.aborted) { var aborted = new Error('aborted'); aborted.name = 'AbortError'; reject(aborted); return; }
    if (pending.size >= 32) { reject(new Error('data_unavailable')); return; }
    if (!validName(binding) || !validName(operation) || !params || typeof params !== 'object' || Array.isArray(params)) { reject(new Error('bad_params')); return; }
    var requestId = id();
    var streaming = options.stream === true, timer = setTimeout(function () { post({ type: 'data:cancel', requestId: requestId }); failPending(requestId, 'data_unavailable'); }, streaming ? 125000 : 32000), abort;
    pending.set(requestId, { resolve: resolve, reject: reject, timer: timer, signal: options.signal, abort: abort, onChunk: typeof options.onChunk === 'function' ? options.onChunk : null });
    if (options.signal) { if (options.signal.aborted) { failPending(requestId, 'aborted'); return; } abort = function () { if (pending.has(requestId)) { failPending(requestId, 'aborted'); post({ type: 'data:cancel', requestId: requestId }); } }; pending.get(requestId).abort = abort; options.signal.addEventListener('abort', abort, { once: true }); }
    var message = { type: 'data:query', requestId: requestId, binding: binding, operation: operation, params: params };
    if (streaming) message.stream = true;
    post(message);
  }
  function settleWaitingQueries() {
    if (!waitingQueries.size) return;
    var waiters = Array.from(waitingQueries);
    waitingQueries.clear();
    waiters.forEach(function (waiter) {
      if (waiter.signal && waiter.abort) waiter.signal.removeEventListener('abort', waiter.abort);
      if (state === 'enabled') dispatchQuery(waiter.binding, waiter.operation, waiter.params, waiter.options, waiter.resolve, waiter.reject);
      else waiter.reject(new Error('data_unavailable'));
    });
  }
  function applyReady(value) {
    if (state === 'enabled' || state === 'disabled') return;
    enabled = value.enabled === true;
    bindings = value.bindings && typeof value.bindings === 'object' ? value.bindings : {};
    state = enabled ? 'enabled' : 'disabled';
    stopHello();
    if (readyTimer !== undefined) { clearTimeout(readyTimer); readyTimer = undefined; }
    if (!readySettled) { readySettled = true; readyResolve({ enabled: enabled, bindings: bindings }); }
    if (state === 'enabled') startPendingSubscriptions(); else failPendingSubscriptions('data_unavailable');
    settleWaitingQueries();
    notifyStatus();
  }
  function expireReady() {
    if (state !== 'connecting') return;
    readyTimer = undefined;
    state = 'unavailable';
    enabled = false;
    bindings = {};
    stopHello();
    if (!readySettled) { readySettled = true; readyResolve({ enabled: false, bindings: {} }); }
    reconnectPendingSubscriptions();
    settleWaitingQueries();
    notifyStatus();
  }
  function receive(event) {
    if (event.source !== parentWindow || !event.data || typeof event.data !== 'object') return;
    var data = event.data;
    if (data.type === 'data:ready') { applyReady(data); return; }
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
    if (options.signal && options.signal.aborted) { var aborted = new Error('aborted'); aborted.name = 'AbortError'; return Promise.reject(aborted); }
    if (state === 'disabled' || state === 'unavailable') return Promise.reject(new Error('data_unavailable'));
    if (state === 'enabled') {
      return new Promise(function (resolve, reject) { Promise.resolve().then(function () { dispatchQuery(binding, operation, params, options, resolve, reject); }); });
    }
    return new Promise(function (resolve, reject) {
      var waiter = { binding: binding, operation: operation, params: params, options: options, resolve: resolve, reject: reject, signal: options.signal, abort: null };
      if (options.signal) {
        waiter.abort = function () { if (waitingQueries.delete(waiter)) { var error = new Error('aborted'); error.name = 'AbortError'; reject(error); } };
        options.signal.addEventListener('abort', waiter.abort, { once: true });
      }
      waitingQueries.add(waiter);
    });
  }
  function subscribe(binding, subscription, callback) {
    if (typeof callback !== 'function') throw new TypeError('subscribe callback must be a function');
    if (!validName(binding) || !validName(subscription)) return localSubscriptionError(binding, subscription, callback, 'bad_params');
    if (activeSubscriptions.size >= 64) return localSubscriptionError(binding, subscription, callback, 'data_unavailable');
    var requestId = id(), entry = { binding: binding, subscription: subscription, key: binding + ':' + subscription, callback: callback, active: true, started: false, reconnectingSent: false };
    activeSubscriptions.set(requestId, entry);
    if (state === 'enabled') Promise.resolve().then(function () { startSubscription(requestId, entry); });
    else if (state === 'disabled') Promise.resolve().then(function () { if (entry.active) failSubscription(requestId, 'data_unavailable'); });
    else if (state === 'unavailable') Promise.resolve().then(function () { if (entry.active && !entry.started && !entry.reconnectingSent && state === 'unavailable') { entry.reconnectingSent = true; deliverReconnecting(entry); } });
    return function () { if (!entry.active) return; entry.active = false; activeSubscriptions.delete(requestId); if (entry.started) post({ type: 'data:unsubscribe', requestId: requestId, binding: binding, subscription: subscription }); };
  }
  // ADR-0017: calls onChunk for every line of a streaming operation and resolves with the last one.
  function stream(binding, operation, params, onChunk, options) { return query(binding, operation, params, Object.assign({}, options || {}, { stream: true, onChunk: onChunk })); }
  root.artifact = root.artifact || {}; root.artifact.data = { ready: ready, query: query, stream: stream, subscribe: subscribe, onStatus: onStatus };
  root.addEventListener('pagehide', function () {
    pageHidden = true;
    stopHello();
    pendingLocalErrors.forEach(function (cancel) { cancel(); }); pendingLocalErrors.clear();
    Array.from(waitingQueries).forEach(function (waiter) { if (waiter.signal && waiter.abort) waiter.signal.removeEventListener('abort', waiter.abort); var error = new Error('aborted'); error.name = 'AbortError'; waiter.reject(error); });
    waitingQueries.clear();
    pending.forEach(function (_, requestId) { failPending(requestId, 'aborted'); post({ type: 'data:cancel', requestId: requestId }); });
    activeSubscriptions.forEach(function (value, requestId) { value.active = false; post({ type: 'data:unsubscribe', requestId: requestId, binding: value.binding, subscription: value.subscription }); });
    activeSubscriptions.clear();
  });
  function retryHello() { if (pageHidden || helloDone) return; post({ type: 'data:hello' }); helloTimer = setTimeout(retryHello, 100); }
  retryHello();
  readyTimer = setTimeout(expireReady, 1100);
})(window);
