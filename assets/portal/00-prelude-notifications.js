(function () {
  "use strict";

  // Every portal mutation carries the stateless request-authenticity signal checked by the
  // server. Cross-origin scripts cannot add it to a credentialed request without CORS preflight.
  var nativeFetch = window.fetch;
  window.fetch = function portalFetch(input, init) {
    var options = init || {};
    var method = String(options.method || (input && input.method) || "GET").toUpperCase();
    if (method === "POST" || method === "PUT" || method === "PATCH" || method === "DELETE") {
      var headers = new Headers(options.headers || (input && input.headers));
      headers.set("x-artifact-mutation", "1");
      options = Object.assign({}, options, { headers: headers });
    }
    return nativeFetch.call(window, input, options);
  };

  var notifSeen = document.getElementById("notif-seen");
  var notifCount = document.querySelector(".notif-count");
  var notifMarked = false;

  function markNotificationsSeen() {
    if (notifMarked) return;
    if (notifSeen) notifSeen.disabled = true;
    fetch("/notifications/seen", { method: "POST" }).then(function (response) {
      if (!response.ok) throw new Error("Could not mark feedback as read");
      notifMarked = true;
      if (notifCount) {
        notifCount.hidden = true;
        notifCount.textContent = "0";
      }
      document.querySelectorAll(".notif-row.unread").forEach(function (row) { row.classList.remove("unread"); });
      if (notifSeen) notifSeen.textContent = "All caught up";
    }).catch(function () {
      if (notifSeen) { notifSeen.disabled = false; notifSeen.textContent = "Try again"; }
    });
  }

  if (notifSeen) notifSeen.addEventListener("click", markNotificationsSeen);

