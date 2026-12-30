  var shareDialog = document.getElementById("share-dialog");
  var shareTitle = document.getElementById("share-title");
  var sharePanel = shareDialog && window.ArtifactSharePanel.mount(
    shareDialog.querySelector("[data-artifact-share-panel]"),
    { publicBaseUrl: shareDialog.dataset.publicBaseUrl, fetch: window.fetch }
  );

  function openShare(card, trigger) {
    if (!sharePanel || shareDialog.open) return;
    closeMenu(trigger.closest(".card-menu"), true);
    shareTitle.textContent = "Share " + card.querySelector(".card-title").textContent.trim();
    shareDialog.showModal();
    sharePanel.open(card.dataset.id, !!card.querySelector(".card-menu[data-can-manage]"));
  }

  if (shareDialog) {
    shareDialog.addEventListener("close", function () {
      if (shareDialog.open) return;
      sharePanel.close();
    });
  }

  var deleteDialog = document.getElementById("delete-dialog");
  var deleteTitle = document.getElementById("delete-title");
  var deleteContext = document.getElementById("delete-context");
  var deleteError = document.getElementById("delete-error");
  var deleteConfirm = document.getElementById("delete-confirm");
  var deleteCard = null;
  var deleteOpening = null;

  function openDelete(card, trigger) {
    if (!deleteDialog) return;
    deleteCard = card;
    deleteOpening = {};
    closeMenu(trigger.closest(".card-menu"), true);
    var title = card.querySelector(".card-title").textContent.trim();
    deleteTitle.textContent = 'Delete "' + title + '"?';
    deleteContext.textContent = card.dataset.org + " · /" + card.dataset.id;
    deleteError.textContent = "";
    deleteDialog.showModal();
    var cancel = deleteDialog.querySelector(".delete-cancel");
    if (cancel) setTimeout(function () { cancel.focus(); }, 0);
  }

  if (deleteDialog) {
    deleteDialog.addEventListener("close", function () {
      deleteError.textContent = "";
      deleteConfirm.disabled = false;
      deleteConfirm.textContent = "Delete artifact";
      deleteCard = null;
    });
  }

  if (deleteConfirm) {
    deleteConfirm.addEventListener("click", function () {
      if (!deleteCard) return;
      var card = deleteCard;
      var opening = deleteOpening;
      deleteConfirm.disabled = true;
      deleteConfirm.textContent = "Deleting…";
      deleteError.textContent = "";
      jsonRequest("/" + card.dataset.id, { method: "DELETE", headers: { accept: "application/json" } })
        .then(function () {
          if (opening === deleteOpening && deleteDialog.open) deleteDialog.close("deleted");
          card.style.opacity = "0";
          card.style.transform = "scale(.975)";
          setTimeout(function () {
            document.querySelectorAll('.card[data-id="' + CSS.escape(card.dataset.id) + '"]').forEach(function(instance){instance.remove();});
            sortDirty = true;
            applyFilters();
            document.dispatchEvent(new CustomEvent("artifact:updated",{detail:{id:card.dataset.id,deleted:true}}));
            toast("Artifact deleted");
          }, 210);
        })
        .catch(function (error) {
          if (opening !== deleteOpening || !deleteDialog.open) {
            var titleEl = card.querySelector(".card-title");
            toast((error.message || "Could not delete artifact") + ' — ' + (titleEl ? titleEl.textContent.trim() : "artifact"));
            return;
          }
          deleteConfirm.disabled = false;
          deleteConfirm.textContent = "Delete artifact";
          deleteError.textContent = error.message || "Could not delete artifact";
          deleteConfirm.focus();
        });
    });
  }

