  // ADR-0028: the archive keeps an artifact out of the library lists. Its link still opens it.
  function setArchiveAction(control, archived, title) {
    control.setAttribute("aria-label", (archived ? "Restore from archive: " : "Archive: ") + title);
    control.querySelector("span").textContent = archived ? "Restore from archive" : "Archive";
  }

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

  // The server takes 100 artifacts at a time.
  async function setArchived(ids, archived, undoing) {
    var changed = [], refused = 0, failure = "";
    try {
      for (var start = 0; start < ids.length; start += 100) {
        var body = await jsonRequest("/api/archive", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ artifactIds: ids.slice(start, start + 100), archived: archived })
        });
        changed.push(...body.changed);
        refused += body.refused.length;
      }
    } catch (error) {
      failure = error.message || "Could not change the archive";
    }
    if (changed.length) {
      changed.forEach(function (id) { markArchived(id, archived); });
      rebuildCategoryFilter(activeCategory);
      applyFilters();
      document.dispatchEvent(new CustomEvent("artifact:updated", { detail: { ids: changed } }));
    }
    var message = changed.length === 1 ? "Artifact " : changed.length + " artifacts ";
    message += archived ? "archived" : "restored";
    if (refused) message += ". " + refused + " can only be changed by the publisher";
    if (failure) message = changed.length ? message + ". " + failure : failure;
    toast(message, changed.length && !undoing && {
      label: "Undo",
      run: function () { setArchived(changed, !archived, true); }
    });
    return !failure;
  }

  document.addEventListener("click", function (event) {
    var control = event.target.closest('[data-action="archive"]');
    var card = control && control.closest(".card");
    if (!card) return;
    control.disabled = true;
    closeMenu(control.closest(".card-menu"), true);
    setArchived([card.dataset.id], card.dataset.archived !== "1").finally(function () { control.disabled = false; });
  });

