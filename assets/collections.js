(function () {
  "use strict";

  var surface = document.getElementById("collection-surface");
  if (!surface) return;
  var statusLine = surface.querySelector(".collection-status");
  var rail = document.getElementById("workspace-folders");
  var railRows = rail.querySelector("#collection-rail-rows");
  var railCreate = rail.querySelector("#collection-rail-create");
  var titleEdit = document.getElementById("collection-title-edit");
  var config = document.getElementById("collection-config");
  var configData = config && config.dataset ? config.dataset : {};
  var viewerOrg = configData.viewerOrg || "";
  var viewerEmail = configData.viewerEmail || "";
  var isAdmin = configData.viewerAdmin === "1";
  var defaultOrg = isAdmin ? "all" : viewerOrg;
  var state = { collections: [], uncollectedCount: 0, preferences: {}, org: defaultOrg, selected: null };
  var view = "all";
  var projectionReady = false;
  var projectionFailed = false;
  var railMarkup = "";
  var collectionStatus = new URL(location.href).searchParams.get("collectionStatus") || "all";
  var suppressPreviewFocus = false;
  var saveTimer = 0;
  var reelId = null;
  var dismissedPreviewId = null;
  var reelPinned = false;
  var dragId = null;
  var artifactDragging = false;
  var requestSequence = 0;
  var reelPage = 0;
  var reelFace = null;
  var selectedArtifacts = new Set();
  var ribbonPages = {};
  var savedPreferences = null;
  var presentationBeforeSave;
  var presentationFailureUrl;
  var preferenceVersion = 0;
  var canonicalCardIndex = null;
  var canonicalCardIndexKey = "";
  var membershipNamesByArtifact = new Map();
  var canonicalEnhancementSignatures = new WeakMap();
  var membershipRevision = 0;
  var lastCanonicalEnhancementRevision = -1;
  var lastCanonicalEnhancementCount = -1;
  var collectionPerformance = { renders: 0, canonicalIndexBuilds: 0, canonicalLookups: 0, canonicalEnhancements: 0, canonicalEnhancementWrites: 0, selectionWrites: 0 };

  function escapeHtml(value) {
    return String(value == null ? "" : value).replace(/[&<>"']/g, function (char) {
      return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[char];
    });
  }
  function json(value) { try { return JSON.parse(value || "{}"); } catch (_error) { return {}; } }
  function icon(name) {
    var paths = {
      folder: '<path d="M3 7V5h6l2 2h10v13H3Z"/>',
      plus: '<path d="M12 5v14M5 12h14"/>',
      grip: '<circle cx="8" cy="5" r="1"/><circle cx="16" cy="5" r="1"/><circle cx="8" cy="12" r="1"/><circle cx="16" cy="12" r="1"/><circle cx="8" cy="19" r="1"/><circle cx="16" cy="19" r="1"/>',
      up: '<path d="m6 14 6-6 6 6"/>', down: '<path d="m6 10 6 6 6-6"/>', close: '<path d="m6 6 12 12M18 6 6 18"/>'
    };
    return '<svg class="icon" viewBox="0 0 24 24" aria-hidden="true">' + (paths[name] || "") + "</svg>";
  }
  function status(message, kind) {
    if(message && window.ArtifactPortal?.toast)window.ArtifactPortal.toast(message);
    statusLine.textContent = message || "";
    statusLine.dataset.kind = kind || "";
  }
  // A failed request reports in its dialog while it is open, and in
  // the status line once it is closed, so the error is not lost.
  function dialogError(dialog, message) {
    if (dialog.open) dialog.querySelector(".category-error").textContent = message;
    else status(message, "error");
  }
  function renderSurface(markup) {
    while (statusLine.nextSibling) statusLine.nextSibling.remove();
    surface.insertAdjacentHTML("beforeend", markup);
  }
  function showCollectionDialog(dialog, restoreFocus, onClose) {
    dialog.setAttribute("aria-label", dialog.querySelector("h2").textContent);
    dialog.querySelectorAll("[data-dialog-close]").forEach(function (button) {
      button.addEventListener("click", function () { dialog.close("cancel"); });
    });
    dialog.addEventListener("close", function () {
      dialog.remove();
      if (onClose) onClose(dialog.returnValue);
      var target = typeof restoreFocus === "function" ? restoreFocus(dialog.returnValue) : restoreFocus;
      if (target?.isConnected) target.focus();
    });
    document.body.appendChild(dialog);
    dialog.showModal();
  }
  function endpoint(path, options) {
    var opts = Object.assign({}, options || {});
    var match = path.match(/^\/collections\/([^/?]+)(?:\/memberships)?(?:\?|$)/);
    if (match && opts.method) {
      var row = state.collections.find(function (item) { return item.id === decodeURIComponent(match[1]); });
      if (row) {
        if (opts.method === "PATCH") { var payload = JSON.parse(opts.body || "{}"); payload.org = row.org; opts.body = JSON.stringify(payload); }
        else { path += (path.indexOf("?") < 0 ? "?" : "&") + "org=" + encodeURIComponent(row.org); }
      }
    }
    var headers = Object.assign({ accept: "application/json", "x-artifact-mutation": "1" }, opts.headers || {});
    if (opts.body && !headers["content-type"]) headers["content-type"] = "application/json";
    return fetch(path, Object.assign({}, opts, { headers: headers })).then(function (response) {
      return response.json().catch(function () { return {}; }).then(function (body) {
        if (!response.ok) throw new Error(body.message || "Collection request failed");
        return body;
      });
    });
  }
  function projectionUrl() {
    var org = state.org || defaultOrg;
    return "/collections?org=" + encodeURIComponent(org || "all") + "&include=projection";
  }
  function normalizeCollection(row) {
    var collection = Object.assign({}, row || {});
    collection.id = String(collection.id || "");
    collection.name = String(collection.name || "Untitled folder");
    collection.org = String(collection.org || viewerOrg);
    collection.artifactIds = Array.isArray(collection.artifactIds) ? collection.artifactIds.map(String) : [];
    collection.previewArtifacts = Array.isArray(collection.previewArtifacts) ? collection.previewArtifacts : [];
    collection.artifactCount = Number(collection.artifactCount == null ? collection.artifactIds.length : collection.artifactCount) || 0;
    collection.color = collection.color || "#e4d3b4";
    return collection;
  }
  function normalizeProjection(body, preferencesCurrent) {
    var rows = Array.isArray(body.collections) ? body.collections : [];
    setCollectionRows(rows.map(normalizeCollection), Number(body.uncollectedCount || 0));
    var firstPreferences = !savedPreferences;
    if (firstPreferences || preferencesCurrent) {
      savedPreferences = JSON.parse(JSON.stringify(body.preferences || state.preferences));
      // A choice made before the first answer waits here, on top of the stored preferences.
      state.preferences = Object.assign({}, savedPreferences, firstPreferences && state.preferences);
    }
    var scope = preferenceOrg();
    ["collectionOrderByOrg", "collapsedCollectionIdsByOrg"].forEach(function (key) {
      var values = state.preferences[key] || {};
      if (values[""] && !values[scope]) values[scope] = values[""];
      delete values[""];
      state.preferences[key] = values;
    });
    if (firstPreferences && preferenceVersion && !saveTimer) savePreferences({});
  }
  function setCollectionRows(rows, uncollectedCount) {
    state.collections = rows;
    state.uncollectedCount = uncollectedCount;
    membershipRevision += 1;
    membershipNamesByArtifact = new Map();
    state.collections.forEach(function (collection) {
      collection.artifactIds.forEach(function (artifactId) {
        var names = membershipNamesByArtifact.get(artifactId) || [];
        names.push(collection.name);
        membershipNamesByArtifact.set(artifactId, names);
      });
    });
  }
  function preferenceOrg() {
    return isAdmin ? (state.org || "all") : viewerOrg;
  }
  function artifactById(id) {
    var wanted = String(id);
    var all = [];
    state.collections.forEach(function (collection) { all = all.concat(collection.previewArtifacts || []); });
    return all.find(function (artifact) { return String(artifact.id) === wanted; }) || null;
  }
  function canonicalCards() {
    var grid = document.getElementById("artifact-grid");
    var children = grid ? grid.children : [];
    var library = window.ArtifactPortal && window.ArtifactPortal.getLibraryState ? window.ArtifactPortal.getLibraryState() : {};
    var key = (library.sort || "recent") + ":" + children.length + ":" + (children[0] ? children[0].dataset.id : "") + ":" + (children[children.length - 1] ? children[children.length - 1].dataset.id : "");
    if (canonicalCardIndex && canonicalCardIndexKey === key) return canonicalCardIndex;
    canonicalCardIndexKey = key;
    collectionPerformance.canonicalIndexBuilds += 1;
    var cards = Array.prototype.slice.call(document.querySelectorAll("#artifact-grid .card"));
    canonicalCardIndex = {
      byId: new Map(cards.map(function (card) { return [card.dataset.id, card]; })),
      order: new Map(cards.map(function (card, index) { return [card.dataset.id, index]; }))
    };
    return canonicalCardIndex;
  }
  function collectionArtifacts(collection) {
    var previews = collection.previewArtifacts || [];
    var byId = new Map(previews.map(function (artifact) { return [String(artifact.id), artifact]; }));
    var index = canonicalCards();
    return (collection.artifactIds || []).filter(function (id) {
      collectionPerformance.canonicalLookups += 1;
      var visible = index.byId.get(String(id));
      return !visible || !visible.hidden;
    }).sort(function (a, b) {
      return (index.order.get(a) || 0) - (index.order.get(b) || 0);
    }).map(function (id) {
      var known = byId.get(String(id));
      collectionPerformance.canonicalLookups += 1;
      var canonical = index.byId.get(String(id));
      if (known) {
        if (canonical) return Object.assign({}, known, { title: (canonical.querySelector(".card-title") || {}).textContent || known.title, org: canonical.dataset.org || known.org, category: canonical.dataset.category || known.category, description: (canonical.querySelector(".desc") || {}).textContent || known.description, favorite: canonical.dataset.fav === "1", hidden: canonical.dataset.hidden === "1" });
        return known;
      }
      if (canonical) return { id: id, title: (canonical.querySelector(".card-title") || {}).textContent || "Artifact", org: canonical.dataset.org, category: canonical.dataset.category, description: (canonical.querySelector(".desc") || {}).textContent || "", thumbnailSrc: (canonical.querySelector(".pv") || {}).src || "", favorite: canonical.dataset.fav === "1", hidden: canonical.dataset.hidden === "1", showDelete: !!canonical.querySelector(".card-menu[data-can-manage]") };
      var knownArtifact = artifactById(id);
      return knownArtifact || { id: id, title: "Artifact " + id };
    });
  }
  function previewImage(artifact) {
    var src = artifact && (artifact.thumbnailSrc || artifact.thumbnail_src || artifact.thumbnail || artifact.preview);
    return src ? '<img src="' + escapeHtml(src) + '" alt="" loading="lazy" decoding="async">' : '<span class="collection-peek-empty">Preview unavailable</span>';
  }
  function artifactData(artifact) {
    var data = Object.assign({}, artifact || {});
    data.id = String(data.id || "");
    data.org = data.org || viewerOrg;
    data.category = data.category || "";
    data.title = data.title || "Artifact";
    data.categoryOptions = Array.isArray(data.categoryOptions) ? data.categoryOptions : [];
    data.orgOptions = Array.isArray(data.orgOptions) ? data.orgOptions : [];
    return data;
  }
  document.addEventListener("artifact-menu:organize", function (event) {
    openFolderPopover(event.target);
  });
  function folderPopoverContext(trigger) {
    var card = trigger.closest(".card");
    var ribbon = card.closest("[data-ribbon-id]");
    return {
      artifactId: card.dataset.id,
      menu: trigger.closest(".card-menu"),
      selector: (card.closest(".collection-reel") ? ".collection-reel " : ribbon ? '[data-ribbon-id="' + CSS.escape(ribbon.dataset.ribbonId) + '"] ' : "#artifact-grid ") + '.card[data-id="' + CSS.escape(card.dataset.id) + '"]'
    };
  }
  function restoreFolderPopover(context, folderId) {
    if (context.menu.hidden) return;
    var card = document.querySelector(context.selector);
    if (!card) return;
    var menu = card.querySelector(".card-menu");
    if (menu.hidden) card.querySelector('[data-action="more"]').click();
    if (menu.querySelector(".menu-organize-panel").hidden) menu.querySelector(".menu-organize").click();
    else if (menu.querySelector(".collection-folder-field").hidden) return;
    else openFolderPopover(menu);
    var focus = folderId ? menu.querySelector('[data-collection-folder-option="' + CSS.escape(folderId) + '"]') : menu.querySelector("[data-picker-new]");
    if (focus) focus.focus({ preventScroll: true });
  }
  function openFolderPopover(menu) {
    var panel = menu.querySelector("[data-collection-folder-panel]");
    var context = folderPopoverContext(menu);
    var artifactOrg = menu.closest(".card").dataset.org;
    var folders = state.collections.filter(function (row) { return row.org === artifactOrg; });
    panel.innerHTML = '<div class="picker-list">' + folders.map(function (row) {
      return '<label class="picker-row"><input type="checkbox" data-collection-folder-option="' + escapeHtml(row.id) + '"' + (row.artifactIds.indexOf(context.artifactId) >= 0 ? ' checked' : '') + (row.editable ? '' : ' disabled') + '><span>' + escapeHtml(row.name) + '</span></label>';
    }).join('') + (folders.length ? '' : '<p class="collection-folder-empty">No folders in this organization yet.</p>') + '</div><p class="category-error" role="status" aria-live="polite"></p>';
    panel.querySelectorAll("[data-collection-folder-option]").forEach(function (input) {
      input.addEventListener("change", function () {
        var checked = input.checked;
        input.disabled = true;
        panel.querySelector(".category-error").textContent = "";
        endpoint("/collections/" + encodeURIComponent(input.dataset.collectionFolderOption) + "/memberships", { method: checked ? "POST" : "DELETE", body: JSON.stringify({ artifactIds: [context.artifactId] }) }).then(function () {
          return refresh();
        }).then(function () { restoreFolderPopover(context, input.dataset.collectionFolderOption); }).catch(function (error) {
          input.checked = !checked;
          input.disabled = false;
          panel.querySelector(".category-error").textContent = error.message;
        });
      });
    });
    menu.querySelector("[data-picker-new]").onclick = function (event) {
      createCollection([context.artifactId], event.currentTarget, function () { restoreFolderPopover(context); });
    };
  }
  function cardMarkup(raw, compact) {
    var a = artifactData(raw);
    var canonical = canonicalCards().byId.get(a.id);
    if (canonical) {
      var clone = canonical.cloneNode(true);
      clone.hidden = false;
      clone.classList.add("collection-artifact-card");
      clone.querySelectorAll("[id]").forEach(function (node) { node.removeAttribute("id"); });
      var canonicalMenu = clone.querySelector(".card-menu");
      if (canonicalMenu) {
        // A clone gets its own controls and folder state on first open.
        canonicalMenu.removeAttribute("open");
        canonicalMenu.replaceChildren();
        canonicalMenu.hidden = true;
        clone.classList.remove("menu-open");
        var more = clone.querySelector('[data-action="more"]');
        more.removeAttribute("aria-controls");
        more.setAttribute("aria-expanded", "false");
      }
      if (!clone.querySelector("[data-collection-select]")) {
        var select = document.createElement("input"); select.type = "checkbox"; select.dataset.collectionSelect = a.id; select.className = "collection-artifact-select"; select.setAttribute("aria-label", "Select " + a.title); var preview = clone.querySelector(".preview"); if (preview) preview.prepend(select);
      }
      clone.draggable = true; clone.dataset.collectionArtifact = a.id;
      return clone.outerHTML;
    }
    var src = a.thumbnailSrc || a.thumbnail_src || a.thumbnail || "";
    var actions = '<div class="actions collection-actions">' +
      '<button class="act save" data-action="favorite" type="button" aria-label="Save ' + escapeHtml(a.title) + '">Save</button>' +
      '<button class="act share" data-action="share" type="button" aria-label="Share ' + escapeHtml(a.title) + '">Share</button>' +
      '<button class="act icon-act more" data-action="more" type="button" aria-label="More actions for ' + escapeHtml(a.title) + '" aria-expanded="false">…</button>' +
      '<dialog class="card-menu vaction-dialog" data-ui="card-menu" aria-label="More actions for ' + escapeHtml(a.title) + '"' + (a.showDelete ? ' data-can-manage' : '') + ' hidden></dialog></div>';
    return '<article class="card collection-artifact-card" draggable="true" data-collection-artifact="' + escapeHtml(a.id) + '" data-id="' + escapeHtml(a.id) + '" data-org="' + escapeHtml(a.org) + '" data-category="' + escapeHtml(a.category) + '" data-fav="' + (a.favorite ? "1" : "0") + '" data-hidden="' + (a.hidden ? "1" : "0") + '" data-needs-review="' + (a.needsReview ? "1" : "0") + '" data-q="' + escapeHtml([a.title, a.org, a.category, a.description].join(" ").toLowerCase()) + '">' +
      '<div class="collection-artifact-preview"><input type="checkbox" class="collection-artifact-select" data-collection-select="' + escapeHtml(a.id) + '" aria-label="Select ' + escapeHtml(a.title) + '">' + (src ? '<img src="' + escapeHtml(src) + '" alt="" loading="lazy" decoding="async">' : '<span class="collection-peek-empty">Preview unavailable</span>') + '<a href="/' + encodeURIComponent(a.id) + '" aria-label="Open ' + escapeHtml(a.title) + '"></a><span class="format-badge ' + (a.isBundle || a.format === "bundle" ? "bundle" : "single") + '">' + (a.isBundle || a.format === "bundle" ? "Bundle" : "HTML") + '</span></div>' +
      '<div class="collection-artifact-copy"><h3 class="collection-artifact-title card-title"><a href="/' + encodeURIComponent(a.id) + '">' + escapeHtml(a.title) + '</a></h3><small class="collection-artifact-sub"><span class="org-dot"></span> ' + escapeHtml(a.org) + (a.category ? " · " + escapeHtml(a.category) : "") + '</small><a class="card-history" href="/' + encodeURIComponent(a.id) + '?panel=history" aria-label="Version history for ' + escapeHtml(a.title) + '">History</a></div>' + actions + '</article>';
  }
  function previewRows(collection, limit) {
    var rows = collectionArtifacts(collection);
    if (collection.coverArtifactId) rows.sort(function(a,b){return Number(b.id === collection.coverArtifactId) - Number(a.id === collection.coverArtifactId);});
    return rows.slice(0, limit || 3).map(artifactData);
  }
  function collectionCountLabel(collection) {
    var visible = collectionArtifacts(collection).length;
    return visible !== collection.artifactCount ? visible + " of " + collection.artifactCount + " match" : visible + (visible === 1 ? " artifact" : " artifacts");
  }
  function faceMarkup(collection) {
    var previews = previewRows(collection, 3).map(function (artifact) { return '<span class="collection-peek">' + previewImage(artifact) + '</span>'; }).join("");
    return '<article class="collection-face" data-match="' + (collection.artifactCount > 0 && collectionArtifacts(collection).length === 0 ? "0" : "1") + '" data-collection-id="' + escapeHtml(collection.id) + '" style="--collection-color:' + escapeHtml(collection.color) + '">' +
      '<div class="collection-face-preview">' + previews + '</div>' +
      '<div class="collection-face-head"><button type="button" data-collection-peek="' + escapeHtml(collection.id) + '" aria-expanded="' + (reelId === collection.id) + '" aria-label="Preview ' + escapeHtml(collection.name) + '"><strong class="collection-face-title">' + escapeHtml(collection.name) + '</strong><span class="collection-face-meta"><span>' + escapeHtml(collectionCountLabel(collection)) + '</span><span aria-hidden="true">·</span><span class="org">' + escapeHtml(collection.org) + '</span></span></button></div></article>';
  }
  function reelPageSize() { return matchMedia("(max-width:760px)").matches ? 1 : 3; }
  function renderReel() {
    var rows = state.collections;
    var current = rows.find(function (row) { return row.id === reelId; });
    var currentArtifacts = current ? collectionArtifacts(current) : [];
    var pageCount = Math.ceil(currentArtifacts.length / reelPageSize());
    if (current && reelPage > Math.max(0, pageCount - 1)) reelPage = 0;
    var reelItems = currentArtifacts.slice(reelPage * reelPageSize(), (reelPage + 1) * reelPageSize());
    var shelf = '<header class="collection-shelf-heading"><h2>Your folders</h2><div class="collection-shelf-tools"><p>Hover to preview. Click to pin. Drag artifacts into folders.</p><button type="button" class="shelf-arrow" data-shelf-scroll="-1" aria-label="Previous folders">‹</button><button type="button" class="shelf-arrow" data-shelf-scroll="1" aria-label="Next folders">›</button></div></header>' +
      '<div class="collection-shelf-nav"><div class="collection-grid">' + rows.map(faceMarkup).join("") + '</div></div>';
    if (!current) return shelf + '<section class="collection-reel" hidden></section>';
    var empty = '<div class="collection-empty">' + (current.artifactCount ? 'No artifacts match the current filters.' : 'This folder is ready for its first artifact.') + '</div>';
    var paging = '<div class="collection-reel-paging"><button class="pager" type="button" data-reel-prev aria-label="Previous reel page"' + (reelPage ? '' : ' disabled') + '>‹</button><small>' + (currentArtifacts.length ? (reelPage + 1) + ' / ' + pageCount : '0 / 0') + '</small><button class="pager" type="button" data-reel-next aria-label="Next reel page"' + (reelPage + 1 < pageCount ? '' : ' disabled') + '>›</button></div>';
    var tools = '<button type="button" data-collection-open="' + escapeHtml(current.id) + '">Open folder ↗</button>' +
      '<button type="button" data-reel-pin aria-label="' + (reelPinned ? 'Unpin' : 'Pin') + ' preview reel">' + (reelPinned ? 'Unpin' : 'Pin open') + '</button>' + paging + organizeButton(current) +
      (current.editable ? '<button type="button" data-collection-edit="' + escapeHtml(current.id) + '" aria-label="Edit folder">Edit</button>' : '') +
      '<button class="pager" type="button" data-reel-close aria-label="Close preview reel">' + icon('close') + '</button>';
    return shelf + '<section class="collection-reel" aria-label="Preview reel for ' + escapeHtml(current.name) + '" data-set-folder="' + escapeHtml(current.id) + '"><header class="collection-reel-head"><strong class="collection-reel-title"><span>' + (reelPinned ? 'Pinned open' : 'Peeking at') + ' / </span>' + escapeHtml(current.name) + '</strong><div class="collection-reel-tools">' + tools + '</div></header>' + folderDescription(current) + '<div class="collection-reel-track">' + reelItems.map(function (artifact) { return '<div class="collection-reel-card">' + cardMarkup(artifact, true) + '</div>'; }).join('') + (currentArtifacts.length ? '' : empty) + '</div></section>';
  }
  function renderSheets() {
    return '<header class="collection-shelf-heading"><h2>Your folders</h2></header><div class="collection-sheet">' + state.collections.map(function (collection) {
      var allRows = collectionArtifacts(collection).map(artifactData); var rows = previewRows(collection, 4); var count = allRows.length === 1 ? "1" : allRows.length === 2 ? "2" : allRows.length === 3 ? "3" : "more";
      return '<article class="collection-sheet-card" data-match="' + (collection.artifactCount > 0 && allRows.length === 0 ? "0" : "1") + '" data-collection-id="' + escapeHtml(collection.id) + '" style="--collection-color:' + escapeHtml(collection.color) + '"><div class="collection-sheet-cover" data-count="' + count + '">' + rows.map(function (a) { return '<span class="sheet-shot">' + previewImage(a) + '</span>'; }).join("") + (rows.length ? "" : '<span class="collection-peek-empty">'+(collection.artifactCount?"No matching artifacts":"Empty folder")+'</span>') + '</div><div class="collection-sheet-body"><h3>' + escapeHtml(collection.name) + '</h3><p>' + escapeHtml(collectionCountLabel(collection)) + ' · ' + escapeHtml(collection.org) + '</p>' + folderDescription(collection) + '<div class="collection-face-actions"><button type="button" data-collection-open="' + escapeHtml(collection.id) + '">Open folder</button>' + organizeButton(collection) + (collection.editable ? '<button type="button" data-collection-edit="'+escapeHtml(collection.id)+'" aria-label="Edit '+escapeHtml(collection.name)+'">Edit</button>' : '') + '</div></div></article>';
    }).join("") + '</div>';
  }
  function orderedCollections() {
    var order = (state.preferences.collectionOrderByOrg || {})[preferenceOrg()] || [];
    return order.map(function (id) { return state.collections.find(function (row) { return row.id === id; }); }).filter(Boolean).concat(state.collections.filter(function (row) { return order.indexOf(row.id) < 0; }));
  }
  function renderRibbons() {
    var collapsed = ((state.preferences.collapsedCollectionIdsByOrg || {})[preferenceOrg()] || []).map(String);
    return '<div class="collection-ribbons">' + orderedCollections().map(function (collection, index) {
      var isCollapsed = collapsed.indexOf(collection.id) >= 0; var rows = collectionArtifacts(collection).map(artifactData);
      var pageSize=reelPageSize(),page=Math.min(ribbonPages[collection.id]||0,Math.max(0,Math.ceil(rows.length/pageSize)-1));ribbonPages[collection.id]=page;
      var pageRows=rows.slice(page*pageSize,(page+1)*pageSize);
      var body = isCollapsed ? '<div class="collection-ribbon-fan" aria-label="Preview fan">' + rows.slice(0, 3).map(function (a, i) { return '<span style="--i:' + i + '">' + previewImage(a) + '</span>'; }).join("") + '</div>' : '<div class="collection-ribbon-cards">' + pageRows.map(function (a) { return '<div class="collection-ribbon-card">' + cardMarkup(a, true) + '</div>'; }).join("") + (rows.length ? "" : '<div class="collection-empty">'+(collection.artifactCount?"No matching artifacts":"Empty folder")+'</div>') + '</div>';
      return '<article class="collection-ribbon ' + (isCollapsed ? "is-collapsed" : "") + '" draggable="true" data-match="' + (collection.artifactCount > 0 && rows.length === 0 ? "0" : "1") + '" data-set-folder="' + escapeHtml(collection.id) + '" data-collection-id="' + escapeHtml(collection.id) + '" data-ribbon-id="' + escapeHtml(collection.id) + '" style="--collection-color:' + escapeHtml(collection.color) + '"><header class="collection-ribbon-head"><button class="collection-ribbon-grip" type="button" draggable="true" data-ribbon-drag aria-label="Reorder ' + escapeHtml(collection.name) + '">' + icon("grip") + '</button><div class="collection-ribbon-title"><button type="button" data-collection-open="' + escapeHtml(collection.id) + '">' + escapeHtml(collection.name) + '</button><small>' + escapeHtml(collectionCountLabel(collection)) + ' · ' + escapeHtml(collection.org) + '</small></div><div class="collection-ribbon-tools">' + (!isCollapsed ? '<button type="button" data-ribbon-page="-1" aria-label="Previous artifacts in '+escapeHtml(collection.name)+'" '+(page===0?'disabled':'')+'>‹</button><button type="button" data-ribbon-page="1" aria-label="Next artifacts in '+escapeHtml(collection.name)+'" '+((page+1)*pageSize>=rows.length?'disabled':'')+'>›</button>':'') + organizeButton(collection) + (collection.editable ? '<button type="button" data-collection-edit="'+escapeHtml(collection.id)+'" aria-label="Edit '+escapeHtml(collection.name)+'">Edit</button>' : '') + '<button type="button" data-ribbon-move="up" aria-label="Move ' + escapeHtml(collection.name) + ' up">' + icon("up") + '</button><button type="button" data-ribbon-move="down" aria-label="Move ' + escapeHtml(collection.name) + ' down">' + icon("down") + '</button><button type="button" data-ribbon-collapse aria-expanded="' + (!isCollapsed) + '">' + (isCollapsed ? "Expand" : "Collapse") + '</button></div></header>' + folderDescription(collection) + '<div class="collection-ribbon-body">' + body + '</div></article>';
    }).join("") + '</div>';
  }
  function renderFolderRail() {
    railCreate.hidden = !projectionReady;
    var nameCounts = new Map();
    state.collections.forEach(function (row) {
      var name = row.name.toLowerCase();
      nameCounts.set(name, (nameCounts.get(name) || 0) + 1);
    });
    var markup = state.collections.map(function (row) {
      var color = /^#[0-9a-f]{6}$/i.test(row.color) ? row.color : "#e4d3b4";
      var org = nameCounts.get(row.name.toLowerCase()) > 1 ? '<span class="collection-rail-org">' + escapeHtml(row.org) + '</span>' : '';
      return '<a class="workspace-nav-item collection-rail-folder" data-rail-folder="' + escapeHtml(row.id) + '" style="--collection-color:' + color + '" href="/?collection=' + encodeURIComponent(row.id) + '">' + icon("folder") + '<span>' + escapeHtml(row.name) + org + '</span><small>' + row.artifactCount + '</small></a>';
    }).join("");
    if (markup !== railMarkup) {
      var focused = document.activeElement?.dataset.railFolder;
      railRows.innerHTML = markup;
      railMarkup = markup;
      if (focused) {
        var next = railRows.querySelector('[data-rail-folder="' + CSS.escape(focused) + '"]');
        (next || document.querySelector('[data-ui="nav-artifacts"]'))?.focus({ preventScroll: true });
      }
    }
    railRows.querySelectorAll("[data-rail-folder]").forEach(function (link) {
      if (link.dataset.railFolder === state.selected) link.setAttribute("aria-current", "page");
      else link.removeAttribute("aria-current");
    });
  }
  function render() {
    if (!projectionReady || projectionFailed) return;
    collectionPerformance.renders += 1;
    var shelf=surface.querySelector(".collection-grid"),shelfScroll=shelf?shelf.scrollLeft:0;
    var active=document.activeElement,focusSelector=null;
    if (surface.contains(active) && active.hasAttribute("data-organize-folder")) {
      focusSelector = '[data-organize-folder="' + CSS.escape(active.dataset.organizeFolder) + '"]';
    } else if(surface.contains(active)){
      var row=active.closest("[data-ribbon-id]");
      if(row){var attr=["data-ribbon-collapse","data-ribbon-move","data-ribbon-drag","data-ribbon-page"].find(function(name){return active.hasAttribute(name);});if(attr)focusSelector='[data-ribbon-id="'+CSS.escape(row.dataset.ribbonId)+'"] ['+attr+(active.getAttribute(attr)?'="'+CSS.escape(active.getAttribute(attr))+'"':'')+']';}
      else {var name=["data-collection-peek","data-reel-pin","data-reel-close","data-reel-prev","data-reel-next"].find(function(attr){return active.hasAttribute(attr);});if(name)focusSelector='['+name+(active.getAttribute(name)?'="'+CSS.escape(active.getAttribute(name))+'"':'')+']';}
    }
    var selected=state.collections.find(function(row){return row.id===state.selected;});
    var body = "";
    if (selected) {
      var back = view === "all" ? "" : '<button type="button" data-collection-back>← Folders</button>';
      var actions = back + organizeButton(selected);
      body = (actions ? '<div class="collection-folder-heading">' + actions + '</div>' : "") + folderDescription(selected);
    } else if (view !== "all") {
      body = view === "sheets" ? renderSheets() : view === "ribbons" ? renderRibbons() : renderReel();
    }
    if(!selected && !state.collections.length && view !== "all")body='<div class="collection-empty">No folders yet.</div>';
    renderSurface(body);
    surface.hidden = !body;
    surface.dataset.view = view;
    surface.querySelectorAll(".collection-artifact-card").forEach(function (card) {
      window.ArtifactPortal.revealCardPreview(card);
    });
    var nextShelf=surface.querySelector(".collection-grid");if(nextShelf)nextShelf.scrollLeft=shelfScroll;
    bindViewEvents();
    updateSelection();
    document.dispatchEvent(new CustomEvent("collections:rendered"));
    placeReel();
    if (focusSelector) restoreSurfaceFocus(surface.querySelector(focusSelector));
  }
  function restoreSurfaceFocus(target) {
    if (!target || target.disabled) return;
    suppressPreviewFocus = true;
    target.focus({ preventScroll: true });
    suppressPreviewFocus = false;
  }
  function enhanceCanonicalCards() {
    var grid = document.getElementById("artifact-grid");
    if (!grid) return;
    if (lastCanonicalEnhancementRevision === membershipRevision && lastCanonicalEnhancementCount === grid.children.length) return;
    lastCanonicalEnhancementRevision = membershipRevision;
    lastCanonicalEnhancementCount = grid.children.length;
    Array.prototype.forEach.call(grid.children, function (card) {
      collectionPerformance.canonicalEnhancements += 1;
      var names = membershipNamesByArtifact.get(card.dataset.id) || [];
      var signature = names.join("\u0001");
      if (canonicalEnhancementSignatures.get(card) === signature) return;
      canonicalEnhancementSignatures.set(card, signature);
      card.draggable = true; card.dataset.collectionArtifact = card.dataset.id;
      card.dataset.collectionNames = names.join(" ").toLowerCase();
      collectionPerformance.canonicalEnhancementWrites += 2;
      if (!card.querySelector("[data-collection-select]")) {
        var checkbox = document.createElement("input"); checkbox.type = "checkbox"; checkbox.className = "collection-artifact-select"; checkbox.dataset.collectionSelect = card.dataset.id; checkbox.setAttribute("aria-label", "Select " + ((card.querySelector(".card-title") || {}).textContent || card.dataset.id)); var preview = card.querySelector(".preview"); if (preview) preview.prepend(checkbox);
      }
    });
  }
  // The selected artifacts this viewer may archive. Once all of them are archived, the action
  // is to restore them.
  function archivableSelection() {
    var cards = Array.from(selectedArtifacts, function (id) { return canonicalCards().byId.get(id); }).filter(function (card) {
      return card?.querySelector(".card-menu[data-can-manage]");
    });
    var current = cards.filter(function (card) { return card.dataset.archived !== "1"; });
    var ids = (current.length ? current : cards).map(function (card) { return card.dataset.id; });
    return { ids: ids, archived: current.length > 0 };
  }
  function archiveSelection(event, action) {
    var button = event.currentTarget;
    // Only what this request sends. Selections made while it runs stay.
    var sent = archivableSelection().ids;
    button.disabled = true;
    window.ArtifactPortal.setArchived(sent, action).then(function (done) {
      button.disabled = false;
      if (done) sent.forEach(function (id) { selectedArtifacts.delete(id); });
      updateSelection();
    });
  }
  document.querySelector("[data-tidy-select]")?.addEventListener("click", function () {
    document.querySelectorAll("#artifact-grid .card[data-tidy]:not([hidden])").forEach(function (card) { selectedArtifacts.add(card.dataset.id); });
    updateSelection();
    document.querySelector("[data-bulk-archive]").focus();
  });
  function updateSelection() {
    var node=document.getElementById("collection-selection");
    if(!node){node=document.createElement("div");node.id="collection-selection";node.className="collection-selection";node.setAttribute("aria-label","Selected artifacts");node.innerHTML='<span role="status"></span><button type="button" data-bulk-collect>Add to folders</button><button type="button" data-bulk-archive></button><button type="button" data-bulk-keep>Keep in library</button><button type="button" data-bulk-clear>Clear selection</button>';node.querySelector("[data-bulk-archive]").addEventListener("click",function(event){archiveSelection(event,archivableSelection().archived?"archive":"keep");});node.querySelector("[data-bulk-keep]").addEventListener("click",function(event){archiveSelection(event,"keep");});node.querySelector("[data-bulk-collect]").addEventListener("click",function(){folderPicker("collection:selection");});node.querySelector("[data-bulk-clear]").addEventListener("click",function(){selectedArtifacts.clear();updateSelection();});}
    var inFolders = document.documentElement.classList.contains("gallery-folders-route");
    var anchor = inFolders ? document.querySelector(".folders-page-heading") : document.getElementById("library-controls");
    if (anchor && node.previousElementSibling !== anchor) anchor.after(node);
    var archive = archivableSelection(), archiveButton = node.querySelector("[data-bulk-archive]");
    archiveButton.hidden = !archive.ids.length;
    node.querySelector("[data-bulk-keep]").hidden = !archive.ids.length || !document.querySelector("#artifact-grid[data-tidy-view]");
    archiveButton.textContent = archive.archived ? "Archive" : "Restore from archive";
    node.hidden=selectedArtifacts.size===0;node.querySelector("span").textContent=selectedArtifacts.size+" selected";
    document.querySelectorAll("[data-collection-select]").forEach(function(input){var checked=selectedArtifacts.has(input.dataset.collectionSelect);if(input.checked!==checked){input.checked=checked;collectionPerformance.selectionWrites+=1;}});
  }
  function placeReel() {
    var reel=surface.querySelector(".collection-reel:not([hidden])"),anchor=surface.querySelector(".collection-shelf-nav");
    if(!reel||!anchor)return;
    reel.classList.toggle("is-pinned",reelPinned);
    if(reelPinned){reel.dataset.placement="below";reel.style.top="";reel.style.maxHeight="";return;}
    var viewport=window.visualViewport,top=viewport?viewport.offsetTop:0,bottom=top+(viewport?viewport.height:innerHeight);
    var toolbar=document.getElementById("library-controls"),bar=toolbar&&toolbar.getBoundingClientRect();
    if(bar&&getComputedStyle(toolbar).position==="sticky"&&bar.top<=top+1)top=Math.max(top,bar.bottom);
    // Selecting a card can move the shelf under the pointer. Its hover preview
    // must leave the bulk actions above the shelf reachable.
    var selection = document.getElementById("collection-selection");
    if (selection && !selection.hidden) top = Math.max(top, selection.getBoundingClientRect().bottom);
    // The shortcut can move the shelf under a stationary pointer. Leave the
    // return link and view tabs available above any unpinned preview.
    var folders = document.getElementById("folders-page");
    if (folders && !folders.hidden) top = Math.max(top, folders.getBoundingClientRect().bottom);
    var rect=anchor.getBoundingClientRect(),surfaceRect=surface.getBoundingClientRect(),gap=12;
    reel.style.maxHeight="";
    var above=Math.max(0,rect.top-top-gap-12),below=Math.max(0,bottom-rect.bottom-gap-12);
    var placement=reel.scrollHeight>above&&below>above?"below":"above";
    var space=placement==="below"?below:above;
    reel.dataset.placement=placement;
    reel.style.maxHeight=Math.max(1,Math.floor(space))+"px";
    var desiredTop=placement==="below"?rect.bottom+gap:rect.top-gap-reel.offsetHeight;var fitTop=Math.min(Math.max(top+8,desiredTop),Math.max(top+8,bottom-reel.offsetHeight-8));reel.style.top=(fitTop-surfaceRect.top)+"px";
  }
  function savePreferences(patch) {
    if (!projectionFailed) status("");
    state.preferences=Object.assign({},state.preferences,patch);
    var version=++preferenceVersion; clearTimeout(saveTimer);
    saveTimer=setTimeout(function(){
      // A save replaces everything stored, so it waits for the first answer.
      if (!savedPreferences) { saveTimer = 0; return; }
      var payload={view:state.preferences.view,previewSize:state.preferences.previewSize,artifactLayout:state.preferences.artifactLayout,collectionOrderByOrg:state.preferences.collectionOrderByOrg||{},collapsedCollectionIdsByOrg:state.preferences.collapsedCollectionIdsByOrg||{}};
      var presentation = new URL(location.href).searchParams.get("libraryView");
      endpoint("/gallery/preferences",{method:"PUT",body:JSON.stringify(payload)}).then(function(body){
        if (version !== preferenceVersion) {
          // A newer change is waiting. If it fails, go back to what this save stored.
          savedPreferences = JSON.parse(JSON.stringify(body.preferences || body));
          if (presentationBeforeSave === undefined) return;
          if (presentation === new URL(location.href).searchParams.get("libraryView")) {
            presentationBeforeSave = undefined;
            presentationFailureUrl = undefined;
          } else presentationBeforeSave = presentation;
          return;
        }
        saveTimer = 0;
        state.preferences = body.preferences || body;
        savedPreferences = JSON.parse(JSON.stringify(state.preferences));
        presentationBeforeSave = undefined;
        presentationFailureUrl = undefined;
      }).catch(function(error){
        if (version !== preferenceVersion) return;
        saveTimer = 0;
        state.preferences = savedPreferences || {};
        if (presentationFailureUrl !== undefined) {
          var rollbackUrl = presentationFailureUrl;
          presentationFailureUrl = undefined;
          history.replaceState(history.state, "", rollbackUrl);
          presentationBeforeSave = undefined;
          window.ArtifactPortal?.restoreDestination?.();
        } else if (presentationBeforeSave !== undefined) {
          replacePresentation(presentationBeforeSave);
          presentationBeforeSave = undefined;
        }
        document.documentElement.dataset.collectionDensity = state.preferences.previewSize || "compact";
        window.ArtifactPortal?.setArtifactLayout(state.preferences.artifactLayout || "grid");
        render();
        status(error.message, "error");
      });
    },180);
  }
  function libraryOrg() {
    return isAdmin ? (window.ArtifactPortal?.getLibraryState().org || "all") : viewerOrg;
  }
  function applyProjectionScope() {
    var url = new URL(location.href);
    var selected = url.searchParams.get("collection");
    collectionStatus = url.searchParams.get("collectionStatus") || "all";
    var scoped = state.collections.find(function (row) { return row.id === selected; });
    if (projectionReady && url.searchParams.has("collection") && !scoped) {
      url.searchParams.delete("collection");
      history.replaceState(history.state, "", url);
    }
    var unfiled = collectionStatus === "uncollected";
    state.selected = unfiled ? null : scoped?.id || null;
    titleEdit.hidden = !state.selected || !scoped.editable;
    renderFolderRail();
    var predicate = null;
    if (!projectionReady && (selected || unfiled)) predicate = function () { return false; };
    else if (unfiled) predicate = function (id) { return !membershipNamesByArtifact.has(String(id)); };
    else if (scoped) predicate = function (id) { return scoped.artifactIds.includes(String(id)); };
    window.ArtifactPortal?.setCollectionScope(predicate);
  }
  function usePresentation(presentation) {
    view = ["reel", "sheets", "ribbons"].includes(presentation) ? presentation : "all";
    reelId = null;
    reelPinned = false;
  }
  function replacePresentation(presentation) {
    var url = new URL(location.href);
    if (presentation === null) url.searchParams.delete("libraryView");
    else url.searchParams.set("libraryView", presentation);
    history.replaceState(history.state, "", url);
    usePresentation(presentation);
  }
  function syncLocation() {
    presentationBeforeSave = undefined;
    presentationFailureUrl = undefined;
    usePresentation(new URL(location.href).searchParams.get("libraryView"));
    if (libraryOrg() !== state.org || !projectionReady) refresh();
    else applyProjectionScope();
  }
  function refresh() {
    var sequence = ++requestSequence;
    var versionAtRequest = preferenceVersion;
    var savedAtRequest = savedPreferences;
    surface.setAttribute("aria-busy", "true");
    var nextOrg = libraryOrg();
    if (nextOrg !== state.org) {
      state.org = nextOrg;
      projectionReady = false;
      reelId = null;
      reelPinned = false;
      setCollectionRows([], 0);
      enhanceCanonicalCards();
    }
    if (!projectionReady) {
      surface.hidden = view === "all";
      statusLine.textContent = "Loading folders…";
      delete statusLine.dataset.kind;
      renderSurface("");
      applyProjectionScope();
    }
    return endpoint(projectionUrl()).then(function (body) {
      if (sequence !== requestSequence) return;
      surface.removeAttribute("aria-busy");
      // The answer can be older than a change or a save that happened since the request.
      normalizeProjection(body, !saveTimer && versionAtRequest === preferenceVersion && savedAtRequest === savedPreferences);
      if (!projectionReady || projectionFailed) status("");
      projectionReady = true;
      projectionFailed = false;
      enhanceCanonicalCards();
      document.documentElement.dataset.collectionDensity = state.preferences.previewSize || "compact";
      window.ArtifactPortal?.setArtifactLayout(state.preferences.artifactLayout || "grid");
      applyProjectionScope();
    }).catch(function (error) {
      if (sequence !== requestSequence) return;
      projectionFailed = true;
      surface.removeAttribute("aria-busy");
      surface.hidden = false;
      renderSurface('<button type="button" class="collection-retry">Retry loading folders</button>');
      surface.querySelector(".collection-retry").addEventListener("click", refresh);
      status(error.message, "error");
    });
  }
  function folderEditor(collection, initialArtifactIds, restoreTarget, onClose) {
    var editing = Boolean(collection);
    var cards = Array.from(document.querySelectorAll("#artifact-grid .card"));
    var selectedOrg = initialArtifactIds.length ? cards.find(function(card){return card.dataset.id === initialArtifactIds[0];})?.dataset.org : null;
    // The admin identity is an access role, not a registered organization.
    var orgs = Array.from(new Set(Array.from(document.querySelectorAll("#org-filter option")).map(function(option){return option.value;}).filter(function(org){return org && org !== "all";}))).sort();
    var initialOrg = editing ? collection.org : selectedOrg || (state.org === "all" ? (isAdmin ? "" : viewerOrg) : state.org);
    var dialog = document.createElement("dialog");
    dialog.className = "collection-create-dialog";
    dialog.setAttribute("closedby", "any");
    dialog.append(document.getElementById("folder-editor-template").content.cloneNode(true));
    var form = dialog.querySelector("form");
    var submit = form.querySelector("button[type=submit]");
    var org = form.elements.org;
    if (org) {
      if (editing || state.org !== "all" || selectedOrg) org.closest("label").remove();
      else orgs.forEach(function(value) { org.add(new Option(value, value)); });
    }
    if (editing) {
      dialog.querySelector("h2").textContent = "Edit folder";
      submit.textContent = "Save changes";
      submit.value = "save";
      dialog.querySelector(".collection-delete-folder").hidden = false;
    }
    form.elements.name.value = collection?.name || "";
    form.elements.description.value = collection?.description || "";
    function targetOrg(){return form.elements.org ? form.elements.org.value : initialOrg;}
    var updatePreview = window.ArtifactWorkspace.setupFolderEditor(form, initialOrg, collection?.color || "#c8d8cf", initialArtifactIds);
    showCollectionDialog(dialog, restoreTarget || document.activeElement, onClose);
    function updateCovers(){
      var previous = form.elements.coverArtifactId.value;
      var cover = form.elements.coverArtifactId;
      cover.replaceChildren(new Option("Automatic", ""));
      for (var card of cards) {
        if(card.dataset.org !== targetOrg() || (editing && !initialArtifactIds.includes(card.dataset.id))) continue;
        var option = new Option(card.querySelector(".card-title")?.textContent || card.dataset.id, card.dataset.id);
        var thumbnail = card.querySelector(".pv, img")?.src;
        if (thumbnail) {
          option.dataset.thumbnail = thumbnail;
          if (card.dataset.id === initialArtifactIds[0]) cover.options[0].dataset.thumbnail = thumbnail;
        }
        cover.add(option);
      }
      // Preserve covers outside the currently filtered artifact grid when editing.
      if(editing && collection.coverArtifactId && !Array.from(form.elements.coverArtifactId.options).some(function(option){return option.value === collection.coverArtifactId;})) form.elements.coverArtifactId.add(new Option("Current cover",collection.coverArtifactId));
      form.elements.coverArtifactId.value = previous || "";
      updatePreview();
    }
    updateCovers();
    form.elements.coverArtifactId.value = collection?.coverArtifactId || "";
    updatePreview();
    form.elements.org?.addEventListener("change",updateCovers);
    if(!editing && isAdmin && state.org === "all" && !orgs.length){form.querySelector(".category-error").textContent = "Create an organization before adding a folder.";submit.disabled = true;}
    if(editing) dialog.querySelector(".collection-delete-folder").addEventListener("click",function(){deleteCollection(collection.id,function(){dialog.close("deleted");});});
    form.elements.name.focus();
    form.addEventListener("submit",function(event){
      event.preventDefault();
      if(!event.submitter || event.submitter !== submit || submit.disabled) return;
      var name = form.elements.name.value.trim();
      if(!name){form.elements.name.setCustomValidity("Enter a folder name.");form.elements.name.reportValidity();return;}
      var body = {org:targetOrg(),name:name,description:form.elements.description.value.trim(),color:form.elements.color.value,coverArtifactId:form.elements.coverArtifactId.value || (editing ? null : undefined)};
      if(!body.org) return;
      if(!editing) body.artifactIds = Array.from(new Set(initialArtifactIds.concat(form.elements.coverArtifactId.value || [])));
      submit.disabled = true;
      form.querySelector(".category-error").textContent = "";
      endpoint(editing ? "/collections/"+encodeURIComponent(collection.id) : "/collections",{method:editing ? "PATCH" : "POST",body:JSON.stringify(body)}).then(function(){dialog.close(editing ? "saved" : "created");return refresh();}).then(function(){status(editing ? "Folder updated" : "Folder created","success");}).catch(function(error){dialogError(dialog, error.message);submit.disabled = false;});
    });
    form.elements.name.addEventListener("input",function(){form.elements.name.setCustomValidity("");});
  }
  function createCollection(initialArtifactIds, restoreTarget, onClose) {
    initialArtifactIds = Array.isArray(initialArtifactIds) ? initialArtifactIds : Array.from(selectedArtifacts);
    var orgs = new Set(initialArtifactIds.map(function(id){return document.querySelector('#artifact-grid .card[data-id="'+CSS.escape(id)+'"]')?.dataset.org;}));
    if(orgs.size > 1 || orgs.has(undefined)){status("Select artifacts from one organization to create a folder.","error");return;}
    folderEditor(null,initialArtifactIds,restoreTarget,onClose);
  }
  function launchCreate(launcher) {
    if (!projectionReady) return;
    createCollection(undefined, function () {
      if (launcher.getClientRects().length) return launcher;
      return railCreate.getClientRects().length ? railCreate : document.getElementById("workspace-nav-toggle");
    });
  }
  railCreate.addEventListener("click", function () { launchCreate(railCreate); });
  titleEdit.addEventListener("click", function () {
    editCollection(state.selected, function (result) {
      return result === "deleted" || titleEdit.hidden ? document.getElementById("page-title") : titleEdit;
    });
  });
  function editCollection(id, restoreFocus) {
    var collection = state.collections.find(function(row){return row.id === id;});
    if (collection?.editable) folderEditor(collection, collection.artifactIds, restoreFocus);
  }
  function deleteCollection(id, onDeleted) {
    var collection = state.collections.find(function(row){return row.id === id;});
    if(!collection?.editable) return;
    var dialog = document.createElement("dialog");
    dialog.className = "category-dialog collection-delete-dialog";
    dialog.innerHTML = '<form method="dialog" class="category-panel"><div class="dialog-head"><div><p class="eyebrow">Remove a collection</p><h2>Delete folder</h2></div><button type="button" data-dialog-close aria-label="Close">×</button></div><div class="category-body"><div class="collection-delete-summary"><strong>'+escapeHtml(collection.name)+'</strong><span>'+escapeHtml(collection.org)+' · '+collection.artifactIds.length+' artifacts</span></div><p>Your artifacts will stay in the library and in their other folders.</p><p class="category-error" role="alert"></p></div><div class="category-actions"><button type="button" data-dialog-close>Cancel</button><button type="submit" class="collection-confirm-delete" value="delete">Delete folder</button></div></form>';
    showCollectionDialog(dialog,document.activeElement);
    dialog.querySelector('.category-actions [data-dialog-close]').focus();
    dialog.querySelector("form").addEventListener("submit",function(event){
      event.preventDefault();
      var submit = dialog.querySelector("button[value=delete]");
      if(event.submitter !== submit || submit.disabled) return;
      submit.disabled = true;
      dialog.querySelector(".category-error").textContent = "";
      endpoint("/collections/"+encodeURIComponent(id),{method:"DELETE"}).then(function(){dialog.close("deleted");if(onDeleted) onDeleted();status("Folder deleted","success");return refresh();}).catch(function(error){dialogError(dialog, error.message);submit.disabled = false;});
    });
  }
  function openFolder(collectionId) {
    var collection = state.collections.find(function (row) { return row.id === collectionId; });
    if (!collection) return;
    window.ArtifactPortal?.saveLibraryState();
    clearTimeout(leaveTimer);
    reelId = null;
    reelPinned = false;
    var url = new URL(location.href);
    url.searchParams.set("collection", collectionId);
    url.searchParams.delete("collectionStatus");
    history.pushState(null, "", url);
    applyProjectionScope();
  }
  function organizeButton(collection) {
    if (!collection.editable) return "";
    return '<button type="button" data-organize-folder="' + escapeHtml(collection.id) +
      '" aria-label="Organize ' + escapeHtml(collection.name) + '">Organize</button>';
  }
  function folderDescription(collection) {
    return collection.description ? '<p class="folder-description">' + escapeHtml(collection.description) + '</p>' : "";
  }
  function organizeFolder(id) {
    var collection = state.collections.find(function (row) { return row.id === id; });
    if (!collection?.editable) return;
    // The active search and folder hide nonmembers. Use the complete authorized grid.
    var members = new Set(collection.artifactIds);
    var cards = Array.from(canonicalCards().byId.values()).filter(function (card) {
      return card.dataset.org === collection.org;
    });
    // Show extra context only for ambiguous titles, including in the phone list.
    var titleCategories = new Map();
    var options = cards.map(function (card) {
      var title = card.querySelector(".card-title")?.textContent.trim() || card.dataset.id;
      var category = card.dataset.category || "";
      var categories = titleCategories.get(title) || new Map();
      categories.set(category, (categories.get(category) || 0) + 1);
      titleCategories.set(title, categories);
      return { id: card.dataset.id, title, category, categories, thumbnail: card.querySelector(".pv")?.getAttribute("src") };
    });
    var dialog = document.createElement("dialog");
    dialog.className = "category-dialog collection-picker-dialog folder-members";
    dialog.innerHTML = '<form class="category-panel"><div class="dialog-head"><h2>Organize ' +
      escapeHtml(collection.name) + '</h2><button type="button" data-dialog-close aria-label="Close">×</button></div>' +
      '<div class="category-body"><p>Select the artifacts that should appear here. Removing a reference keeps the original in place.</p>' +
      '<div class="picker-list">' + options.map(function ({ id, title, category, categories, thumbnail }) {
        var context = "";
        if (categories.get(category) > 1) context = [category, id].filter(Boolean).join(" · ");
        else if (categories.size > 1) context = category || id;
        var accessibleTitle = context ? title + " · " + context : title;
        return '<label class="picker-row"><input type="checkbox" aria-label="' + escapeHtml(accessibleTitle) + '" value="' + escapeHtml(id) + '"' +
          (members.has(id) ? ' checked' : '') + '>' + (thumbnail ? '<img class="picker-thumbnail" src="' + escapeHtml(thumbnail) + '" alt="" loading="lazy">' : '') +
          '<span class="picker-copy"><span class="picker-title">' + escapeHtml(title) + '</span>' +
          (context ? '<small class="picker-context">' + escapeHtml(context) + '</small>' : '') + '</span></label>';
      }).join("") + (cards.length ? '' : '<p>No artifacts in this organization yet.</p>') +
      '</div><p class="category-error" role="alert"></p></div>' +
      '<div class="category-actions"><button type="submit">Save members</button></div></form>';
    dialog.querySelectorAll(".picker-thumbnail").forEach(function (thumbnail) {
      thumbnail.addEventListener("error", function () { thumbnail.hidden = true; }, { once: true });
    });
    showCollectionDialog(dialog, function () {
      return surface.querySelector('[data-organize-folder="' + CSS.escape(id) + '"]');
    });
    var form = dialog.querySelector("form");
    var submit = form.querySelector("button[type=submit]");
    var inputs = Array.from(form.querySelectorAll("input"));
    var error = form.querySelector(".category-error");
    var saving = false;
    dialog.addEventListener("cancel", function (event) { if (saving) event.preventDefault(); });
    form.addEventListener("submit", async function (event) {
      event.preventDefault();
      if (saving) return;
      var changes = inputs.filter(function (input) { return input.checked !== input.defaultChecked; });
      if (!changes.length) { dialog.close(); return; }
      saving = true;
      error.textContent = "";
      submit.textContent = "Saving…";
      for (var control of form.elements) control.disabled = true;
      var completed = 0;
      try {
        // Make room in a full folder first. Each request accepts up to 100 IDs.
        for (var adding of [false, true]) {
          var group = changes.filter(function (input) { return input.checked === adding; });
          for (var start = 0; start < group.length; start += 100) {
            var batch = group.slice(start, start + 100);
            await endpoint("/collections/" + encodeURIComponent(id) + "/memberships", {
              method: adding ? "POST" : "DELETE",
              body: JSON.stringify({ artifactIds: batch.map(function (input) { return input.value; }) })
            });
            batch.forEach(function (input) { input.defaultChecked = input.checked; });
            completed += batch.length;
          }
        }
        await refresh();
        dialog.close("saved");
      } catch (failure) {
        if (completed) await refresh();
        saving = false;
        for (var control of form.elements) control.disabled = false;
        submit.textContent = "Save members";
        if (dialog.open) submit.focus();
        dialogError(dialog, (completed ? "Some changes were saved. " : "") + failure.message);
      }
    });
  }
  function folderPicker(target) {
    var artifactId = target.indexOf("collection:") === 0 ? "" : target;
    var selectedIds = artifactId ? [artifactId] : Array.from(selectedArtifacts);
    var targetOrgs = new Set(selectedIds.map(function(id){var card=document.querySelector('#artifact-grid .card[data-id="'+CSS.escape(id)+'"]');return card&&card.dataset.org;}).filter(Boolean));
    if(targetOrgs.size!==1){status("Select artifacts from one organization to choose their folders.","error");return;}
    var artifactOrg = selectedIds.length ? ((document.querySelector('#artifact-grid .card[data-id="' + CSS.escape(selectedIds[0]) + '"]') || {}).dataset || {}).org : null;
    var allowedCollections = state.collections.filter(function (collection) { return collection.editable && (!artifactOrg || collection.org === artifactOrg); });
    var selected = allowedCollections.filter(function (collection) { return selectedIds.some(function (id) { return collection.artifactIds.indexOf(id) >= 0; }); }).map(function (collection) { return collection.id; });
    var restoreFocus=document.activeElement;
    var dialog = document.createElement("dialog"); dialog.className = "category-dialog collection-picker-dialog";
    dialog.innerHTML = '<form method="dialog" class="category-panel"><div class="dialog-head"><div><p class="eyebrow">Organize artifact</p><h2>Choose folders</h2></div><button type="button" data-dialog-close value="cancel" aria-label="Close">×</button></div><div class="category-body"><div class="picker-list">' + allowedCollections.map(function (collection) { return '<label class="picker-row"><input type="checkbox" value="' + escapeHtml(collection.id) + '"' + (selected.indexOf(collection.id) >= 0 ? " checked" : "") + '>' + escapeHtml(collection.name) + '<small>' + escapeHtml(collection.org) + '</small></label>'; }).join("") + '</div><button type="button" data-picker-new>＋ New folder</button><p class="category-error"></p></div><div class="category-actions"><button type="button" data-dialog-close value="cancel">Cancel</button><button type="submit" class="solid" value="save">Save folders</button></div></form>';
    showCollectionDialog(dialog, restoreFocus);
    dialog.querySelectorAll('.picker-row input').forEach(function(input){var row=allowedCollections.find(function(c){return c.id===input.value;});var count=selectedIds.filter(function(id){return row.artifactIds.indexOf(id)>=0;}).length;input.checked=count===selectedIds.length;input.indeterminate=count>0&&count<selectedIds.length;input.addEventListener("change",function(){input.dataset.changed="1";});});
    dialog.querySelector("[data-picker-new]").addEventListener("click", function (event) {
      createCollection(selectedIds, event.currentTarget, function (result) {
        if (result === "created") dialog.close("created");
      });
    });
    dialog.querySelector("form").addEventListener("submit", function (event) { if (!event.submitter || event.submitter.value !== "save") return; event.preventDefault(); if (!selectedIds.length) { dialog.close(); dialog.remove(); return; } var changed = Array.from(dialog.querySelectorAll('.picker-row input[data-changed="1"]')); var adds=changed.filter(function(input){return input.checked;}).map(function(input){return input.value;});var removes=changed.filter(function(input){return !input.checked;}).map(function(input){return input.value;}); var submit=dialog.querySelector("button[value=save]");submit.disabled=true;var calls = adds.map(function (id) { return endpoint("/collections/" + encodeURIComponent(id) + "/memberships", { method: "POST", body: JSON.stringify({ artifactIds: selectedIds }) }); }).concat(removes.map(function (id) { return endpoint("/collections/" + encodeURIComponent(id) + "/memberships", { method: "DELETE", body: JSON.stringify({ artifactIds: selectedIds }) }); })); Promise.all(calls).then(function () { selectedIds.forEach(function (id) { selectedArtifacts.delete(id); }); updateSelection(); dialog.close(); dialog.remove(); return refresh(); }).catch(function (error) { submit.disabled=false; // refresh() can clear the status line, so report only once it settles.
              refresh().then(function () { dialogError(dialog, error.message); }); }); });
  }
  function reorder(id, delta) { var rows = orderedCollections(); var index = rows.findIndex(function (row) { return row.id === id; }); var next = index + delta; if (index < 0 || next < 0 || next >= rows.length) return; var order = rows.map(function (row) { return row.id; }); var moved = order.splice(index, 1)[0]; order.splice(next, 0, moved); var byOrg = Object.assign({}, state.preferences.collectionOrderByOrg || {}); byOrg[preferenceOrg()] = order; savePreferences({ collectionOrderByOrg: byOrg }); render(); status("Moved folder to position "+(next+1)+" of "+rows.length,"success"); }
  function toggleCollapse(id) { var byOrg = Object.assign({}, state.preferences.collapsedCollectionIdsByOrg || {}); var list = (byOrg[preferenceOrg()] || []).slice(); var index = list.indexOf(id); if (index < 0) list.push(id); else list.splice(index, 1); byOrg[preferenceOrg()] = list; savePreferences({ collapsedCollectionIdsByOrg: byOrg }); render(); }
  function collectArtifacts(collectionId, artifactIds) {
    var ids = artifactIds.filter(Boolean).map(String);
    if (!ids.length) return;
    endpoint("/collections/" + encodeURIComponent(collectionId) + "/memberships", { method: "POST", body: JSON.stringify({ artifactIds: ids }) }).then(function () { status("Added " + ids.length + " artifact" + (ids.length === 1 ? "" : "s") + " to the folder", "success"); return refresh(); }).catch(function (error) { status(error.message, "error"); });
  }
  function bindViewEvents() {
    surface.querySelectorAll("[data-organize-folder]").forEach(function (button) {
      button.addEventListener("click", function () { organizeFolder(button.dataset.organizeFolder); });
    });
    surface.querySelector("[data-collection-back]")?.addEventListener("click",function(){window.ArtifactCollections.setScope(null);});
    surface.querySelectorAll("[data-shelf-scroll]").forEach(function (button) { button.addEventListener("click", function () { var rail = surface.querySelector(".collection-grid"); if (rail) rail.scrollBy({ left: Number(button.dataset.shelfScroll) * Math.max(240, rail.clientWidth * .72), behavior: "smooth" }); }); });
    surface.querySelectorAll("[data-collection-open]").forEach(function (button) { button.addEventListener("click", function () { openFolder(button.dataset.collectionOpen); }); });
    surface.querySelectorAll(".collection-face[data-collection-id]").forEach(function (face) {
      face.addEventListener("mouseenter", function () { if (matchMedia("(hover: none)").matches || artifactDragging || reelPinned || reelId === face.dataset.collectionId || dismissedPreviewId === face.dataset.collectionId) return;dismissedPreviewId=null; reelId = face.dataset.collectionId; reelPage = 0; render(); });
    });
    surface.querySelectorAll("[data-collection-peek]").forEach(function (button) {
      button.addEventListener("mouseenter", function () { if (matchMedia("(hover: none)").matches || artifactDragging || reelPinned || reelId === button.dataset.collectionPeek || dismissedPreviewId === button.dataset.collectionPeek) return;dismissedPreviewId=null; reelId = button.dataset.collectionPeek; reelPage = 0; render(); });
      button.addEventListener("focus", function () {
        // Pointer focus precedes click. Replacing the button here loses a tap.
        if (!button.matches(":focus-visible")) return;
        if (suppressPreviewFocus || reelPinned || reelId === button.dataset.collectionPeek || dismissedPreviewId === button.dataset.collectionPeek) return;
        reelId = button.dataset.collectionPeek;
        reelPage = 0;
        // render() restores focus to the replacement button using its folder ID.
        render();
      });
      button.addEventListener("click", function () { var id=button.dataset.collectionPeek;var dismiss=reelId===id&&reelPinned;dismissedPreviewId=dismiss?id:null;reelId=dismiss?null:id;reelPage=0;reelPinned=!dismiss;render(); });
      button.addEventListener("keydown", function (event) { if (event.key === "ArrowUp") { event.preventDefault(); reelId = button.dataset.collectionPeek; reelPinned = true; render(); var close = surface.querySelector("[data-reel-close]"); if (close) close.focus(); } });
    });
    var close = surface.querySelector("[data-reel-close]"); if (close) close.addEventListener("click", function () { dismissedPreviewId=reelId;reelId = null; reelPinned = false; render(); });
    var pin = surface.querySelector("[data-reel-pin]"); if (pin) pin.addEventListener("click", function () { reelPinned = !reelPinned; render(); });
    var previous = surface.querySelector("[data-reel-prev]"); if (previous) previous.addEventListener("click", function () { if (reelPage > 0) { reelPage -= 1; render(); } });
    var next = surface.querySelector("[data-reel-next]"); if (next) next.addEventListener("click", function () { var current = state.collections.find(function (row) { return row.id === reelId; }); var total = current ? collectionArtifacts(current).length : 0; if (current && reelPage + 1 < Math.ceil(total / reelPageSize())) { reelPage += 1; render(); } });
    surface.querySelectorAll("[data-collection-edit]").forEach(function (button) { button.addEventListener("click", function () { editCollection(button.dataset.collectionEdit); }); });
    surface.querySelectorAll("[data-collection-delete]").forEach(function (button) { button.addEventListener("click", function () { deleteCollection(button.dataset.collectionDelete); }); });
    surface.querySelectorAll("[data-ribbon-page]").forEach(function(button){button.addEventListener("click",function(){var id=button.closest("[data-ribbon-id]").dataset.ribbonId;ribbonPages[id]=Math.max(0,(ribbonPages[id]||0)+Number(button.dataset.ribbonPage));render();});});
    surface.querySelectorAll("[data-ribbon-collapse]").forEach(function (button) { button.addEventListener("click", function () { toggleCollapse(button.closest("[data-ribbon-id]").dataset.ribbonId); }); });
    surface.querySelectorAll("[data-ribbon-move]").forEach(function (button) { button.addEventListener("click", function () { reorder(button.closest("[data-ribbon-id]").dataset.ribbonId, button.dataset.ribbonMove === "up" ? -1 : 1); }); });
    surface.querySelectorAll("[data-ribbon-drag]").forEach(function (grip) { grip.addEventListener("keydown", function (event) { if (event.key === "ArrowUp" || event.key === "ArrowDown") { event.preventDefault(); reorder(grip.closest("[data-ribbon-id]").dataset.ribbonId, event.key === "ArrowUp" ? -1 : 1); } }); });
    surface.querySelectorAll("[data-ribbon-id]").forEach(function (row) { row.addEventListener("dragstart", function (event) { if (event.target.closest("[data-collection-artifact]")) return; dragId = row.dataset.ribbonId; row.classList.add("is-dragging"); }); row.addEventListener("dragend", function () { dragId = null; row.classList.remove("is-dragging"); }); row.addEventListener("dragover", function (event) { if (!dragId) return; event.preventDefault(); var after=event.clientY>row.getBoundingClientRect().top+row.getBoundingClientRect().height/2;row.classList.toggle("drop-after",after);row.classList.toggle("drop-before",!after); }); row.addEventListener("dragleave", function () { row.classList.remove("drop-after","drop-before"); }); row.addEventListener("drop", function (event) { event.preventDefault(); row.classList.remove("drop-after","drop-before"); if (!dragId || dragId === row.dataset.ribbonId) return; var rows = orderedCollections().map(function (item) { return item.id; }); var from = rows.indexOf(dragId); var after=event.clientY>row.getBoundingClientRect().top+row.getBoundingClientRect().height/2;rows.splice(from,1);var to=rows.indexOf(row.dataset.ribbonId)+(after?1:0);rows.splice(to,0,dragId); var byOrg = Object.assign({}, state.preferences.collectionOrderByOrg || {}); byOrg[preferenceOrg()] = rows; savePreferences({ collectionOrderByOrg: byOrg }); render(); }); });
    surface.querySelectorAll("[data-collection-id]").forEach(function (drop) { drop.addEventListener("dragover", function (event) { if (dragId) return; event.preventDefault(); drop.classList.add("drop-ready"); }); drop.addEventListener("dragleave", function () { drop.classList.remove("drop-ready"); }); drop.addEventListener("drop", function (event) { if (dragId) return; event.preventDefault(); drop.classList.remove("drop-ready"); var ids = event.dataTransfer && event.dataTransfer.getData("text/plain"); collectArtifacts(drop.dataset.collectionId, ids ? ids.split(",") : Array.from(selectedArtifacts)); }); });
    surface.querySelectorAll("[data-collection-select]").forEach(function (input) { input.checked = selectedArtifacts.has(input.dataset.collectionSelect); input.addEventListener("change", function () { if (input.checked) selectedArtifacts.add(input.dataset.collectionSelect); else selectedArtifacts.delete(input.dataset.collectionSelect); }); });
  }
  document.addEventListener("change", function (event) {
    var input = event.target.closest("[data-collection-select]");
    if (!input) return;
    if (input.checked) selectedArtifacts.add(input.dataset.collectionSelect); else selectedArtifacts.delete(input.dataset.collectionSelect);
    updateSelection();
    placeReel();
  });
  document.addEventListener("dragstart", function (event) {
    var card = event.target.closest("[data-collection-artifact]");
    if (!card) return;
    var control = event.target.closest("button,input,select,textarea,a");
    if (control && !control.matches(".preview a,.collection-artifact-preview a")) { event.preventDefault(); return; }
    if (!event.dataTransfer) return;
    artifactDragging = true;
    clearTimeout(leaveTimer);
    event.dataTransfer.effectAllowed = "copy";
    event.dataTransfer.setData("text/plain", selectedArtifacts.has(card.dataset.collectionArtifact) ? Array.from(selectedArtifacts).join(",") : card.dataset.collectionArtifact);
  });
  document.addEventListener("dragend", function () {
    artifactDragging = false;
    surface.querySelectorAll(".drop-ready").forEach(function (node) { node.classList.remove("drop-ready"); });
  });
  document.addEventListener("keydown", function (event) {
    if (event.defaultPrevented || event.key !== "Escape" || !reelId || document.querySelector("dialog[open]")) return;
    var id = reelId; dismissedPreviewId=id;reelId = null; reelPinned = false; render();
    restoreSurfaceFocus(surface.querySelector('[data-collection-peek="' + CSS.escape(id) + '"]'));
  });
  document.addEventListener("pointermove",function(event){if(!dismissedPreviewId)return;var face=surface.querySelector('[data-collection-peek="'+CSS.escape(dismissedPreviewId)+'"]');var rect=face?.getBoundingClientRect();if(!rect||event.clientX<rect.left||event.clientX>rect.right||event.clientY<rect.top||event.clientY>rect.bottom)dismissedPreviewId=null;});
  window.addEventListener("scroll", placeReel, { passive: true });
  var narrowViewport=matchMedia("(max-width:760px)");narrowViewport.addEventListener("change",function(){reelPage=0;ribbonPages={};render();});
  window.addEventListener("resize", placeReel);
  function previewHasInteraction(){return artifactDragging || !!document.querySelector("dialog[open]") || !!surface.querySelector(".card-menu:not([hidden])") || !!surface.querySelector(".collection-reel:focus-within");}
  var leaveTimer = 0;
  surface.addEventListener("pointerleave", function () {
    if (artifactDragging || !reelId || reelPinned) return;
    clearTimeout(leaveTimer);
    leaveTimer = setTimeout(function () {
      if (!reelId || surface.matches(":hover") || previewHasInteraction()) return;
      reelId = null; reelPage = 0; render();
    }, 140);
  });
  surface.addEventListener("pointerout", function (event) {
    if (artifactDragging || !reelId || reelPinned || !event.target.closest(".collection-grid")) return;
    var next = event.relatedTarget;
    if (next && (next.closest && (next.closest(".collection-grid") || next.closest(".collection-reel")))) return;
    clearTimeout(leaveTimer);
    leaveTimer = setTimeout(function () { if (reelId && !surface.querySelector(".collection-reel:hover") && !previewHasInteraction()) { reelId = null; reelPage = 0; render(); } }, 140);
  });
  document.addEventListener("collections:filters-changed", function () {
    if (libraryOrg() !== state.org) refresh();
    else render();
  });
  document.addEventListener("gallery:cards-added", function () { if (projectionReady || projectionFailed) enhanceCanonicalCards(); });
  document.addEventListener("artifact:updated", function (event) {
    var detail = event.detail || {};
    if (detail.deleted && selectedArtifacts.delete(detail.id)) updateSelection();
    refresh();
  });
  window.ArtifactCollections = Object.freeze({
    refresh: refresh,
    syncLocation: syncLocation,
    launchCreate: launchCreate,
    getState: function () { var library = window.ArtifactPortal && window.ArtifactPortal.getLibraryState ? window.ArtifactPortal.getLibraryState() : {}; return { preferences: state.preferences, selected: state.selected, org: state.org, view: view, status: collectionStatus === "uncollected" ? "uncollected" : library.status || "all", query: library.q || "", category: library.category || "all", sort: library.sort || "recent", collections: state.collections.slice(), uncollectedCount: state.uncollectedCount, projectionReady: projectionReady }; },
    getPerformanceStats: function () { return Object.assign({}, collectionPerformance); },
    setView: function (next, rollbackUrl) {
      if (!["reel", "sheets", "ribbons", "all"].includes(next)) return;
      if (presentationBeforeSave === undefined) {
        presentationBeforeSave = new URL(location.href).searchParams.get("libraryView");
      }
      presentationFailureUrl = typeof rollbackUrl === "string" ? rollbackUrl : undefined;
      replacePresentation(next);
      savePreferences({ view: next });
      render();
    },
    setStatus: function (next) { document.querySelector('[data-filter-view="' + CSS.escape(next) + '"]')?.click(); },
    setDensity: function (next) { if (next !== "compact" && next !== "large") return; savePreferences({ previewSize: next }); document.documentElement.dataset.collectionDensity = next; render(); },
    setLayout: function (next) { var button = document.querySelector('.layout-toggle [data-layout="' + CSS.escape(next) + '"]'); if (button) button.click(); savePreferences({ artifactLayout: next }); },
    setScope: function (id) { if (id) openFolder(id); else { var url = new URL(location.href); url.searchParams.delete("collection"); history.replaceState(history.state, "", url); applyProjectionScope(); } },
    clearFilters: function () {
      var url = new URL(location.href);
      url.searchParams.delete("collection");
      url.searchParams.delete("collectionStatus");
      history.replaceState(history.state, "", url);
      window.ArtifactPortal?.clearFilters();
      applyProjectionScope();
    }
  });
  state.org = libraryOrg();
  syncLocation();
}());
