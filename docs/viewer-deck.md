# Slide decks in the viewer

The signed-in viewer has two review views and a presentation view:

- **Expand** grows the artifact in place. Review controls, notes and feedback stay available.
- **Present** hides every review control, private pin, inspector and library surface. It shows
  only the artifact and an **Exit presentation** button. Press **Esc** or select the button to
  return to the same review layout, panel, zoom and focus.

Up to 900 pixels wide, the artifact already fills the page, so **Expand** is named **Zoom** there and
adds zoom and pan controls. Zoom, and on phones **Present**, are in the **More** sheet. On a phone, the
slide controls take the place of the title in the bar.

Neither view reloads or moves the artifact. Unsaved inputs, scroll position and custom widgets
keep their state. Present grants no access and creates no link.

An ordinary document scrolls continuously and keeps its own keys. The viewer shows slide
controls only for a deck that opts in with the handshake below. Until then, the viewer never
moves slides, and the artifact's own controls and keyboard shortcuts work as before.

## The handshake (version 1)

All messages are plain objects sent with `postMessage`. The viewer frame is sandboxed without
`allow-same-origin`, so use the target origin `'*'` and check `event.source`.

| Direction | Message | Meaning |
| --- | --- | --- |
| Deck to viewer | `{ type: 'artifact-deck:ready', version: 1 }` | Optional. Ask the viewer to send `hello` again, for example when the deck script starts late. |
| Viewer to deck | `{ type: 'artifact-deck:hello', version: 1, instance }` | Sent after each load of the frame. `instance` is a new random string each time. |
| Deck to viewer | `{ type: 'artifact-deck:state', version: 1, instance, index, count }` | Reply to `hello`, and send again after every slide change. |
| Viewer to deck | `{ type: 'artifact-deck:go', version: 1, instance, index }` | Show slide `index`, then reply with `state`. |

The viewer ignores a `state` message unless all of these are true:

- It comes from the artifact frame that is currently loaded.
- `version` is `1` and `instance` matches the latest `hello`.
- `count` is an integer from 1 to 1000, and `index` is an integer from 0 to `count - 1`.

`go` commands always carry an `index` inside the last reported `count`. A deck should still
clamp the value and ignore a `go` message with a different `instance`.

After the first valid `state` message, the viewer shows previous and next slide buttons and the
slide position. The arrow keys, **Home** and **End** then move slides when the viewer has focus.
Keys pressed inside the deck stay with the deck.

When a reviewer compares versions, the earlier revision loads in its own sandboxed frame from
the history route with `?compare=1`. That frame receives its own `hello`. The viewer accepts
only the deck handshake and an unhandled `view:escape` from that pane. The comparison
representation adds only the Escape handler. The viewer keeps both panes on the same slide.

Raw, history and public links serve the artifact unchanged. A deck must therefore keep its own
navigation for those standalone views.

## Example

```html
<main>
  <section class="slide">Slide one</section>
  <section class="slide" hidden>Slide two</section>
  <section class="slide" hidden>Slide three</section>
</main>
<nav><button id="prev">Previous</button> <button id="next">Next</button></nav>
<script>
  (function () {
    var slides = Array.prototype.slice.call(document.querySelectorAll('.slide'));
    var index = 0, instance = null, embedded = window.parent !== window;

    function report() {
      if (!embedded || !instance) return;
      window.parent.postMessage({
        type: 'artifact-deck:state', version: 1, instance: instance,
        index: index, count: slides.length
      }, '*');
    }
    function show(next) {
      index = Math.max(0, Math.min(slides.length - 1, next));
      slides.forEach(function (slide, at) { slide.hidden = at !== index; });
      report();
    }

    window.addEventListener('message', function (event) {
      var data = event.data;
      if (event.source !== window.parent || !data || data.version !== 1) return;
      if (data.type === 'artifact-deck:hello' && typeof data.instance === 'string') {
        instance = data.instance;
        report();
      } else if (data.type === 'artifact-deck:go' && data.instance === instance &&
                 Number.isInteger(data.index)) {
        show(data.index);
      }
    });

    // Standalone controls keep working in raw, history and public views.
    document.getElementById('prev').addEventListener('click', function () { show(index - 1); });
    document.getElementById('next').addEventListener('click', function () { show(index + 1); });
    document.addEventListener('keydown', function (event) {
      if (event.key === 'ArrowRight') show(index + 1);
      if (event.key === 'ArrowLeft') show(index - 1);
    });

    show(0);
    if (embedded) window.parent.postMessage({ type: 'artifact-deck:ready', version: 1 }, '*');
  })();
</script>
```

The browser test fixture `browser-tests/tests/fixtures/artifact-viewer/deck.html` uses the same
pattern.

## Ordinary documents

The viewer adds a small helper only to its own signed-in representation (`?reader=1`). When the
frame changes size for Expand or Present, the helper keeps the passage at the top of the frame in
view. It also tells the viewer about an **Esc** key that the document did not handle, so Present
can end. Call `event.preventDefault()` on **Esc** to keep the key for your artifact.
