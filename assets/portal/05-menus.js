  function resetOrganize(menu) {
    var panel = menu.querySelector(".menu-organize-panel");
    if (!panel) return;
    menu.querySelector(".menu-heading").textContent = menu.dataset.title;
    panel.hidden = true;
    menu.querySelector(".menu-grid").hidden = false;
    panel.querySelector("[data-organize-category]").open = false;
  }

  function closeMenu(menu, restoreFocus) {
    if (!menu) return;
    if (menu.open) menu.close();
    menu.hidden = true;
    resetOrganize(menu);
    var card = menu.closest(".card");
    if (card) card.classList.remove("menu-open");
    var trigger = card && card.querySelector('[data-action="more"]');
    if (trigger) {
      trigger.setAttribute("aria-expanded", "false");
      if (restoreFocus) trigger.focus();
    }
  }

  var menuSequence = 0;
  function populateMenu(card, menu, trigger) {
    if (menu.firstElementChild) return;
    var titleLink = card.querySelector(".card-title a");
    var title = titleLink.textContent.trim();
    var history = card.querySelector(".card-history");
    var manage = menu.hasAttribute("data-can-manage");
    var content = document.getElementById("card-menu-template").content.cloneNode(true);
    menu.dataset.title = title;
    content.querySelector(".menu-heading").textContent = title;
    content.querySelector(".menu-details").href = titleLink.getAttribute("href") + "?panel=details";
    content.querySelector(".menu-history").href = history.getAttribute("href");
    content.querySelector(".menu-feedback").href = titleLink.getAttribute("href") + "?panel=feedback";
    content.querySelector(".menu-raw").href = "/raw/" + encodeURIComponent(card.dataset.id) + (card.querySelector(".format-badge.bundle") ? "/" : "");
    if (history.textContent.startsWith("v")) content.querySelector(".menu-history").setAttribute("aria-label", "History · " + history.textContent);
    content.querySelectorAll("[data-viewer-panel]").forEach(function (link) {
      link.href = titleLink.getAttribute("href") + "?panel=" + link.dataset.viewerPanel;
    });
    if (manage) {
      setVisibilityAction(content.querySelector(".visibility"), card.dataset.hidden === "1", title);
      setArchiveAction(content.querySelector(".archive"), card.dataset.archived === "1", title);
    } else {
      content.querySelector(".visibility")?.remove();
      content.querySelector(".archive")?.remove();
      content.querySelector(".del")?.remove();
    }
    var download = content.querySelector(".card-download");
    if (card.querySelector(".format-badge.bundle")) {
      download.remove();
    } else {
      content.querySelector(".menu-note").remove();
      download.href = "/raw/" + encodeURIComponent(card.dataset.id) + "?download";
      download.setAttribute("aria-label", "Download HTML: " + title);
    }
    var category = content.querySelector(".category-menu");
    category.dataset.canCreate = manage ? "1" : "0";
    category.setAttribute("aria-label", "Change category for " + title);
    var org = content.querySelector(".org-menu");
    if (org) {
      org.setAttribute("aria-label", "Move " + title + " to another organization");
      appendOption(org, "", card.dataset.org, true);
      Array.from(orgFilter.options).slice(1).forEach(function (option) {
        if (option.value !== card.dataset.org) appendOption(org, option.value, option.textContent, false);
      });
    }
    if (!menu.id) menu.id = "collection-card-menu-" + (++menuSequence);
    trigger.setAttribute("aria-controls", menu.id);
    menu.appendChild(content);
    rebuildCardCategory(card, card.dataset.org, card.dataset.category);
  }

  function openMenu(trigger) {
    var card = trigger.closest(".card");
    var menu = card.querySelector(".card-menu");
    document.querySelectorAll(".card-menu:not([hidden])").forEach(function (candidate) {
      if (candidate !== menu) closeMenu(candidate, false);
    });
    if (!menu.hidden) { closeMenu(menu, false); return; }
    populateMenu(card, menu, trigger);
    menu.hidden = false;
    menu.showModal();
    menu.scrollTop = 0;
    card.classList.add("menu-open");
    trigger.setAttribute("aria-expanded", "true");
    menu.querySelector(".menu-details").focus();
  }

  document.addEventListener("click", function (event) {
    if (!event.target.closest("[data-open-personal]")) return;
    var menu = event.target.closest(".card-menu[open]");
    if (menu) closeMenu(menu, true);
  }, true);

  document.addEventListener("click", function (event) {
    var menu = event.target.closest(".card-menu[open]");
    if (!menu) return;
    if (event.target === menu) {
      var rect = menu.getBoundingClientRect();
      if (event.clientX < rect.left || event.clientX > rect.right || event.clientY < rect.top || event.clientY > rect.bottom) closeMenu(menu, true);
      return;
    }
    if (event.target.closest("[data-menu-close], a[href]")) { closeMenu(menu, true); return; }
    if (event.target.closest("[data-menu-back]")) {
      var previous = menu.querySelector(".collection-folder-field").hidden ? ".menu-move" : ".menu-organize";
      resetOrganize(menu);
      menu.querySelector(previous).focus();
      return;
    }
    if (event.target.closest(".menu-organize, .menu-move")) {
      menu.querySelector(".menu-grid").hidden = true;
      var panel = menu.querySelector(".menu-organize-panel");
      var moving = !!event.target.closest(".menu-move");
      panel.hidden = false;
      menu.querySelector(".menu-heading").textContent = moving ? "Move to org" : "Organize " + menu.dataset.title;
      panel.querySelector("[data-picker-new]").hidden = moving;
      panel.querySelector(".collection-folder-field").hidden = moving;
      panel.querySelector("[data-organize-category]").open = moving;
      var org = panel.querySelector(".org-menu");
      if (org) org.closest("label").hidden = !moving;
      if (moving) org.focus();
      else {
        menu.dispatchEvent(new CustomEvent("artifact-menu:organize", { bubbles: true }));
        panel.querySelector("[data-collection-folder-option]:not(:disabled), [data-picker-new]")?.focus();
      }
    }
  });
  document.addEventListener("cancel", function (event) {
    var menu = event.target.closest(".card-menu");
    if (!menu) return;
    event.preventDefault();
    closeMenu(menu, true);
  }, true);
