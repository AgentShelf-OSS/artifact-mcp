  function setVisibilityAction(control, hidden, title) {
    control.setAttribute("aria-label", (hidden ? "Show in gallery: " : "Hide from gallery: ") + title);
    control.title = hidden ? "Show in gallery" : "Hide from gallery";
    control.innerHTML = !hidden
      ? '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m3 3 18 18"></path><path d="M10.6 6.2A10.5 10.5 0 0 1 12 6c6 0 9.5 6 9.5 6a17.7 17.7 0 0 1-3.1 3.8M6.1 6.1C3.8 7.7 2.5 10 2.5 12c0 0 3.5 6 9.5 6 1.4 0 2.7-.3 3.8-.8"></path><path d="M9.9 9.9a3 3 0 0 0 4.2 4.2"></path></svg><span>Hide</span>'
      : '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0"></path><circle cx="12" cy="12" r="2.5"></circle></svg><span>Unhide</span>';
  }

  function updateVisibility(card, control) {
    var nextHidden = card.dataset.hidden !== "1";
    var visibilityDialog = document.getElementById("visibility-dialog");
    if (visibilityDialog && visibilityDialog.open) visibilityDialog.close("confirm");
    control.disabled = true;
    jsonRequest("/" + card.dataset.id + "/visibility", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ hidden: nextHidden }),
    }).then(function (body) {
      matchingCards(card.dataset.id).forEach(function (instance) {
        instance.dataset.hidden = body.hidden ? "1" : "0";
        instance.classList.toggle("is-hidden", !!body.hidden);
        var button = instance.querySelector('[data-action="visibility"]');
        if (button) setVisibilityAction(button, body.hidden, instance.querySelector(".card-title").textContent.trim());
      });
      closeMenu(card.querySelector(".card-menu[open]"), true);
      applyFilters();
      toast(body.hidden ? "Artifact hidden from Gallery" : "Artifact shown in Gallery");
      document.dispatchEvent(new CustomEvent("artifact:updated", { detail: { id: card.dataset.id, body: body } }));
    }).catch(function (error) {
      toast(error.message || "Could not change visibility");
    }).finally(function () {
      control.disabled = false;
    });
  }

  var visibilityCard = null;
  var visibilityTrigger = null;
  var visibilityDialog = document.getElementById("visibility-dialog");
  var visibilityConfirm = document.getElementById("visibility-confirm");
  var visibilityTitle = document.getElementById("visibility-title");
  function openVisibility(card, trigger) {
    if (!visibilityDialog) return;
    visibilityCard = card;
    visibilityTrigger = trigger;
    closeMenu(trigger.closest(".card-menu"), true);
    var title = card.querySelector(".card-title").textContent.trim();
    visibilityTitle.textContent = "Hide " + title + "?";
    visibilityDialog.showModal();
    visibilityDialog.querySelector(".visibility-cancel").focus();
  }
  if (visibilityDialog) visibilityDialog.addEventListener("close", function () {
    if (visibilityDialog.open) return;
    visibilityCard = null;
    visibilityTrigger = null;
    if (visibilityConfirm) { visibilityConfirm.disabled = false; visibilityConfirm.textContent = "Hide artifact"; }
  });
  if (visibilityConfirm) visibilityConfirm.addEventListener("click", function () {
    if (!visibilityCard) return;
    var trigger = visibilityTrigger;
    visibilityConfirm.disabled = true;
    visibilityConfirm.textContent = "Saving…";
    updateVisibility(visibilityCard, trigger);
  });

  var moveDialog = document.getElementById("move-dialog");
  var moveConfirmButton = document.getElementById("move-confirm");
  var moveError = document.getElementById("move-error");
  var pendingMove = null;
  var moveOpening = null;
  var moveRequestsRunning = 0;
  var moveReloadPending = false;
  if (moveDialog) moveDialog.addEventListener("close", function () {
    pendingMove = null;
    moveConfirmButton.disabled = false;
    moveConfirmButton.textContent = "Move artifact";
    scheduleMoveReload();
  });
  if (moveConfirmButton) moveConfirmButton.addEventListener("click", function () {
    var move = pendingMove;
    if (!move || !move.card || !move.card.isConnected) return;
    var card = move.card;
    var opening = moveOpening;
    var destination = move.destination;
    var destinationCategory = card.querySelector(".category-menu").value;
    moveConfirmButton.disabled = true;
    moveConfirmButton.textContent = "Moving…";
    moveError.textContent = "";
    requestMove(card, destination, destinationCategory).then(function () {
      if (opening === moveOpening && moveDialog.open) moveDialog.close("moved");
    }).catch(function (error) {
      if (opening !== moveOpening || !moveDialog.open) {
        toast((error.message || "Could not move artifact") + ' — ' + card.querySelector(".card-title").textContent.trim());
        return;
      }
      moveConfirmButton.disabled = false;
      moveConfirmButton.textContent = "Move artifact";
      moveError.textContent = error.message || "Could not move artifact";
      moveConfirmButton.focus();
    });
  });

  function updateFavorite(card, control) {
    var nextFavorite = card.dataset.fav !== "1";
    control.disabled = true;
    jsonRequest("/" + card.dataset.id + "/react", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ favorite: nextFavorite, vote: Number(card.dataset.vote || 0) }),
    }).then(function (body) {
      var favorite = !!body.favorite;
      matchingCards(card.dataset.id).forEach(function (instance) {
        instance.dataset.fav = favorite ? "1" : "0";
        var button = instance.querySelector('[data-action="favorite"]');
        if (!button) return;
        var title = instance.querySelector(".card-title").textContent.trim();
        button.classList.toggle("active", favorite);
        button.setAttribute("aria-pressed", String(favorite));
        button.setAttribute("aria-label", (favorite ? "Remove " : "Save ") + title + (favorite ? " from favorites" : " to favorites"));
        button.title = favorite ? "Remove from favorites" : "Save to favorites";
        var text = button.querySelector("span");
        if (text) text.textContent = favorite ? "Favorited" : "Favorite";
      });
      applyFilters();
      toast(favorite ? "Saved to favorites" : "Removed from favorites");
      document.dispatchEvent(new CustomEvent("artifact:updated", { detail: { id: card.dataset.id, body: body } }));
    }).catch(function (error) {
      toast(error.message || "Could not update favorite");
    }).finally(function () {
      control.disabled = false;
    });
  }

  function matchingCards(id) {
    return document.querySelectorAll('.card[data-id="' + CSS.escape(id) + '"]');
  }

  function countCategory(org, category, change) {
    const row = (orgCategoryIndex[org] || []).find(row => row.name === category);
    if (row) row.count = Math.max(0, row.count + change);
    if (categoryDataNode) categoryDataNode.dataset.json = JSON.stringify(orgCategoryIndex);
  }

  function updateCardCategory(card, category) {
    const previous = card.dataset.category;
    if (previous === category) return;
    const org = card.dataset.org;
    registerCategoryLocally(org, category);
    // Category counts leave archived artifacts out.
    if (card.dataset.archived !== "1") {
      countCategory(org, previous, -1);
      countCategory(org, category, 1);
    }
    matchingCards(card.dataset.id).forEach(function (instance) {
      const label = instance.querySelector(".card-category");
      const prefix = (instance.querySelector(".card-title").textContent + " " + instance.dataset.org + " ").toLowerCase();
      instance.dataset.q = prefix + category.toLowerCase() + instance.dataset.q.slice(prefix.length + instance.dataset.category.toLowerCase().length);
      instance.dataset.category = category;
      label.textContent = category || "Uncategorized";
      rebuildCardCategory(instance, instance.dataset.org, category);
    });
    rebuildCategoryFilter(activeCategory);
    applyFilters();
    document.dispatchEvent(new CustomEvent("artifact:updated", { detail: { id: card.dataset.id } }));
  }

  function updateCardVote(id, vote, admin) {
    matchingCards(id).forEach(function (card) {
      const previous = Number(card.dataset.vote);
      card.dataset.vote = vote;
      let sentiment = card.querySelector(".sentiment");
      if (admin && !sentiment && vote) {
        sentiment = document.getElementById("first-reaction").content.firstElementChild.cloneNode(true);
        card.querySelector(".facts").prepend(sentiment);
      }
      let needsReview = vote < 0;
      if (sentiment) {
        const counts = Array.from(sentiment.children, item => Number(item.textContent.trim()));
        counts[1] += Number(vote > 0) - Number(previous > 0);
        counts[2] += Number(vote < 0) - Number(previous < 0);
        counts.forEach((count, index) => sentiment.children[index].lastChild.textContent = String(count));
        sentiment.setAttribute("aria-label", "Aggregate reactions: " + counts[0] + " favorites, " + counts[1] + " positive, " + counts[2] + " negative");
        needsReview = counts[2] > 0;
        if (!counts.some(Boolean)) sentiment.remove();
      } else {
        card.querySelector(".your-vote")?.remove();
        if (vote) {
          const badge = document.createElement("span");
          badge.className = "your-vote " + (vote > 0 ? "positive" : "negative");
          badge.textContent = vote > 0 ? "Approved" : "Needs work";
          card.querySelector(".facts").prepend(badge);
        }
      }
      card.dataset.needsReview = needsReview ? "1" : "0";
      const slot = card.querySelector(".card-review-slot");
      if (!needsReview) slot.replaceChildren();
      else if (!slot.firstElementChild) {
        const link = document.createElement("a");
        link.className = "card-review";
        link.href = "/" + encodeURIComponent(id) + "?panel=feedback";
        const label = admin ? "Needs review" : "Needs work";
        link.setAttribute("aria-label", label + " for " + card.querySelector(".card-title").textContent + ". Open feedback.");
        link.appendChild(document.createElement("span")).textContent = label;
        slot.appendChild(link);
      }
    });
    applyFilters();
    document.dispatchEvent(new CustomEvent("artifact:updated", { detail: { id } }));
  }

  function requestCategory(card, category) {
    return jsonRequest("/" + card.dataset.id + "/category", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ category: category }),
    }).then(function () {
      toast("Category changed to " + (category || "Uncategorized"));
      setTimeout(function () { location.reload(); }, 250);
    });
  }

  function requestMove(card, org, category) {
    moveRequestsRunning += 1;
    return jsonRequest("/" + card.dataset.id + "/move", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ org: org, category: category }),
    }).then(function () {
      moveRequestsRunning -= 1;
      toast("Artifact moved to " + org);
      moveReloadPending = true;
      scheduleMoveReload();
    }).catch(function (error) {
      moveRequestsRunning -= 1;
      scheduleMoveReload();
      throw error;
    });
  }

  // A successful move only needs a reload once no move dialog is open
  // and no move request is still running, so the reload can neither
  // close a dialog the user is working in nor cut off a request.
  function scheduleMoveReload() {
    if (!moveReloadPending || moveRequestsRunning > 0) return;
    if (moveDialog && moveDialog.open) return;
    moveReloadPending = false;
    setTimeout(function () { location.reload(); }, 250);
  }

  document.addEventListener("click", function (event) {
    var more = event.target.closest('[data-action="more"]');
    if (more) {
      openMenu(more);
      return;
    }
    if (!event.target.closest(".card-menu") && !event.target.closest('[data-action="more"]') && !event.target.closest("dialog")) {
      document.querySelectorAll(".card-menu:not([hidden])").forEach(function (menu) {
        closeMenu(menu, false);
      });
    }

    var card = event.target.closest(".card");
    if (!card) return;
    var visibility = event.target.closest('[data-action="visibility"]');
    if (visibility) {
      if (card.dataset.hidden === "1") updateVisibility(card, visibility);
      else openVisibility(card, visibility);
      return;
    }
    var favorite = event.target.closest('[data-action="favorite"]');
    if (favorite) {
      updateFavorite(card, favorite);
      return;
    }
    var share = event.target.closest('[data-action="share"]');
    if (share) {
      openShare(card, share);
      return;
    }
    var del = event.target.closest('[data-action="delete"]');
    if (del) {
      openDelete(card, del);
      return;
    }
    var moveNo = event.target.closest(".move-no");
    if (moveNo) {
      var moveConfirm = moveNo.closest(".move-confirm");
      moveConfirm.hidden = true;
      var orgMenu = card.querySelector(".org-menu");
      orgMenu.value = "";
      rebuildCardCategory(card, card.dataset.org, card.dataset.category || "");
      orgMenu.focus();
      return;
    }
    var moveYes = event.target.closest(".move-yes");
    if (moveYes && moveDialog) {
      var destination = moveYes.closest(".move-confirm").dataset.destination;
      pendingMove = {card:card, destination:destination};
      moveOpening = {};
      moveDialog.querySelector("#move-context").textContent = card.querySelector(".card-title").textContent.trim() + " · " + card.dataset.org + " → " + destination;
      moveError.textContent = "";
      moveDialog.showModal();
      moveDialog.querySelector(".move-cancel").focus();
    }
  });

  document.addEventListener("change", function (event) {
    var card = event.target.closest(".card");
    if (!card) return;
    var category = event.target.closest('[data-action="category"]');
    if (category) {
      var nextCategory = category.value;
      var orgMenu = card.querySelector(".org-menu");
      var targetOrg = orgMenu && orgMenu.value || card.dataset.org;
      if (nextCategory === createCategoryValue) {
        category.value = category.dataset.stagedCategory || "";
        openCategoryDialog({ mode: "card", org: targetOrg, card: card, restoreFocus: category });
        return;
      }
      category.dataset.stagedCategory = nextCategory;
      if (targetOrg !== card.dataset.org) {
        stageMove(card, targetOrg);
        return;
      }
      category.disabled = true;
      requestCategory(card, nextCategory).catch(function (error) {
        category.disabled = false;
        toast(error.message || "Could not change category");
      });
      return;
    }
    var org = event.target.closest('[data-action="move-org"]');
    if (org) {
      var destination = org.value || card.dataset.org;
      var confirm = card.querySelector(".move-confirm");
      if (destination === card.dataset.org) {
        confirm.hidden = true;
        rebuildCardCategory(card, card.dataset.org, card.dataset.category || "");
        return;
      }
      var available = categoryRows(destination).some(function (row) { return row.name === card.dataset.category; });
      var selected = rebuildCardCategory(card, destination, available ? card.dataset.category : "");
      stageMove(card, destination);
      card.querySelector(".category-menu").value = selected;
      card.querySelector(".category-menu").focus();
    }
  });

