import {test, assert, readText, runInNewContext} from './harness.js';

const source = await readText('assets/shell/11-recording.js');
const script = await readText('assets/shell/11-reader-script.js');
const {matchRecording, readingQueue, naturalPause} = runInNewContext(
  script + source + ';({matchRecording,readingQueue,naturalPause})', {Intl}
);
const queue = readingQueue([
  {id:'r0', ordinal:0, text:'Chapter 1', pause:'heading'},
  {id:'r1', ordinal:1, text:'She asked, '},
  {id:'r2', ordinal:2, text:'“Ready?”', pause:'segment'},
], null, () => 'pocket_alba');
const cues = [0, 1700, 2400].map((startMs,ordinal) => ({ordinal,chunk:0,startMs}));
const track = {durationMs:3100, fingerprint:'chapter-one', cues};

test('compact reader uses slide language and exposes voice saving beside the selected voice', async () => {
  const ui = await readText('assets/shell/09-reader-ui.js');
  const host = await readText('assets/shell/11-reader-host.js');
  const styles = await readText('assets/viewer-reader.css');
  assert.ok(ui.indexOf('id="vreader-voice-save"') < ui.indexOf('id="vreader-voice-dialog"'));
  assert.match(host, /dataset\.viewerDeck === '1'[\s\S]*?'Read from a slide'/);
  assert.match(host, /attributeFilter: \['data-viewer-deck'\]/);
  assert.match(styles, /\.vreader\.is-playing \.vreader-wave i:nth-child/);
  assert.match(styles, /prefers-reduced-motion: reduce[\s\S]*?animation: none !important/);
});

test('recording matches only the chapter and exact sequence that was synthesized', () => {
  assert.equal(matchRecording(track, 'chapter-one', queue).length, 3);
  assert.equal(matchRecording(track, 'stale', queue), null);
  assert.equal(matchRecording(track, 'chapter-one', queue.slice(0,2)), null);
  assert.equal(matchRecording(track, 'chapter-one', [queue[0],queue[2]]), null);
  assert.equal(matchRecording(track, 'chapter-one', [{...queue[2],chunk:1}]), null);
  assert.equal(matchRecording(track, 'chapter-one', queue.slice(1))[0].startMs, 1700);
});

test('recording rejects invalid durations and non-increasing or out-of-bounds cues', () => {
  for (const startMs of [-1, 1.1, NaN, null, 0, 2400, 3101]) {
    const corrupt = {...track,cues:[cues[0],{...cues[1],startMs},cues[2]]};
    assert.equal(matchRecording(corrupt,'chapter-one',queue),null);
  }
  assert.equal(matchRecording({...track,durationMs:2400},'chapter-one',queue),null);
  for (const words of [null, [0], [[10,0,100]], [[-1,0,1]]]) {
    assert.equal(matchRecording({...track,cues:[{...cues[0],words},...cues.slice(1)]},'chapter-one',queue),null);
  }
});

test('offline and live narration use the same sentence splitting, substitutions and pauses', () => {
  const entries = readingQueue([{text:'Vashti waited. ' + 'A'.repeat(595),
    pronunciations:[{start:0,end:6,text:'Vash-tie'}]}],null,()=> 'pocket_alba');
  assert.equal(entries.length,2);
  assert.equal(entries[0].text,'Vash-tie waited.');
  assert.equal(entries[0].sourceText,'Vashti waited.');
  assert.equal(naturalPause(entries[1],entries[0],false),0);
  assert.equal(naturalPause(queue[1],queue[0],false),900);
  assert.equal(naturalPause(queue[2],queue[1],false),150);
});

test('a drag follows one recording across its cues but cannot commit in another source or chapter', async () => {
  const controls = await readText('assets/shell/13-reader-controls.js');
  const start = controls.indexOf('    function seekTarget()');
  const end = controls.indexOf('    seek.addEventListener', start);
  const results = runInNewContext(`
    let epoch = 1, position = 0, recording = {};
    ${controls.slice(start, end)}
    const chapterDrag = seekTarget();
    position = 2;
    const withinChapter = !!currentSeek(chapterDrag);
    recording = {};
    const afterChapterChange = !!currentSeek(chapterDrag);
    recording = null; epoch++;
    const afterSourceChange = !!currentSeek(chapterDrag);
    const liveDrag = seekTarget();
    position++;
    ({withinChapter, afterChapterChange, afterSourceChange, afterLiveBlockChange:!!currentSeek(liveDrag)})
  `);
  assert.equal(results.withinChapter, true);
  assert.equal(results.afterChapterChange, false);
  assert.equal(results.afterSourceChange, false);
  assert.equal(results.afterLiveBlockChange, false);
});

test('releasing the seek thumb restores the chapter clock and still commits a drag', async () => {
  const controls = await readText('assets/shell/13-reader-controls.js');
  const ui = await readText('assets/shell/09-reader-ui.js');
  const player = document.createElement('div');
  player.innerHTML = ui.match(/<div class="vreader-seek"[^>]*>[\s\S]*?<\/div>/)[0];
  const get = id => player.querySelector('#vreader-' + id);
  const seek = get('seek');
  const audio = {currentTime:0};
  const seeks = [];
  const tick = runInNewContext(`
    const compact = true, captureActive = false, extraction = null, stream = null, epoch = 1;
    const recording = {duration:20, cues:[{startMs:0},{startMs:8000}]};
    let position = 0, loaded = 0;
    ${controls.slice(0, controls.indexOf("    get('mini-forward')"))}
    (time => {
      audio.currentTime = time;
      loaded = position = time < 8 ? 0 : 1;
      paintSeek();
    });
  `, {get, audio, readerVisible:() => true, seekRecording(time) { seeks.push(time); return true; }});
  const pointer = type => seek.dispatchEvent(new PointerEvent(type));
  const input = value => {
    seek.value = value;
    seek.dispatchEvent(new Event('input'));
  };

  tick(5);
  pointer('pointerdown');
  pointer('pointerup');
  tick(7);
  assert.equal(seek.value, '7');
  assert.equal(get('seek-time').textContent, '0:07');
  assert.equal(seek.getAttribute('aria-valuetext'), '0:07 of 0:20');
  assert.deepEqual(seeks, []);

  pointer('pointerdown');
  input('12');
  input('7');
  pointer('pointerup');
  tick(7.5);
  assert.equal(seek.value, '7.5');
  assert.deepEqual(seeks, []);

  pointer('pointerdown');
  input('14');
  pointer('pointerup');
  tick(9);
  assert.equal(seek.value, '14');
  seek.dispatchEvent(new Event('change'));
  assert.deepEqual(seeks, [14]);
});
