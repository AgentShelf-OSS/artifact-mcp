  function rememberLibraryReturn() {
    saveLibraryState();
    try { sessionStorage.setItem("artifact-library-return", "1"); } catch (_error) {}
  }

  function restoreScrollPosition(position) {
    window.scrollTo({ top: position, left: 0, behavior: "instant" });
  }

  // Dialogs keep the current search, folder, scroll position and actual card instance.
  // Direct URLs and modified clicks still open the viewer's docked inspector.
  const cardInspector = document.getElementById("vinspector");
  const feedbackDrafts = new Map();
  let cardRequest, activeDrafts;

  // Each card owns a session-only map. An empty parent ID denotes general feedback.
  function draftField(parentId) {
    if (!parentId) return cardInspector.querySelector("#vfb-body");
    return cardInspector.querySelector('.vfb-reply-form[data-parent-id="' + CSS.escape(parentId) + '"] textarea');
  }
  cardInspector?.addEventListener("input", function (event) {
    if (!activeDrafts || !event.target.matches("#vfb-body, .vfb-reply-form textarea")) return;
    const parentId = event.target.closest(".vfb-reply-form")?.dataset.parentId || "";
    if (event.target.value) activeDrafts.set(parentId, event.target.value);
    else activeDrafts.delete(parentId);
  });
  cardInspector?.addEventListener("close", function () {
    if (cardInspector.open) return;
    activeDrafts = null;
    cardRequest?.abort();
    cardInspector.querySelector(".inspector-body").replaceChildren();
  });

  async function inspectCard(link, mode) {
    const card = link.closest(".card");
    const title = card.querySelector(".card-title").textContent.trim();
    const body = cardInspector.querySelector(".inspector-body");
    const heading = cardInspector.querySelector("#inspector-title");
    activeDrafts = null;
    const request = new AbortController();
    cardRequest?.abort();
    cardRequest = request;
    closeMenu(link.closest(".card-menu"), true);
    heading.textContent = mode === "history" ? "Version history" : mode === "feedback" ? title + " feedback" : title;
    body.textContent = "Loading…";
    cardInspector.showModal();
    function openViewer(query) {
      rememberLibraryReturn();
      cardInspector.close();
      location.assign(link.pathname + "?" + query);
    }
    try {
      const response = await fetch(link.pathname, {
        headers: { "x-artifact-inspector": "1" }, redirect: "error", signal: request.signal
      });
      // Only the trusted, autoescaped inspector fragment is valid here. Never
      // insert a sign-in response, full viewer, or raw artifact into the gallery.
      if (!response.ok || response.headers.get("x-artifact-inspector") !== "1") throw new Error();
      const fragment = await response.text();
      if (request.signal.aborted || !cardInspector.open) return;
      body.innerHTML = fragment;
      const config = body.querySelector("#shell-config").dataset;
      const panel = body.querySelector("#inspector-" + mode);
      panel.hidden = false;
      panel.setAttribute("role", "group");
      panel.setAttribute("aria-labelledby", "inspector-title");
      const draftKey = JSON.parse(config.artifactId);
      const drafts = feedbackDrafts.get(draftKey) || new Map();
      const content = window.ArtifactInspector(config, {
        announce: toast,
        onPin: () => openViewer("panel=pin"),
        onCompare: (_, revision) => openViewer("compare=" + revision),
        onPreview: (_, revision) => openViewer("panel=history&preview=" + revision),
        onDraftSent: (parentId, text) => {
          // A response can arrive after closing, reopening, or typing a newer draft.
          if (drafts.get(parentId)?.trim() !== text) return;
          drafts.delete(parentId);
          if (activeDrafts !== drafts) return;
          const field = draftField(parentId);
          if (field?.value.trim() === text) field.value = "";
        },
        onReaction: result => updateCardVote(card.dataset.id, result.vote, config.viewerIsAdmin === "1"),
        onCategory: category => updateCardCategory(card, category)
      });
      content.open(mode);
      if (mode === "feedback") {
        activeDrafts = drafts;
        feedbackDrafts.set(draftKey, drafts);
        drafts.forEach((value, parentId) => {
          const field = draftField(parentId);
          if (field) field.value = value;
        });
      }
      body.scrollTop = 0;
    } catch (_error) {
      if (request.signal.aborted || !cardInspector.open) return;
      body.textContent = "Could not load this panel. Close it and try again.";
    }
  }

  document.addEventListener("click", function (event) {
    const link = event.target.closest(".card a[href]");
    if (!link || link.hasAttribute("download") || /\/raw\//.test(link.pathname || "")) return;
    if (event.defaultPrevented || event.button || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    const mode = new URLSearchParams(link.search).get("panel");
    if (cardInspector && ["history", "details", "feedback"].includes(mode)) {
      event.preventDefault();
      inspectCard(link, mode);
      return;
    }
    rememberLibraryReturn();
  }, true);
  window.addEventListener("pagehide", function () { saveLibraryState(); });
  // A browser Back can revive this document from bfcache without rerunning restoreLibraryState.
  // Its DOM already has the prior library state, so discard the one-shot marker immediately.
  window.addEventListener("pageshow", function (event) {
    if (!event.persisted) return;
    try { sessionStorage.removeItem("artifact-library-return"); } catch (_error) {}
  });

  document.querySelectorAll("[data-layout]").forEach(function (button) {
    if (!button.closest(".layout-toggle")) return;
    button.addEventListener("click", function () {
      if (!grid) return;
      grid.dataset.layout = button.dataset.layout;
      pressOnly(".layout-toggle [data-layout]", button);
      try {
        localStorage.setItem("artifact-layout", button.dataset.layout);
      } catch (_error) {
        // Layout persistence is optional.
      }
    });
  });
  if (grid) {
    try {
      var storedLayout = localStorage.getItem("artifact-layout");
      if (storedLayout === "list") {
        var storedButton = document.querySelector('.layout-toggle [data-layout="list"]');
        if (storedButton) storedButton.click();
      }
    } catch (_error) {
      // Layout persistence is optional.
    }
  }

  function restoreLibraryState() {
    var state = null;
    var restoreScroll = false;
    try {
      var url = new URL(location.href);
      var inboxRoute = url.searchParams.get("inbox") === "1";
      var inboxReturnsToArtifact = false;
      if (inboxRoute) {
        try {
          var inboxReturnPath = url.searchParams.get("return");
          if (inboxReturnPath) {
            var inboxReturn = new URL(inboxReturnPath, location.origin);
            inboxReturnsToArtifact = inboxReturn.origin === location.origin && /^\/[A-Za-z0-9_-]+$/.test(inboxReturn.pathname);
          }
        } catch (_error) {}
      }
      var returning = sessionStorage.getItem("artifact-library-return") === "1";
      var saved = returning && JSON.parse(sessionStorage.getItem("artifact-library-state") || "null");
      if (!inboxReturnsToArtifact) sessionStorage.removeItem("artifact-library-return");
      if ([...Object.keys(filterDefaults), ...collectionParams].some(function (key) { return url.searchParams.has(key); })) {
        state = Object.fromEntries(url.searchParams.entries());
      } else if (saved) {
        state = saved;
        collectionParams.forEach(function (key) {
          if (state[key]) url.searchParams.set(key, state[key]);
        });
        history.replaceState(history.state, "", url);
        restoreScroll = true;
      }
    } catch (_error) {}
    if (!state) return null;
    readLibraryFilters(state);
    if (!restoreScroll || !Number.isFinite(Number(state.scrollY))) return null;
    var scrollY = Math.max(0, Number(state.scrollY));
    if (!state.collection && state.collectionStatus !== "uncollected") return scrollY;
    // The results can shrink while the selected folder's membership loads.
    document.addEventListener("collections:rendered", function () {
      var scope = window.ArtifactCollections?.getState();
      if (scope?.selected === state.collection || (state.collectionStatus === "uncollected" && scope?.status === "uncollected")) {
        requestAnimationFrame(function () { restoreScrollPosition(scrollY); });
      }
    }, { once: true });
    return null;
  }

  function readLibraryFilters(state) {
    if (search) search.value = state.q || "";
    if (sort) sort.value = Array.from(sort.options).some(function (option) { return option.value === state.sort; }) ? state.sort : "recent";
    var viewValue = state.view || "all";
    var viewButton = document.querySelector('[data-filter-view="' + CSS.escape(viewValue) + '"]');
    activeView = viewButton && viewValue !== "uncollected" ? viewValue : "all";
    activeOrg = orgFilter && Array.from(orgFilter.options).some(function (option) { return option.value === state.org; }) ? state.org : "all";
    if (orgFilter) orgFilter.value = activeOrg;
    rebuildCategoryFilter(state.category ?? "all");
  }

  function restoreLibraryDestination() {
    readLibraryFilters(Object.fromEntries(new URL(location.href).searchParams));
    if (window.ArtifactCollections) window.ArtifactCollections.syncLocation();
    else applyFilters();
  }
  window.addEventListener("popstate", function () {
    window.ArtifactWorkspace?.closePersonal?.({ preserveNavigation: true });
    restoreLibraryDestination();
  });

  try {
    if (sessionStorage.getItem("artifact-focus-search") === "1") {
      sessionStorage.removeItem("artifact-focus-search");
      requestAnimationFrame(function () { if (search?.getClientRects().length) search.focus({preventScroll:true}); });
    }
  } catch (_error) {}

  document.addEventListener("keydown", function (event) {
    if (event.key === "Escape") {
      if (categoryDialog && categoryDialog.open) {
        event.preventDefault();
        closeCategoryDialog();
        return;
      }
      // Let the topmost native dialog handle Escape before the underlying menu.
      if (document.querySelector("dialog[open]")) return;
      var openMenu = document.querySelector(".card-menu:not([hidden])");
      if (openMenu) {
        event.preventDefault();
        closeMenu(openMenu, true);
        return;
      }
      if (document.activeElement === search && search.value) {
        search.value = "";
        applyFilters();
      }
    }
    if (!search || event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
    if (document.querySelector("dialog[open]")) return;
    if (event.key === "/" && search.getClientRects().length && !event.target.closest("input,textarea,select,[contenteditable]")) {
      event.preventDefault();
      search.focus();
    }
  });

