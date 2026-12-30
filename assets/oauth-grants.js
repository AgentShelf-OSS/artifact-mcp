(function () {
  'use strict';

  document.addEventListener('click', event => {
    const opener = event.target.closest('[data-open-revoke]');
    if (opener) {
      const dialog = document.getElementById(opener.dataset.openRevoke);
      if (dialog instanceof HTMLDialogElement && !dialog.open) dialog.showModal();
      return;
    }

    const closer = event.target.closest('[data-close-revoke]');
    if (closer) {
      closer.closest('dialog')?.close('cancel');
      return;
    }

    const backdrop = event.target;
    if (backdrop instanceof HTMLDialogElement && backdrop.matches('.artifact-confirm-dialog[open]')) {
      const bounds = backdrop.getBoundingClientRect();
      if (event.clientX < bounds.left || event.clientX > bounds.right ||
          event.clientY < bounds.top || event.clientY > bounds.bottom) {
        backdrop.close('cancel');
      }
    }
  });
})();
