(function () {
  "use strict";

  const input = document.getElementById("starter-search");
  const feature = document.getElementById("starter-feature");
  const cards = Array.from(document.querySelectorAll(".starter-card")).map(element => ({
    element,
    terms: [element.textContent, element.dataset.starter, element.dataset.starterSummary, element.dataset.starterUses].join(" ").toLowerCase(),
    kind: element.dataset.starterKind,
    uses: new Set(element.dataset.starterUses.trim().split(/\s+/)),
  }));
  const kinds = Array.from(document.querySelectorAll("[data-kind]"));
  const clear = document.getElementById("clear-starter-filters");
  let kind = "all";

  function render() {
    const search = input.value.trim().toLowerCase();
    const selected = feature.value;
    const count = { all: 0, document: 0, tool: 0 };
    let visible = 0;
    for (const card of cards) {
      const matches = card.terms.includes(search) && (!selected || card.uses.has(selected));
      if (matches) {
        count.all += 1;
        count[card.kind] += 1;
      }
      card.element.hidden = !(matches && (kind === "all" || card.kind === kind));
      if (!card.element.hidden) visible += 1;
    }
    for (const button of kinds) {
      button.setAttribute("aria-pressed", String(button.dataset.kind === kind));
      button.querySelector("small").textContent = count[button.dataset.kind];
    }
    document.getElementById("starter-count").textContent = visible;
    document.getElementById("starter-grid").hidden = visible === 0;
    document.getElementById("starter-empty").hidden = visible > 0;
  }

  function update() {
    const url = new URL(location.href);
    for (const [key, value] of [["q", input.value.trim()], ["kind", kind === "all" ? "" : kind], ["uses", feature.value]]) {
      if (value) url.searchParams.set(key, value);
      else url.searchParams.delete(key);
    }
    history.replaceState(history.state, "", url);
    render();
  }

  function restore() {
    const params = new URLSearchParams(location.search);
    const selectedKind = params.get("kind");
    input.value = params.get("q") || "";
    kind = kinds.some(button => button.dataset.kind === selectedKind) ? selectedKind : "all";
    feature.value = params.get("uses") || "";
    if (feature.selectedIndex === -1) feature.selectedIndex = 0;
    render();
  }

  input.addEventListener("input", update);
  feature.addEventListener("change", update);
  for (const button of kinds) button.addEventListener("click", () => {
    kind = button.dataset.kind;
    update();
  });
  clear.addEventListener("click", () => {
    kind = "all";
    input.value = "";
    feature.value = "";
    update();
    input.focus();
  });
  document.addEventListener("keydown", event => {
    if (event.key !== "/" || event.metaKey || event.ctrlKey || event.altKey ||
        event.target.matches("input, textarea, select, [contenteditable]") ||
        document.querySelector("dialog[open]")) return;
    event.preventDefault();
    input.focus();
  });
  window.addEventListener("pageshow", restore);
  window.addEventListener("popstate", restore);
  restore();
})();
