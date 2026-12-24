  var search = document.getElementById("q");
  var count = document.getElementById("count");
  var empty = document.getElementById("empty");
  var grid = document.getElementById("artifact-grid");
  var sort = document.getElementById("sort");
  var orgFilter = document.getElementById("org-filter");
  var categoryFilter = document.getElementById("category-filter");
  var pageTitle = document.getElementById("page-title");
  var emptyTitle = document.getElementById("empty-title");
  var emptyCopy = document.getElementById("empty-copy");
  var allArtifacts = document.querySelector('[data-ui="nav-artifacts"]');
  if (allArtifacts) allArtifacts.dataset.filterView = "all";
  var statusLinks = Array.from(document.querySelectorAll("[data-filter-view]"));
  // Studio shows the same destinations as page links because its navigation stays in the menu.
  var scopeLinks = Array.from(document.querySelectorAll("[data-scope-view]"));
  var studioKicker = document.getElementById("studio-kicker");
  var memberScope = studioKicker ? studioKicker.textContent.trim() : "";
  var studioOrg = document.querySelector("[data-studio-org]");
  var studioNote = document.getElementById("studio-start-note");
  var emptyReset = document.querySelector('[data-empty-action="reset"]');
  var emptyStarters = document.querySelector('[data-empty-action="starters"]');
  var emptyAll = document.querySelector('[data-empty-action="all-artifacts"]');
  var inbox = document.getElementById("feedback-inbox");
  var foldersPage = document.getElementById("folders-page");
  var categoryDataNode = document.getElementById("org-category-data");
  var createCategoryValue = "__create_category__";
  var canCreateCategories = categoryDataNode && categoryDataNode.dataset.canCreate === "1";
  var orgCategoryIndex = {};
  try {
    orgCategoryIndex = JSON.parse(categoryDataNode && categoryDataNode.dataset.json || "{}");
  } catch (_error) {
    orgCategoryIndex = {};
  }
  var activeView = "all";
  var activeOrg = "all";
  var activeCategory = "all";
  var collectionScope = null;
  var libraryStateTimer = 0;
  var sortDirty = true;
  var lastSortMode = null;
  var cardSortMeta = new Map();
  var performanceStats = { filterRuns: 0, sortRuns: 0, cardVisibilityWrites: 0, sortReorders: 0, stateWrites: 0 };

  function categoryRows(org) {
    if (org !== "all") return Array.isArray(orgCategoryIndex[org]) ? orgCategoryIndex[org].slice() : [];
    var totals = new Map();
    Object.keys(orgCategoryIndex).forEach(function (name) {
      (orgCategoryIndex[name] || []).forEach(function (row) {
        totals.set(row.name, (totals.get(row.name) || 0) + Number(row.count || 0));
      });
    });
    return Array.from(totals, function (entry) { return { name: entry[0], count: entry[1] }; });
  }

  function sortCategoryRows(rows) {
    return rows.sort(function (left, right) {
      if (!left.name) return 1;
      if (!right.name) return -1;
      return String(left.name).toLowerCase().localeCompare(String(right.name).toLowerCase());
    });
  }

  function appendOption(select, value, label, selected) {
    var option = document.createElement("option");
    option.value = value;
    option.textContent = label;
    option.selected = !!selected;
    select.appendChild(option);
  }

  function rebuildCategoryFilter(preferred) {
    if (!categoryFilter) return;
    var rows = sortCategoryRows(categoryRows(activeOrg));
    categoryFilter.replaceChildren();
    appendOption(categoryFilter, "all", "Category", preferred === "all");
    rows.forEach(function (row) {
      appendOption(categoryFilter, row.name, (row.name || "Uncategorized") + " (" + Number(row.count || 0) + ")", preferred === row.name);
    });
    if (canCreateCategories) appendOption(categoryFilter, createCategoryValue, "+ Category", false);
    var valid = preferred !== createCategoryValue && Array.prototype.some.call(categoryFilter.options, function (option) { return option.value === preferred; });
    activeCategory = valid ? preferred : "all";
    categoryFilter.value = activeCategory;
  }

  function visibleCards() {
    return cards.filter(function (card) { return card.isConnected; });
  }

  function sortMeta(card) {
    var meta = cardSortMeta.get(card);
    if (meta) return meta;
    var title = card.querySelector(".card-title");
    meta = {
      title: title ? title.textContent || "" : "",
      views: Number(card.dataset.views) || 0,
      updated: String(card.dataset.updated || "")
    };
    cardSortMeta.set(card, meta);
    return meta;
  }

  function applySort() {
    if (!grid || !sort) return;
    var mode = sort.value;
    if (!sortDirty && mode === lastSortMode) return;
    performanceStats.sortRuns += 1;
    var ordered = visibleCards().sort(function (left, right) {
      var leftMeta = sortMeta(left);
      var rightMeta = sortMeta(right);
      if (mode === "title") return leftMeta.title.localeCompare(rightMeta.title);
      if (mode === "views") return rightMeta.views - leftMeta.views;
      return rightMeta.updated.localeCompare(leftMeta.updated);
    });
    // Filtering does not usually change order. Avoid detaching every card (and its
    // focused controls) on each filter or collection refresh.
    var existing = Array.prototype.slice.call(grid.children);
    if (ordered.some(function (card, index) { return existing[index] !== card; })) {
      performanceStats.sortReorders += 1;
      var fragment = document.createDocumentFragment();
      ordered.forEach(function (card) { fragment.appendChild(card); });
      grid.appendChild(fragment);
    }
    lastSortMode = mode;
    sortDirty = false;
  }

  var filterDefaults = { q: "", view: "all", org: "all", category: "all", sort: "recent" };
  var collectionParams = ["collection", "collectionStatus", "libraryView", "folders"];

  function writeFilters(url, state) {
    if (document.documentElement.dataset.workspaceLayout === "studio") url.searchParams.set("browse", "1");
    Object.keys(filterDefaults).forEach(function (key) {
      if (state[key] !== filterDefaults[key]) url.searchParams.set(key, state[key]);
      else url.searchParams.delete(key);
    });
  }

  function queueLibraryStateSave() {
    clearTimeout(libraryStateTimer);
    libraryStateTimer = setTimeout(function () {
      libraryStateTimer = 0;
      saveLibraryState();
    }, 150);
  }

  function saveLibraryState() {
    if (new URL(location.href).searchParams.get("inbox") === "1") return;
    clearTimeout(libraryStateTimer);
    libraryStateTimer = 0;
    performanceStats.stateWrites += 1;
    var state = {
      q: search && search.value || "",
      view: activeView,
      org: activeOrg,
      category: activeCategory,
      sort: sort && sort.value || "recent",
      scrollY: Math.max(0, window.scrollY || window.pageYOffset || 0)
    };
    try {
      var url = new URL(location.href);
      collectionParams.forEach(function (key) { state[key] = url.searchParams.get(key); });
      writeFilters(url, state);
      history.replaceState(history.state, "", url);
    } catch (_error) {}
    try { sessionStorage.setItem("artifact-library-state", JSON.stringify(state)); } catch (_error) {}
  }

  document.addEventListener("workspace-layout-change", function () {
    saveLibraryState();
    applyFilters();
  });

  function pressOnly(selector, active) {
    document.querySelectorAll(selector).forEach(function (button) {
      button.setAttribute("aria-pressed", button === active ? "true" : "false");
    });
  }

  function setText(node, value) {
    if (node && node.textContent !== value) node.textContent = value;
  }

  function destinationHref(view, folder, resetSearch) {
    var url = new URL(location.href);
    var target = new URL(url.pathname, url);
    if (url.searchParams.has("browse")) target.searchParams.set("browse", url.searchParams.get("browse"));
    writeFilters(target, {
      q: resetSearch ? "" : search && search.value || "", view: view === "uncollected" ? "all" : view,
      org: activeOrg, category: resetSearch ? "all" : activeCategory, sort: sort && sort.value || "recent"
    });
    // Folder presentation belongs to Folders. Scope links start a clean grid.
    if (folder) target.searchParams.set("collection", folder);
    if (view === "uncollected") target.searchParams.set("collectionStatus", "uncollected");
    return target.pathname + target.search;
  }

  function foldersReturnHref(studio) {
    // The Studio header remembers which artifact opened Browse.
    if (studio && studioReturn?.pathname !== "/" && studioReturn?.origin === location.origin) {
      return studioReturn.href;
    }
    var target = new URL(location.href);
    var previous = history.state?.foldersReturn || target.searchParams.get("foldersReturn");
    if (typeof previous === "string") {
      try {
        var saved = new URL(previous, location.href);
        if (saved.origin === location.origin && saved.pathname === "/") target = saved;
      } catch (_error) {}
    }
    for (var key of ["folders", "libraryView", "inbox", "return", "foldersReturn"]) target.searchParams.delete(key);
    if (studio) target.searchParams.set("browse", "1");
    return target.pathname + target.search;
  }

  function enterFolders(presentation) {
    if (foldersPage && !foldersPage.hidden) return;
    saveLibraryState();
    var current = new URL(location.href);
    // Keep the previous filters for Back. They have no visible controls on Folders.
    var target = new URL("/?browse=1&folders=1", current);
    if (activeOrg !== "all") target.searchParams.set("org", activeOrg);
    var view = ["reel", "sheets", "ribbons"].includes(presentation) ? presentation : "reel";
    target.searchParams.set("libraryView", view);
    var foldersReturn = current.pathname + current.search;
    target.searchParams.set("foldersReturn", foldersReturn);
    history.pushState({ foldersReturn: foldersReturn }, "", target);
    restoreLibraryDestination();
    if (presentation) window.ArtifactCollections?.setView(view, current.href);
    foldersPage?.querySelector('[data-folder-view="' + view + '"]')?.focus();
  }

  document.addEventListener("collections:rendered", function () {
    var createFolder = document.getElementById("folders-new");
    if (createFolder) createFolder.disabled = !window.ArtifactCollections?.getState().projectionReady;
    if (foldersPage && !foldersPage.hidden) {
      var selectedFolderView = window.ArtifactCollections?.getState().view;
      foldersPage.querySelectorAll("[data-folder-view]").forEach(function (tab) {
        tab.setAttribute("aria-pressed", String(tab.dataset.folderView === selectedFolderView));
      });
    }
    var folders = document.querySelectorAll("[data-rail-folder]");
    if (!folders.length) return;
    var base = destinationHref("all", null, true);
    var prefix = base + (base.includes("?") ? "&" : "?") + "collection=";
    folders.forEach(function (link) {
      var href = prefix + encodeURIComponent(link.dataset.railFolder);
      if (link.getAttribute("href") !== href) link.setAttribute("href", href);
    });
  });

  // While the rest of a large library loads, the server's totals stay on the page.
  var cardsPending = !!document.getElementById("cards-more");

  function searchTerm() { return (search && search.value || "").trim().toLowerCase(); }
  function inDestination(card) {
    return (activeOrg === "all" || card.dataset.org === activeOrg) &&
      (activeView === "all" ||
        (activeView === "favorites" && card.dataset.fav === "1") ||
        (activeView === "review" && card.dataset.needsReview === "1") ||
        (activeView === "hidden" && card.dataset.hidden === "1")) &&
      (!collectionScope || collectionScope(card.dataset.id));
  }
  function matchesResultFilters(card, term) {
    return (activeCategory === "all" || card.dataset.category === activeCategory) &&
      (!term || (card.dataset.q + " " + (card.dataset.collectionNames || "")).indexOf(term) !== -1);
  }

  function applyFilters() {
    performanceStats.filterRuns += 1;
    var term = searchTerm();
    var totals = { all: 0, favorites: 0, review: 0, hidden: 0 };
    var shown = 0;
    var inScope = 0;
    var startable = 0;
    applySort();
    visibleCards().forEach(function (card) {
      var favorite = card.dataset.fav === "1";
      var review = card.dataset.needsReview === "1";
      var hidden = card.dataset.hidden === "1";
      var orgMatch = activeOrg === "all" || card.dataset.org === activeOrg;
      if (orgMatch) {
        totals.all += 1;
        if (!hidden) startable += 1;
        if (favorite) totals.favorites += 1;
        if (review) totals.review += 1;
        if (hidden) totals.hidden += 1;
      }
      var destined = inDestination(card);
      if (destined) inScope += 1;
      var visible = destined && matchesResultFilters(card, term);
      if (card.hidden === visible) {
        card.hidden = !visible;
        performanceStats.cardVisibilityWrites += 1;
      }
      if (visible) shown += 1;
    });
    var url = new URL(location.href);
    var inboxRoute = url.searchParams.get("inbox") === "1";
    var foldersRoute = url.searchParams.get("folders") === "1" && !url.searchParams.has("collection");
    if (foldersRoute && !url.searchParams.has("libraryView")) {
      url.searchParams.set("browse", "1");
      url.searchParams.set("libraryView", "reel");
      history.replaceState(history.state, "", url);
    }
    var browse = url.searchParams.has("browse");
    var content = document.querySelector(".library-heading");
    var results = document.querySelector(".collection-results");
    if (inbox) inbox.hidden = !inboxRoute;
    if (content) content.hidden = inboxRoute || foldersRoute;
    if (results) results.hidden = inboxRoute;
    if (foldersPage) {
      foldersPage.hidden = inboxRoute || !foldersRoute;
      if (!foldersPage.hidden) {
        var back = foldersPage.querySelector(".inbox-back");
        var inStudio = document.documentElement.dataset.workspaceLayout === "studio";
        back.href = foldersReturnHref(inStudio);
        var returnLabel = inStudio ? "Studio" : "Library";
        back.textContent = "← " + returnLabel;
      }
    }
    document.documentElement.classList.toggle("gallery-browse-route", browse && !inboxRoute);
    document.documentElement.classList.toggle("gallery-folders-route", foldersRoute && !inboxRoute);
    document.documentElement.classList.toggle("gallery-inbox-route", inboxRoute);
    if (inboxRoute) {
      setText(pageTitle, "Feedback inbox");
      return;
    }
    var collections = window.ArtifactCollections?.getState();
    var folderRow = collections && (!orgFilter || collections.org === activeOrg)
      ? collections.collections.find(function (row) { return row.id === collections.selected; })
      : null;
    var unfiled = url.searchParams.get("collectionStatus") === "uncollected";
    var destination = unfiled ? "uncollected" : activeView;
    statusLinks.forEach(function (link) {
      var value = link.dataset.filterView;
      var current = !foldersRoute && !folderRow && value === destination;
      if (current) link.setAttribute("aria-current", "page");
      else link.removeAttribute("aria-current");
      if (value !== "uncollected" && !cardsPending) setText(link.querySelector("small"), String(totals[value]));
      link.setAttribute("href", destinationHref(value, null, true));
    });
    scopeLinks.forEach(function (link) {
      var value = link.dataset.scopeView;
      if (!folderRow && value === destination) {
        link.setAttribute("aria-current", "page");
        // Phones show the scopes in one scrolling row; keep the current one in view.
        var row = link.parentElement, left = link.offsetLeft - row.offsetLeft, right = left + link.offsetWidth;
        if (left < row.scrollLeft || right > row.scrollLeft + row.clientWidth) row.scrollLeft = left - 64;
      }
      else link.removeAttribute("aria-current");
      link.setAttribute("href", destinationHref(value));
    });
    var studio = document.documentElement.dataset.workspaceLayout === "studio";
    var currentLink = statusLinks.find(function (link) { return link.dataset.filterView === destination; });
    var title = currentLink?.querySelector("span")?.textContent || "All artifacts";
    if ((studio || browse) && destination === "all") title = "Browse artifacts";
    setText(pageTitle, folderRow?.name || title);
    var scopeName = !orgFilter ? memberScope : activeOrg === "all" ? "All organizations" : activeOrg;
    setText(studioKicker, folderRow ? scopeName + " · Folder" : scopeName);
    if (studioOrg) studioOrg.value = activeOrg;
    if (grid) grid.toggleAttribute("data-org-scoped", !orgFilter || activeOrg !== "all");
    if (!cardsPending) {
      setText(count?.firstElementChild, shown === inScope ? String(shown) : shown + " / " + inScope);
      setText(document.getElementById("results-unit"), shown === 1 && inScope === 1 ? " artifact" : " artifacts");
      setText(count?.lastElementChild, shown + " of " + inScope + " shown");
    }
    if (empty) empty.hidden = shown !== 0 || cardsPending;
    var filtered = !!term || activeCategory !== "all";
    var emptyMessage = "No artifacts in this organization";
    if (activeOrg === "all" && orgFilter) emptyMessage = "No artifacts in the library";
    if (folderRow || destination !== "all") emptyMessage = "No artifacts in this view";
    var emptyFolder = folderRow?.artifactCount === 0;
    setText(emptyTitle, emptyFolder ? "This folder is empty" : filtered ? "No matching artifacts" : emptyMessage);
    var firstUse = cards.length === 0;
    if (firstUse) {
      setText(emptyTitle, "No artifacts here yet");
      setText(emptyCopy, "Published artifacts appear here. Start from a starter, or publish from a connected agent.");
    } else {
      setText(emptyCopy, filtered && !emptyFolder ? "Try a different search or remove a filter." :
        destination === "favorites" ? "Use the heart on an artifact to save it here." : "");
    }
    if (emptyReset) emptyReset.hidden = !(filtered && !emptyFolder);
    if (emptyAll) emptyAll.hidden = !(shown === 0 && !filtered && destination !== "all");
    if (emptyStarters) emptyStarters.hidden = !firstUse;
    // Studio opens a visible artifact. Explain a scope where every artifact is hidden.
    setText(studioNote, studio && totals.all > 0 && startable === 0
      ? "Every artifact here is hidden. Studio opens visible artifacts, so unhide one or keep browsing."
      : "");
    queueLibraryStateSave();
    document.dispatchEvent(new CustomEvent("collections:filters-changed"));
  }

  // An explicit Browse, filter or folder address. The default address is a new Studio start.
  function hasExplicitDestination(url) {
    return ["browse", "inbox"].concat(Object.keys(filterDefaults), collectionParams).some(function (key) {
      return url.searchParams.has(key);
    });
  }

  function clearResultFilters() {
    if (search) search.value = "";
    if (sort) sort.value = "recent";
    rebuildCategoryFilter("all");
    applyFilters();
    saveLibraryState();
  }

  document.addEventListener("click", function (event) {
    var folderTab = event.target.closest("[data-folder-view]");
    if (folderTab) {
      window.ArtifactCollections?.setView(folderTab.dataset.folderView);
      return;
    }
    if (event.target.closest("#folders-new")) {
      var createButton = document.getElementById("folders-new");
      if (createButton && !createButton.disabled) window.ArtifactCollections?.launchCreate(createButton);
      return;
    }
    var foldersLink = event.target.closest("[data-gallery-folders]");
    if (foldersLink) {
      var href = new URL(foldersLink.href);
      if (activeOrg !== "all") href.searchParams.set("org", activeOrg);
      else href.searchParams.delete("org");
      foldersLink.href = href.href;
    }
    if (foldersLink && !event.ctrlKey && !event.metaKey && !event.shiftKey && !event.altKey && event.button === 0) {
      event.preventDefault();
      window.ArtifactWorkspace?.closePersonal?.({ preserveNavigation: true });
      enterFolders();
      return;
    }
    var link = event.target.closest("[data-filter-view], [data-scope-view], [data-rail-folder]");
    if (link && !event.ctrlKey && !event.metaKey && !event.shiftKey && !event.altKey && event.button === 0) {
      event.preventDefault();
      saveLibraryState();
      var workspaceNavigation = link.hasAttribute("data-filter-view") || link.hasAttribute("data-rail-folder");
      if (workspaceNavigation) window.ArtifactWorkspace?.closePersonal?.({ preserveNavigation: true });
      var href = destinationHref(
        link.dataset.filterView || link.dataset.scopeView || "all",
        link.dataset.railFolder,
        workspaceNavigation || link === allArtifacts
      );
      if (new URL(href, location.href).href !== location.href) history.pushState(null, "", href);
      restoreLibraryDestination();
    }
    if (event.target.closest("[data-reset-filters]")) clearResultFilters();
    if (event.target.closest('[data-empty-action="reset"]')) {
      clearResultFilters();
      if (search) search.focus();
    }
  });

  if (search) search.addEventListener("input", applyFilters);
  if (sort) sort.addEventListener("change", function () { sortDirty = true; applyFilters(); saveLibraryState(); });
  if (orgFilter) orgFilter.addEventListener("change", function () {
    activeOrg = orgFilter.value;
    rebuildCategoryFilter(activeCategory);
    applyFilters();
    saveLibraryState();
  });
  if (categoryFilter) categoryFilter.addEventListener("change", function () {
    if (categoryFilter.value === createCategoryValue) {
      categoryFilter.value = activeCategory;
      openCategoryDialog({ mode: "filter", org: activeOrg, restoreFocus: categoryFilter });
      return;
    }
    activeCategory = categoryFilter.value;
    applyFilters();
    saveLibraryState();
  });

