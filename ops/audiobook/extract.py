"""Build a narration script from a local e-reader using Listen's own reader bridge."""

import argparse
import json
from pathlib import Path

from playwright.sync_api import sync_playwright

ASSETS = Path(__file__).resolve().parents[2] / "assets"

# Only the sandboxed frame runs manuscript code. No network, storage or service
# worker access. The outer page owns the queue and the operator's voice list.
EXTRACT = """
async ({gains, title}) => {
  const frame = document.querySelector('iframe');
  async function request(type, fields = {}) {
    return new Promise((resolve, reject) => {
      const requestId = Math.random().toString(36);
      const timer = setTimeout(() => reject(new Error('Reader timed out')), 8000);
      function receive(event) {
        if (event.source !== frame.contentWindow || event.data?.requestId !== requestId) return;
        clearTimeout(timer); removeEventListener('message', receive);
        if (event.data.type === 'reader:error') reject(new Error(event.data.message));
        else resolve(event.data);
      }
      addEventListener('message', receive);
      frame.contentWindow.postMessage({type, requestId, ...fields}, '*');
    });
  }
  const outline = await request('reader:outline');
  if (!outline.chapters?.length) throw new Error('No e-reader chapters');
  const chapters = [];
  for (const {index, label} of outline.chapters) {
    const data = await request('reader:jump', {mode:'page', chapterIndex:index});
    if (data.truncated || data.chapter?.index !== chapters.length || !data.blocks?.length)
      throw new Error('Incomplete chapter ' + index);
    const cast = data.cast;
    if (!cast) throw new Error('Expected an artifact-reader-cast declaration');
    const voices = new Map(cast.roles.map(role => {
      const voice = role.suggest.find(id => Object.hasOwn(gains, id));
      if (!voice) throw new Error('Missing catalog voice for ' + role.id);
      return [role.id, voice];
    }));
    const select = entry => voices.get(entry.role || cast.default);
    const queue = readingQueue(data.blocks, cast, select);
    const entries = queue.map((entry,i) => ({
      ordinal:entry.ordinal, chunk:entry.chunk, text:entry.text, voice:select(entry),
      gainDb:gains[select(entry)], pauseMs:naturalPause(entry,queue[i-1],index>0 && i===0)
    }));
    chapters.push({label, fingerprint:data.fingerprint, entries});
  }
  return {title, chapters};
}
"""


def extract(args):
    catalog = json.loads(args.catalog.read_text(encoding="utf-8"))
    gains = {"pocket_" + item["id"]: item.get("gainDb") or 0 for item in catalog["voices"]}
    source = args.html.read_text(encoding="utf-8")
    bridge = "\n".join((ASSETS / name).read_text(encoding="utf-8")
                       for name in ("reader-ereader.js", "reader-bridge.js"))
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=args.chrome)
        page = browser.new_page(service_workers="block")
        page.route("**/*", lambda route: route.abort())
        page.set_content('<iframe sandbox="allow-scripts" width="1200" height="850"></iframe>')
        page.add_script_tag(path=str(ASSETS / "shell/11-reader-script.js"))
        page.evaluate("src => {document.querySelector('iframe').srcdoc=src}",
                      source + "<script>" + bridge + "</script>")
        frame = page.frame_locator("iframe")
        frame.locator("#article .ch-head, [data-go='0']").first.wait_for(state="attached")
        if not frame.locator("#article .ch-head").count():
            frame.locator("[data-go='0']:visible").first.click()
        frame.locator("#article .ch-head").wait_for()
        result = page.evaluate(EXTRACT, {"gains": gains, "title": args.title})
        browser.close()
    args.output.write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--html", type=Path, required=True)
    parser.add_argument("--title", required=True)
    parser.add_argument("--catalog", type=Path, required=True)
    parser.add_argument("--chrome")
    parser.add_argument("--output", type=Path, required=True)
    extract(parser.parse_args())
