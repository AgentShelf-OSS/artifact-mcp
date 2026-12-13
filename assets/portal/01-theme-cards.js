
  // Keep the original lazy image as the fallback and the source for folder cards.
  // Only visible, downscaled previews need an extra bitmap.
  function smoothPreview(entry) {
    var image = entry.target;
    var preview = image.parentElement;
    if (!preview) return;
    var canvas = preview.querySelector(".pv-smooth");
    var density = window.devicePixelRatio || 1;
    var width = Math.round(entry.contentRect.width * density);
    var height = Math.round(entry.contentRect.height * density);
    var scale = Math.max(width / image.naturalWidth, height / image.naturalHeight);
    if (!width || !height || scale >= 1) {
      if (canvas) canvas.remove();
      return;
    }
    if (!canvas) {
      canvas = document.createElement("canvas");
      canvas.className = "pv-smooth";
      canvas.setAttribute("aria-hidden", "true");
    }
    canvas.width = width;
    canvas.height = height;
    var context = canvas.getContext("2d");
    if (!context) return;
    context.imageSmoothingQuality = "high";
    // Match object-fit: cover and object-position: top center.
    var drawnWidth = image.naturalWidth * scale;
    context.drawImage(image, (width - drawnWidth) / 2, 0, drawnWidth, image.naturalHeight * scale);
    if (!canvas.parentNode) image.after(canvas);
  }

  if (window.IntersectionObserver && window.ResizeObserver) {
    var sizes = new ResizeObserver(function (entries) { entries.forEach(smoothPreview); });
    var visible = new IntersectionObserver(function (entries) {
      entries.forEach(function (entry) {
        var image = entry.target;
        if (entry.isIntersecting) {
          sizes.observe(image);
        } else {
          sizes.unobserve(image);
          image.parentElement?.querySelector(".pv-smooth")?.remove();
        }
      });
    });
  }

  function revealCardPreview(card) {
    var image = card.querySelector(".pv");
    if (!image) return;
    var reveal = function () {
      card.classList.add("preview-ready");
      if (visible && image.naturalWidth) visible.observe(image);
    };
    if (image.complete && image.naturalWidth > 0) reveal();
    else {
      image.addEventListener("load", reveal, { once: true });
      image.addEventListener("error", reveal, { once: true });
    }
  }
  var cards = Array.prototype.slice.call(document.querySelectorAll(".card"));
  cards.forEach(function (card) {
    card.classList.add("settled");
    revealCardPreview(card);
  });

