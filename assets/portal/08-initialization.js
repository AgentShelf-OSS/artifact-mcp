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

  // The rail shortens a long account email to one line. Keep the full value on hover.
  var identity = document.querySelector(".workspace-identity > strong");
  if (identity && !identity.title) identity.title = identity.textContent.trim();

  // Reuse the drawer's authorized options and change handler for the phone row.
  if (studioOrg && orgFilter) {
    studioOrg.replaceChildren(...Array.from(orgFilter.options, option => option.cloneNode(true)));
    studioOrg.addEventListener("change", function () {
      orgFilter.value = studioOrg.value;
      orgFilter.dispatchEvent(new Event("change", { bubbles: true }));
    });
  }

  var returnScrollY = restoreLibraryState();
  applyFilters();
  if (returnScrollY !== null) requestAnimationFrame(function () { returnToScroll(returnScrollY); });

  // A large library arrives with its newest cards. Add the others at once, a batch at a time,
  // so the page answers input between batches. The list repeats the first cards, which are
  // skipped by ID, so nothing is missed when an artifact changes between the two requests.
  var cardsMore = document.getElementById("cards-more");
  async function loadRemainingCards() {
    var status = cardsMore.querySelector("[role=status]");
    var retry = cardsMore.querySelector("button");
    status.textContent = "Loading the rest of the library…";
    retry.hidden = true;
    try {
      var response = await fetch("/?cards=list", { cache: "no-store", credentials: "same-origin", redirect: "error", signal: AbortSignal.timeout?.(30000) });
      // Only the trusted, autoescaped card list is valid here, never a sign-in page.
      if (!response.ok || response.headers.get("x-artifact-cards") !== "1") throw new Error();
      var batches = (await response.text()).split("<!--batch-->");
      var known = new Set(cards.map(function (card) { return card.dataset.id; }));
      var holder = document.createElement("template");
      for (var batch of batches) {
        holder.innerHTML = batch;
        var term = searchTerm();
        var added = Array.from(holder.content.children).filter(function (card) { return !known.has(card.dataset.id); });
        if (!added.length) continue;
        added.forEach(function (card) {
          known.add(card.dataset.id);
          card.classList.add("settled");
          card.hidden = !(inDestination(card) && matchesResultFilters(card, term));
          cards.push(card);
        });
        grid.append(...added);
        added.forEach(revealCardPreview);
        await new Promise(function (resolve) { setTimeout(resolve, 0); });
      }
    } catch (_error) {
      status.textContent = "Could not load the rest of the library.";
      retry.hidden = false;
      return;
    }
    cardsPending = false;
    cardsMore.remove();
    sortDirty = true;
    // Folder data may have arrived first; it adds selection, dragging and folder-name search.
    document.dispatchEvent(new CustomEvent("gallery:cards-added"));
    applyFilters();
    retryScrollReturn();
  }
  if (cardsMore) {
    cardsMore.querySelector("button").addEventListener("click", loadRemainingCards);
    loadRemainingCards();
  }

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
    restoreDestination: restoreLibraryDestination,
    enterFolders: enterFolders,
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
    setArchived: setArchived,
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
