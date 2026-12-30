(function () {
  "use strict";

  const page = document.getElementById("starter-prompt");
  const form = document.getElementById("starter-prompt-form");
  const review = document.getElementById("starter-prompt-review");
  const instructions = document.getElementById("starter-prompt-instructions");
  const title = document.getElementById("starter-prompt-title");
  const prompt = document.getElementById("starter-prompt-text");
  const status = document.getElementById("starter-copy-status");
  const rebuild = document.getElementById("starter-rebuild");
  const handoffStatus = document.getElementById("starter-handoff-status");
  const drafts = new Map();
  const fields = ["topic", "audience", "sources"];
  const handoffKey = "artifact-starter-prompt-handoff-v1";
  const handoffLifetime = 30 * 60 * 1000;
  const handoffLimit = 110000;
  const identity = document.querySelector(".workspace-identity strong")?.textContent.trim().toLowerCase() || "";
  let current;
  let opener;
  let promptEdited = false;

  function normalizedDraft(value) {
    if (!value || typeof value !== "object") return null;
    const input = value.fields;
    if (!input || typeof input !== "object") return null;
    const values = {};
    for (const [field, limit] of [["topic", 250], ["audience", 250], ["sources", 2000]]) {
      if (typeof input[field] !== "string" || input[field].length > limit) return null;
      values[field] = input[field];
    }
    if (typeof value.prompt !== "string" || value.prompt.length > 100000) return null;
    return {fields: values, prompt: value.prompt, promptEdited: value.promptEdited === true};
  }

  function validSlug(slug) {
    return typeof slug === "string" && /^[a-z0-9-]{1,80}$/i.test(slug);
  }

  function rememberDraft(slug, draft) {
    if (draft && ((draft.promptEdited && draft.prompt.trim()) || fields.some(field => draft.fields[field].trim()))) {
      drafts.set(slug, draft);
    } else {
      drafts.delete(slug);
    }
  }

  function captureDraft() {
    rememberDraft(current.starter, {
      fields: Object.fromEntries(fields.map(field => [field, form.elements[field].value])),
      prompt: prompt.value,
      promptEdited,
    });
  }

  function restoreHandoff() {
    let saved;
    try {
      saved = sessionStorage.getItem(handoffKey);
    } catch (_error) {
      return;
    }
    drafts.clear();
    if (!saved) return;
    try {
      if (saved.length > handoffLimit) throw new Error("Invalid handoff size");
      const handoff = JSON.parse(saved);
      if (!identity || handoff?.identity !== identity ||
          !Number.isFinite(handoff.expiresAt) || handoff.expiresAt < Date.now()) {
        sessionStorage.removeItem(handoffKey);
        return;
      }
      // Keep the snapshot so browser Back can restore a page from session storage.
      // Tabs opened before the multi-draft handoff still carry one starter.
      if (handoff.version === 1 && validSlug(handoff.slug)) {
        rememberDraft(handoff.slug, normalizedDraft(handoff.draft));
      } else if (handoff.version === 2 && handoff.drafts &&
          typeof handoff.drafts === "object" && !Array.isArray(handoff.drafts)) {
        for (const [slug, value] of Object.entries(handoff.drafts)) {
          if (validSlug(slug)) rememberDraft(slug, normalizedDraft(value));
        }
      }
    } catch (_error) {
      try { sessionStorage.removeItem(handoffKey); } catch (_storageError) {}
    }
  }

  function saveHandoff() {
    if (current) captureDraft();
    if (!drafts.size) {
      try { sessionStorage.removeItem(handoffKey); } catch (_error) {}
      return true;
    }
    if (!identity) return false;
    for (const [slug, draft] of drafts) {
      if (!validSlug(slug) || !normalizedDraft(draft)) return false;
    }
    try {
      const value = JSON.stringify({
        version: 2,
        identity,
        drafts: Object.fromEntries(drafts),
        expiresAt: Date.now() + handoffLifetime,
      });
      if (value.length > handoffLimit) return false;
      sessionStorage.setItem(handoffKey, value);
      return true;
    } catch (_error) {
      return false;
    }
  }

  restoreHandoff();

  window.addEventListener("pagehide", saveHandoff);
  window.addEventListener("pageshow", event => {
    if (!event.persisted) return;
    restoreHandoff();
    if (!current) return;
    const draft = normalizedDraft(drafts.get(current.starter));
    for (const field of fields) form.elements[field].value = draft?.fields[field] || "";
    promptEdited = draft?.promptEdited === true;
    prompt.value = draft?.prompt || "";
    updateDraft();
  });

  function compose(template, values) {
    const text = {
      topic: values.topic,
      audience: values.audience || "Confirm the intended audience with me.",
      sources: values.sources || "Ask me for the source material before building.",
    };
    return template.replace(/\{\{(topic|audience|sources)\}\}/g, (_, field) => text[field]);
  }

  function editInputs() {
    form.elements.topic.focus();
  }

  document.addEventListener("click", event => {
    const button = event.target.closest("[data-use-starter]");
    if (!button || !page.hidden) return;
    current = button.closest("[data-starter]").dataset;
    opener = button;
    const draft = normalizedDraft(drafts.get(current.starter));
    for (const field of fields) {
      form.elements[field].value = draft?.fields[field] || "";
      form.elements[field].setCustomValidity("");
    }
    promptEdited = draft?.promptEdited === true;
    prompt.value = draft?.prompt || "";
    document.getElementById("starter-prompt-summary").textContent = current.starterSummary;
    title.textContent = current.starterName;
    review.hidden = true;
    instructions.hidden = false;
    status.textContent = "";
    const sample = button.closest("[data-starter]").querySelector("[data-preview-starter]");
    document.getElementById("starter-prompt-sample").href = sample?.href || "#";
    const catalogBack = document.querySelector("[data-back-to-starters]");
    if (catalogBack) document.getElementById("starter-prompt-all").href = catalogBack.href;
    page.hidden = false;
    updateDraft();
    page.scrollIntoView({block:"start"});
    editInputs();
  });

  form.addEventListener("input", () => updateDraft());
  document.getElementById("starter-example").addEventListener("click", () => {
    for (const [field, property] of [["topic", "exampleTopic"], ["audience", "exampleAudience"], ["sources", "exampleSources"]]) {
      form.elements[field].value = current[property] || "";
    }
    updateDraft();
    form.elements.topic.focus();
  });

  function updateDraft() {
    form.elements.topic.setCustomValidity("");
    const values = Object.fromEntries(fields.map(field => [field, form.elements[field].value.trim()]));
    status.textContent = "";
    instructions.hidden = !!values.topic;
    review.hidden = !values.topic;
    if (!values.topic) {
      form.elements.topic.setCustomValidity("Enter a topic to build.");
      if (!promptEdited) prompt.value = "";
      return;
    }
    rebuild.hidden = !promptEdited;
    if (promptEdited) {
      status.textContent = "Your edits are preserved. Rebuild to replace them with the current inputs.";
    } else {
      prompt.value = compose(current.starterTemplate, values);
    }
  }

  rebuild.addEventListener("click", () => {
    promptEdited = false;
    updateDraft();
    prompt.focus();
  });

  prompt.addEventListener("input", () => {
    promptEdited = true;
    status.textContent = "";
  });

  form.addEventListener("submit", event => {
    event.preventDefault();
    if (review.hidden) return;
    prompt.focus();
    prompt.setSelectionRange(0, 0);
    prompt.scrollTop = 0;
  });

  document.getElementById("starter-edit-inputs").addEventListener("click", editInputs);
  document.getElementById("starter-copy-prompt").addEventListener("click", async () => {
    const value = prompt.value;
    const started = current;
    try {
      await navigator.clipboard.writeText(value);
      if (!page.hidden && current === started && !review.hidden) status.textContent = "Prompt copied.";
    } catch (_) {
      if (page.hidden || current !== started || review.hidden) return;
      prompt.focus();
      prompt.select();
      status.textContent = "Prompt selected. Use your device’s Copy command.";
    }
  });

  document.getElementById("starter-prompt-close").addEventListener("click", close);
  page.addEventListener("keydown", event => {
    if (event.key === "Escape") close();
  });
  document.addEventListener("click", event => {
    if (event.defaultPrevented || event.button !== 0 ||
        event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const link = event.target.closest("a");
    if (!link || (link.target && link.target !== "_self") || link.hasAttribute("download")) return;
    if (link.hasAttribute("data-handoff-leave")) return;
    const inPrompt = !page.hidden && page.contains(link);
    const originHasSample = !!opener?.closest("[data-starter]")?.querySelector("[data-preview-starter]");
    const returnsToCurrentCatalog = inPrompt && link.id === "starter-prompt-all" && originHasSample;
    const staysOnCurrentSample = inPrompt && link.id === "starter-prompt-sample" && !originHasSample;
    if (returnsToCurrentCatalog || staysOnCurrentSample) {
      event.preventDefault();
      close();
      return;
    }
    const leavesForSample = inPrompt && link.id === "starter-prompt-sample" && originHasSample;
    const leavesForCatalog = inPrompt && link.id === "starter-prompt-all" && !originHasSample;
    if (inPrompt && !leavesForSample && !leavesForCatalog) return;
    let destination;
    try { destination = new URL(link.href, location.href); } catch (_error) { return; }
    if (destination.href === location.href) {
      event.preventDefault();
      link.closest("dialog[open]")?.close();
      if (current) close();
      else saveHandoff();
      return;
    }
    if (destination.origin !== location.origin || /^\/(?:cdn-cgi|api)(?:\/|$)/.test(destination.pathname)) return;
    if (!saveHandoff()) {
      event.preventDefault();
      link.closest("dialog[open]")?.close();
      showHandoffFailure(destination.href);
    }
  }, true);

  function showHandoffFailure(destination) {
    // A sample can carry drafts whose editors only exist in the catalog.
    const single = drafts.size === 1 && drafts.keys().next().value;
    if (single && page.hidden) {
      const source = Array.from(document.querySelectorAll("[data-use-starter]"))
        .find(button => button.closest("[data-starter]").dataset.starter === single);
      source?.click();
    }
    const message = handoffStatus.querySelector("[data-handoff-message]");
    const actions = handoffStatus.querySelector("[data-handoff-actions]");
    const copyArea = handoffStatus.querySelector("[data-handoff-copy-area]");
    handoffStatus.querySelector("[data-handoff-leave]").href = destination;
    actions.replaceChildren();
    message.textContent = "";
    copyArea.hidden = true;
    copyArea.value = "";
    for (const [slug, draft] of drafts) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "starter-button";
      const name = slug.replaceAll("-", " ");
      button.textContent = "Copy " + name;
      button.addEventListener("click", async () => {
        const text = recoveryText(draft);
        copyArea.hidden = true;
        try {
          await navigator.clipboard.writeText(text);
          if (button.isConnected) message.textContent = "Copied " + name + ".";
        } catch (_error) {
          if (!button.isConnected || !handoffStatus.open) return;
          copyArea.value = text;
          copyArea.hidden = false;
          copyArea.focus();
          copyArea.select();
          message.textContent = "Draft selected. Use your device’s Copy command.";
        }
      });
      actions.append(button);
    }
    handoffStatus.showModal();
  }

  function recoveryText(draft) {
    const inputs = fields.filter(field => draft.fields[field].trim())
      .map(field => field[0].toUpperCase() + field.slice(1) + ": " + draft.fields[field].trim())
      .join("\n");
    if (draft.promptEdited && draft.prompt.trim()) {
      return "Manual prompt:\n" + draft.prompt.trim() +
        (inputs ? "\n\nCurrent inputs:\n" + inputs : "");
    }
    return draft.prompt.trim() || inputs;
  }

  function close() {
    if (!current) return;
    captureDraft();
    page.hidden = true;
    opener?.focus();
    opener = undefined;
    current = undefined;
    prompt.value = "";
    saveHandoff();
  }
})();
