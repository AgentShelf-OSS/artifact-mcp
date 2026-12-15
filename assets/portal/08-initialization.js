  try {
    var currentUrl = new URL(location.href);
    if (currentUrl.searchParams.get("deleted") === "1") {
      toast("Artifact deleted");
      currentUrl.searchParams.delete("deleted");
      history.replaceState(null, "", currentUrl.pathname + currentUrl.search + currentUrl.hash);
    }
  } catch (_error) {
    // The success message is optional when URL APIs are unavailable.
  }

  // Studio keeps navigation in the workspace menu. Browse then carries this one search field,
  // the scope links and a return to Studio. Both layouts share these cards and handlers.
  var root = document.documentElement;
  var searchField = search && search.closest(".library-search");
  var headerSearchSlot = searchField && searchField.parentNode;
  var studioSearchSlot = document.getElementById("studio-search-slot");
  function placeSearch() {
    if (!searchField || !headerSearchSlot || !studioSearchSlot) return;
    var target = root.dataset.workspaceLayout === "studio" ? studioSearchSlot : headerSearchSlot;
    if (searchField.parentNode === target) return;
    var focused = document.activeElement === search;
    target.append(searchField);
    if (focused) search.focus({ preventScroll: true });
  }

  var studioReturn = document.querySelector('[data-ui="studio-return"]');
  if (studioReturn) {
    var returnPath = null;
    try {
      var from = document.referrer ? new URL(document.referrer) : null;
      if (from && from.origin === location.origin && /^\/[A-Za-z0-9_-]+$/.test(from.pathname) &&
          !/^\/(starters|settings)$/.test(from.pathname)) {
        returnPath = from.pathname;
        sessionStorage.setItem("artifact-studio-return", returnPath);
      } else {
        returnPath = sessionStorage.getItem("artifact-studio-return");
      }
    } catch (_error) {}
    function updateReturnLink() {
      var studio = root.dataset.workspaceLayout === "studio";
      var label = studio ? "Studio" : "Library";
      var returnLabel = studioReturn.querySelector("span");
      if (returnLabel) returnLabel.textContent = label;
      studioReturn.setAttribute("href", studio && returnPath && /^\/[A-Za-z0-9_-]+$/.test(returnPath) ? returnPath : "/");
      studioReturn.setAttribute("aria-label", "Back to " + label);
    }
    updateReturnLink();
    document.addEventListener("workspace-layout-change", updateReturnLink);
  }

  // The rail shortens a long account email to one line. Keep the full value on hover.
  var identity = document.querySelector(".workspace-identity > strong");
  if (identity && !identity.title) identity.title = identity.textContent.trim();

  var studioOrg = document.querySelector("[data-studio-org]");
  var navToggle = document.getElementById("workspace-nav-toggle");
  var navDrawer = document.getElementById("workspace-drawer");
  if (studioOrg && navToggle && navDrawer && orgFilter) {
    studioOrg.addEventListener("click", function () {
      if (navToggle.hidden) return;
      navToggle.click();
      if (!navDrawer.open) return;
      orgFilter.focus();
      navDrawer.addEventListener("close", function () {
        requestAnimationFrame(function () { studioOrg.focus({ preventScroll: true }); });
      }, { once: true });
    });
  }

  // A switch from the default Library address is a new Studio start: open the newest visible
  // artifact in the current scope through its authorized viewer route once the choice is saved.
  // Explicit Browse, filter and folder addresses stay in Studio Browse.
  var appearanceDialog = document.getElementById("account-appearance");
  var pendingStudioStart = false;
  window.addEventListener("workspace-layout-change", function (event) {
    pendingStudioStart = event.detail.layout === "studio" && event.detail.previousLayout === "library" &&
      !hasExplicitDestination(new URL(location.href));
  }, true);
  document.addEventListener("workspace-layout-change", placeSearch);

  function studioCandidate() {
    var best = null;
    cards.forEach(function (card) {
      if (!card.isConnected || card.hidden || card.dataset.hidden === "1") return;
      var updated = String(card.dataset.updated || "");
      var id = card.dataset.id;
      if (!best || updated > best.updated || (updated === best.updated && id < best.id)) best = { id: id, updated: updated };
    });
    return best && best.id;
  }

  function studioSaved(attempt) {
    if (root.dataset.workspaceLayout !== "studio") return Promise.resolve(false);
    return fetch("/api/me/appearance", { cache: "no-store", credentials: "same-origin" })
      .then(function (response) { return response.ok ? response.json() : null; })
      .catch(function () { return null; })
      .then(function (saved) {
        if (saved && saved.workspaceLayout === "studio") return true;
        if (attempt >= 20) return false;
        return new Promise(function (resolve) { setTimeout(resolve, 150); })
          .then(function () { return studioSaved(attempt + 1); });
      });
  }

  function startStudio() {
    var id = studioCandidate();
    if (!id) {
      if (pageTitle) pageTitle.focus({ preventScroll: true });
      return;
    }
    studioSaved(0).then(function (ready) {
      if (!ready || root.dataset.workspaceLayout !== "studio") return;
      saveLibraryState();
      try { sessionStorage.setItem("artifact-library-return", "1"); } catch (_error) {}
      location.assign("/" + encodeURIComponent(id));
    });
  }

  if (appearanceDialog) {
    appearanceDialog.addEventListener("close", function () {
      if (!pendingStudioStart || root.dataset.workspaceLayout !== "studio") return;
      pendingStudioStart = false;
      startStudio();
    });
  }
  placeSearch();

  var returnScrollY = restoreLibraryState();
  applyFilters();
  if (returnScrollY !== null) requestAnimationFrame(function () { window.scrollTo(0, returnScrollY); });

  // Collection views render the same artifact actions in a different arrangement. Keep
  // their integration on this trusted portal surface so they reuse the gallery's existing
  // request handlers, URL/history behavior, and feedback instead of copying mutations.
  window.ArtifactPortal = Object.freeze({
    getLibraryState: function () {
      return {
        q: search && search.value || "",
        view: activeView,
        org: activeOrg,
        category: activeCategory,
        sort: sort && sort.value || "recent",
        status: activeView
      };
    },
    applyFilters: applyFilters,
    revealCardPreview: revealCardPreview,
    saveLibraryState: saveLibraryState,
    getPerformanceStats: function () { return Object.assign({}, performanceStats); },
    clearFilters: function () {
      activeView = "all"; activeOrg = "all"; activeCategory = "all";
      if (search) search.value = "";
      if (sort) sort.value = "recent";
      if (orgFilter) orgFilter.value = "all";
      rebuildCategoryFilter("all");
      applyFilters();
    },
    setCollectionScope: function (predicate) { collectionScope = typeof predicate === "function" ? predicate : null; applyFilters(); },
    setArtifactLayout: function (layout) {
      var button = document.querySelector('.layout-toggle [data-layout="' + (layout === "list" ? "list" : "grid") + '"]');
      if (!grid || !button) return;
      grid.dataset.layout = button.dataset.layout;
      pressOnly(".layout-toggle [data-layout]", button);
      try { localStorage.setItem("artifact-layout", button.dataset.layout); } catch (_error) {}
    },
    clearCollectionScope: function () { collectionScope = null; applyFilters(); },
    toast: toast,
    openActions: function (trigger) {
      if (trigger && trigger.matches && trigger.matches('[data-action="more"]')) openMenu(trigger);
    },
    triggerAction: function (card, action) {
      if (!card || !action) return false;
      var target = card.querySelector('[data-action="' + CSS.escape(action) + '"]');
      if (!target) return false;
      target.click();
      return true;
    }
  });
}());
