import { test, assert, readText, runInNewContext } from './harness.js';

const source = await readText('assets/shell/16-frame-wiring.js');
const start = source.indexOf('  function viewerDeviceLabels(');
const end = source.indexOf('  var devicesPage', start);
const labels = runInNewContext(source.slice(start, end) + '\nviewerDeviceLabels');

test('browser permission remains separate from per-artifact location and reminders', () => {
  const status = labels({
    geo: { available: true, remembered: true },
    geoPermission: 'denied',
    push: { enabled: true, optedIn: false, permission: 'granted' },
    native: { available: false, capabilities: [] },
    download: { pending: false },
  });
  assert.equal(status.geo, 'Remembered for this version');
  assert.equal(status['geo-browser'], 'Blocked');
  assert.equal(status.push, 'Off for this artifact');
  assert.equal(status['push-browser'], 'Allowed');
  assert.equal(status.download, 'No download requested');
  assert.equal(status.cast, 'Unavailable for this artifact');
});

test('capabilities, native consent, an active download request and cast retry come from their owners', () => {
  const status = labels({
    geo: { available: false, remembered: false },
    geoPermission: 'unknown',
    push: { enabled: false, optedIn: false, needsInstall: true, permission: 'unsupported' },
    native: { available: true, capabilities: ['media.mirror', 'geo.watch', 'notify'], location: true, notifications: false },
    download: { pending: true },
    cast: { state: 'ended', detail: 'The stream disconnected. Pair the Roku again to retry.' },
  });
  assert.equal(status.native, 'Connected to the Android app');
  assert.equal(status.car, 'Available in the app');
  assert.equal(status.background, 'Remembered for this version');
  assert.equal(status.geotrigger, 'Unavailable');
  assert.equal(status.notify, 'Ask when requested');
  assert.equal(status.push, 'Requires Home Screen installation');
  assert.equal(status.download, 'Waiting for your download confirmation');
  assert.match(status.cast, /Pair the Roku again to retry/);
});

test('cast status reports a real pairing failure and frame revocation without prompting for capture', async () => {
  const castSource = await readText('assets/cast.js');
  const host = { document, location, crypto, setInterval: setInterval.bind(window),
    clearInterval: clearInterval.bind(window) };
  runInNewContext(castSource, {window: host, AbortSignal, URL});
  class Track {
    getCaptureHandle() {}
    cropTo() {}
  }
  let captures = 0;
  let pairingRequests = 0;
  const frame = {contentWindow: {}};
  const messages = [];
  const bridge = host.createArtifactCastBridge({
    frame, artifactId:'test-artifact', revision:1,
    serverEnabled:true, authenticated:true, stateEnabled:true,
    CropTarget:{fromElement() {}}, MediaStreamTrack:Track,
    MediaRecorder:{isTypeSupported:() => true}, WebSocket:{},
    mediaDevices:{setCaptureHandleConfig() {}, getDisplayMedia() { captures++; }},
    post:message => messages.push(message),
    fetch:async () => {
      pairingRequests++;
      return {ok:false, status:429, json:async () => ({})};
    },
  });
  const wait = () => new Promise(resolve => setTimeout(resolve, 0));
  try {
    bridge.onFrameLoad();
    await wait();
    assert.equal(bridge.getStatus().state, 'idle');
    const {channel, artifactId, revision} = messages.find(message => message.type === 'cast:host-init');
    const send = (type, extra) => bridge.handle({
      source:frame.contentWindow, data:{v:1, channel, artifactId, revision, type, ...extra},
    });
    assert.equal(send('cast:ready'), true);
    assert.equal(bridge.getStatus().state, 'ready');
    assert.equal(send('cast:pair', {code:'123456'}), true);
    await wait();
    assert.equal(bridge.getStatus().state, 'error');
    assert.match(bridge.getStatus().detail, /Wait a minute and try again/);
    bridge.onFrameLoad();
    assert.equal(bridge.getStatus().state, 'unavailable');
    assert.equal(pairingRequests, 1);
    assert.equal(captures, 0);
  } finally {
    bridge.destroy();
  }
});
