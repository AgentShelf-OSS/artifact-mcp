(function () {
  "use strict";

  const dialog = document.getElementById("starter-prompt");
  const form = document.getElementById("starter-prompt-form");
  const review = document.getElementById("starter-prompt-review");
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
    form.hidden = false;
    review.hidden = true;
    document.getElementById("starter-prompt-title").textContent = `Use ${current.starterName}`;
    form.elements.topic.focus();
  }

  document.addEventListener("click", event => {
    const button = event.target.closest("[data-use-starter]");
    if (!button || dialog.open) return;
    current = button.closest("[data-starter]").dataset;
    opener = button;
    const draft = drafts.get(current.starter);
    for (const field of fields) {
      form.elements[field].value = draft?.[field] || "";
      form.elements[field].setCustomValidity("");
    }
    document.getElementById("starter-prompt-summary").textContent = current.starterSummary;
    dialog.showModal();
    editInputs();
  });

  form.elements.topic.addEventListener("input", () => form.elements.topic.setCustomValidity(""));
  document.getElementById("starter-example").addEventListener("click", () => {
    for (const [field, property] of [["topic", "exampleTopic"], ["audience", "exampleAudience"], ["sources", "exampleSources"]]) {
      form.elements[field].value = current[property] || "";
    }
    form.elements.topic.setCustomValidity("");
    form.elements.topic.focus();
  });

  form.addEventListener("submit", event => {
    event.preventDefault();
    const values = Object.fromEntries(fields.map(field => [field, form.elements[field].value.trim()]));
    if (!values.topic) {
      form.elements.topic.setCustomValidity("Enter a topic to build.");
      form.elements.topic.reportValidity();
      return;
    }
    drafts.set(current.starter, values);
    prompt.value = compose(current.starterTemplate, values);
    form.hidden = true;
    review.hidden = false;
    status.textContent = "";
    document.getElementById("starter-prompt-title").textContent = "Your starter prompt";
    prompt.focus();
  });

  document.getElementById("starter-edit-inputs").addEventListener("click", editInputs);
  document.getElementById("starter-copy-prompt").addEventListener("click", async () => {
    const value = prompt.value;
    const started = current;
    try {
      await navigator.clipboard.writeText(value);
      if (dialog.open && current === started && !review.hidden) status.textContent = "Prompt copied.";
    } catch (_) {
      if (!dialog.open || current !== started || review.hidden) return;
      prompt.focus();
      prompt.select();
      status.textContent = "Prompt selected. Use your device’s Copy command.";
    }
  });

  document.getElementById("starter-prompt-close").addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => {
    if (!current) return;
    drafts.set(current.starter, Object.fromEntries(fields.map(field => [field, form.elements[field].value])));
    opener?.focus();
    opener = undefined;
    current = undefined;
    prompt.value = "";
  });
})();
