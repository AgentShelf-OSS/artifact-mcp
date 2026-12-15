  function encodeViewerCsv(message) {
    if (!message || typeof message !== 'object' || Array.isArray(message) || message.type !== 'download:csv' ||
        !Object.hasOwn(message, 'filename') || !Object.hasOwn(message, 'rows') ||
        Object.keys(message).length !== 3) return null;
    const { filename, rows } = message;
    if (typeof filename !== 'string' || filename.length > 64 || filename.includes('..') ||
        !/^[A-Za-z0-9][A-Za-z0-9._-]*\.csv(?![\s\S])/.test(filename) ||
        !Array.isArray(rows) || rows.length < 1 || rows.length > 10001 ||
        !Array.isArray(rows[0]) || rows[0].length < 1 || rows[0].length > 64) return null;

    const columns = rows[0].length;
    const encoder = new TextEncoder();
    let allowance = 1024 * 1024;
    const lines = [];
    for (const row of rows) {
      if (!Array.isArray(row) || row.length !== columns) return null;
      allowance -= columns - 1 + 2; // Delimiters and CRLF.
      const cells = [];
      for (const value of row) {
        // UTF-8 takes at least one byte per UTF-16 code unit. Check before escaping or encoding.
        if (typeof value !== 'string' || value.length + 2 > allowance) return null;
        const guarded = /^[\s\uFEFF]*[=+@-]|^[\t\r\n]/.test(value) ? "'" + value : value;
        const field = '"' + guarded.replace(/"/g, '""') + '"';
        if (field.length > allowance) return null;
        allowance -= encoder.encode(field).length;
        if (allowance < 0) return null;
        cells.push(field);
      }
      lines.push(cells.join(','));
    }
    return { filename, rowCount: rows.length - 1, content: lines.join('\r\n') + '\r\n' };
  }

  function createViewerCsvBroker(frame) {
    let pending = null;
    const frameId = frame.id;
    const activeFrame = source => frame.isConnected && document.getElementById(frameId) === frame &&
      source === frame.contentWindow;

    function discard() {
      if (!pending) return;
      const request = pending;
      pending = null;
      request.changes.disconnect();
      if (request.dialog.open) request.dialog.close('cancel');
    }

    frame.addEventListener('load', discard);
    window.addEventListener('pagehide', discard);
    window.addEventListener('popstate', discard);
    window.addEventListener('hashchange', discard);
    window.navigation?.addEventListener('navigate', discard);

    async function confirmDownload(csv, source) {
      const href = window.location.href;
      const choice = window.ArtifactDialogs.confirm({
        title: 'Download CSV?',
        subject: csv.filename,
        message: `Save ${csv.rowCount} data ${csv.rowCount === 1 ? 'row' : 'rows'} and a header as a CSV file.`,
        action: 'Download CSV',
      });
      // The shared confirmation opens synchronously. The handler admits no overlapping dialog.
      const dialog = document.querySelector('dialog.artifact-confirm-dialog[open]');
      if (!dialog) return;
      const submit = dialog.querySelector('button[type="submit"]');
      let approved = false;
      submit.addEventListener('click', event => {
        if (event.isTrusted) approved = true;
        else event.preventDefault();
      });
      const changes = new MutationObserver(records => {
        if (!activeFrame(source) || records.some(record => record.target === frame)) discard();
      });
      changes.observe(frame, { attributes: true, attributeFilter: ['src', 'srcdoc', 'sandbox', 'id'] });
      changes.observe(document.body, { childList: true, subtree: true });
      const request = { dialog, changes };
      pending = request;

      try {
        const confirmed = await choice;
        if (!confirmed || !approved || pending !== request || !activeFrame(source) ||
            href !== window.location.href) return;
        const url = URL.createObjectURL(new Blob([csv.content], { type: 'text/csv;charset=utf-8' }));
        const link = document.createElement('a');
        link.href = url;
        link.download = csv.filename;
        link.hidden = true;
        document.body.appendChild(link);
        try {
          link.click();
        } finally {
          link.remove();
          setTimeout(() => URL.revokeObjectURL(url), 0);
        }
      } finally {
        if (pending === request) discard();
      }
    }

    return {
      status() { return { pending: pending !== null }; },
      handle(event) {
        if (event.data?.type !== 'download:csv') return false;
        if (pending || event.origin !== 'null' || !activeFrame(event.source) ||
            document.querySelector('dialog[open]')) return true;
        const csv = encodeViewerCsv(event.data);
        if (csv) void confirmDownload(csv, event.source);
        return true;
      },
    };
  }
