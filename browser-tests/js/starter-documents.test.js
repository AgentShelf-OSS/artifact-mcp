// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman

import { assert, readText, test } from './harness.js';

const documents = [
  ['decision-brief', 'Where should background jobs run?'],
  ['report-audit', 'Access and data review'],
  ['dashboard-snapshot', 'Service desk, 2026'],
  ['quote-proposal', 'Internal tools rollout for Riverside Facilities'],
  ['guide-runbook', 'Deploy a release'],
];
const htmlFor = slug => readText(`starters/${slug}/index.html`);
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));

async function until(predicate, description) {
  const deadline = performance.now() + 3000;
  do {
    if (predicate()) return;
    await wait(20);
  } while (performance.now() < deadline);
  throw new Error(`Timed out waiting for ${description}`);
}

async function withDocument(slug, run, respond = () => {}) {
  const markup = await htmlFor(slug);
  // Forbid resource loads and form submissions before any sample code runs.
  // An attempt to load an asset must fail the case even though CSP blocks it.
  const offline = `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; form-action 'none'">
  <script>
    window.blockedRequests = [];
    window.addEventListener('securitypolicyviolation', event => window.blockedRequests.push(event.blockedURI));
  </script>`;
  const url = URL.createObjectURL(new Blob([markup.replace('<head>', `<head>${offline}`)], { type: 'text/html' }));
  const frame = document.createElement('iframe');
  frame.title = slug;
  frame.width = '320';
  frame.height = '720';
  const messages = [];
  const receive = event => {
    if (event.source !== frame.contentWindow) return;
    messages.push(event.data);
    respond(event.data, reply => event.source.postMessage(reply, '*'));
  };
  window.addEventListener('message', receive);
  try {
    const loaded = new Promise(resolve => frame.addEventListener('load', resolve, { once: true }));
    frame.src = url;
    document.body.append(frame);
    await loaded;
    await run(frame.contentDocument, frame.contentWindow, messages);
    await wait(0);
    assert.deepEqual(Array.from(frame.contentWindow.blockedRequests), [], `${slug} attempted a resource load`);
    const resources = frame.contentWindow.performance.getEntriesByType('resource');
    assert.deepEqual(Array.from(resources, entry => entry.name), [], `${slug} loaded resources`);
  } finally {
    window.removeEventListener('message', receive);
    frame.remove();
    URL.revokeObjectURL(url);
  }
}

for (const [slug, heading] of documents) {
  test(`${slug} opens offline in both themes at 320 pixels`, () => withDocument(slug, async (doc, frame) => {
    assert.equal(doc.querySelector('h1').textContent, heading);
    assert.equal(doc.documentElement.lang, 'en');
    for (const element of doc.querySelectorAll('.scroll')) {
      assert.equal(element.tabIndex, 0);
      assert.ok(element.getAttribute('aria-label'));
    }
    for (const input of doc.querySelectorAll('input, select, textarea')) {
      assert.ok(input.labels?.length || input.getAttribute('aria-label'));
    }
    const colors = [];
    for (const theme of ['light', 'dark']) {
      doc.documentElement.dataset.theme = theme;
      colors.push(frame.getComputedStyle(doc.body).backgroundColor);
      assert.ok(doc.documentElement.scrollWidth <= frame.innerWidth, `${slug} overflows in ${theme}`);
    }
    assert.ok(colors[0] !== colors[1], `${slug} should change colors with the theme`);
  }));
}

test('decision weights update the recommendation and leave stable feedback anchors', () => withDocument('decision-brief', (doc, frame) => {
  const result = doc.getElementById('recommendation-result');
  assert.match(result.textContent, /Postgres queue · 4\.45/);
  for (const input of doc.querySelectorAll('input')) input.value = 0;
  const growth = doc.getElementById('w-growth');
  growth.dispatchEvent(new frame.Event('input'));
  assert.equal(result.textContent, 'No weighted recommendation');
  growth.value = 40;
  growth.dispatchEvent(new frame.Event('input'));
  assert.match(result.textContent, /Managed broker · 5\.00/);
  const broker = doc.querySelector('[data-option="broker"]');
  broker.focus();
  broker.click();
  assert.equal(broker.getAttribute('aria-pressed'), 'true');
  assert.equal(doc.activeElement, broker);
  assert.match(doc.getElementById('option-detail').textContent, /delivery volume and retries/i);
  doc.getElementById('reset-weights').click();
  assert.match(result.textContent, /Postgres queue · 4\.45/);
  assert.equal(doc.querySelector('[data-artifact-node="recommendation"]'), result.closest('section'));
}));

test('audit compares labeled sample periods and keeps the finding IDs', () => withDocument('report-audit', doc => {
  const finding = () => doc.getElementById('finding-f-03');
  assert.match(finding().textContent, /High.*Raised from medium/);
  assert.match(doc.getElementById('finding-f-06').textContent, /New/);
  assert.match(doc.getElementById('finding-f-07').textContent, /Resolved/);
  const november = doc.querySelector('[data-period="2"]');
  november.focus();
  november.click();
  assert.equal(november.getAttribute('aria-pressed'), 'true');
  assert.equal(november, doc.activeElement);
  assert.match(finding().textContent, /Medium.*New/);
  assert.equal(finding().dataset.artifactNode, 'finding-f-03');
  assert.match(doc.getElementById('period-status').textContent, /November sample/);
  assert.equal(doc.querySelectorAll('#evidence tbody tr').length, 4);
}));

test('dashboard renders local SVG, filters the trend and updates its text values', () => withDocument('dashboard-snapshot', doc => {
  const plotted = () => [...doc.querySelectorAll('#trend-chart polyline')].map(line => line.getAttribute('points').split(' ').length);
  assert.deepEqual(plotted(), [12, 12, 12]);
  assert.equal(doc.querySelectorAll('#heatmap-chart rect').length, 168);
  assert.equal(doc.querySelectorAll('#categories li').length, 7);
  assert.match(doc.getElementById('category-total').textContent, /1,479/);
  const six = doc.querySelector('[data-months="6"]');
  six.focus();
  six.click();
  assert.equal(doc.activeElement, six);
  assert.equal(six.getAttribute('aria-pressed'), 'true');
  assert.deepEqual(plotted(), [6, 6, 6]);
  assert.match(doc.getElementById('trend-chart').getAttribute('aria-label'), /^Jul to Dec/);
  assert.equal(doc.querySelectorAll('#trend-values tr').length, 6);
}));

test('public proposal recalculates sample one-time and monthly totals without sending a mutation', () => withDocument('quote-proposal', async (doc, frame, messages) => {
  const value = id => doc.getElementById(id).textContent;
  assert.equal(value('quote-total'), '$15,390.00');
  doc.getElementById('data-import').click();
  assert.equal(value('quote-total'), '$14,418.00');
  assert.equal(value('tax'), '$1,068.00');
  doc.getElementById('monthly-review').click();
  doc.getElementById('priority-support').click();
  assert.equal(value('quote-total'), '$14,418.00');
  assert.equal(value('recurring-total'), '+ $950.00 per month before tax');
  assert.equal(doc.querySelector('form'), null);
  await wait(20);
  assert.deepEqual(messages, []);
}));

const progressKey = { scope: 'viewer', key: 'progress' };
const ready = { type: 'state:ready', enabled: true, scopes: ['org', 'viewer'], viewer: { id: 'viewer-1', name: 'Sample viewer' } };
const envelope = (...items) => ({ v: 1, items });
const snapshot = (revision, value, fields = {}) => ({ type: 'state:value', ...progressKey, revision, value, ...fields });
const saved = revision => ({ type: 'state:saved', ...progressKey, revision });
const set = (ifRevision, value) => ({ type: 'state:set', ...progressKey, ifRevision, value });
const checkbox = (doc, id) => doc.getElementById(`done-${id}`);

test('runbook inlines the canonical state client byte for byte', async () => {
  const html = await htmlFor('guide-runbook');
  const body = html.split('<script data-starter-state-client>\n');
  assert.equal(body.length, 2);
  assert.equal(body[1].split('</script>')[0], await readText('starters/state-client.js'));
});

test('runbook supports temporary progress, a timer and same-document jumps without a bridge', () => withDocument('guide-runbook', async (doc, frame, messages) => {
  const check = checkbox(doc, 'announce');
  await until(() => !check.disabled, 'temporary checklist');
  assert.match(doc.getElementById('state-mode').textContent, /Temporary progress/);
  check.click();
  assert.equal(doc.getElementById('checklist-progress').value, 1);
  const timer = doc.getElementById('timer-toggle');
  const clock = doc.getElementById('clock');
  timer.click();
  await until(() => clock.textContent !== '00:00', 'timer tick');
  timer.click();
  assert.equal(timer.textContent, 'Resume run');
  doc.getElementById('timer-reset').click();
  assert.equal(clock.textContent, '00:00');
  assert.equal(doc.getElementById('checklist-progress').value, 1);
  doc.querySelector('a[href="#step-snapshot"]').click();
  await until(() => frame.location.hash === '#step-snapshot', 'sample command jump');
  assert.deepEqual(messages, [{ type: 'state:hello' }]);
}));

test('runbook opening an absent private key performs no writes and the first edit uses revision zero', async () => {
  let revision = 0;
  let value = null;
  const respond = (message, reply) => {
    if (message.type === 'state:hello') reply(ready);
    if (message.type === 'state:get') reply(snapshot(revision, value));
    if (message.type === 'state:set') {
      value = message.value;
      revision++;
      reply(saved(revision));
    }
  };
  await withDocument('guide-runbook', async (doc, _frame, messages) => {
    await until(() => doc.getElementById('state-mode').textContent.startsWith('Private progress'), 'private load');
    assert.deepEqual(messages, [{ type: 'state:hello' }, { type: 'state:get', ...progressKey }]);
    assert.equal(checkbox(doc, 'snapshot').checked, false);
    checkbox(doc, 'snapshot').click();
    await until(() => checkbox(doc, 'snapshot').checked, 'first private edit');
    assert.deepEqual(messages.filter(message => message.type === 'state:set'), [set(0, envelope('snapshot'))]);
  }, respond);
  await withDocument('guide-runbook', async (doc, _frame, messages) => {
    await until(() => checkbox(doc, 'snapshot').checked, 'reloaded private progress');
    assert.equal(doc.getElementById('checklist-progress').value, 1);
    assert.deepEqual(messages, [{ type: 'state:hello' }, { type: 'state:get', ...progressKey }]);
  }, respond);
});

test('runbook surfaces a late conflict for review and preserves an unrelated edit', async () => {
  let revision = 1;
  let value = { ...envelope(), note: 'before' };
  const respond = (message, reply) => {
    if (message.type === 'state:hello') reply(ready);
    if (message.type === 'state:get') reply(snapshot(revision, value));
    if (message.type === 'state:set' && message.ifRevision === revision) {
      value = message.value;
      revision++;
      reply(saved(revision));
    } else if (message.type === 'state:set') {
      reply(snapshot(revision, value, { conflict: true }));
      reply({ type: 'state:error', ...progressKey, reason: 'conflict' });
    }
  };
  await withDocument('guide-runbook', async (doc, _frame, messages) => {
    await until(() => !checkbox(doc, 'announce').disabled, 'private checklist loaded');
    checkbox(doc, 'announce').click();
    await until(() => checkbox(doc, 'announce').checked, 'first acknowledged edit');
    revision = 3;
    value = { ...envelope('restore'), note: 'other session' };
    checkbox(doc, 'snapshot').click();
    await until(() => checkbox(doc, 'snapshot').checked && !doc.getElementById('state-problem').hidden, 'review of the ambiguous edit');
    assert.equal(checkbox(doc, 'announce').checked, false);
    assert.equal(checkbox(doc, 'restore').checked, true);
    assert.match(doc.getElementById('problem-edits').textContent, /Announce.*Requested checked.*current progress is unchecked/i);
    assert.deepEqual(messages.filter(message => message.type === 'state:set').map(message => message.ifRevision), [1, 2, 3]);
    assert.deepEqual(value, { ...envelope('restore', 'snapshot'), note: 'other session' });
    doc.getElementById('dismiss-review').click();
    assert.ok(doc.getElementById('state-problem').hidden);
  }, respond);
});
