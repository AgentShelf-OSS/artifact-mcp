(function () {
  "use strict";

  const page = document.getElementById("starter-prompt");
  const form = document.getElementById("starter-prompt-form");
  const review = document.getElementById("starter-prompt-review");
  const instructions = document.getElementById("starter-prompt-instructions");
  const title = document.getElementById("starter-prompt-title");
  const prompt = document.getElementById("starter-prompt-text");
  const status = document.getElementById("starter-copy-status");
  const drafts = new Map();
  const fields = ["topic", "audience", "sources"];
  let current;
  let opener;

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
    const draft = drafts.get(current.starter);
    for (const field of fields) {
      form.elements[field].value = draft?.[field] || "";
      form.elements[field].setCustomValidity("");
    }
    document.getElementById("starter-prompt-summary").textContent = current.starterSummary;
    title.textContent = current.starterName;
    review.hidden = true;
    instructions.hidden = false;
    status.textContent = "";
    const sample = button.closest("[data-starter]").querySelector("[data-preview-starter]");
    document.getElementById("starter-prompt-sample").href = sample?.href || "#";
    page.hidden = false;
    updateDraft();
    page.scrollIntoView({block:"start"});
    editInputs();
  });

  form.addEventListener("input", updateDraft);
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
      return;
    }
    prompt.value = compose(current.starterTemplate, values);
  }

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
  page.addEventListener("click", event => {
    const link = event.target.closest("a");
    if (link && link.id === (opener.closest("[data-starter]").querySelector("[data-preview-starter]") ? "starter-prompt-all" : "starter-prompt-sample")) {
      event.preventDefault();
      close();
    }
  });
  function close() {
    if (!current) return;
    drafts.set(current.starter, Object.fromEntries(fields.map(field => [field, form.elements[field].value])));
    page.hidden = true;
    opener?.focus();
    opener = undefined;
    current = undefined;
    prompt.value = "";
  }
})();
