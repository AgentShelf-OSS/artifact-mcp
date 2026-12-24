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
    const previewRows = [];
    let rowNumber = 0;
    for (const row of rows) {
      if (!Array.isArray(row) || row.length !== columns) return null;
      const previewRow = rowNumber < 5 ? [] : null;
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
        if (previewRow) previewRow.push(guarded.slice(0, 160));
      }
      lines.push(cells.join(','));
      if (previewRow) previewRows.push(previewRow);
      rowNumber++;
    }
    return { filename, rowCount: rows.length - 1, content: lines.join('\r\n') + '\r\n', previewRows };
  }

  function createViewerCsvBroker(frame, onStatus) {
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
      onStatus?.();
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
      const preview = document.createElement('div');
      preview.className = 'viewer-csv-preview';
      preview.tabIndex = 0;
      preview.setAttribute('role', 'region');
      preview.setAttribute('aria-label', 'CSV data preview');
      const caption = document.createElement('p');
      const shownRows = Math.max(0, csv.previewRows.length - 1);
      caption.textContent = 'Previewing ' + shownRows + ' of ' + csv.rowCount + ' data ' + (csv.rowCount === 1 ? 'row' : 'rows');
      preview.append(caption);
      const table = document.createElement('table');
      const [headers, ...dataRows] = csv.previewRows;
      const head = table.createTHead().insertRow();
      headers.forEach(value => {
        const cell = document.createElement('th');
        cell.scope = 'col';
        cell.textContent = value;
        head.append(cell);
      });
      const body = table.createTBody();
      dataRows.forEach(values => {
        const row = body.insertRow();
        values.forEach(value => {
          const cell = row.insertCell();
          cell.textContent = value;
        });
      });
      preview.append(table);
      dialog.querySelector('.artifact-confirm-body').append(preview);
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
      onStatus?.();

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
        preview.remove();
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
