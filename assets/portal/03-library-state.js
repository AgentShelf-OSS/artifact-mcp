  // The viewer's Back link is deliberately a clean `href="/"`. Preserve a return snapshot
  // only when the viewer was opened from this library, rather than writing on every scroll.
  document.addEventListener("click", function (event) {
    var artifactLink = event.target.closest(".card a[href]");
    if (!artifactLink || artifactLink.hasAttribute("download") || /\/raw\//.test(artifactLink.pathname || "")) return;
    if (!event.ctrlKey && !event.metaKey && !event.shiftKey && !event.altKey && ["history","details","feedback"].includes(new URLSearchParams(artifactLink.search).get("panel"))) {
      const card = artifactLink.closest(".card");
      const source = artifactLink.matches(".card-history,.card-review") ? artifactLink.classList.contains("card-history") ? ".card-history" : ".card-review" : "[data-action=more]";
      history.replaceState({...history.state, panelCard:card.dataset.id, panelSource:source}, "");
      try { sessionStorage.setItem("artifact-card-panel", artifactLink.pathname + artifactLink.search); } catch (_error) {}
    }
    saveLibraryState();
    try { sessionStorage.setItem("artifact-library-return", "1"); } catch (_error) {}
  }, true);
  window.addEventListener("pagehide", function () { saveLibraryState(); });
  // A browser Back can revive this document from bfcache without rerunning restoreLibraryState.
  // Its DOM already has the prior library state, so discard the one-shot marker immediately.
  window.addEventListener("pageshow", function (event) {
    const state = history.state;
    if (state?.panelCard) {
      const card = Array.from(document.querySelectorAll(".card")).find(row => row.dataset.id === state.panelCard);
      const source = card?.querySelector(state.panelSource);
      requestAnimationFrame(() => source?.focus({preventScroll:true}));
      const {panelCard, panelSource, ...rest} = state;
      history.replaceState(rest, "");
    }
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
        requestAnimationFrame(function () { window.scrollTo(0, scrollY); });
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
  window.addEventListener("popstate", restoreLibraryDestination);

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

