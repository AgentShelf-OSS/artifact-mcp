// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
(function () {
  "use strict";
  const panel = document.getElementById("connections-workspace");
  if (!panel) return;
  const $ = id => document.getElementById(id);
  const api = "/settings/data-sources";
  const settings = $("settings-content");
  const allOrganizations = $("conn-all-organizations");
  let records = [], orgs = [], credentials = [], selected = null, sequence = 0;
  let scopeVersion = 0, registryRequest = 0, selectionRequest = 0, impactRequest = 0;
  let loading = false, stale = false, canDelete = false, bindingArtifact = null, bindingRequest = 0;
  let bindingTrigger = null;
  const bindingPicker = $("conn-binding-artifact");
  const healthLabels = { connected:"Connected", idle:"Idle", unavailable:"Unavailable", config_error:"Configuration error", disabled:"Disabled" };
  const healthState = row => row.enabled ? row.health?.state || "idle" : "disabled";
  const artifactCount = count => count + " connected " + (count === 1 ? "artifact" : "artifacts");
  const busy = new WeakMap();
  const scope = () => settings.dataset.settingsOrg;
  const inScope = row => allOrganizations.checked || row.org === scope();
  const node = (tag, text, className) => {
    const el = document.createElement(tag);
    if (text !== undefined) el.textContent = text;
    if (className) el.className = className;
    return el;
  };
  function notify(text, bad = false) {
    $(bad ? "conn-error" : "conn-status").textContent = text;
    $("conn-error").hidden = !bad;
    if (bad) $("conn-status").textContent = "";
  }
  async function request(url, method = "GET", body) {
    const options = { method, headers: { accept: "application/json" }, cache: "no-store" };
    if (method !== "GET") options.headers["x-artifact-mutation"] = "1";
    if (body !== undefined) {
      options.headers["content-type"] = "application/json";
      options.body = JSON.stringify(body);
    }
    const response = await fetch(url, options);
    const result = await response.json();
    if (!response.ok) {
      const error = new Error(result.message || result.error || "This action could not be completed.");
      error.code = result.error;
      throw error;
    }
    return result;
  }
  function markStale() {
    stale = true;
    $("conn-stale").hidden = false;
    $("conn-save").disabled = $("conn-toggle").disabled = $("conn-delete").disabled = $("conn-test").disabled = true;
  }
  async function action(button, task, trackSelection = true) {
    const scopeAtStart = scopeVersion, selectionAtStart = selectionRequest;
    const current = () => scopeAtStart === scopeVersion && (!trackSelection || selectionAtStart === selectionRequest);
    const ticket = {};
    if (button) { button.disabled = true; busy.set(button, ticket); }
    $("conn-error").hidden = true;
    try {
      await task(current);
    } catch (error) {
      if (current()) {
        if (error.code === "stale_version") markStale();
        notify(error.message || "Connection unavailable. Try again.", true);
      }
    } finally {
      if (button && busy.get(button) === ticket) {
        busy.delete(button);
        button.disabled = button.id === "conn-delete" ? !canDelete || stale
          : ["conn-save", "conn-toggle", "conn-test"].includes(button.id) && stale;
      }
    }
  }
  function field(parent, label, key, value = "", type = "text", placeholder = "") {
    const wrap = node("div", undefined, "field"), caption = node("label", label);
    const input = node(type === "textarea" ? "textarea" : "input");
    input.id = "conn-field-" + ++sequence;
    caption.htmlFor = input.id;
    input.dataset.field = key;
    if (type !== "textarea") input.type = type;
    input.value = value ?? "";
    input.placeholder = placeholder;
    input.autocomplete = "off";
    wrap.append(caption, input); parent.append(wrap);
    return input;
  }
  function choice(parent, label, key, value, options) {
    const wrap = node("div", undefined, "field"), caption = node("label", label), select = node("select");
    select.id = "conn-field-" + ++sequence; select.dataset.field = key; caption.htmlFor = select.id;
    for (const option of options) select.add(new Option(option.label ?? option, option.value ?? option));
    select.value = value; wrap.append(caption, select); parent.append(wrap); return select;
  }
  const value = (parent, key) => parent.querySelector('[data-field="' + key + '"]')?.value.trim() || "";
  function removeButton(parent, target, label = "Remove") {
    const button = node("button", label, "secondary-button conn-remove"); button.type = "button";
    button.addEventListener("click", () => target.remove()); parent.append(button); return button;
  }
  function card(parent, title, className, open = false) {
    const details = node("details", undefined, "conn-rule " + className), summary = node("summary", title);
    const body = node("div", undefined, "conn-rule-body"); details.append(summary, body); details.open = open || !selected;
    parent.append(details); return { details, summary, body };
  }
  function mapHeader(name = "", env = "") {
    const row = node("div", undefined, "conn-map-row");
    field(row, "Header name", "header", name, "text", "Authorization").required = true;
    credentialChoice(row, env);
    removeButton(row, row); $("conn-headers").append(row);
  }
  // Lists the ARTIFACT_DATA_CREDENTIAL_* names the server has. A saved name it lacks stays
  // selected and is marked, so editing an older connection never drops a reference silently.
  function credentialChoice(parent, env) {
    const missing = selected?.missing_references || [];
    const names = !env || credentials.includes(env) ? credentials : [...credentials, env];
    const select = choice(parent, "Environment variable", "env", env, names.map(name => ({
      label: !credentials.includes(name) && missing.includes(name) ? name + " (unavailable)" : name, value: name
    })));
    select.add(new Option(credentials.length ? "Choose a variable" : "No ARTIFACT_DATA_CREDENTIAL_ variables are set", ""), 0);
    select.value = env; select.required = true;
    return select;
  }
  function parameter(parent, name = "", spec = {}) {
    const row = node("div", undefined, "conn-param"), grid = node("div", undefined, "field-grid");
    field(grid, "Parameter name", "name", name).required = true;
    choice(grid, "Value type", "type", spec.type || "string", ["string", "integer", "boolean"]);
    choice(grid, "Required", "required", spec.required ? "yes" : "no", ["no", "yes"]);
    field(grid, "Minimum (integer)", "minimum", spec.minimum, "number");
    field(grid, "Maximum (integer)", "maximum", spec.maximum, "number");
    field(grid, "Maximum length (string)", "max_length", spec.max_length, "number");
    field(grid, "Allowed values (JSON array)", "enum", spec.enum == null ? "" : JSON.stringify(spec.enum), "text", '["open", "closed"]');
    field(grid, "Default value (JSON)", "default", spec.default == null ? "" : JSON.stringify(spec.default), "text", "Leave blank for no default");
    row.append(grid); removeButton(row, row, "Remove parameter"); parent.append(row);
  }
  function operation(name = "", spec = {}) {
    const { details, summary, body } = card($("conn-operations"), name || "New operation", "conn-operation", !name);
    const grid = node("div", undefined, "field-grid");
    const nameInput = field(grid, "Operation name", "name", name); nameInput.required = true;
    nameInput.addEventListener("input", () => { summary.textContent = nameInput.value || "New operation"; });
    choice(grid, "HTTP method", "method", spec.method || "GET", ["GET", "POST"]).closest(".field").classList.add("conn-http-only");
    const path = field(grid, "Request path", "path", spec.path, "text", "/api/status"); path.closest(".field").classList.add("conn-http-only");
    choice(grid, "Response format", "stream", spec.stream ? "ndjson" : "json", [
      {value:"json", label:"JSON"}, {value:"ndjson", label:"NDJSON stream"}
    ]).closest(".field").classList.add("conn-http-only");
    field(grid, "Snapshot key", "key", spec.key, "text", "Defaults to the operation name").closest(".field").classList.add("conn-push-only");
    field(grid, "Timeout (ms)", "timeout_ms", spec.timeout_ms ?? 10000, "number");
    field(grid, "Response size limit (bytes)", "max_bytes", spec.max_bytes ?? 1048576, "number");
    body.append(grid);
    const params = node("div", undefined, "conn-params conn-http-only");
    for (const [paramName, config] of Object.entries(spec.params || {})) parameter(params, paramName, config);
    body.append(params);
    const actions = node("div", undefined, "conn-rule-actions"), add = node("button", "Add parameter", "secondary-button conn-http-only");
    add.type = "button"; add.addEventListener("click", () => parameter(params)); actions.append(add);
    removeButton(actions, details, "Remove operation"); body.append(actions); kindFields();
  }
  function subscription(name = "", spec = {}) {
    const { details, summary, body } = card($("conn-subscriptions"), name || "New subscription", "conn-subscription", !name);
    const grid = node("div", undefined, "field-grid");
    const input = field(grid, "Subscription name", "name", name); input.required = true;
    input.addEventListener("input", () => { summary.textContent = input.value || "New subscription"; });
    const transport = choice(grid, "Transport", "transport", "", []);
    const path = field(grid, "Event stream path", "path", spec.path, "text", "/api/events");
    const events = field(grid, "Event names (one per line)", "events", (spec.events || []).join("\n"), "textarea", "dashboard-event");
    const op = field(grid, "Polling operation", "operation", spec.operation, "text", "status");
    const interval = field(grid, "Poll interval (ms)", "interval_ms", spec.interval_ms ?? 2000, "number");
    function visibility() {
      path.closest(".field").hidden = events.closest(".field").hidden = transport.value !== "sse";
      op.closest(".field").hidden = interval.closest(".field").hidden = transport.value !== "poll";
    }
    transport.addEventListener("change", visibility);
    options(transport, $("conn-kind").value === "http" ? ["sse", "poll"] : ["push"]);
    if (spec.transport) transport.value = spec.transport;
    visibility(); body.append(grid);
    const actions = node("div", undefined, "conn-rule-actions"); removeButton(actions, details, "Remove subscription"); body.append(actions);
  }
  function kindFields() {
    const http = $("conn-kind").value === "http";
    $("conn-url-field").hidden = $("conn-credentials").hidden = !http;
    $("conn-url").required = http;
    panel.querySelectorAll(".conn-http-only").forEach(el => { el.hidden = !http; el.querySelectorAll("input,select,textarea,button").forEach(control => { control.disabled = !http; }); });
    panel.querySelectorAll(".conn-push-only").forEach(el => { el.hidden = http; });
    for (const transport of $("conn-subscriptions").querySelectorAll('[data-field="transport"]')) {
      const previous = transport.value;
      const allowed = http ? ["sse", "poll"] : ["push"];
      if (!allowed.includes(previous)) {
        options(transport, allowed);
        transport.dispatchEvent(new Event("change"));
      }
    }
  }
  function unique(target, name, spec) {
    if (!name) throw new Error("Every operation, subscription and parameter needs a name.");
    if (Object.hasOwn(target, name)) throw new Error("Duplicate name: " + name);
    target[name] = spec;
  }
  function number(parent, key, spec) {
    const raw = value(parent, key);
    if (raw) { const parsed = Number(raw); if (!Number.isSafeInteger(parsed)) throw new Error("Use a whole number for " + key + "."); spec[key] = parsed; }
  }
  function jsonField(parent, key, spec) {
    const raw = value(parent, key);
    if (raw) { try { spec[key] = JSON.parse(raw); } catch { throw new Error("Use valid JSON for " + key + "."); } }
  }
  function definition() {
    const http = $("conn-kind").value === "http";
    const source = { id: $("conn-id").value.trim(), org: $("conn-org").value, kind: $("conn-kind").value, operations: Object.create(null), subscriptions: Object.create(null) };
    if (http) {
      source.base_url = $("conn-url").value.trim(); source.headers_env = Object.create(null);
      $("conn-headers").querySelectorAll(".conn-map-row").forEach(row => unique(source.headers_env, value(row, "header"), value(row, "env")));
    }
    $("conn-operations").querySelectorAll(".conn-operation").forEach(row => {
      const spec = {}; number(row, "timeout_ms", spec); number(row, "max_bytes", spec);
      if (http) {
        spec.method = value(row, "method");
        spec.stream = value(row, "stream") === "ndjson";
        spec.path = value(row, "path"); spec.params = Object.create(null);
        row.querySelectorAll(".conn-param").forEach(param => {
          const rule = { type: value(param, "type"), required: value(param, "required") === "yes" };
          if (rule.type === "integer") { number(param, "minimum", rule); number(param, "maximum", rule); }
          if (rule.type === "string") number(param, "max_length", rule);
          jsonField(param, "enum", rule); jsonField(param, "default", rule);
          unique(spec.params, value(param, "name"), rule);
        });
      } else if (value(row, "key")) spec.key = value(row, "key");
      unique(source.operations, value(row, "name"), spec);
    });
    $("conn-subscriptions").querySelectorAll(".conn-subscription").forEach(row => {
      const spec = { transport: value(row, "transport") };
      if (spec.transport === "sse") { spec.path = value(row, "path"); spec.events = value(row, "events").split("\n").map(v => v.trim()).filter(Boolean); }
      if (spec.transport === "poll") { spec.operation = value(row, "operation"); number(row, "interval_ms", spec); }
      unique(source.subscriptions, value(row, "name"), spec);
    });
    return source;
  }
  function options(select, names, initial) {
    select.replaceChildren(); if (initial) select.add(new Option(initial, ""));
    names.forEach(name => select.add(new Option(name, name)));
  }
  function age(raw) {
    if (!raw) return "Not observed";
    const date = Date.parse(/Z$|[+-]\d\d:\d\d$/.test(raw) ? raw : raw.replace(" ", "T") + "Z");
    if (!Number.isFinite(date)) return "Not observed";
    const seconds = Math.max(0, Math.floor((Date.now() - date) / 1000));
    return seconds < 60 ? seconds + "s ago" : seconds < 3600 ? Math.floor(seconds / 60) + "m ago" : Math.floor(seconds / 3600) + "h ago";
  }
  function health(row) {
    const container = $("conn-health"); container.replaceChildren(); container.hidden = false;
    const info = row.health || {};
    const state = healthState(row), badge = $("conn-detail-state");
    badge.hidden = false;
    badge.dataset.state = state;
    badge.textContent = healthLabels[state] || state;
    for (const [label, text] of [["Last success", age(info.last_success_at)], ["Last query", age(info.last_query_at)], ["Last event", age(info.last_event_at)], ["Retries / error", (info.retry_count || 0) + " / " + (info.error || "none")]]) {
      const cell = node("div"); cell.append(node("small", label), node("strong", text)); container.append(cell);
    }
  }
  function filteredRows() {
    const search = $("conn-search").value.trim().toLowerCase();
    const status = $("conn-status-filter").value;
    return records.filter(row => inScope(row) &&
      (status === "all" || (status === "enabled" ? row.enabled : healthState(row) === status)) &&
      [row.id, row.org, row.origin, row.definition.kind, row.definition.kind === "http" ? "HTTP API" : "Producer channel"]
        .join(" ").toLowerCase().includes(search));
  }
  function list() {
    const container = $("conn-list");
    const focused = container.contains(document.activeElement) ? document.activeElement.dataset.connectionId : null;
    container.replaceChildren();
    const rows = filteredRows();
    $("conn-result-count").textContent = rows.length + " shown";
    for (const row of rows) {
      const button = node("button", undefined, "org-list-button");
      button.type = "button";
      button.dataset.connectionId = row.id;
      button.setAttribute("aria-current", String(selected?.id === row.id));
      const identity = node("span", undefined, "conn-row-identity");
      const stamp = node("span", undefined, "settings-stamp");
      stamp.innerHTML = '<svg class="settings-icon" aria-hidden="true"><use href="#settings-icon-plug"></use></svg>';
      const label = node("span");
      label.append(node("strong", row.id), node("small", row.definition.kind === "http" ? "HTTP API" : "Producer channel"));
      identity.append(stamp, label);
      const meta = node("span", undefined, "conn-row-meta");
      meta.append(node("span", row.origin === "operator" ? "Operator · Read-only" : "Managed here"));
      const count = row.artifact_count;
      meta.append(node("small", (allOrganizations.checked ? row.org + " · " : "") + count + " connected"));
      const state = healthState(row);
      const pill = node("span", healthLabels[state] || state, "conn-pill");
      pill.dataset.state = state;
      const actionLabel = node("span", row.origin === "operator" ? "Inspect" : "Manage", "conn-row-action");
      button.append(identity, meta, pill, actionLabel);
      button.addEventListener("click", () => open(row.id, true));
      container.append(button);
      if (row.id === focused) button.focus({preventScroll:true});
    }
    if (!rows.length) container.append(node("p", "No connections match this registry view.", "directory-empty"));
  }
  async function load() {
    const ticket = ++registryRequest, version = scopeVersion;
    loading = true;
    try {
      const result = await request(api);
      if (version !== scopeVersion || ticket !== registryRequest) return false;
      records = result.connections;
      orgs = result.orgs;
      credentials = result.credential_variables || [];
      $("conn-new").disabled = orgs.length === 0;
      list();
      const current = selected && records.find(row => row.id === selected.id);
      if (selected && (!current || current.version !== selected.version)) markStale();
      if (current) {
        health(current);
        selected.artifact_count = current.artifact_count;
        $("conn-description").textContent = artifactCount(current.artifact_count);
        $("conn-save-impact").textContent = current.artifact_count ? "Saving restarts this source for " + current.artifact_count + " artifacts. Other sources continue." : "Changes take effect without restarting the application.";
      }
      return true;
    } catch (error) {
      if (version === scopeVersion && ticket === registryRequest) throw error;
      return false;
    } finally {
      if (ticket === registryRequest) loading = false;
    }
  }
  function closeBinding(restoreFocus = true) {
    ++bindingRequest;
    if ($("conn-binding-dialog").open) $("conn-binding-dialog").close();
    if (restoreFocus && bindingTrigger?.isConnected) bindingTrigger.focus();
    bindingTrigger = null;
    bindingArtifact = null;
    bindingPicker.replaceChildren();
    $("conn-binding-next").disabled = true;
    $("conn-bindings").replaceChildren();
    $("conn-binding-error").textContent = "";
    $("conn-binding-save").disabled = false;
  }
  function clearDetail(text = "") {
    ++selectionRequest;
    closeBinding(false);
    for (const id of ["conn-save", "conn-toggle", "conn-delete", "conn-test", "conn-test-operation", "conn-reload", "conn-start-binding", "conn-binding-save"]) {
      busy.delete($(id));
      $(id).disabled = id === "conn-delete";
    }
    selected = null;
    stale = canDelete = false;
    $("conn-detail").hidden = true;
    if ($("conn-detail-dialog").open) {
      $("conn-detail-dialog").close();
      panel.querySelector(".conn-detail-region").append($("conn-status"), $("conn-error"));
    }
    $("conn-artifacts").replaceChildren();
    $("conn-delete-help").textContent = "";
    $("conn-test-result").textContent = "";
    notify(text);
  }
  function fill(row) {
    selected = row; stale = false; $("conn-stale").hidden = true; $("conn-save").disabled = $("conn-toggle").disabled = false; canDelete = false; $("conn-delete").disabled = true; const source = row?.definition || { kind: "http", operations: {}, subscriptions: {}, headers_env: {} };
    $("conn-detail").hidden = false;
    $("conn-origin").textContent = row ? (row.origin === "operator" ? "Operator" : "Managed") + " · " + row.org + " · " + (source.kind === "http" ? "HTTP API" : "Producer channel") : "Managed connection";
    $("conn-title").textContent = row?.id || "New connection"; $("conn-description").textContent = row ? artifactCount(row.artifact_count) : "Save a source, then grant its operations to an artifact.";
    $("conn-id").value = source.id || ""; $("conn-id").readOnly = !!row;
    const orgOptions = source.org && !orgs.includes(source.org) ? [source.org, ...orgs] : orgs;
    options($("conn-org"), orgOptions);
    $("conn-org").value = source.org || scope() || orgs[0] || "";
    $("conn-kind").value = source.kind; $("conn-url").value = source.base_url || ""; $("conn-enabled").checked = row ? row.enabled : true;
    $("conn-config").disabled = row?.origin === "operator";
    $("conn-delete").hidden = row?.origin === "operator";
    $("conn-headers").replaceChildren(); Object.entries(source.headers_env || {}).forEach(([name, env]) => mapHeader(name, env));
    $("conn-operations").replaceChildren(); Object.entries(source.operations || {}).forEach(([name, spec]) => operation(name, spec));
    $("conn-subscriptions").replaceChildren(); Object.entries(source.subscriptions || {}).forEach(([name, spec]) => subscription(name, spec));
    $("conn-notice").hidden = true;
    const missing = row?.missing_references || [];
    if (row?.origin === "operator" || missing.length) {
      $("conn-notice").hidden = false;
      $("conn-notice").textContent = (row?.origin === "operator" ? "This connection comes from the operator file. Edit that file to change its configuration. " : "") + (missing.length ? "Provide these environment variables in deployment configuration: " + missing.join(", ") + "." : "");
    }
    $("conn-toggle").hidden = !row || row.origin === "operator"; $("conn-toggle").textContent = row?.enabled ? "Disable connection" : "Enable connection";
    $("conn-save").textContent = row ? "Save connection" : "Create connection";
    $("conn-save-impact").textContent = row?.artifact_count ? "Saving restarts this source for " + row.artifact_count + " artifacts. Other sources continue." : "Changes take effect without restarting the application.";
    $("conn-health").hidden = $("conn-detail-state").hidden = !row;
    if (row) health(row);
    $("conn-test-section").hidden = $("conn-impact-section").hidden = !row; $("conn-test-result").textContent = "";
    $("conn-delete-area").hidden = !row || row.origin === "operator";
    if (row) { options($("conn-test-operation"), Object.keys(source.operations || {})); testParameters(); }
    kindFields(); list();
    if (!$("conn-detail-dialog").open) {
      $("conn-detail").querySelector(".detail-head").after($("conn-status"), $("conn-error"));
      $("conn-detail-dialog").showModal();
    }
  }
  async function open(id, focus = false) {
    clearDetail("Loading connection…");
    const ticket = selectionRequest, version = scopeVersion;
    const current = () => ticket === selectionRequest && version === scopeVersion;
    try {
      const row = await request(api + "/" + encodeURIComponent(id));
      if (!current() || !inScope(row)) return false;
      fill(row);
      notify("");
      await impact();
      if (current() && focus) {
        const title = $("conn-title");
        title.focus({preventScroll:true});
        title.scrollIntoView({block:"start"});
      }
      return current();
    } catch (error) {
      if (current()) notify(error.message || "Connection unavailable. Try again.", true);
      return false;
    }
  }
  async function impact() {
    const row = selected;
    if (!row) return;
    const ticket = ++impactRequest;
    const result = await request(api + "/" + encodeURIComponent(row.id) + "/impact");
    if (selected !== row || ticket !== impactRequest) return;
    const container = $("conn-artifacts"); container.replaceChildren();
    for (const artifact of result.artifacts) {
      const item = node("div", undefined, "conn-artifact"), detail = node("div"), link = node("a", artifact.title || artifact.id);
      link.href = "/" + encodeURIComponent(artifact.id); link.target = "_blank"; link.rel = "noopener";
      detail.append(link);
      for (const binding of artifact.bindings) {
        const grants = ["operations", "subscriptions"].filter(key => binding[key].length)
          .map(key => key + ": " + binding[key].join(", "));
        detail.append(node("small", binding.name + (grants.length ? " · " + grants.join(" · ") : "")));
      }
      const edit = node("button", "Manage bindings", "secondary-button"); edit.type = "button";
      edit.addEventListener("click", () => action(edit, current => editBindings(artifact, current, {trigger:edit})));
      item.append(detail, edit); container.append(item);
    }
    if (!result.artifacts.length) container.append(node("p", "No artifacts use this connection."));
    canDelete = !!result.can_delete;
    $("conn-delete").disabled = !canDelete || stale || busy.has($("conn-delete"));
    $("conn-delete-help").textContent = result.can_delete ? "This connection has no artifact bindings. Deletion removes its saved configuration." : "Remove or migrate these bindings before deleting this connection.";
    return result;
  }
  function testParameters() {
    const container = $("conn-test-params"); container.replaceChildren();
    $("conn-test-result").textContent = "";
    if (!selected) return;
    $("conn-test-operation").closest(".field").hidden = selected.definition.kind === "push";
    const spec = selected.definition.operations[$("conn-test-operation").value];
    for (const [name, param] of Object.entries(spec?.params || {})) {
      const initial = param.default == null ? "" : String(param.default);
      const allowed = param.enum || (param.type === "boolean" ? [false, true] : null);
      let input;
      if (allowed) {
        input = choice(container, name, name, "", []);
        options(input, allowed.map(String), "Choose a value");
        if (param.default != null) input.selectedIndex = allowed.indexOf(param.default) + 1;
      } else {
        input = field(container, name, name, initial, param.type === "integer" ? "number" : "text", param.type);
        if (param.minimum != null) input.min = param.minimum;
        if (param.maximum != null) input.max = param.maximum;
        if (param.max_length != null) input.maxLength = param.max_length;
      }
      input.required = !!param.required;
    }
  }
  function bindingCard(name = "", binding = {}, artifactOrg) {
    const { details, summary, body } = card($("conn-bindings"), name || "New binding", "conn-binding"); details.open = true;
    details.dataset.newBinding = String(!name);
    const grid = node("div", undefined, "field-grid");
    const nameInput = field(grid, "Binding name", "name", name); nameInput.required = true;
    nameInput.addEventListener("input", () => { summary.textContent = nameInput.value || "New binding"; });
    const sources = records.filter(row => row.org === artifactOrg);
    const sourceIds = sources.map(row => row.id); if (binding.source && !sourceIds.includes(binding.source)) sourceIds.push(binding.source);
    const select = choice(grid, "Connection", "source", binding.source || sources[0]?.id, sourceIds); body.append(grid);
    const grants = node("div"); body.append(grants);
    function draw(current = {}) {
      grants.replaceChildren(); const source = sources.find(row => row.id === select.value)?.definition;
      for (const key of ["operations", "subscriptions"]) {
        const group = node("fieldset", undefined, "conn-grants"); group.dataset.grant = key;
        group.append(node("legend", key === "operations" ? "Operations" : "Subscriptions"));
        const capabilities = [...new Set([...Object.keys(source?.[key] || {}), ...(current[key] || [])])];
        if (!capabilities.length) group.append(node("small", "None configured"));
        for (const capability of capabilities) {
          const label = node("label"), check = node("input"); check.type = "checkbox"; check.value = capability; check.checked = (current[key] || []).includes(capability);
          label.append(check, document.createTextNode(capability + (Object.hasOwn(source?.[key] || {}, capability) ? "" : " (unavailable; reload before saving)"))); group.append(label);
        }
        grants.append(group);
      }
    }
    select.addEventListener("change", () => draw()); draw(binding); removeButton(body, details, "Remove binding");
    return nameInput;
  }
  async function chooseBindingArtifact(selectionCurrent) {
    const ticket = ++bindingRequest;
    const row = selected;
    const result = await request(api + "/" + encodeURIComponent(row.id) + "/binding-candidates");
    if (!selectionCurrent() || ticket !== bindingRequest) return;
    options(bindingPicker, [], "Select an artifact");
    for (const artifact of result.artifacts) {
      const option = new Option((artifact.title || artifact.id) + " · " + artifact.id, artifact.id);
      option.dataset.title = artifact.title || artifact.id;
      bindingPicker.add(option);
    }
    const hasCandidates = result.artifacts.length > 0;
    bindingPicker.disabled = !hasCandidates;
    $("conn-binding-next").disabled = true;
    $("conn-binding-title").textContent = "Choose an artifact";
    $("conn-binding-picker-status").textContent = hasCandidates
      ? "Choose an artifact in " + row.org + " to bind to " + row.id + "."
      : "This organization has no artifacts to bind.";
    $("conn-binding-picker").hidden = false;
    $("conn-binding-form").hidden = true;
    bindingTrigger = $("conn-start-binding");
    $("conn-binding-dialog").showModal();
    if (hasCandidates) bindingPicker.focus();
  }
  async function editBindings(artifact, selectionCurrent, {add = false, trigger} = {}) {
    const ticket = ++bindingRequest;
    const current = () => selectionCurrent() && ticket === bindingRequest;
    await load();
    if (!current()) return;
    const result = await request("/settings/data-bindings/" + encodeURIComponent(artifact.id));
    if (!current()) return;
    bindingArtifact = artifact;
    $("conn-binding-picker").hidden = true;
    $("conn-binding-form").hidden = false;
    $("conn-binding-title").textContent = artifact.title || artifact.id;
    $("conn-binding-error").textContent = "";
    $("conn-bindings").replaceChildren();
    Object.entries(result.bindings).forEach(([name, binding]) => bindingCard(name, binding, artifact.org));
    const input = add && bindingCard("", {source: selected.id}, artifact.org);
    if (!$("conn-binding-dialog").open) {
      bindingTrigger = trigger;
      $("conn-binding-dialog").showModal();
    }
    (input || $("conn-binding-close")).focus();
  }
  async function reviewDisable(row, current) {
    const reviewed = await impact();
    if (!current() || !reviewed || stale) return false;
    const count = reviewed.artifacts.length;
    if (!count) return true;
    const subject = count === 1 ? "1 artifact uses" : count + " artifacts use";
    const confirmed = await window.ArtifactDialogs.confirm({
      title:"Disable connection", subject:row.id, message:subject + " this connection. Other sources will continue.",
      action:"Disable connection", danger:true
    });
    return confirmed && current() && !stale;
  }
  $("conn-form").addEventListener("submit", event => {
    event.preventDefault(); action($("conn-save"), async current => {
      const row = selected;
      const body = { definition: definition(), enabled: $("conn-enabled").checked };
      if (row) body.expected_version = row.version;
      if (row?.enabled && !body.enabled && !await reviewDisable(row, current)) return;
      const saved = await request(row ? api + "/" + encodeURIComponent(row.id) : api, row ? "PATCH" : "POST", body);
      if (!current()) return;
      await load();
      if (!current()) return;
      if (inScope(saved)) {
        if (await open(saved.id, true)) notify("Connection saved.");
      } else {
        clearDetail("Connection saved. View all organizations to see it in the registry.");
      }
    });
  });
  $("conn-toggle").addEventListener("click", () => action($("conn-toggle"), async current => {
    const row = selected;
    if (!row) return;
    if (row.enabled && !await reviewDisable(row, current)) return;
    if (!current() || stale) return;
    const saved = await request(api + "/" + encodeURIComponent(row.id) + (row.enabled ? "/disable" : "/enable"), "POST", { expected_version: row.version });
    if (!current()) return;
    await load();
    if (current() && await open(saved.id, true)) notify(saved.enabled ? "Connection enabled." : "Connection disabled. Existing bindings are retained.");
  }));
  $("conn-test-form").addEventListener("submit", event => {
    event.preventDefault(); action($("conn-test"), async current => {
      if (!selected || stale) return; const body = {};
      const operation = $("conn-test-operation");
      const params = $("conn-test-params").querySelectorAll("[data-field]");
      if (selected.definition.kind === "http") {
        body.operation = $("conn-test-operation").value; body.params = Object.create(null);
        const spec = selected.definition.operations[body.operation];
        params.forEach(input => {
          if (input.tagName === "SELECT" ? input.selectedIndex < 1 : input.value === "") return;
          const type = spec.params[input.dataset.field].type;
          const param = type === "integer" ? Number(input.value) : type === "boolean" ? input.value === "true" : input.value;
          if (type === "integer" && !Number.isSafeInteger(param)) throw new Error("Use a whole number for " + input.dataset.field + ".");
          body.params[input.dataset.field] = param;
        });
      }
      operation.disabled = true;
      params.forEach(input => { input.disabled = true; });
      $("conn-test-result").textContent = "Running check…";
      try {
        const result = await request(api + "/" + encodeURIComponent(selected.id) + "/test", "POST", body);
        if (!current()) return;
        $("conn-test-result").textContent = (result.ok ? "Check passed" : "Check failed: " + (result.error || "unavailable")) + " · " + result.elapsed_ms + " ms" + (result.summary?.bytes != null ? " · " + result.summary.bytes + " bytes · " + result.summary.response_type : "");
        await load();
      } catch (error) {
        if (current() && $("conn-test-result").textContent === "Running check…") $("conn-test-result").textContent = "";
        throw error;
      } finally {
        if (current()) operation.disabled = false;
        params.forEach(input => { input.disabled = false; });
      }
    });
  });
  $("conn-delete").addEventListener("click", () => action($("conn-delete"), async current => {
    const row = selected;
    if (!row || !(await impact())?.can_delete || !current() || stale) return;
    if (!await window.ArtifactDialogs.confirm({title:"Delete saved connection",subject:row.id,message:"No artifacts are bound to this connection. Its saved definition will be removed.",action:"Delete connection",danger:true}) || !current() || stale) return;
    await request(api + "/" + encodeURIComponent(row.id), "DELETE", { expected_version: row.version });
    if (!current()) return;
    await load();
    if (!current()) return;
    clearDetail();
    list();
    notify("Connection deleted.");
    $("conn-new").focus();
  }));
  $("conn-binding-form").addEventListener("submit", async event => {
    event.preventDefault();
    const button = $("conn-binding-save"), artifact = bindingArtifact;
    const ticket = bindingRequest, selectionTicket = selectionRequest;
    const current = () => bindingRequest === ticket && bindingArtifact === artifact;
    const sameSource = () => selectionRequest === selectionTicket;
    if (!artifact) return;
    button.disabled = true;
    try {
      const bindings = Object.create(null);
      $("conn-bindings").querySelectorAll(".conn-binding").forEach(row => {
        const spec = { source: value(row, "source"), operations: [], subscriptions: [] };
        for (const key of ["operations", "subscriptions"]) spec[key] = [...row.querySelectorAll('[data-grant="' + key + '"] input:checked')].map(input => input.value);
        if (row.dataset.newBinding === "true" && !spec.operations.length && !spec.subscriptions.length) {
          throw new Error("Grant at least one operation or subscription for each new binding.");
        }
        unique(bindings, value(row, "name"), spec);
      });
      await request("/settings/data-bindings/" + encodeURIComponent(artifact.id), "PUT", { bindings });
      if (!current()) return;
      closeBinding();
      await load();
      if (!sameSource()) return;
      await impact();
      if (sameSource()) notify("Artifact bindings saved.");
    } catch (error) {
      if (current()) $("conn-binding-error").textContent = error.message;
      else if (sameSource() && !$("conn-binding-dialog").open) notify(error.message, true);
    } finally {
      if (current()) button.disabled = false;
    }
  });
  $("conn-binding-close").addEventListener("click", () => closeBinding());
  $("conn-binding-dialog").addEventListener("cancel", event => {
    event.preventDefault();
    closeBinding();
  });
  $("conn-start-binding").addEventListener("click", () => action($("conn-start-binding"), chooseBindingArtifact));
  bindingPicker.addEventListener("change", () => { $("conn-binding-next").disabled = !bindingPicker.value; });
  $("conn-binding-next").addEventListener("click", async () => {
    const ticket = selectionRequest, row = selected;
    const current = () => selectionRequest === ticket && $("conn-binding-dialog").open;
    const candidate = bindingPicker.selectedOptions[0];
    if (!row || !candidate?.value) return;
    const button = $("conn-binding-next");
    bindingPicker.disabled = button.disabled = true;
    $("conn-binding-error").textContent = "";
    try {
      await editBindings({id: candidate.value, title: candidate.dataset.title, org: row.org}, current, {add:true});
    } catch (error) {
      if (current()) $("conn-binding-error").textContent = error.message;
    } finally {
      if (current() && !$("conn-binding-picker").hidden) bindingPicker.disabled = button.disabled = false;
    }
  });
  $("conn-add-binding").addEventListener("click", () => bindingCard("", {source:selected.id}, bindingArtifact.org).focus());
  $("conn-add-header").addEventListener("click", () => mapHeader());
  $("conn-add-operation").addEventListener("click", () => operation());
  $("conn-add-subscription").addEventListener("click", () => subscription());
  $("conn-kind").addEventListener("change", kindFields);
  $("conn-test-operation").addEventListener("change", testParameters);
  $("conn-new").addEventListener("click", () => {
    clearDetail();
    fill(null);
    $("conn-id").focus();
  });
  $("conn-reload").addEventListener("click", () => selected && open(selected.id, true));
  $("conn-detail-close").addEventListener("click", () => {
    const id = selected?.id;
    clearDetail();
    list();
    const row = id && $("conn-list").querySelector('[data-connection-id="' + CSS.escape(id) + '"]');
    (row || $("conn-new")).focus();
  });
  $("conn-detail-dialog").addEventListener("cancel", event => {
    event.preventDefault();
    $("conn-detail-close").click();
  });
  $("conn-search").addEventListener("input", list);
  $("conn-status-filter").addEventListener("change", list);
  allOrganizations.addEventListener("change", () => {
    if (selected && !inScope(selected)) clearDetail();
    list();
  });
  $("conn-refresh").addEventListener("click", () => action($("conn-refresh"), async current => {
    const ticket = selectionRequest;
    if (!await load() || !current()) return;
    if (selected && selectionRequest === ticket) await impact();
    if (current() && selectionRequest === ticket) notify("Connection health refreshed.");
  }, false));
  function switchContext() {
    ++scopeVersion;
    records = [];
    orgs = [];
    credentials = [];
    allOrganizations.checked = false;
    $("conn-search").value = "";
    $("conn-status-filter").value = "all";
    $("conn-new").disabled = true;
    $("conn-result-count").textContent = "";
    clearDetail();
    $("conn-list").replaceChildren(node("p", "Loading connections…", "directory-empty"));
    if (panel.hidden) return;
    action(null, load, false);
  }
  settings.addEventListener("settings-context-change", switchContext);
  switchContext();
  const timer = setInterval(() => {
    if (!panel.hidden && !loading && document.visibilityState === "visible") action(null, load, false);
  }, 15000);
  window.addEventListener("pagehide", () => clearInterval(timer), { once: true });
})();
