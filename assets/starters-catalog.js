(function () {
  "use strict";

  const input = document.getElementById("starter-search");
  const feature = document.getElementById("starter-feature");
  const kinds = Array.from(document.querySelectorAll(".starter-tabs [data-kind]"));
  const clear = document.getElementById("clear-starter-filters");
  const count = document.getElementById("starter-count");
  const grid = document.getElementById("starter-grid");
  const empty = document.getElementById("starter-empty");
  const cards = Array.from(document.querySelectorAll(".starter-card")).map(element => {
    const button = element.querySelector("[data-select-starter]");
    const panel = document.getElementById(button.getAttribute("aria-controls"));
    const preview = panel.querySelector("[data-preview-starter]");
    return {
      element, button, panel, preview,
      previewPath: preview.getAttribute("href"),
      slug: element.dataset.starter,
      terms: [element.textContent, panel.textContent, element.dataset.starter].join(" ").toLowerCase(),
      kind: element.dataset.starterKind,
      uses: new Set(element.dataset.starterUses.trim().split(/\s+/)),
    };
  });
  let kind = "all";
  let selected = "";

  function filters() {
    const params = new URLSearchParams();
    if (input.value.trim()) params.set("q", input.value.trim());
    if (kind !== "all") params.set("kind", kind);
    if (feature.value) params.set("uses", feature.value);
    return params;
  }

  function render() {
    const query = input.value.trim().toLowerCase().split(/\s+/);
    const capability = feature.value;
    const counts = { all: 0, document: 0, tool: 0 };
    const featureCounts = new Map();
    const visible = [];
    for (const card of cards) {
      const matchesSearch = query.every(word => card.terms.includes(word));
      const matchesKind = kind === "all" || card.kind === kind;
      const matchesFeature = !capability || card.uses.has(capability);
      if (matchesSearch && matchesKind) {
        for (const use of card.uses) featureCounts.set(use, (featureCounts.get(use) || 0) + 1);
      }
      if (matchesSearch && matchesFeature) {
        counts.all += 1;
        counts[card.kind] += 1;
      }
      card.element.hidden = !(matchesSearch && matchesKind && matchesFeature);
      if (!card.element.hidden) visible.push(card);
    }
    if (!visible.some(card => card.slug === selected)) selected = visible[0]?.slug || "";
    for (const card of cards) {
      const active = card.slug === selected;
      card.button.setAttribute("aria-pressed", String(active));
      card.panel.hidden = !active;
      if (active) {
        const params = filters();
        params.set("starter", selected);
        card.preview.href = `${card.previewPath}?${params}`;
      }
    }
    for (const button of kinds) {
      button.setAttribute("aria-pressed", String(button.dataset.kind === kind));
      button.querySelector("small").textContent = counts[button.dataset.kind];
    }
    for (const option of feature.options) {
      if (option.value) option.textContent = `${option.dataset.label} (${featureCounts.get(option.value) || 0})`;
    }
    clear.hidden = filters().size === 0;
    count.textContent = visible.length;
    grid.hidden = visible.length === 0;
    empty.hidden = visible.length > 0;
  }

  function update() {
    render();
    const url = new URL(location.href);
    const params = filters();
    if (selected && selected !== cards[0]?.slug) params.set("starter", selected);
    for (const key of ["q", "kind", "uses", "starter"]) {
      if (params.has(key)) url.searchParams.set(key, params.get(key));
      else url.searchParams.delete(key);
    }
    history.replaceState(history.state, "", url);
  }

  function restore() {
    const params = new URLSearchParams(location.search);
    const selectedKind = params.get("kind");
    input.value = params.get("q") || "";
    kind = kinds.some(button => button.dataset.kind === selectedKind) ? selectedKind : "all";
    feature.value = params.get("uses") || "";
    if (feature.selectedIndex === -1) feature.selectedIndex = 0;
    selected = params.get("starter") || "";
    render();
  }

  for (const card of cards) card.button.addEventListener("click", () => {
    selected = card.slug;
    update();
    card.panel.querySelector("h2").focus();
  });
  input.addEventListener("input", update);
  feature.addEventListener("change", update);
  for (const button of kinds) button.addEventListener("click", () => {
    kind = button.dataset.kind;
    update();
  });
  clear.addEventListener("click", () => {
    kind = "all";
    selected = "";
    input.value = "";
    feature.value = "";
    update();
    input.focus();
  });
  document.addEventListener("keydown", event => {
    if (event.key !== "/" || event.metaKey || event.ctrlKey || event.altKey ||
        event.target.closest?.("input, textarea, select, [contenteditable]") ||
        document.querySelector("dialog[open], #starter-prompt:not([hidden])")) return;
    event.preventDefault();
    input.focus();
  });
  window.addEventListener("pageshow", restore);
  window.addEventListener("popstate", restore);
  restore();
})();
