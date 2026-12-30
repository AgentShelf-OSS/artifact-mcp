  function validDownloadFilename(filename, extensions) {
    if (typeof filename !== 'string' || filename.length > 64 || filename.includes('..')) return false;
    const suffix = extensions.map(extension => extension.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|');
    return new RegExp('^[A-Za-z0-9][A-Za-z0-9._-]*(' + suffix + ')(?![\\s\\S])').test(filename);
  }

  function encodeViewerCsv(message) {
    if (!message || typeof message !== 'object' || Array.isArray(message) || message.type !== 'download:csv' ||
        !Object.hasOwn(message, 'filename') || !Object.hasOwn(message, 'rows') ||
        Object.keys(message).length !== 3) return null;
    const { filename, rows } = message;
    if (!validDownloadFilename(filename, ['.csv']) ||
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

  const VIEWER_TEXT_TYPES = {
    '.txt': 'text/plain;charset=utf-8',
    '.md': 'text/markdown;charset=utf-8',
    '.json': 'application/json;charset=utf-8',
  };

  function encodeViewerText(message) {
    if (!message || typeof message !== 'object' || Array.isArray(message) || message.type !== 'download:text' ||
        !Object.hasOwn(message, 'filename') || !Object.hasOwn(message, 'text') ||
        Object.keys(message).length !== 3) return null;
    const { filename, text } = message;
    // UTF-8 takes at least one byte per UTF-16 code unit, so a longer string is over the cap
    // before it is encoded.
    if (!validDownloadFilename(filename, Object.keys(VIEWER_TEXT_TYPES)) ||
        typeof text !== 'string' || text.length === 0 || text.length > 1024 * 1024) return null;
    const sizeBytes = new TextEncoder().encode(text).length;
    if (sizeBytes > 1024 * 1024) return null;
    const lines = text.split('\n');
    let preview = lines.slice(0, 20).join('\n');
    // A trailing line feed ends the last line; it does not add an empty one.
    let truncated = (lines.length - (text.endsWith('\n') ? 1 : 0)) > 20;
    if (preview.length > 2000) {
      preview = preview.slice(0, 2000);
      truncated = true;
    }
    const extension = Object.keys(VIEWER_TEXT_TYPES).find(suffix => filename.endsWith(suffix));
    return { filename, mime: VIEWER_TEXT_TYPES[extension], content: text, sizeBytes, preview, truncated };
  }

  function formatViewerDownloadSize(sizeBytes) {
    if (sizeBytes < 1024) return sizeBytes + (sizeBytes === 1 ? ' byte' : ' bytes');
    const kb = sizeBytes / 1024;
    return (Number.isInteger(kb) ? String(kb) : kb.toFixed(1)) + ' KB';
  }

  function createViewerDownloadBroker(frame, onStatus) {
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

    async function confirmDownload(download, source) {
      const href = window.location.href;
      const choice = window.ArtifactDialogs.confirm({
        title: download.title,
        subject: download.filename,
        message: download.message,
        action: download.action,
      });
      // The shared confirmation opens synchronously. The handler admits no overlapping dialog.
      const dialog = document.querySelector('dialog.artifact-confirm-dialog[open]');
      if (!dialog) return;
      const preview = download.buildPreview();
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
        const url = URL.createObjectURL(new Blob([download.content], { type: download.mime }));
        const link = document.createElement('a');
        link.href = url;
        link.download = download.filename;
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

    function confirmCsv(csv, source) {
      return confirmDownload({
        filename: csv.filename,
        content: csv.content,
        mime: 'text/csv;charset=utf-8',
        title: 'Download CSV?',
        message: `Save ${csv.rowCount} data ${csv.rowCount === 1 ? 'row' : 'rows'} and a header as a CSV file.`,
        action: 'Download CSV',
        buildPreview() {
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
          return preview;
        },
      }, source);
    }

    function confirmText(file, source) {
      return confirmDownload({
        filename: file.filename,
        content: file.content,
        mime: file.mime,
        title: 'Download text file?',
        message: `Save this file (${formatViewerDownloadSize(file.sizeBytes)}).`,
        action: 'Download text file',
        buildPreview() {
          const preview = document.createElement('div');
          preview.className = 'viewer-text-preview';
          preview.tabIndex = 0;
          preview.setAttribute('role', 'region');
          preview.setAttribute('aria-label', 'Text file preview');
          const caption = document.createElement('p');
          caption.textContent = file.truncated
            ? 'Preview truncated to the first 20 lines and 2,000 characters.'
            : 'Preview';
          preview.append(caption);
          const pre = document.createElement('pre');
          pre.textContent = file.preview;
          preview.append(pre);
          return preview;
        },
      }, source);
    }

    return {
      status() { return { pending: pending !== null }; },
      handle(event) {
        const type = event.data?.type;
        if (type !== 'download:csv' && type !== 'download:text') return false;
        if (pending || event.origin !== 'null' || !activeFrame(event.source) ||
            document.querySelector('dialog[open]')) return true;
        if (type === 'download:csv') {
          const csv = encodeViewerCsv(event.data);
          if (csv) void confirmCsv(csv, event.source);
        } else {
          const file = encodeViewerText(event.data);
          if (file) void confirmText(file, event.source);
        }
        return true;
      },
    };
  }
