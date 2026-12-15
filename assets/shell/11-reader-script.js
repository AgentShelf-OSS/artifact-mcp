    // Shared with the offline audiobook extractor. Keep these helpers independent of the player DOM.
    function pronunciationPlan(text, hints) {
      const segments = []; let spoken = '', cursor = 0;
      if (!Array.isArray(hints) || hints.length > 128) hints = [];
      const valid = hints.every(h => h && Number.isInteger(h.start) && Number.isInteger(h.end) && h.start >= cursor && h.end > h.start && h.end <= text.length && h.end-h.start <= 200 && typeof h.text === 'string' && h.text.trim().length > 0 && h.text.length <= 200 && !/[\u0000-\u001f]/.test(h.text) && (cursor = h.end));
      if (!valid) hints = [];
      cursor = 0;
      function add(value, start, end, replacement) {
        if (!value) return;
        segments.push({start:spoken.length,end:spoken.length+value.length,sourceStart:start,sourceEnd:end,replacement}); spoken += value;
      }
      for (const hint of hints) {
        add(text.slice(cursor,hint.start),cursor,hint.start,false);
        add(hint.text.replace(/\s+/g,' ').trim(),hint.start,hint.end,true); cursor = hint.end;
      }
      add(text.slice(cursor),cursor,text.length,false);
      return {text:spoken,segments};
    }
    function pronunciationRange(plan, start, end) {
      const first = plan.segments.find(s=>s.start<=start && start<s.end);
      const last = plan.segments.find(s=>s.start<end && end<=s.end);
      if (!first || !last) return null;
      return {start:first.replacement ? first.sourceStart : first.sourceStart+start-first.start,
        end:last.replacement ? last.sourceEnd : last.sourceStart+end-last.start};
    }
    function splitLongText(text, limit) {
      const result = [], chars = Array.from(text); let start = 0;
      while (start < chars.length) {
        let end = Math.min(start + limit, chars.length);
        if (end < chars.length) {
          for (let i = end; i > start + Math.floor(limit / 2); i--) {
            if (/\s/.test(chars[i - 1])) { end = i; break; }
          }
        }
        const value = chars.slice(start, end).join('').trim(); if (value) result.push(value); start = end;
      }
      return result;
    }
    function chunks(text, selectedVoice) {
      const limit = /^moss_/.test(selectedVoice) ? 300 : 600;
      if (!/^(pocket_|raven_)/.test(selectedVoice) || typeof Intl.Segmenter !== 'function') return splitLongText(text, limit);
      // Keep complete sentences together. Only split within a sentence when it
      // exceeds the worker chunk limit, including text without punctuation.
      const result = []; let pending = '';
      for (const { segment } of new Intl.Segmenter('en', { granularity: 'sentence' }).segment(text)) {
        const sentence = segment.trim();
        if (!sentence) continue;
        if (pending && Array.from(pending + ' ' + sentence).length > limit) { result.push(pending); pending = ''; }
        if (Array.from(sentence).length > limit) {
          const parts = splitLongText(sentence, limit); result.push(...parts.slice(0, -1)); pending = parts[parts.length - 1] || '';
        } else pending = pending ? pending + ' ' + sentence : sentence;
      }
      if (pending) result.push(pending);
      return result;
    }
    function naturalPause(entry, previous, chapterContinuation) {
      if (entry.chunk > 0 || !previous && !chapterContinuation) return 0;
      return chapterContinuation ? 1500 : entry.pause === 'none' ? 0 : entry.pause === 'scene' ? 1800 : entry.pause === 'long' || entry.pause === 'heading' ? 1200 : entry.pause === 'short' ? 300 : previous.pause === 'heading' ? 900 : entry.pause === 'segment' ? 150 : 600;
    }
    function readingQueue(blocks, cast, voiceFor) {
      return blocks.flatMap((b, index) => {
        let cursor = 0;
        const pronunciation = pronunciationPlan(b.text,b.pronunciations);
        return chunks(pronunciation.text, voiceFor({role:b.role})).map((text, chunk) => {
          const textOffset = pronunciation.text.indexOf(text, cursor);
          cursor = textOffset < 0 ? pronunciation.text.length : textOffset + text.length;
          const source = pronunciationRange(pronunciation,textOffset,textOffset+text.length);
          const sourceOffset = source?.start || 0, sourceText = source ? b.text.slice(source.start,source.end) : '';
          return {id:b.id, text, textOffset, pronunciation, sourceOffset, sourceText, block:index, ordinal:Number.isInteger(b.ordinal) ? b.ordinal : index, chunk, pause:['heading','scene','segment','none','short','long'].includes(b.pause) ? b.pause : '', role:cast && typeof b.role === 'string' && cast.roles.some(role => role.id === b.role) ? b.role : cast?.default || '', sectionLabel:typeof b.sectionLabel === 'string' ? b.sectionLabel.slice(0,120) : '', sectionEndOrdinal:Number.isInteger(b.sectionEndOrdinal) ? b.sectionEndOrdinal : blocks.length - 1};
        });
      });
    }
