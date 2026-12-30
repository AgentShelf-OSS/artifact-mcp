  // ADR-0028: the archive keeps an artifact out of the library lists. Its link still opens it.
  function setArchiveAction(control, archived, title) {
    control.setAttribute("aria-label", (archived ? "Restore from archive: " : "Archive: ") + title);
    control.querySelector("span").textContent = archived ? "Restore from archive" : "Archive";
  }

  // Tidy up suggests, and people decide. The page asks at most once a week in this browser.
  var tidyNotice = document.getElementById("tidy-notice");
  var tidyIntro = document.getElementById("tidy-intro");
  var TIDY_ASKED = "artifact-tidy-asked", TIDY_PAUSE = 7 * 24 * 60 * 60 * 1000;
  // Fewer suggestions than this can wait for the next week.
  var TIDY_MINIMUM = 5;
  var tidyDue = true;
  try { tidyDue = Date.now() - Number(localStorage.getItem(TIDY_ASKED) || 0) > TIDY_PAUSE; } catch (_error) {}
  function tidyAsked() {
    tidyDue = false;
    try { localStorage.setItem(TIDY_ASKED, String(Date.now())); } catch (_error) {}
  }
  // The server's total stands until every card has arrived.
  function showTidy(total, view) {
    if (!tidyNotice) return;
    var count = tidyNotice.querySelector("[data-library-total]");
    if (total === null) total = Number(count.textContent);
    else setText(count, String(total));
    if (view === "tidy") tidyAsked();
    document.querySelectorAll('[data-filter-view="tidy"], .studio-scope[data-scope-view="tidy"]').forEach(function (link) {
      link.hidden = !total && view !== "tidy";
    });
    tidyNotice.hidden = view !== "all" || !tidyDue || total < TIDY_MINIMUM || !!searchTerm();
    tidyIntro.hidden = view !== "tidy" || !total;
    if (grid) grid.toggleAttribute("data-tidy-view", view === "tidy");
  }
  if (tidyNotice) tidyNotice.querySelector("[data-tidy-later]").addEventListener("click", function () {
    tidyAsked();
    tidyNotice.hidden = true;
    if (pageTitle) pageTitle.focus({ preventScroll: true });
  });

  function markArchived(id, archived) {
    var counted = false;
    matchingCards(id).forEach(function (card) {
      if (!counted) countCategory(card.dataset.org, card.dataset.category, archived ? -1 : 1);
      counted = true;
      card.dataset.archived = archived ? "1" : "0";
      var control = card.querySelector('[data-action="archive"]');
      if (control) setArchiveAction(control, archived, card.querySelector(".card-title").textContent.trim());
    });
  }

  // The action is "archive", "keep" or "undo". The server takes 100 artifacts at a time.
  async function setArchived(ids, action) {
    var archived = action === "archive", changed = [], kept = 0, refused = 0, failure = "";
    try {
      for (var start = 0; start < ids.length; start += 100) {
        var body = await jsonRequest("/api/archive", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ artifactIds: ids.slice(start, start + 100), action: action })
        });
        changed.push(...body.changed);
        refused += body.refused.length;
        if (action === "keep") body.changed.concat(body.unchanged).forEach(function (id) {
          kept += 1;
          // Someone decided, so it is no longer a suggestion.
          matchingCards(id).forEach(function (card) { delete card.dataset.tidy; });
        });
      }
    } catch (error) {
      failure = error.message || "Could not change the archive";
    }
    if (changed.length || kept) {
      changed.forEach(function (id) { markArchived(id, archived); });
      rebuildCategoryFilter(activeCategory);
      applyFilters();
      document.dispatchEvent(new CustomEvent("artifact:updated", { detail: { ids: changed } }));
    }
    var done = kept || changed.length;
    var message = done === 1 ? "Artifact " : done + " artifacts ";
    message += archived ? "archived" : kept && !changed.length ? "kept in the library" : "restored";
    if (refused) message += ". " + refused + " can only be changed by the publisher";
    if (failure) message = done ? message + ". " + failure : failure;
    toast(message, changed.length && action !== "undo" && {
      label: "Undo",
      run: function () { setArchived(changed, archived ? "undo" : "archive"); }
    });
    return !failure;
  }

  document.addEventListener("click", function (event) {
    var control = event.target.closest('[data-action="archive"]');
    var card = control && control.closest(".card");
    if (!card) return;
    control.disabled = true;
    closeMenu(control.closest(".card-menu"), true);
    setArchived([card.dataset.id], card.dataset.archived === "1" ? "keep" : "archive").finally(function () { control.disabled = false; });
  });

