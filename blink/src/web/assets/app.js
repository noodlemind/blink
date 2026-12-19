(() => {
  'use strict';

  const SLASH_COMMANDS = [
    { name: '/today', desc: "show & focus today's daily note", args: false },
    { name: '/day', desc: 'open or create date (tomorrow, next week)', args: true },
    { name: '/page', desc: 'open or browse a page (live picker)', args: true },
    { name: '/search', desc: 'live search or find blocks & notes', args: false },
    { name: '/tasks', desc: 'enter tasks view', args: false },
    { name: '/pages', desc: 'browse all pages & #tags', args: false },
    { name: '/done', desc: 'complete a task (live picker)', args: true },
    { name: '/todo', desc: 'add a [ ] task (or append /todo)', args: true },
    { name: '/edit', desc: 'edit current Markdown file', args: false },
    { name: '/undo', desc: 'undo last capture or edit', args: false },
    { name: '/back', desc: 'return to the previous view', args: false },
    { name: '/forward', desc: 'return to the next view', args: false },
    { name: '/nb', desc: 'switch notebook (e.g. /nb work)', args: true },
    { name: '/help', desc: 'show composer gestures & commands', args: false },
  ];

  const FULL_DATE_FMT = new Intl.DateTimeFormat('en-US', {
    weekday: 'long',
    month: 'long',
    day: 'numeric',
    timeZone: 'UTC',
  });
  const MONTH_DAY_FMT = new Intl.DateTimeFormat('en-US', {
    month: 'short',
    day: 'numeric',
    timeZone: 'UTC',
  });

  const state = {
    meta: null,
    notebook: null,
    view: 'today', // 'today' | 'tasks' | 'pages' | 'node'
    dayDate: null,
    dayData: null,
    nodeTarget: null,
    taskFilter: 'open', // 'open' | 'p1' | 'today' | 'all'
    pagesFilter: '',
    nodes: [],
    openTasksCache: [],
    navHistory: [],
    navIndex: -1,
    navRestoring: false,
    fingerprint: null,
    syncInFlight: false,
    mutationInFlight: 0,
    carryoverOpen: false,
    drawerOpen: false,
    searchSelectedIdx: 0,
    searchHits: [],
    composer: {
      literalDates: false,
      detectedDate: null,
      detectedRecurrence: null,
      nestingTarget: null, // { rel_path, line }
      editingEntry: null,  // { rel_path, line, prefix, expected }
      notice: null,
      noticeTimer: null,
      popoverKind: null,   // 'wiki' | 'mention' | 'tag' | 'slash' | 'search' | 'done' | 'page'
      popoverItems: [],
      popoverIdx: 0,
      triggerStart: 0,
    },
    undoStack: [],
    editor: {
      active: false,
      relPath: null,
      rev: null,
      draft: '',
      dirty: false,
      conflict: null,
      diskChanged: false,
    },
    pendingCreateMode: null,
  };

  const els = {
    drawerToggle: document.getElementById('drawer-toggle'),
    drawerClose: document.getElementById('drawer-close'),
    drawerBackdrop: document.getElementById('drawer-backdrop'),
    navDrawer: document.getElementById('nav-drawer'),
    nbCrumbBtn: document.getElementById('nb-crumb-btn'),
    versionBadge: document.getElementById('version-badge'),
    themeToggle: document.getElementById('theme-toggle'),
    notebookSelect: document.getElementById('notebook-select'),
    newNotebookBtn: document.getElementById('new-notebook-btn'),
    newPageBtn: document.getElementById('new-page-btn'),
    navButtons: Array.from(document.querySelectorAll('.drawer-nav-btn[data-view]')),
    navTaskCount: document.getElementById('nav-task-count'),
    openSearchBtn: document.getElementById('open-search-btn'),
    drawerSearchBtn: document.getElementById('drawer-search-btn'),
    sidebarPagesList: document.getElementById('sidebar-pages-list'),
    syncPill: document.getElementById('sync-pill'),
    homePathLabel: document.getElementById('home-path-label'),
    captureDock: document.getElementById('capture-dock'),
    composerPopover: document.getElementById('composer-popover'),
    captureForm: document.getElementById('capture-form'),
    composerPrompt: document.getElementById('composer-prompt'),
    composerGhostLayer: document.getElementById('composer-ghost-layer'),
    captureInput: document.getElementById('capture-input'),
    composerRightTag: document.getElementById('composer-right-tag'),
    composerStatusLeft: document.getElementById('composer-status-left'),
    composerStatusRight: document.getElementById('composer-status-right'),
    authView: document.getElementById('auth-view'),
    authForm: document.getElementById('auth-form'),
    authTokenInput: document.getElementById('auth-token-input'),
    mainContent: document.getElementById('main-content'),
    searchDialog: document.getElementById('search-dialog'),
    searchCloseBtn: document.getElementById('search-close-btn'),
    searchDialogInput: document.getElementById('search-dialog-input'),
    searchDialogResults: document.getElementById('search-dialog-results'),
    newItemDialog: document.getElementById('new-item-dialog'),
    newItemForm: document.getElementById('new-item-form'),
    newItemTitle: document.getElementById('new-item-title'),
    newItemLabel: document.getElementById('new-item-label'),
    newItemInput: document.getElementById('new-item-input'),
    newItemHint: document.getElementById('new-item-hint'),
    newItemCloseBtn: document.getElementById('new-item-close-btn'),
    newItemCancelBtn: document.getElementById('new-item-cancel-btn'),
    toastRegion: document.getElementById('toast-region'),
  };

  function el(tag, attrs, children) {
    const node = document.createElement(tag);
    if (attrs) {
      for (const [k, v] of Object.entries(attrs)) {
        if (v === undefined || v === null || v === false) continue;
        if (k === 'className') node.className = v;
        else if (k === 'textContent') node.textContent = v;
        else if (k === 'value') node.value = v;
        else if (k === 'checked') node.checked = Boolean(v);
        else if (k === 'hidden') node.hidden = Boolean(v);
        else if (k.startsWith('on') && typeof v === 'function') {
          node.addEventListener(k.slice(2).toLowerCase(), v);
        } else {
          node.setAttribute(k, String(v));
        }
      }
    }
    if (children !== undefined && children !== null) {
      const list = Array.isArray(children) ? children : [children];
      for (const child of list) {
        if (child === undefined || child === null) continue;
        if (typeof child === 'string') {
          node.appendChild(document.createTextNode(child));
        } else {
          node.appendChild(child);
        }
      }
    }
    return node;
  }

  function clearNode(node) {
    while (node.firstChild) {
      node.removeChild(node.firstChild);
    }
  }

  function safeRun(promise) {
    Promise.resolve(promise).catch((err) => {
      if (err && err.message !== 'unauthorized') {
        showToast(err.message || 'Request failed');
      }
    });
  }

  let pollIntervalId = null;

  function stopPolling() {
    if (pollIntervalId !== null) {
      window.clearInterval(pollIntervalId);
      pollIntervalId = null;
    }
  }

  function startPolling() {
    if (pollIntervalId === null) {
      pollIntervalId = window.setInterval(pollSync, 2000);
    }
  }

  function showToast(msg) {
    const item = el('div', { className: 'toast', textContent: msg });
    els.toastRegion.appendChild(item);
    window.setTimeout(() => {
      item.remove();
    }, 2400);
  }

  async function api(path, options = {}) {
    const headers = { ...(options.headers || {}) };
    if (options.body !== undefined && !headers['Content-Type']) {
      headers['Content-Type'] = 'application/json';
    }
    if (
      state.notebook &&
      !headers['X-Blink-Notebook'] &&
      path !== '/api/auth' &&
      path !== '/api/notebook'
    ) {
      headers['X-Blink-Notebook'] = encodeURIComponent(state.notebook);
    }
    const resp = await fetch(path, {
      ...options,
      headers,
      credentials: 'same-origin',
    });
    const payload = await resp
      .json()
      .catch(() => ({ ok: false, error: { message: resp.statusText } }));
    if (resp.status === 401) {
      stopPolling();
      els.syncPill.textContent = 'Locked';
      els.syncPill.classList.add('is-stale');
      els.authView.hidden = false;
      els.mainContent.hidden = true;
      els.captureDock.hidden = true;
      throw new Error('unauthorized');
    }
    if (!resp.ok || payload.ok === false) {
      const err = new Error(payload?.error?.message || `Request failed (${resp.status})`);
      err.status = resp.status;
      err.code = payload?.error?.code;
      err.data = payload?.data;
      throw err;
    }
    return payload.data;
  }

  // ---- Color Scheme ----
  function getColorSchemeMeta() {
    return document.querySelector('meta[name="color-scheme"]');
  }

  function currentSystemScheme() {
    return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  }

  function currentRenderedScheme() {
    const stored = (() => {
      try {
        return localStorage.getItem('color-scheme');
      } catch {
        return null;
      }
    })();
    if (stored === 'light' || stored === 'dark') return stored;
    return currentSystemScheme();
  }

  function applyStoredScheme(val) {
    const meta = getColorSchemeMeta();
    if (!meta) return;
    meta.content = val === 'light' || val === 'dark' ? val : 'light dark';
  }

  function toggleColorScheme() {
    const target = currentRenderedScheme() === 'dark' ? 'light' : 'dark';
    const sys = currentSystemScheme();
    try {
      if (target === sys) {
        localStorage.removeItem('color-scheme');
        applyStoredScheme(null);
      } else {
        localStorage.setItem('color-scheme', target);
        applyStoredScheme(target);
      }
    } catch {
      applyStoredScheme(target);
    }
  }

  window.addEventListener('storage', (event) => {
    if (event.key === 'color-scheme') {
      applyStoredScheme(event.newValue);
    }
  });

  // ---- Native <dialog> light-dismiss fallback & close hygiene ----
  function setupDialog(dialog) {
    dialog.addEventListener('close', () => {
      dialog.returnValue = '';
    });

    if (!('closedBy' in HTMLDialogElement.prototype)) {
      const outside = (e) => {
        const r = dialog.getBoundingClientRect();
        return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
      };
      let pressedOutside = false;
      dialog.addEventListener('pointerdown', (e) => {
        pressedOutside = outside(e);
      });
      dialog.addEventListener('pointerup', (e) => {
        if (pressedOutside && outside(e)) {
          dialog.close();
        }
      });
    }
  }

  // ---- Slide-over Navigation Drawer ----
  let drawerReturnFocus = null;

  function getDrawerFocusable() {
    return Array.from(
      els.navDrawer.querySelectorAll(
        'button:not([disabled]), select:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])',
      ),
    ).filter((node) => node.offsetParent !== null);
  }

  function setDrawerOpen(open) {
    if (open && !state.drawerOpen) {
      drawerReturnFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    }
    state.drawerOpen = open;
    els.navDrawer.hidden = !open;
    els.drawerBackdrop.hidden = !open;
    els.drawerToggle.setAttribute('aria-expanded', open ? 'true' : 'false');
    if (open) {
      const focusable = getDrawerFocusable();
      if (focusable.length > 0) {
        focusable[0].focus();
      }
    } else if (drawerReturnFocus) {
      const target = drawerReturnFocus.isConnected ? drawerReturnFocus : els.drawerToggle;
      drawerReturnFocus = null;
      target.focus();
    }
  }

  els.navDrawer.addEventListener('keydown', (e) => {
    if (!state.drawerOpen || e.key !== 'Tab') return;
    const focusable = getDrawerFocusable();
    if (focusable.length === 0) return;
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (e.shiftKey && document.activeElement === first) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    }
  });

  // ---- Date Formatting ----
  function formatFullDate(iso) {
    if (!/^\d{4}-\d{2}-\d{2}$/.test(iso || '')) return iso || '';
    const [y, m, d] = iso.split('-').map(Number);
    const dt = new Date(Date.UTC(y, m - 1, d));
    return FULL_DATE_FMT.format(dt);
  }

  function formatShortDue(iso) {
    if (!iso) return '';
    const today = state.meta?.today;
    if (today && iso === today) return 'Today';
    if (today && iso === shiftDate(today, 1)) return 'Tomorrow';
    if (today && iso === shiftDate(today, -1)) return 'Yesterday';
    if (/^\d{4}-\d{2}-\d{2}$/.test(iso)) {
      const [y, m, d] = iso.split('-').map(Number);
      const dt = new Date(Date.UTC(y, m - 1, d));
      return MONTH_DAY_FMT.format(dt);
    }
    return iso;
  }

  function shiftDate(iso, deltaDays) {
    const [y, m, d] = iso.split('-').map(Number);
    const dt = new Date(Date.UTC(y, m - 1, d + deltaDays));
    return dt.toISOString().slice(0, 10);
  }

  function stripInternalRefs(text) {
    return String(text || '').replace(/\s+\^[a-f0-9]{4,16}(?=\s|$)/gi, '');
  }

  // ---- Safe Markdown & Inline Token Renderer (no innerHTML) ----
  function appendInlineTokens(parent, rawText) {
    const text = stripInternalRefs(rawText);
    const tokenRe =
      /(`[^`]+`|\[\[[^[\]]+\]\]|#\[[^[\]]+\]|@\[[^[\]]+\]|#[A-Za-z0-9_/-]+|@[A-Za-z0-9_.-]+|\[[^[\]]+\]\(https?:\/\/[^\s)]+\)|https?:\/\/[^\s<>()]+|\*\*[^*]+\*\*|\*[^*]+\*)/g;
    let last = 0;
    let m;
    while ((m = tokenRe.exec(text)) !== null) {
      if (m.index > last) {
        parent.appendChild(document.createTextNode(text.slice(last, m.index)));
      }
      const tok = m[0];
      if (tok.startsWith('`') && tok.endsWith('`') && tok.length >= 2) {
        parent.appendChild(el('code', { textContent: tok.slice(1, -1) }));
      } else if (tok.startsWith('[[') && tok.endsWith(']]')) {
        const inner = tok.slice(2, -2);
        const [target, alias] = inner.split('|');
        const label = (alias || target).trim();
        const dest = target.trim();
        parent.appendChild(
          el(
            'button',
            {
              type: 'button',
              className: 'wikilink-btn',
              onClick: () => safeRun(openTargetOrDate(dest)),
            },
            [
              el('span', { className: 'wikilink-bracket', textContent: '[[' }),
              el('span', { className: 'wikilink-label', textContent: label }),
              el('span', { className: 'wikilink-bracket', textContent: ']]' }),
            ],
          ),
        );
      } else if (tok === '#p1' || tok === '#p2' || tok === '#p3') {
        parent.appendChild(el('span', { className: 'prio-inline', textContent: tok }));
      } else if (tok.startsWith('#[') && tok.endsWith(']')) {
        const tag = tok.slice(2, -1).trim();
        parent.appendChild(
          el('button', {
            type: 'button',
            className: 'tag-chip',
            textContent: `#${tag}`,
            onClick: () => safeRun(openNode(tag)),
          }),
        );
      } else if (tok.startsWith('#')) {
        const tag = tok.slice(1);
        parent.appendChild(
          el('button', {
            type: 'button',
            className: 'tag-chip',
            textContent: tok,
            onClick: () => safeRun(openNode(tag)),
          }),
        );
      } else if (tok.startsWith('@')) {
        const who = tok.startsWith('@[') && tok.endsWith(']') ? tok.slice(2, -1) : tok.slice(1);
        parent.appendChild(
          el('button', {
            type: 'button',
            className: 'mention-chip',
            textContent: tok,
            onClick: () => safeRun(openTargetOrDate(who)),
          }),
        );
      } else if (tok.startsWith('[') && tok.includes('](')) {
        const splitIdx = tok.indexOf('](');
        const label = tok.slice(1, splitIdx);
        const url = tok.slice(splitIdx + 2, -1);
        parent.appendChild(
          el('a', {
            href: url,
            target: '_blank',
            rel: 'noopener noreferrer',
            textContent: label,
          }),
        );
      } else if (tok.startsWith('http://') || tok.startsWith('https://')) {
        parent.appendChild(
          el('a', {
            href: tok,
            target: '_blank',
            rel: 'noopener noreferrer',
            textContent: tok,
          }),
        );
      } else if (tok.startsWith('**') && tok.endsWith('**')) {
        const b = el('strong');
        appendInlineTokens(b, tok.slice(2, -2));
        parent.appendChild(b);
      } else if (tok.startsWith('*') && tok.endsWith('*')) {
        const em = el('em');
        appendInlineTokens(em, tok.slice(1, -1));
        parent.appendChild(em);
      } else {
        parent.appendChild(document.createTextNode(tok));
      }
      last = tokenRe.lastIndex;
    }
    if (last < text.length) {
      parent.appendChild(document.createTextNode(text.slice(last)));
    }
  }

  function stripFrontmatter(md) {
    const lines = String(md || '').split(/\r?\n/);
    if (lines[0] !== '---') return lines;
    for (let i = 1; i < lines.length; i += 1) {
      if (lines[i] === '---' || lines[i] === '...') {
        return lines.slice(i + 1);
      }
    }
    return lines;
  }

  function renderMarkdown(container, rawMarkdown) {
    const lines = stripFrontmatter(rawMarkdown);
    const root = el('div', { className: 'md-prose' });
    let i = 0;

    while (i < lines.length) {
      const line = lines[i];
      const trimmed = line.trim();

      if (!trimmed) {
        i += 1;
        continue;
      }

      if (trimmed.startsWith('```')) {
        const codeLines = [];
        i += 1;
        while (i < lines.length && !lines[i].trim().startsWith('```')) {
          codeLines.push(lines[i]);
          i += 1;
        }
        i += 1;
        root.appendChild(el('pre', null, el('code', { textContent: codeLines.join('\n') })));
        continue;
      }

      if (/^---+$/.test(trimmed)) {
        root.appendChild(el('hr'));
        i += 1;
        continue;
      }

      const headingMatch = trimmed.match(/^(#{1,6})\s+(.+)$/);
      if (headingMatch) {
        const level = Math.min(4, headingMatch[1].length);
        const h = el(`h${level}`);
        appendInlineTokens(h, headingMatch[2]);
        root.appendChild(h);
        i += 1;
        continue;
      }

      if (trimmed.startsWith('>')) {
        const bq = el('blockquote');
        while (i < lines.length && lines[i].trim().startsWith('>')) {
          const p = el('p');
          appendInlineTokens(p, lines[i].trim().replace(/^>\s?/, ''));
          bq.appendChild(p);
          i += 1;
        }
        root.appendChild(bq);
        continue;
      }

      if (/^[-*]\s+/.test(trimmed)) {
        const stack = [{ indent: -1, ul: el('ul'), lastLi: null }];
        while (i < lines.length && /^\s*[-*]\s+/.test(lines[i])) {
          const rawLine = lines[i];
          const indent = (rawLine.match(/^\s*/) || [''])[0].length;
          const itemText = stripInternalRefs(rawLine.replace(/^\s*[-*]\s+/, ''));

          while (stack.length > 1 && indent < stack[stack.length - 1].indent) {
            stack.pop();
          }
          if (indent > stack[stack.length - 1].indent && stack[stack.length - 1].lastLi) {
            const nestedUl = el('ul');
            stack[stack.length - 1].lastLi.appendChild(nestedUl);
            stack.push({ indent, ul: nestedUl, lastLi: null });
          }

          const curLevel = stack[stack.length - 1];
          if (curLevel.indent === -1) curLevel.indent = indent;
          const li = el('li');
          appendInlineTokens(li, itemText);
          curLevel.ul.appendChild(li);
          curLevel.lastLi = li;
          i += 1;
        }
        root.appendChild(stack[0].ul);
        continue;
      }

      if (/^\d+\.\s+/.test(trimmed)) {
        const ol = el('ol');
        while (i < lines.length && /^\s*\d+\.\s+/.test(lines[i])) {
          const itemText = lines[i].replace(/^\s*\d+\.\s+/, '');
          const li = el('li');
          appendInlineTokens(li, itemText);
          ol.appendChild(li);
          i += 1;
        }
        root.appendChild(ol);
        continue;
      }

      const paraLines = [];
      while (
        i < lines.length &&
        lines[i].trim() &&
        !/^(#{1,6}\s+|```|>|[-*]\s+|\d+\.\s+|---+$)/.test(lines[i].trim())
      ) {
        paraLines.push(lines[i].trim());
        i += 1;
      }
      const p = el('p');
      appendInlineTokens(p, paraLines.join(' '));
      root.appendChild(p);
    }

    container.appendChild(root);
  }

  function extractEntryTimeAndCleanBody(body) {
    const rawLines = String(body || '').split(/\r?\n/);
    if (rawLines.length === 0) return { time: null, cleanBody: '' };
    const first = rawLines[0];
    const m = first.match(/^\s*[-*]\s+(?:\*\*)?(\d{1,2}:\d{2})(?:\*\*)?\s+(.*)$/);
    if (m) {
      const rest = [m[2], ...rawLines.slice(1)].join('\n').trim();
      return { time: m[1].padStart(5, '0'), cleanBody: rest };
    }
    const strippedBullet = first.replace(/^\s*[-*]\s+/, '');
    return {
      time: null,
      cleanBody: [strippedBullet, ...rawLines.slice(1)].join('\n').trim(),
    };
  }

  function isStandaloneCheckboxEntry(body) {
    const lines = String(body || '')
      .trim()
      .split(/\r?\n/)
      .filter((l) => l.trim().length > 0);
    return lines.length === 1 && /^\s*[-*]\s+\[[ xX]\]\s+/.test(lines[0]);
  }

  function openTargetOrDate(target) {
    if (/^\d{4}-\d{2}-\d{2}$/.test(target)) {
      openDay(target);
    } else {
      openNode(target);
    }
  }

  function setActiveNav(viewName) {
    for (const btn of els.navButtons) {
      btn.classList.toggle('is-active', btn.dataset.view === viewName);
    }
  }

  function resetEditor() {
    state.editor = {
      active: false,
      relPath: null,
      rev: null,
      draft: '',
      dirty: false,
      conflict: null,
      diskChanged: false,
    };
  }

  // ---- Composer State, Chrome & Popovers ----
  let datePreviewSeq = 0;

  function formatMonthDay(iso) {
    if (!/^\d{4}-\d{2}-\d{2}$/.test(iso || '')) return iso || '';
    const [y, m, d] = iso.split('-').map(Number);
    const dt = new Date(Date.UTC(y, m - 1, d));
    return MONTH_DAY_FMT.format(dt);
  }

  function isTaskPrefix(trimmed) {
    const afterBullet = trimmed.replace(/^[-*]\s*/, '');
    return /^\[ ?\](?:$|\s)/.test(afterBullet);
  }

  function convertTrailingTodoText(raw) {
    const trimmedEnd = raw.replace(/\s+$/, '');
    if (!trimmedEnd || (trimmedEnd.startsWith('/') && !trimmedEnd.startsWith('//'))) {
      return null;
    }
    const m = trimmedEnd.match(/^(.*?)\s+\/todo$/i);
    if (!m || !m[1].trim()) return null;
    const body = m[1].trimStart();
    if (isTaskPrefix(body)) return body;
    return `[ ] ${body}`;
  }

  function hasDetectedDateOrRecurrence() {
    return Boolean(state.composer.detectedDate || state.composer.detectedRecurrence);
  }

  function clearDatePreview() {
    datePreviewSeq += 1;
    state.composer.detectedDate = null;
    state.composer.detectedRecurrence = null;
  }

  function setComposerNotice(msg) {
    state.composer.notice = msg;
    if (state.composer.noticeTimer) {
      window.clearTimeout(state.composer.noticeTimer);
    }
    state.composer.noticeTimer = window.setTimeout(() => {
      state.composer.notice = null;
      state.composer.noticeTimer = null;
      renderComposerChrome();
    }, 2400);
    renderComposerChrome();
  }

  function syncCaptureTextareaHeight() {
    els.captureInput.style.height = 'auto';
    els.captureInput.style.height = `${Math.min(150, els.captureInput.scrollHeight)}px`;
  }

  function getGhostSlashSuffix(val, caret) {
    if (caret !== val.length || val.length < 2 || val.includes('\n') || val.includes(' ')) {
      return '';
    }
    if (!val.startsWith('/') || val.startsWith('//')) return '';
    const needle = val.toLowerCase();
    const match = SLASH_COMMANDS.find((c) => c.name.startsWith(needle));
    if (!match || match.name.length <= val.length) return '';
    return match.name.slice(val.length);
  }

  function renderComposerGhostLayer(val, caret, explicitSearch) {
    clearNode(els.composerGhostLayer);
    els.composerGhostLayer.scrollTop = els.captureInput.scrollTop;
    if (!val) return;

    const ghostSuffix = explicitSearch ? '' : getGhostSlashSuffix(val, caret);
    if (ghostSuffix) {
      els.composerGhostLayer.appendChild(document.createTextNode(val));
      els.composerGhostLayer.appendChild(
        el('span', { className: 'ghost-suffix', textContent: ghostSuffix }),
      );
      return;
    }

    const span =
      !explicitSearch && !state.composer.literalDates && !val.includes('\n')
        ? state.composer.detectedRecurrence || state.composer.detectedDate
        : null;
    if (
      span &&
      Number.isInteger(span.start_utf16) &&
      Number.isInteger(span.end_utf16) &&
      span.start_utf16 >= 0 &&
      span.end_utf16 > span.start_utf16 &&
      span.end_utf16 <= val.length
    ) {
      els.composerGhostLayer.appendChild(
        document.createTextNode(val.slice(0, span.start_utf16)),
      );
      els.composerGhostLayer.appendChild(
        el('span', {
          className: 'date-underline',
          textContent: val.slice(span.start_utf16, span.end_utf16),
        }),
      );
      els.composerGhostLayer.appendChild(document.createTextNode(val.slice(span.end_utf16)));
    }
  }

  function renderComposerChrome() {
    const val = els.captureInput.value;
    const caret = els.captureInput.selectionStart ?? val.length;
    const trimmed = val.trimStart();
    const explicitSearch = !state.composer.editingEntry && !val.includes('\n') && val.startsWith('?');
    const isTask =
      !explicitSearch &&
      (isTaskPrefix(trimmed) ||
        trimmed.toLowerCase().startsWith('/todo ') ||
        /\s+\/todo(?:\s|$)/i.test(trimmed));
    const isForceCapture = !explicitSearch && trimmed.startsWith('++');
    const isCmd = !explicitSearch && trimmed.startsWith('/') && !trimmed.startsWith('//');

    const popOpen = !els.composerPopover.hidden && state.composer.popoverItems.length > 0;
    const popKind = popOpen ? state.composer.popoverKind : null;
    const rec = !explicitSearch && !state.composer.literalDates ? state.composer.detectedRecurrence : null;
    const detDate = !explicitSearch && !state.composer.literalDates ? state.composer.detectedDate : null;

    let mode = 'default';
    let prompt = '›';
    if (state.composer.editingEntry) {
      mode = 'edit';
      prompt = 'editing ›';
    } else if (state.composer.nestingTarget) {
      mode = 'nest';
      prompt = 'nest ›';
    } else if (explicitSearch) {
      mode = 'search';
      prompt = '›';
    } else if (isTask) {
      mode = 'task';
      prompt = '›';
    } else if (isForceCapture) {
      mode = 'capture';
      prompt = '›';
    } else if (isCmd) {
      mode = 'cmd';
      prompt = '›';
    } else if (state.view === 'tasks') {
      prompt = 'tasks ›';
    } else if (state.view === 'pages') {
      prompt = 'pages ›';
    }

    els.captureForm.dataset.mode = mode;
    els.composerPrompt.textContent = prompt;
    renderComposerGhostLayer(val, caret, explicitSearch);

    let rightTag = '';
    if (state.composer.editingEntry) {
      if (rec) rightTag = `edit · ${rec.short_label}`;
      else if (detDate) rightTag = `edit · ${detDate.short_label}`;
      else rightTag = 'edit';
    } else if (rec) {
      rightTag = `task · ${rec.short_label}`;
    } else if (detDate) {
      rightTag = `${isTask ? 'task' : 'date'} · ${detDate.short_label}`;
    } else if (popKind === 'done') {
      rightTag = 'done';
    } else if (popKind === 'page') {
      rightTag = 'page';
    } else if (isTask) {
      rightTag = 'task';
    } else if (isForceCapture) {
      rightTag = 'capture';
    } else if (isCmd) {
      rightTag = 'cmd';
    } else if (popKind === 'search' && state.composer.popoverItems.length > 0) {
      const n = state.composer.popoverItems.length;
      rightTag = n === 1 ? '1 match' : `${n} matches`;
    } else if (state.view === 'node') {
      rightTag = 'node';
    } else if (
      state.view === 'today' &&
      state.dayDate &&
      state.meta?.today &&
      state.dayDate !== state.meta.today
    ) {
      rightTag = 'day';
    }

    els.composerRightTag.textContent = rightTag;
    els.composerRightTag.hidden = !rightTag;

    let leftStatus = '';
    let rightStatus = '';
    if (state.composer.notice) {
      leftStatus = state.composer.notice;
    } else if (popKind === 'done') {
      leftStatus = '↑↓ select · ↵ complete · esc cancel';
      rightStatus = `${state.composer.popoverItems.length} open`;
    } else if (popKind === 'tag') {
      leftStatus = '↑↓ select · ↵/tab insert · esc dismiss';
      rightStatus = '#tag';
    } else if (popKind === 'mention') {
      leftStatus = '↑↓ select · ↵/tab insert · esc dismiss';
      rightStatus = '@person';
    } else if (popKind === 'page') {
      leftStatus = '↑↓ select · ↵ open · tab complete · esc dismiss';
      rightStatus = `${state.composer.popoverItems.length} pages`;
    } else if (popKind === 'wiki') {
      leftStatus = '↑↓ select · ↵/tab insert · esc dismiss';
      rightStatus = '[[page]]';
    } else if (popKind === 'search') {
      leftStatus = '↑↓ select · ↵ open · ⌘K search';
      rightStatus = 'esc back';
    } else if (popKind === 'slash') {
      leftStatus = '↑↓ select · ↵/tab complete · esc dismiss';
      rightStatus = 'cmd';
    } else if (rec) {
      leftStatus = `↻ ${rec.canonical_phrase} · next ${formatShortDue(rec.first_date)} · esc keep literal`;
      rightStatus = 'shift+↵ nest';
    } else if (detDate) {
      leftStatus = `scheduled ${detDate.full_label} (${detDate.iso}) · esc keep literal`;
      rightStatus = 'shift+↵ nest';
    } else if (state.composer.editingEntry) {
      leftStatus = 'editing · last note';
      rightStatus = 'enter save · esc cancel';
    } else if (state.composer.nestingTarget) {
      const preview = state.composer.nestingTarget.preview;
      leftStatus = preview ? `nest · ${preview}` : 'nesting under last note';
      rightStatus = 'shift+tab / esc exit · ↵ add';
    } else if (state.view === 'today') {
      const todayIso = state.meta?.today;
      if (!state.dayDate || !todayIso || state.dayDate === todayIso) {
        leftStatus = `today · ${formatMonthDay(todayIso || state.dayDate)}`;
        rightStatus = val === '' ? '/ commands · ↑ edit · tab nest' : 'shift+↵ nest · ^c clear';
      } else {
        leftStatus = `day · ${formatShortDue(state.dayDate)} (${state.dayDate})`;
        rightStatus = val === '' ? '↑ edit · /today' : 'shift+↵ nest · ^c clear';
      }
    } else if (state.view === 'node') {
      leftStatus = `[[${state.nodeTarget || ''}]]`;
      rightStatus = val === '' ? '/edit · /today' : '^c clear';
    } else if (state.view === 'tasks') {
      leftStatus = 'tasks';
      rightStatus = val === '' ? '/today · ⌘K search' : '↵ capture · ^c clear';
    } else if (state.view === 'pages') {
      leftStatus = 'pages';
      rightStatus = val === '' ? '/page · /today' : '^c clear';
    }

    els.composerStatusLeft.textContent = leftStatus;
    els.composerStatusRight.textContent = rightStatus;
  }

  function hideComposerPopover() {
    state.composer.popoverKind = null;
    state.composer.popoverItems = [];
    state.composer.popoverIdx = 0;
    clearNode(els.composerPopover);
    els.composerPopover.hidden = true;
    els.captureInput.setAttribute('aria-expanded', 'false');
    els.captureInput.removeAttribute('aria-activedescendant');
    renderComposerChrome();
  }

  function renderComposerPopover() {
    clearNode(els.composerPopover);
    const items = state.composer.popoverItems;
    if (!items || items.length === 0) {
      els.composerPopover.hidden = true;
      els.captureInput.setAttribute('aria-expanded', 'false');
      els.captureInput.removeAttribute('aria-activedescendant');
      renderComposerChrome();
      return;
    }
    items.forEach((item, idx) => {
      const selected = idx === state.composer.popoverIdx;
      els.composerPopover.appendChild(
        el(
          'button',
          {
            id: `composer-opt-${idx}`,
            type: 'button',
            role: 'option',
            'aria-selected': selected ? 'true' : 'false',
            className: `popover-item${selected ? ' is-selected' : ''}`,
            onMousedown: (e) => {
              e.preventDefault();
              safeRun(applyPopoverSelection(idx, e.type));
            },
          },
          [
            el('span', { className: 'popover-title', textContent: item.title }),
            item.meta ? el('span', { className: 'popover-meta', textContent: item.meta }) : null,
          ],
        ),
      );
    });
    els.composerPopover.hidden = false;
    els.captureInput.setAttribute('aria-expanded', 'true');
    els.captureInput.setAttribute('aria-activedescendant', `composer-opt-${state.composer.popoverIdx}`);
    renderComposerChrome();
  }

  function suggestDatesForMention(query) {
    const q = query.trim().toLowerCase();
    const today = state.meta?.today;
    if (!today) return [];
    const candidates = [
      { word: 'today', iso: today, hint: 'today' },
      { word: 'tomorrow', iso: shiftDate(today, 1), hint: 'tomorrow' },
      { word: 'yesterday', iso: shiftDate(today, -1), hint: 'yesterday' },
    ];
    return candidates
      .filter((c) => !q || c.word.startsWith(q) || c.iso.startsWith(q))
      .map((c) => ({
        title: `[[${c.iso}]]`,
        meta: c.hint,
        value: c.iso,
        isDailyDate: true,
      }));
  }

  async function ensureOpenTasksLoaded() {
    if (state.openTasksCache && state.openTasksCache.length > 0) return state.openTasksCache;
    try {
      const data = await api('/api/tasks?include_done=0');
      state.openTasksCache = data.tasks || [];
    } catch {
      state.openTasksCache = [];
    }
    return state.openTasksCache;
  }

  function insertComposerToken(inserted) {
    const val = els.captureInput.value;
    const before = val.slice(0, state.composer.triggerStart);
    const after = val.slice(els.captureInput.selectionStart ?? val.length);
    els.captureInput.value = `${before}${inserted}${after}`;
    const pos = before.length + inserted.length;
    els.captureInput.setSelectionRange(pos, pos);
    hideComposerPopover();
    syncCaptureTextareaHeight();
    els.captureInput.focus();
    onComposerInputChange();
  }

  async function completeTaskByRef(refId, title) {
    state.mutationInFlight += 1;
    try {
      await api('/api/tasks/toggle', {
        method: 'POST',
        body: JSON.stringify({ ref_id: refId }),
      });
      state.openTasksCache = state.openTasksCache.filter((t) => t.ref_id !== refId);
      await Promise.all([refreshTaskBadge(), refreshCurrentView({ keepScroll: true })]);
      await syncFingerprintQuietly();
      setComposerNotice(`Completed: ${stripInternalRefs(title)}`);
    } catch (err) {
      showToast(err.message);
    } finally {
      state.mutationInFlight = Math.max(0, state.mutationInFlight - 1);
    }
  }

  async function applyPopoverSelection(idx, keyOrEvent) {
    const item = state.composer.popoverItems[idx];
    if (!item) return;
    const kind = state.composer.popoverKind;

    if (kind === 'wiki') {
      insertComposerToken(`[[${item.value}]] `);
      return;
    }

    if (kind === 'mention') {
      const inserted = item.isDailyDate
        ? `[[${item.value}]] `
        : item.value.includes(' ')
          ? `@[${item.value}] `
          : `@${item.value} `;
      insertComposerToken(inserted);
      return;
    }

    if (kind === 'tag') {
      insertComposerToken(`${item.value} `);
      return;
    }

    if (kind === 'page') {
      hideComposerPopover();
      if (keyOrEvent === 'Tab') {
        els.captureInput.value = `/page ${item.value}`;
        syncCaptureTextareaHeight();
        els.captureInput.focus();
        renderComposerChrome();
        return;
      }
      els.captureInput.value = '';
      syncCaptureTextareaHeight();
      clearDatePreview();
      if (item.isCreate) {
        state.mutationInFlight += 1;
        try {
          await api('/api/notes', {
            method: 'POST',
            body: JSON.stringify({ title: item.value, body: '' }),
          });
          await refreshMetaAndSidebar();
          await syncFingerprintQuietly();
          setComposerNotice(`Created [[${item.value}]]`);
        } catch (err) {
          showToast(err.message);
          return;
        } finally {
          state.mutationInFlight = Math.max(0, state.mutationInFlight - 1);
        }
      }
      await openNode(item.value);
      return;
    }

    if (kind === 'done') {
      hideComposerPopover();
      els.captureInput.value = '';
      syncCaptureTextareaHeight();
      clearDatePreview();
      await completeTaskByRef(item.ref_id, item.title);
      return;
    }

    if (kind === 'slash') {
      hideComposerPopover();
      if (item.value === '/todo') {
        els.captureInput.value = '[ ] ';
        syncCaptureTextareaHeight();
        els.captureInput.focus();
        onComposerInputChange();
        return;
      }
      if (item.args) {
        els.captureInput.value = `${item.value} `;
        syncCaptureTextareaHeight();
        els.captureInput.focus();
        onComposerInputChange();
      } else {
        els.captureInput.value = '';
        syncCaptureTextareaHeight();
        clearDatePreview();
        renderComposerChrome();
        await executeSlashCommand(item.value);
      }
      return;
    }

    if (kind === 'search') {
      hideComposerPopover();
      els.captureInput.value = '';
      syncCaptureTextareaHeight();
      clearDatePreview();
      renderComposerChrome();
      await openDocByRelPath(item.rel_path);
    }
  }

  let liveSearchTimer = null;
  let liveSearchSeq = 0;

  async function updateComposerAutocomplete() {
    const val = els.captureInput.value;
    const caret = els.captureInput.selectionStart ?? val.length;
    const before = val.slice(0, caret);

    // 1. Live ? search
    if (val.startsWith('?') && !val.includes('\n')) {
      const query = val.slice(1).trim();
      state.composer.popoverKind = 'search';
      window.clearTimeout(liveSearchTimer);
      const seq = ++liveSearchSeq;
      liveSearchTimer = window.setTimeout(async () => {
        if (!els.captureInput.value.startsWith('?')) return;
        try {
          const data = await api(`/api/search?q=${encodeURIComponent(query)}&limit=8`);
          if (seq !== liveSearchSeq || !els.captureInput.value.startsWith('?')) return;
          state.composer.popoverKind = 'search';
          state.composer.popoverItems = (data.results || []).map((r) => ({
            title: r.display,
            meta: r.rel_path.replace(/\.md$/, ''),
            rel_path: r.rel_path,
          }));
          state.composer.popoverIdx = 0;
          renderComposerPopover();
        } catch {
          if (seq === liveSearchSeq) {
            hideComposerPopover();
          }
        }
      }, 65);
      return;
    }

    // 2. Live /done picker
    if (!state.composer.editingEntry && !val.includes('\n') && /^\/done\s+/i.test(val)) {
      const needle = val.replace(/^\/done\s+/i, '').trim().toLowerCase();
      const tasks = await ensureOpenTasksLoaded();
      if (!/^\/done\s+/i.test(els.captureInput.value)) return;
      const words = needle.split(/\s+/).filter(Boolean);
      const matches = tasks
        .filter((t) => words.every((w) => t.text.toLowerCase().includes(w)))
        .slice(0, 8)
        .map((t) => ({
          title: stripInternalRefs(t.text),
          meta: t.scheduled_date ? formatShortDue(t.scheduled_date) : (t.rel_path || '').replace(/\.md$/, ''),
          ref_id: t.ref_id,
        }));
      if (matches.length > 0) {
        state.composer.popoverKind = 'done';
        state.composer.popoverItems = matches;
        state.composer.popoverIdx = 0;
        renderComposerPopover();
        return;
      }
      hideComposerPopover();
      return;
    }

    // 3. Live /page picker
    if (!state.composer.editingEntry && !val.includes('\n') && /^\/p(?:age)?\s+/i.test(val)) {
      const rawArg = val.replace(/^\/p(?:age)?\s+/i, '').trim();
      const qLower = rawArg.toLowerCase();
      const nodes = (state.nodes || []).filter((n) => n.kind !== 'virtual');
      const matches = nodes
        .filter((n) => !qLower || n.title.toLowerCase().includes(qLower))
        .slice(0, 6)
        .map((n) => ({
          title: `[[${n.title}]]`,
          meta: `${n.backlink_count} refs`,
          value: n.title,
          isCreate: false,
        }));
      const hasExact = qLower && nodes.some((n) => n.title.toLowerCase() === qLower);
      if (rawArg && !hasExact) {
        matches.push({
          title: `+ Create "${rawArg}"`,
          meta: 'new page',
          value: rawArg,
          isCreate: true,
        });
      }
      if (matches.length > 0) {
        state.composer.popoverKind = 'page';
        state.composer.popoverItems = matches;
        state.composer.popoverIdx = 0;
        renderComposerPopover();
        return;
      }
      hideComposerPopover();
      return;
    }

    // 4. Slash command autocomplete at start of line
    if (
      !state.composer.editingEntry &&
      before.startsWith('/') &&
      !before.startsWith('//') &&
      !before.includes(' ') &&
      !before.includes('\n')
    ) {
      const needle = before.toLowerCase();
      const matches = SLASH_COMMANDS.filter((c) => c.name.startsWith(needle));
      if (matches.length > 0) {
        state.composer.popoverKind = 'slash';
        state.composer.popoverItems = matches.map((c) => ({
          title: c.name,
          meta: c.desc,
          value: c.name,
          args: c.args,
        }));
        state.composer.popoverIdx = 0;
        renderComposerPopover();
        return;
      }
    }

    // 5. [[Wiki page autocomplete (including create option)
    const wikiIdx = before.lastIndexOf('[[');
    if (
      wikiIdx !== -1 &&
      !before.slice(wikiIdx + 2).includes(']]') &&
      !before.slice(wikiIdx + 2).includes('\n')
    ) {
      const rawQuery = before.slice(wikiIdx + 2);
      const qLower = rawQuery.trim().toLowerCase();
      const nodes = (state.nodes || []).filter((n) => n.kind !== 'virtual');
      const matches = nodes
        .filter((n) => !qLower || n.title.toLowerCase().includes(qLower))
        .slice(0, 6)
        .map((n) => ({
          title: `[[${n.title}]]`,
          meta: `${n.backlink_count} refs`,
          value: n.title,
        }));
      const hasExact = qLower && nodes.some((n) => n.title.toLowerCase() === qLower);
      if (rawQuery.trim() && !hasExact) {
        matches.push({
          title: `+ Create [[${rawQuery.trim()}]]`,
          meta: 'new page',
          value: rawQuery.trim(),
        });
      }
      if (matches.length > 0) {
        state.composer.popoverKind = 'wiki';
        state.composer.triggerStart = wikiIdx;
        state.composer.popoverItems = matches;
        state.composer.popoverIdx = 0;
        renderComposerPopover();
        return;
      }
    }

    // 6. @Mention & @[Multi Word] + date suggestion autocomplete
    const lineStart = before.lastIndexOf('\n') + 1;
    const curLine = before.slice(lineStart);
    const mentionBracket = curLine.match(/(?:^|\s)(@\[[^\]]*)$/);
    const mentionWord = mentionBracket ? null : curLine.match(/(?:^|\s)(@[A-Za-z0-9_.-]*)$/);
    if (mentionBracket || mentionWord) {
      const rawTok = mentionBracket ? mentionBracket[1] : mentionWord[1];
      const rawQuery = mentionBracket ? rawTok.slice(2) : rawTok.slice(1);
      const qLower = rawQuery.trim().toLowerCase();
      const nodes = (state.nodes || []).filter((n) => n.kind !== 'virtual');
      const items = nodes
        .filter((n) => !qLower || n.title.toLowerCase().includes(qLower))
        .slice(0, 5)
        .map((n) => ({
          title: n.title.includes(' ') ? `@[${n.title}]` : `@${n.title}`,
          meta: `${n.backlink_count} refs`,
          value: n.title,
          isDailyDate: false,
        }));
      for (const ds of suggestDatesForMention(rawQuery)) {
        items.push(ds);
      }
      const hasExact = qLower && nodes.some((n) => n.title.toLowerCase() === qLower);
      if (rawQuery.trim() && !hasExact) {
        const cleanName = rawQuery.trim();
        items.push({
          title: cleanName.includes(' ') ? `+ Create @[${cleanName}]` : `+ Create @${cleanName}`,
          meta: 'new page',
          value: cleanName,
          isDailyDate: false,
        });
      }
      if (items.length > 0) {
        state.composer.popoverKind = 'mention';
        state.composer.triggerStart = before.length - rawTok.length;
        state.composer.popoverItems = items.slice(0, 8);
        state.composer.popoverIdx = 0;
        renderComposerPopover();
        return;
      }
    }

    // 7. #Tag & #p1..#p3 autocomplete
    const tagMatch = before.match(/(?:^|\s)(#[A-Za-z0-9_/-]*)$/);
    if (tagMatch) {
      const rawTag = tagMatch[1];
      const needle = rawTag.slice(1).toLowerCase();
      const prios = [
        { title: '#p1', meta: 'High priority', value: '#p1' },
        { title: '#p2', meta: 'Medium priority', value: '#p2' },
        { title: '#p3', meta: 'Low priority', value: '#p3' },
      ];
      const tags = (state.nodes || [])
        .filter((n) => n.kind === 'virtual')
        .map((n) => ({
          title: `#${n.title}`,
          meta: `${n.backlink_count} refs`,
          value: n.title.includes(' ') ? `#[${n.title}]` : `#${n.title}`,
        }));
      const combined = [...prios, ...tags]
        .filter((t) => t.title.slice(1).toLowerCase().includes(needle))
        .slice(0, 8);
      if (combined.length > 0) {
        state.composer.popoverKind = 'tag';
        state.composer.triggerStart = before.length - rawTag.length;
        state.composer.popoverItems = combined;
        state.composer.popoverIdx = 0;
        renderComposerPopover();
        return;
      }
    }

    hideComposerPopover();
  }

  async function executeUndo() {
    const entry = state.undoStack.pop();
    if (!entry) {
      showToast('Nothing to undo');
      return;
    }
    const rev = entry.expect_rev || entry.prev_rev || null;
    const payload = {
      rel_path: entry.rel_path,
      content: entry.prev_content,
      ...(rev ? { expect_rev: rev } : { create_only: true }),
    };
    state.mutationInFlight += 1;
    try {
      await api('/api/doc', {
        method: 'PUT',
        body: JSON.stringify(payload),
      });
      await Promise.all([
        refreshMetaAndSidebar(),
        refreshTaskBadge(),
        refreshCurrentView({ keepScroll: true }),
      ]);
      await syncFingerprintQuietly();
      setComposerNotice('Undone');
    } catch (err) {
      if (err.status === 409) {
        setComposerNotice('Undo skipped: file changed on disk');
      } else {
        showToast(err.message);
      }
    } finally {
      state.mutationInFlight = Math.max(0, state.mutationInFlight - 1);
    }
  }

  function pushNavHistory(entry) {
    if (state.navRestoring) return;
    const key = JSON.stringify(entry);
    const cur = state.navHistory[state.navIndex];
    if (cur && JSON.stringify(cur) === key) return;
    state.navHistory = state.navHistory.slice(0, state.navIndex + 1);
    state.navHistory.push(entry);
    state.navIndex = state.navHistory.length - 1;
  }

  async function restoreNavEntry(entry) {
    state.navRestoring = true;
    try {
      if (entry.view === 'today') await openDay(entry.date);
      else if (entry.view === 'tasks') await openTasksView();
      else if (entry.view === 'pages') await openPagesView();
      else if (entry.view === 'node') await openNode(entry.target);
    } finally {
      state.navRestoring = false;
    }
  }

  async function executeSlashCommand(rawLine) {
    const parts = rawLine.trim().split(/\s+/);
    const cmd = (parts[0] || '').toLowerCase();
    const arg = rawLine.trim().slice(cmd.length).trim();

    if (cmd === '/today') {
      await openDay(state.meta?.today);
      return true;
    }
    if (cmd === '/tasks') {
      await openTasksView();
      return true;
    }
    if (cmd === '/pages') {
      await openPagesView();
      return true;
    }
    if (cmd === '/search') {
      els.captureInput.value = arg ? `?${arg}` : '?';
      syncCaptureTextareaHeight();
      els.captureInput.focus();
      onComposerInputChange();
      return true;
    }
    if (cmd === '/todo') {
      if (!arg) {
        els.captureInput.value = '[ ] ';
        syncCaptureTextareaHeight();
        els.captureInput.focus();
        onComposerInputChange();
        return true;
      }
      els.captureInput.value = `[ ] ${arg}`;
      await submitComposer();
      return true;
    }
    if (cmd === '/done') {
      const tasks = await ensureOpenTasksLoaded();
      const words = arg.toLowerCase().split(/\s+/).filter(Boolean);
      const matches = tasks.filter((t) =>
        words.every((w) => t.text.toLowerCase().includes(w)),
      );
      if (matches.length === 1) {
        await completeTaskByRef(matches[0].ref_id, matches[0].text);
        return true;
      }
      if (matches.length > 0) {
        els.captureInput.value = arg ? `/done ${arg}` : '/done ';
        syncCaptureTextareaHeight();
        els.captureInput.focus();
        safeRun(updateComposerAutocomplete());
        return true;
      }
      setComposerNotice('No matching open task');
      return true;
    }
    if (cmd === '/back') {
      if (state.navIndex > 0) {
        state.navIndex -= 1;
        await restoreNavEntry(state.navHistory[state.navIndex]);
      } else {
        setComposerNotice('At earliest view');
      }
      return true;
    }
    if (cmd === '/forward') {
      if (state.navIndex + 1 < state.navHistory.length) {
        state.navIndex += 1;
        await restoreNavEntry(state.navHistory[state.navIndex]);
      } else {
        setComposerNotice('At latest view');
      }
      return true;
    }
    if (cmd === '/help') {
      setComposerNotice('[] task · [[page]] · @mention · #tag · ? search · ↑ edit · tab nest · ⌘Z undo');
      return true;
    }
    if (cmd === '/edit') {
      if (state.view === 'today' || state.view === 'node') {
        state.editor.active = true;
        await refreshCurrentView();
      }
      return true;
    }
    if (cmd === '/undo') {
      await executeUndo();
      return true;
    }
    if (cmd === '/day') {
      if (!arg) {
        await openDay(state.meta?.today);
        return true;
      }
      const res = await api('/api/parse-date', {
        method: 'POST',
        body: JSON.stringify({ expr: arg }),
      });
      if (res.date) {
        await openDay(res.date);
      } else {
        setComposerNotice(`Could not parse date: ${arg}`);
      }
      return true;
    }
    if (cmd === '/page') {
      if (!arg) {
        await openPagesView();
      } else {
        await openNode(arg);
      }
      return true;
    }
    if (cmd === '/nb') {
      if (!arg) {
        setDrawerOpen(true);
        return true;
      }
      await switchNotebook(arg, true);
      setComposerNotice(`Notebook: ${arg}`);
      return true;
    }
    return false;
  }

  async function switchNotebook(name, create = false) {
    state.mutationInFlight += 1;
    try {
      const meta = await api('/api/notebook', {
        method: 'POST',
        body: JSON.stringify({ name, create }),
      });
      state.notebook = meta.active_notebook || name;
      state.fingerprint = null;
      state.undoStack = [];
      state.navHistory = [];
      state.navIndex = -1;
      state.composer.nestingTarget = null;
      state.composer.editingEntry = null;
      state.openTasksCache = [];
      resetEditor();
      setDrawerOpen(false);
      await Promise.all([refreshMetaAndSidebar(), refreshTaskBadge()]);
      await openDay(state.meta?.today);
      await syncFingerprintQuietly();
      renderComposerChrome();
      return meta;
    } finally {
      state.mutationInFlight = Math.max(0, state.mutationInFlight - 1);
    }
  }

  // ---- Task Row ----
  function renderTaskRow(task, options = {}) {
    const row = el('div', { className: `task-row${task.done ? ' is-done' : ''}` });

    const checkbox = el('input', {
      type: 'checkbox',
      className: 'task-checkbox',
      checked: task.done,
      'aria-label': `Toggle ${task.text}`,
      onChange: async () => {
        if (task.optimistic) return;
        const nextDone = checkbox.checked;
        task.done = nextDone;
        row.classList.toggle('is-done', nextDone);
        state.mutationInFlight += 1;
        try {
          await api('/api/tasks/toggle', {
            method: 'POST',
            body: JSON.stringify({ ref_id: task.ref_id }),
          });
          await Promise.all([refreshTaskBadge(), refreshCurrentView({ keepScroll: true })]);
          await syncFingerprintQuietly();
        } catch (err) {
          task.done = !nextDone;
          checkbox.checked = !nextDone;
          row.classList.toggle('is-done', !nextDone);
          showToast(err.message);
        } finally {
          state.mutationInFlight = Math.max(0, state.mutationInFlight - 1);
        }
      },
    });

    const cleanText = stripInternalRefs(task.text)
      .replace(/\s+#p[123]\b/g, '')
      .replace(/\s+\[\[\d{4}-\d{2}-\d{2}\]\]/g, '')
      .trim();

    const titleEl = el('span', { className: 'task-title' });
    appendInlineTokens(titleEl, cleanText || stripInternalRefs(task.text));

    const hoverControls = el('div', { className: 'task-hover-actions' });
    if (!task.optimistic) {
      for (const p of [1, 2, 3]) {
        const isAct = task.priority === p;
        hoverControls.appendChild(
          el('button', {
            type: 'button',
            className: `mini-prio-btn${isAct ? ' is-active' : ''}`,
            textContent: `P${p}`,
            onClick: async () => {
              const prev = task.priority;
              task.priority = isAct ? null : p;
              state.mutationInFlight += 1;
              try {
                await api('/api/tasks/priority', {
                  method: 'POST',
                  body: JSON.stringify({ ref_id: task.ref_id, priority: task.priority }),
                });
                await refreshCurrentView({ keepScroll: true });
                await syncFingerprintQuietly();
              } catch (err) {
                task.priority = prev;
                showToast(err.message);
              } finally {
                state.mutationInFlight = Math.max(0, state.mutationInFlight - 1);
              }
            },
          }),
        );
      }
    }

    const rightChildren = [hoverControls];
    if (task.priority >= 1 && task.priority <= 3) {
      rightChildren.push(
        el('span', {
          className: `prio-pill p${task.priority}`,
          textContent: `P${task.priority}`,
        }),
      );
    }
    if (options.showSource && task.rel_path) {
      rightChildren.push(
        el('button', {
          type: 'button',
          className: 'source-link',
          textContent: task.rel_path.replace(/\.md$/, ''),
          onClick: () => safeRun(openDocByRelPath(task.rel_path)),
        }),
      );
    } else if (
      task.scheduled_date &&
      (!options.currentDay || task.scheduled_date !== options.currentDay)
    ) {
      rightChildren.push(
        el('span', {
          className: 'task-due',
          textContent: formatShortDue(task.scheduled_date),
        }),
      );
    }

    row.appendChild(el('span', { className: 'task-check-wrap' }, checkbox));
    row.appendChild(el('div', { className: 'task-content' }, [titleEl]));
    row.appendChild(el('div', { className: 'task-right' }, rightChildren));
    return row;
  }

  // ---- Plain-Markdown CAS Editor ----
  function renderEditorBlock(relPath, rev, initialContent, onSaved) {
    if (state.editor.relPath !== relPath || (!state.editor.dirty && state.editor.rev !== rev)) {
      state.editor.relPath = relPath;
      state.editor.rev = rev;
      state.editor.draft = initialContent || '';
      state.editor.dirty = false;
      state.editor.conflict = null;
      state.editor.diskChanged = false;
    }

    const wrap = el('section', { className: 'editor-wrap' });

    if (state.editor.conflict) {
      wrap.appendChild(
        el('div', { className: 'conflict-banner' }, [
          el('span', {
            textContent: 'Save conflict: file changed on disk since you started editing.',
          }),
          el('div', { className: 'conflict-actions' }, [
            el('button', {
              type: 'button',
              className: 'quiet-btn',
              textContent: 'Copy draft',
              onClick: async () => {
                try {
                  await navigator.clipboard.writeText(state.editor.draft);
                  showToast('Draft copied');
                } catch {
                  showToast('Copy manually from editor');
                }
              },
            }),
            el('button', {
              type: 'button',
              className: 'quiet-btn',
              textContent: 'Reload latest',
              onClick: () => {
                const latest = state.editor.conflict;
                state.editor.rev = latest.latest_rev || rev;
                state.editor.draft = latest.latest_content || '';
                state.editor.dirty = false;
                state.editor.conflict = null;
                state.editor.diskChanged = false;
                refreshCurrentView();
              },
            }),
            el('button', {
              type: 'button',
              className: 'accent-btn',
              textContent: 'Force save mine',
              onClick: () =>
                safeRun(saveEditor(relPath, state.editor.conflict?.latest_rev || null, onSaved)),
            }),
          ]),
        ]),
      );
    } else if (state.editor.diskChanged) {
      wrap.appendChild(
        el('div', { className: 'conflict-banner' }, [
          el('span', { textContent: 'Changed on disk while editing.' }),
          el('button', {
            type: 'button',
            className: 'quiet-btn',
            textContent: 'Discard & reload',
            onClick: async () => {
              resetEditor();
              state.editor.active = true;
              await refreshCurrentView();
            },
          }),
        ]),
      );
    }

    const textarea = el('textarea', {
      className: 'editor-textarea',
      value: state.editor.draft,
      'aria-label': `Edit ${relPath}`,
      onInput: (e) => {
        state.editor.draft = e.target.value;
        state.editor.dirty = true;
      },
      onKeydown: (e) => {
        if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
          e.preventDefault();
          safeRun(saveEditor(relPath, state.editor.rev, onSaved));
        }
      },
    });

    wrap.appendChild(
      el('div', { className: 'editor-toolbar' }, [
        el('span', {
          className: 'editor-meta',
          textContent: `${relPath} · ${state.editor.rev ? state.editor.rev.slice(0, 8) : 'new'}`,
        }),
        el('div', { className: 'conflict-actions' }, [
          el('button', {
            type: 'button',
            className: 'quiet-btn',
            textContent: 'Cancel',
            onClick: async () => {
              resetEditor();
              await refreshCurrentView();
            },
          }),
          el('button', {
            type: 'button',
            className: 'accent-btn',
            textContent: 'Save (⌘S)',
            onClick: () => safeRun(saveEditor(relPath, state.editor.rev, onSaved)),
          }),
        ]),
      ]),
    );
    wrap.appendChild(textarea);
    return wrap;
  }

  async function saveEditor(relPath, expectRev, onSaved) {
    const payload = {
      rel_path: relPath,
      content: state.editor.draft,
      ...(expectRev ? { expect_rev: expectRev } : { create_only: true }),
    };
    state.mutationInFlight += 1;
    try {
      const res = await api('/api/doc', {
        method: 'PUT',
        body: JSON.stringify(payload),
      });
      state.editor.rev = res.rev;
      state.editor.dirty = false;
      state.editor.conflict = null;
      state.editor.diskChanged = false;
      state.editor.active = false;
      showToast(`Saved ${relPath}`);
      await onSaved();
      await syncFingerprintQuietly();
    } catch (err) {
      if (err.status === 409) {
        state.editor.conflict = err.data || {};
        safeRun(refreshCurrentView({ preserveEditor: true }));
      } else {
        showToast(err.message);
      }
    } finally {
      state.mutationInFlight = Math.max(0, state.mutationInFlight - 1);
    }
  }

  async function openDocByRelPath(relPath) {
    if (/^\d{4}-\d{2}-\d{2}\.md$/.test(relPath)) {
      return openDay(relPath.slice(0, 10));
    }
    try {
      const doc = await api(`/api/doc?target=${encodeURIComponent(relPath)}`);
      if (doc.title) {
        return openNode(doc.title);
      }
    } catch (err) {
      showToast(err.message);
    }
  }

  // ---- Views ----
  async function openDay(dateStr) {
    resetEditor();
    state.view = 'today';
    state.dayDate = dateStr || state.meta?.today;
    setActiveNav('today');
    pushNavHistory({ view: 'today', date: state.dayDate });
    await loadDayView();
  }

  async function loadDayView() {
    const targetDate = state.dayDate || state.meta?.today || '';
    const data = await api(`/api/day?date=${encodeURIComponent(targetDate)}`);
    state.dayDate = data.date;
    state.dayData = data;

    const isToday = data.date === state.meta?.today;
    clearNode(els.mainContent);

    const titleCluster = el('div', { className: 'title-cluster' }, [
      isToday ? el('span', { className: 'today-star', 'aria-hidden': 'true', textContent: '★' }) : null,
      el('h1', { className: 'page-title', textContent: isToday ? 'Today' : formatFullDate(data.date) }),
      el('span', {
        className: 'page-date-sub',
        textContent: isToday ? formatFullDate(data.date) : data.date,
      }),
    ]);

    const header = el('header', { className: 'editorial-header' }, [
      titleCluster,
      el('div', { className: 'header-controls' }, [
        el('button', {
          type: 'button',
          className: 'quiet-icon-btn',
          'aria-label': 'Previous day',
          textContent: '‹',
          onClick: () => safeRun(openDay(shiftDate(data.date, -1))),
        }),
        !isToday
          ? el('button', {
              type: 'button',
              className: 'quiet-btn',
              textContent: 'Today',
              onClick: () => safeRun(openDay(state.meta?.today)),
            })
          : null,
        el('button', {
          type: 'button',
          className: 'quiet-icon-btn',
          'aria-label': 'Next day',
          textContent: '›',
          onClick: () => safeRun(openDay(shiftDate(data.date, 1))),
        }),
        el('button', {
          type: 'button',
          className: 'quiet-btn',
          textContent: state.editor.active ? 'Done' : 'Edit',
          onClick: () => {
            if (state.editor.active) resetEditor();
            else state.editor.active = true;
            safeRun(loadDayView());
          },
        }),
      ]),
    ]);
    els.mainContent.appendChild(header);

    if (state.editor.active) {
      els.mainContent.appendChild(
        renderEditorBlock(data.file.rel_path, data.file.rev, data.file.raw_content, loadDayView),
      );
      return;
    }

    // Tasks section
    const hasTasks = data.tasks.length > 0 || (data.rollover && data.rollover.length > 0);
    if (hasTasks) {
      const tasksSection = el('section', { className: 'stream-section', 'aria-label': 'Tasks' }, [
        el('h2', { className: 'section-label', textContent: 'Tasks' }),
      ]);
      if (data.tasks.length > 0) {
        const list = el('div', { className: 'task-list' });
        for (const t of data.tasks) {
          list.appendChild(renderTaskRow(t, { currentDay: data.date }));
        }
        tasksSection.appendChild(list);
      }
      if (data.rollover && data.rollover.length > 0) {
        const carryoverList = el('div', {
          className: 'carryover-list',
          hidden: !state.carryoverOpen,
        });
        for (const t of data.rollover) {
          carryoverList.appendChild(renderTaskRow(t, { currentDay: data.date }));
        }
        const chevron = el('span', {
          textContent: state.carryoverOpen ? '▾' : '▸',
        });
        const toggleBtn = el(
          'button',
          {
            type: 'button',
            className: 'disclosure-btn',
            'aria-expanded': state.carryoverOpen ? 'true' : 'false',
            onClick: () => {
              state.carryoverOpen = !state.carryoverOpen;
              carryoverList.hidden = !state.carryoverOpen;
              chevron.textContent = state.carryoverOpen ? '▾' : '▸';
              toggleBtn.setAttribute('aria-expanded', state.carryoverOpen ? 'true' : 'false');
            },
          },
          [chevron, `Carryover (${data.rollover.length})`],
        );
        tasksSection.appendChild(el('div', { className: 'carryover-wrap' }, [toggleBtn, carryoverList]));
      }
      els.mainContent.appendChild(tasksSection);
    }

    // Daily Notes section
    const noteEntries = (data.entries || []).filter((e) => !isStandaloneCheckboxEntry(e.body));
    const notesSection = el('section', { className: 'stream-section', 'aria-label': 'Daily Notes' }, [
      el('h2', { className: 'section-label', textContent: 'Daily Notes' }),
    ]);

    if (noteEntries.length === 0) {
      notesSection.appendChild(
        el('p', {
          className: 'empty-note',
          textContent: 'A quiet page. Just start typing to capture.',
        }),
      );
    } else {
      const stream = el('div', { className: 'note-stream' });
      for (const entry of noteEntries) {
        const { time, cleanBody } = extractEntryTimeAndCleanBody(entry.body);
        const article = el('article', { className: 'note-entry' });
        if (time) {
          article.appendChild(el('time', { className: 'gutter-time', textContent: time }));
        } else {
          article.appendChild(el('span', { className: 'gutter-bullet', 'aria-hidden': 'true', textContent: '•' }));
        }
        renderMarkdown(article, cleanBody || entry.body);
        stream.appendChild(article);
      }
      notesSection.appendChild(stream);
    }
    els.mainContent.appendChild(notesSection);

    // Scheduled / Referenced Section
    if (data.scheduled && data.scheduled.length > 0) {
      const refHeading = isToday
        ? 'Scheduled for Today'
        : `Referenced on ${formatShortDue(data.date)}`;
      const schedSection = el(
        'section',
        { className: 'stream-section', 'aria-label': refHeading },
        [el('h2', { className: 'section-label', textContent: refHeading })],
      );
      const list = el('div', { className: 'ref-list' });
      for (const b of data.scheduled) {
        const row = el('div', { className: 'ref-row' }, [
          el('div', { className: 'ref-source-row' }, [
            el('button', {
              type: 'button',
              className: 'source-link',
              textContent: b.source_label,
              onClick: () => safeRun(openDocByRelPath(b.source_rel_path)),
            }),
          ]),
        ]);
        const lineBox = el('div', { className: 'ref-line-text' });
        appendInlineTokens(lineBox, b.line_text.replace(/^\s*[-*]\s+/, ''));
        row.appendChild(lineBox);
        list.appendChild(row);
      }
      schedSection.appendChild(list);
      els.mainContent.appendChild(schedSection);
    }
    renderComposerChrome();
  }

  async function openTasksView() {
    resetEditor();
    state.view = 'tasks';
    setActiveNav('tasks');
    pushNavHistory({ view: 'tasks' });
    await loadTasksView();
  }

  async function loadTasksView() {
    const includeDone = state.taskFilter === 'all';
    const data = await api(`/api/tasks?include_done=${includeDone ? '1' : '0'}`);
    const today = state.meta?.today;
    let items = data.tasks || [];
    if (state.taskFilter === 'p1') {
      items = items.filter((t) => t.priority === 1);
    } else if (state.taskFilter === 'today') {
      items = items.filter((t) => t.scheduled_date && today && t.scheduled_date <= today);
    }

    clearNode(els.mainContent);
    els.mainContent.appendChild(
      el('header', { className: 'editorial-header' }, [
        el('div', { className: 'title-cluster' }, [
          el('h1', { className: 'page-title', textContent: 'Tasks' }),
          el('span', { className: 'page-date-sub', textContent: `${items.length} shown` }),
        ]),
        el(
          'div',
          { className: 'filter-bar' },
          [
            ['open', 'Open'],
            ['p1', '#p1'],
            ['today', 'Today & Overdue'],
            ['all', 'All'],
          ].map(([key, label]) =>
            el('button', {
              type: 'button',
              className: `chip-btn${state.taskFilter === key ? ' is-active' : ''}`,
              textContent: label,
              onClick: () => {
                state.taskFilter = key;
                safeRun(loadTasksView());
              },
            }),
          ),
        ),
      ]),
    );

    const section = el('section', { className: 'stream-section' });
    if (items.length === 0) {
      section.appendChild(el('p', { className: 'empty-note', textContent: 'No matching tasks.' }));
    } else {
      const list = el('div', { className: 'task-list' });
      for (const task of items) list.appendChild(renderTaskRow(task, { showSource: true }));
      section.appendChild(list);
    }
    els.mainContent.appendChild(section);
    renderComposerChrome();
  }

  async function openPagesView() {
    resetEditor();
    state.view = 'pages';
    setActiveNav('pages');
    pushNavHistory({ view: 'pages' });
    await loadPagesView();
  }

  let pagesFilterTimer = null;
  let pagesSeq = 0;

  async function fetchAndRenderPagesResults() {
    const seq = ++pagesSeq;
    const data = await api(`/api/nodes?q=${encodeURIComponent(state.pagesFilter)}&limit=150`);
    if (seq !== pagesSeq || state.view !== 'pages') return;
    const nodes = data.nodes || [];

    const countEl = document.getElementById('pages-view-count');
    if (countEl) {
      countEl.textContent = `${nodes.length} nodes`;
    }
    const section = document.getElementById('pages-view-results');
    if (!section) return;
    clearNode(section);
    if (nodes.length === 0) {
      section.appendChild(el('p', { className: 'empty-note', textContent: 'No matching pages.' }));
    } else {
      const list = el('div', { className: 'pages-index-list' });
      for (const n of nodes) {
        list.appendChild(
          el(
            'button',
            {
              type: 'button',
              className: 'page-index-row',
              onClick: () => safeRun(openNode(n.title)),
            },
            [
              el('span', {
                textContent: n.kind === 'virtual' ? `#${n.title}` : n.title,
              }),
              el('span', {
                className: 'page-index-meta',
                textContent: `${n.backlink_count} ref${n.backlink_count === 1 ? '' : 's'}`,
              }),
            ],
          ),
        );
      }
      section.appendChild(list);
    }
    renderComposerChrome();
  }

  async function loadPagesView() {
    const existingInput = document.getElementById('pages-filter-input');
    const existingResults = document.getElementById('pages-view-results');
    if (existingInput && existingResults) {
      if (document.activeElement !== existingInput && existingInput.value !== state.pagesFilter) {
        existingInput.value = state.pagesFilter;
      }
      await fetchAndRenderPagesResults();
      return;
    }

    clearNode(els.mainContent);
    const filterInput = el('input', {
      id: 'pages-filter-input',
      type: 'search',
      className: 'line-input',
      value: state.pagesFilter,
      placeholder: 'Filter pages and #tags…',
      'aria-label': 'Filter pages',
      onInput: (e) => {
        state.pagesFilter = e.target.value;
        window.clearTimeout(pagesFilterTimer);
        pagesFilterTimer = window.setTimeout(() => {
          safeRun(fetchAndRenderPagesResults());
        }, 60);
      },
    });

    els.mainContent.appendChild(
      el('header', { className: 'editorial-header' }, [
        el('div', { className: 'title-cluster' }, [
          el('h1', { className: 'page-title', textContent: 'Pages' }),
          el('span', { id: 'pages-view-count', className: 'page-date-sub', textContent: '' }),
        ]),
        el('div', { className: 'header-controls' }, [
          el('button', {
            type: 'button',
            className: 'quiet-btn',
            textContent: '+ New Page',
            onClick: () => openCreateDialog('page'),
          }),
        ]),
      ]),
    );

    els.mainContent.appendChild(filterInput);
    els.mainContent.appendChild(el('section', { id: 'pages-view-results', className: 'stream-section' }));
    await fetchAndRenderPagesResults();
  }

  async function openNode(target) {
    resetEditor();
    state.view = 'node';
    state.nodeTarget = target;
    setActiveNav('pages');
    pushNavHistory({ view: 'node', target });
    await loadNodeView();
  }

  async function loadNodeView() {
    const data = await api(`/api/node?target=${encodeURIComponent(state.nodeTarget || '')}`);
    const n = data.node;
    clearNode(els.mainContent);

    const actions = [];
    if (n.rel_path) {
      actions.push(
        el('button', {
          type: 'button',
          className: 'quiet-btn',
          textContent: state.editor.active ? 'Done' : 'Edit',
          onClick: () => {
            if (state.editor.active) resetEditor();
            else state.editor.active = true;
            safeRun(loadNodeView());
          },
        }),
      );
    } else {
      actions.push(
        el('button', {
          type: 'button',
          className: 'quiet-btn',
          textContent: 'Create Page',
          onClick: async () => {
            state.mutationInFlight += 1;
            try {
              await api('/api/notes', {
                method: 'POST',
                body: JSON.stringify({ title: n.title, body: '' }),
              });
              await refreshMetaAndSidebar();
              await loadNodeView();
              await syncFingerprintQuietly();
              showToast(`Created [[${n.title}]]`);
            } catch (err) {
              showToast(err.message);
            } finally {
              state.mutationInFlight = Math.max(0, state.mutationInFlight - 1);
            }
          },
        }),
      );
    }

    els.mainContent.appendChild(
      el('header', { className: 'editorial-header' }, [
        el('div', { className: 'title-cluster' }, [
          el('h1', {
            className: 'page-title',
            textContent: n.kind === 'virtual' ? `#${n.title}` : n.title,
          }),
          n.rel_path ? el('span', { className: 'page-date-sub', textContent: n.rel_path }) : null,
        ]),
        el('div', { className: 'header-controls' }, actions),
      ]),
    );

    if (state.editor.active && n.rel_path) {
      els.mainContent.appendChild(
        renderEditorBlock(n.rel_path, data.rev, data.raw_content || '', async () => {
          await refreshMetaAndSidebar();
          await loadNodeView();
        }),
      );
      return;
    }

    if (data.body !== null && data.body !== undefined) {
      const bodySection = el('section', { className: 'stream-section' });
      if (data.body.trim()) {
        renderMarkdown(bodySection, data.body);
      } else {
        bodySection.appendChild(
          el('p', { className: 'empty-note', textContent: 'Empty page. Type /edit or click Edit to write.' }),
        );
      }
      els.mainContent.appendChild(bodySection);
    }

    const backlinksSection = el('section', { className: 'stream-section' }, [
      el('h2', { className: 'section-label', textContent: `Linked References (${data.linked.length})` }),
    ]);
    if (data.linked.length === 0) {
      backlinksSection.appendChild(
        el('p', { className: 'empty-note', textContent: 'No linked references yet.' }),
      );
    } else {
      const list = el('div', { className: 'ref-list' });
      for (const b of data.linked) {
        const row = el('div', { className: 'ref-row' }, [
          el('div', { className: 'ref-source-row' }, [
            el('button', {
              type: 'button',
              className: 'source-link',
              textContent: b.source_label,
              onClick: () => safeRun(openDocByRelPath(b.source_rel_path)),
            }),
          ]),
        ]);
        const lineBox = el('div', { className: 'ref-line-text' });
        appendInlineTokens(lineBox, b.line_text.replace(/^\s*[-*]\s+/, ''));
        row.appendChild(lineBox);
        if (b.child_lines && b.child_lines.length > 0) {
          renderMarkdown(row, b.child_lines.join('\n'));
        }
        list.appendChild(row);
      }
      backlinksSection.appendChild(list);
    }
    els.mainContent.appendChild(backlinksSection);

    if (data.unlinked && data.unlinked.length > 0) {
      const unlinkedSection = el('section', { className: 'stream-section' }, [
        el('h2', {
          className: 'section-label',
          textContent: `Unlinked Mentions (${data.unlinked.length})`,
        }),
      ]);
      const list = el('div', { className: 'ref-list' });
      for (const u of data.unlinked) {
        const row = el('div', { className: 'ref-row' }, [
          el('div', { className: 'ref-source-row' }, [
            el('button', {
              type: 'button',
              className: 'source-link',
              textContent: u.source_label,
              onClick: () => safeRun(openDocByRelPath(u.rel_path)),
            }),
            el('button', {
              type: 'button',
              className: 'quiet-btn',
              textContent: `Link [[${n.title}]]`,
              onClick: async () => {
                state.mutationInFlight += 1;
                try {
                  await api('/api/node/link-unlinked', {
                    method: 'POST',
                    body: JSON.stringify({
                      rel_path: u.rel_path,
                      line: u.line,
                      term: u.matched_term,
                      target: n.title,
                    }),
                  });
                  showToast(`Linked mention in ${u.source_label}`);
                  await Promise.all([refreshMetaAndSidebar(), loadNodeView()]);
                  await syncFingerprintQuietly();
                } catch (err) {
                  showToast(err.message);
                } finally {
                  state.mutationInFlight = Math.max(0, state.mutationInFlight - 1);
                }
              },
            }),
          ]),
        ]);
        const lineBox = el('div', { className: 'ref-line-text' });
        appendInlineTokens(lineBox, u.line_text.replace(/^\s*[-*]\s+/, ''));
        row.appendChild(lineBox);
        list.appendChild(row);
      }
      unlinkedSection.appendChild(list);
      els.mainContent.appendChild(unlinkedSection);
    }
    renderComposerChrome();
  }

  // ---- Refresh & Sync ----
  async function refreshCurrentView(opts = {}) {
    if (state.editor.active && state.editor.dirty && !opts.preserveEditor) {
      state.editor.diskChanged = true;
      els.syncPill.textContent = 'Changed on disk';
      els.syncPill.classList.add('is-stale');
      return;
    }
    const prevY = opts.keepScroll ? window.scrollY : null;
    if (state.view === 'today') await loadDayView();
    else if (state.view === 'tasks') await loadTasksView();
    else if (state.view === 'pages') await loadPagesView();
    else if (state.view === 'node') await loadNodeView();
    if (prevY !== null) {
      window.scrollTo(0, prevY);
    }
  }

  async function refreshTaskBadge() {
    try {
      const data = await api('/api/tasks?include_done=0');
      const tasks = data.tasks || [];
      state.openTasksCache = tasks;
      els.navTaskCount.textContent = String(tasks.length);
    } catch {
      // ignore during lock
    }
  }

  async function refreshMetaAndSidebar() {
    const meta = await api('/api/meta');
    state.meta = meta;
    if (!state.notebook) {
      state.notebook = meta.active_notebook;
    }
    els.authView.hidden = true;
    els.mainContent.hidden = false;
    els.captureDock.hidden = false;
    if (
      !state.drawerOpen &&
      !els.searchDialog.open &&
      !els.newItemDialog.open &&
      document.activeElement === document.body
    ) {
      els.captureInput.focus();
    }
    els.versionBadge.textContent = `v${meta.version}`;
    els.nbCrumbBtn.textContent = meta.active_notebook;
    els.homePathLabel.textContent = meta.home;
    els.homePathLabel.title = meta.home;

    clearNode(els.notebookSelect);
    for (const nb of meta.notebooks) {
      els.notebookSelect.appendChild(
        el('option', {
          value: nb.name,
          textContent: nb.name,
          selected: nb.active,
        }),
      );
    }
    els.notebookSelect.value = meta.active_notebook;

    const nodesData = await api('/api/nodes?limit=48');
    state.nodes = nodesData.nodes || [];
    clearNode(els.sidebarPagesList);
    for (const n of state.nodes.filter((x) => x.kind === 'zettel')) {
      els.sidebarPagesList.appendChild(
        el(
          'button',
          {
            type: 'button',
            className: 'drawer-page-item',
            onClick: () => {
              setDrawerOpen(false);
              safeRun(openNode(n.title));
            },
          },
          [
            el('span', { className: 'drawer-page-title', textContent: n.title }),
            el('span', { className: 'drawer-count', textContent: String(n.backlink_count) }),
          ],
        ),
      );
    }
  }

  async function syncFingerprintQuietly() {
    try {
      const st = await api('/api/state');
      if (st?.fingerprint) {
        state.fingerprint = st.fingerprint;
        els.syncPill.textContent = 'Synced';
        els.syncPill.classList.remove('is-stale');
      }
    } catch {
      // ignore transient errors
    }
  }

  async function pollSync() {
    if (
      document.visibilityState !== 'visible' ||
      !state.meta ||
      state.syncInFlight ||
      state.mutationInFlight > 0
    ) {
      return;
    }
    state.syncInFlight = true;
    try {
      const st = await api('/api/state');
      if (state.mutationInFlight > 0) return;
      if (state.fingerprint && st.fingerprint !== state.fingerprint) {
        state.fingerprint = st.fingerprint;
        const active = document.activeElement;
        const editingMain = Boolean(
          active && els.mainContent.contains(active) && /^(INPUT|TEXTAREA)$/.test(active.tagName),
        );
        const refreshes = [refreshMetaAndSidebar(), refreshTaskBadge()];
        if (editingMain || state.editor.dirty) {
          els.syncPill.textContent = 'Stale';
          els.syncPill.classList.add('is-stale');
        } else {
          els.syncPill.textContent = 'Synced';
          els.syncPill.classList.remove('is-stale');
          refreshes.push(refreshCurrentView({ keepScroll: true }));
        }
        await Promise.all(refreshes);
      } else {
        els.syncPill.textContent = 'Synced';
        els.syncPill.classList.remove('is-stale');
        if (!state.fingerprint) {
          state.fingerprint = st.fingerprint;
        }
      }
    } catch (err) {
      if (err?.message === 'unauthorized') {
        stopPolling();
        els.syncPill.textContent = 'Locked';
        els.syncPill.classList.add('is-stale');
      } else {
        els.syncPill.textContent = 'Offline';
        els.syncPill.classList.add('is-stale');
      }
    } finally {
      state.syncInFlight = false;
    }
  }

  // ---- Search Modal (Keyboard navigable ↑ / ↓ / Enter) ----
  let searchTimer = null;
  let searchModalSeq = 0;

  function openSearchModal() {
    setDrawerOpen(false);
    if (!els.searchDialog.open) {
      els.searchDialog.showModal();
    }
    els.searchDialogInput.focus();
    els.searchDialogInput.select();
    safeRun(runSearchQuery(els.searchDialogInput.value));
  }

  function renderSearchResults() {
    clearNode(els.searchDialogResults);
    if (state.searchHits.length === 0) {
      els.searchDialogResults.appendChild(
        el('p', { className: 'empty-note', textContent: 'No matching entries found.' }),
      );
      return;
    }
    state.searchHits.forEach((r, idx) => {
      els.searchDialogResults.appendChild(
        el(
          'button',
          {
            type: 'button',
            className: `search-hit${idx === state.searchSelectedIdx ? ' is-selected' : ''}`,
            onClick: () => {
              els.searchDialog.close();
              safeRun(openDocByRelPath(r.rel_path));
            },
          },
          [
            el('span', { className: 'search-hit-title', textContent: r.display }),
            el('span', {
              className: 'search-hit-meta',
              textContent: r.rel_path.replace(/\.md$/, ''),
            }),
          ],
        ),
      );
    });
  }

  async function runSearchQuery(q) {
    const seq = ++searchModalSeq;
    try {
      const data = await api(`/api/search?q=${encodeURIComponent(q)}&limit=18`);
      if (seq !== searchModalSeq || !els.searchDialog.open) return;
      state.searchHits = data.results || [];
      state.searchSelectedIdx = 0;
      renderSearchResults();
    } catch (err) {
      if (err?.message !== 'unauthorized') {
        showToast(err.message);
      }
    }
  }

  // ---- Create Dialog ----
  function openCreateDialog(mode) {
    setDrawerOpen(false);
    state.pendingCreateMode = mode;
    els.newItemInput.value = '';
    if (mode === 'notebook') {
      els.newItemTitle.textContent = 'New Notebook';
      els.newItemLabel.textContent = 'Notebook name (e.g. work or project/api)';
      els.newItemHint.textContent = '1–4 lowercase segments separated by /.';
    } else {
      els.newItemTitle.textContent = 'New Page';
      els.newItemLabel.textContent = 'Page title';
      els.newItemHint.textContent = 'Creates a permanent Markdown note under notes/.';
    }
    els.newItemDialog.showModal();
    els.newItemInput.focus();
  }

  // ---- Submit Capture / Inline Edit / Slash Command ----
  async function submitComposer() {
    const raw = els.captureInput.value;
    const text = raw.trim();
    if (!text) return;

    // 1. Slash command execution (// escapes & ++ force captures skip command routing)
    if (!state.composer.editingEntry && text.startsWith('/') && !text.startsWith('//')) {
      els.captureInput.value = '';
      syncCaptureTextareaHeight();
      clearDatePreview();
      hideComposerPopover();
      const handled = await executeSlashCommand(text);
      if (handled) return;
      setComposerNotice(`Unknown command: ${text.split(/\s+/)[0]}`);
      return;
    }

    // 2. Inline edit of last note
    if (state.composer.editingEntry) {
      const edit = state.composer.editingEntry;
      const prevDraft = raw;
      const replacement = `${edit.prefix}${text}`;
      els.captureInput.value = '';
      syncCaptureTextareaHeight();
      clearDatePreview();
      state.composer.editingEntry = null;
      renderComposerChrome();
      state.mutationInFlight += 1;
      try {
        await api('/api/entry/edit', {
          method: 'POST',
          body: JSON.stringify({
            rel_path: edit.rel_path,
            line: edit.line,
            expected: edit.expected,
            replacement,
          }),
        });
        await Promise.all([refreshMetaAndSidebar(), refreshCurrentView({ keepScroll: true })]);
        await syncFingerprintQuietly();
        setComposerNotice('Updated');
      } catch (err) {
        state.composer.editingEntry = edit;
        els.captureInput.value = prevDraft;
        syncCaptureTextareaHeight();
        renderComposerChrome();
        showToast(err.message);
      } finally {
        state.mutationInFlight = Math.max(0, state.mutationInFlight - 1);
      }
      return;
    }

    // 3. Normal or Nested capture
    const targetDate = state.view === 'today' ? state.dayDate : state.meta?.today;
    let displayBody = text;
    if (/^\+\+(?:$|\s)/.test(displayBody)) {
      displayBody = displayBody.slice(2).trimStart();
    } else if (displayBody.startsWith('//')) {
      displayBody = displayBody.slice(1);
    }
    const convertedTodo = convertTrailingTodoText(displayBody);
    if (convertedTodo) displayBody = convertedTodo;

    const isTask = isTaskPrefix(displayBody.trimStart());
    const literalDates = state.composer.literalDates;
    const nestingTarget = state.composer.nestingTarget;

    els.captureInput.value = '';
    syncCaptureTextareaHeight();
    clearDatePreview();
    state.composer.literalDates = false;
    state.composer.nestingTarget = null;
    hideComposerPopover();
    renderComposerChrome();

    // Optimistic immediate feedback when sitting on Today view
    if (state.view === 'today' && !state.editor.active && !nestingTarget) {
      if (isTask) {
        const taskList = els.mainContent.querySelector('.task-list');
        if (taskList) {
          taskList.appendChild(
            renderTaskRow(
              {
                done: false,
                priority: null,
                text: displayBody.replace(/^\s*(?:[-*]\s+)?\[\s*\]\s+/, ''),
                optimistic: true,
              },
              { currentDay: targetDate },
            ),
          );
        }
      } else {
        const stream = els.mainContent.querySelector('.note-stream');
        if (stream) {
          const now = new Date();
          const hhmm = `${String(now.getHours()).padStart(2, '0')}:${String(now.getMinutes()).padStart(2, '0')}`;
          const art = el('article', { className: 'note-entry' }, [
            el('time', { className: 'gutter-time', textContent: hhmm }),
          ]);
          renderMarkdown(art, displayBody.replace(/^[-*]\s+/, ''));
          stream.appendChild(art);
        }
      }
    }

    state.mutationInFlight += 1;
    try {
      const res = await api('/api/capture', {
        method: 'POST',
        body: JSON.stringify({
          text,
          date: targetDate,
          literal_dates: literalDates,
          parent_rel_path: nestingTarget?.rel_path || null,
          parent_line: nestingTarget?.line || null,
        }),
      });
      if (res.undo) {
        state.undoStack.push(res.undo);
      }
      const tasks = [refreshCurrentView({ keepScroll: true })];
      if (text.includes('[[') || text.includes('#') || text.includes('@')) {
        tasks.push(refreshMetaAndSidebar());
      }
      if (isTask) {
        tasks.push(refreshTaskBadge());
      }
      await Promise.all(tasks);
      await syncFingerprintQuietly();
    } catch (err) {
      els.captureInput.value = text;
      syncCaptureTextareaHeight();
      onComposerInputChange();
      showToast(err.message);
    } finally {
      state.mutationInFlight = Math.max(0, state.mutationInFlight - 1);
    }
  }

  // ---- Event Wiring ----
  els.drawerToggle.addEventListener('click', () => setDrawerOpen(!state.drawerOpen));
  els.nbCrumbBtn.addEventListener('click', () => setDrawerOpen(true));
  els.drawerClose.addEventListener('click', () => setDrawerOpen(false));
  els.drawerBackdrop.addEventListener('click', () => setDrawerOpen(false));
  els.themeToggle.addEventListener('click', toggleColorScheme);

  for (const btn of els.navButtons) {
    btn.addEventListener('click', () => {
      setDrawerOpen(false);
      const v = btn.dataset.view;
      if (v === 'today') safeRun(openDay(state.meta?.today));
      else if (v === 'tasks') safeRun(openTasksView());
      else if (v === 'pages') safeRun(openPagesView());
    });
  }

  els.openSearchBtn.addEventListener('click', openSearchModal);
  els.drawerSearchBtn.addEventListener('click', openSearchModal);
  els.searchCloseBtn.addEventListener('click', () => els.searchDialog.close());

  els.searchDialogInput.addEventListener('input', () => {
    window.clearTimeout(searchTimer);
    searchTimer = window.setTimeout(() => safeRun(runSearchQuery(els.searchDialogInput.value)), 80);
  });

  els.searchDialogInput.addEventListener('keydown', (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === 'ArrowDown' && state.searchHits.length > 0) {
      e.preventDefault();
      state.searchSelectedIdx = (state.searchSelectedIdx + 1) % state.searchHits.length;
      renderSearchResults();
    } else if (e.key === 'ArrowUp' && state.searchHits.length > 0) {
      e.preventDefault();
      state.searchSelectedIdx =
        (state.searchSelectedIdx - 1 + state.searchHits.length) % state.searchHits.length;
      renderSearchResults();
    } else if (e.key === 'Enter' && state.searchHits[state.searchSelectedIdx]) {
      e.preventDefault();
      const hit = state.searchHits[state.searchSelectedIdx];
      els.searchDialog.close();
      safeRun(openDocByRelPath(hit.rel_path));
    }
  });

  els.newNotebookBtn.addEventListener('click', () => openCreateDialog('notebook'));
  els.newPageBtn.addEventListener('click', () => openCreateDialog('page'));
  els.newItemCloseBtn.addEventListener('click', () => els.newItemDialog.close());
  els.newItemCancelBtn.addEventListener('click', () => els.newItemDialog.close());

  els.newItemForm.addEventListener('submit', async (e) => {
    e.preventDefault();
    const val = els.newItemInput.value.trim();
    if (!val) return;
    try {
      if (state.pendingCreateMode === 'notebook') {
        els.newItemDialog.close();
        await switchNotebook(val, true);
        showToast(`Notebook: ${val}`);
      } else {
        state.mutationInFlight += 1;
        try {
          await api('/api/notes', {
            method: 'POST',
            body: JSON.stringify({ title: val, body: '' }),
          });
          els.newItemDialog.close();
          await refreshMetaAndSidebar();
          await openNode(val);
          await syncFingerprintQuietly();
          showToast(`Created [[${val}]]`);
        } finally {
          state.mutationInFlight = Math.max(0, state.mutationInFlight - 1);
        }
      }
    } catch (err) {
      showToast(err.message);
    }
  });

  els.notebookSelect.addEventListener('change', async () => {
    const selected = els.notebookSelect.value;
    try {
      await switchNotebook(selected, false);
      showToast(`Notebook: ${selected}`);
    } catch (err) {
      showToast(err.message);
      if (state.meta) els.notebookSelect.value = state.meta.active_notebook;
    }
  });

  let previewTimer = null;

  function maybeConvertTrailingTodoOnSpace() {
    const val = els.captureInput.value;
    const caret = els.captureInput.selectionStart ?? val.length;
    if (caret !== val.length || val.includes('\n')) return;
    if (!/\s\/todo\s$/i.test(val)) return;
    const converted = convertTrailingTodoText(val);
    if (!converted) return;
    els.captureInput.value = `${converted} `;
    const pos = els.captureInput.value.length;
    els.captureInput.setSelectionRange(pos, pos);
  }

  function currentLineBounds() {
    const val = els.captureInput.value;
    const start = els.captureInput.selectionStart ?? val.length;
    const end = els.captureInput.selectionEnd ?? start;
    const lineStart = start === 0 ? 0 : val.lastIndexOf('\n', start - 1) + 1;
    const lineEndIdx = val.indexOf('\n', start);
    const lineEnd = lineEndIdx === -1 ? val.length : lineEndIdx;
    return { val, start, end, lineStart, lineEnd };
  }

  function indentCurrentLine() {
    const { val, start, end, lineStart } = currentLineBounds();
    els.captureInput.value = `${val.slice(0, lineStart)}  ${val.slice(lineStart)}`;
    els.captureInput.setSelectionRange(start + 2, end + 2);
    onComposerInputChange();
  }

  function outdentCurrentLine() {
    const { val, start, end, lineStart, lineEnd } = currentLineBounds();
    const lineText = val.slice(lineStart, lineEnd);
    let removeLen = 0;
    if (lineText.startsWith('  ')) {
      removeLen = 2;
    } else if (lineText.startsWith(' ')) {
      removeLen = 1;
    } else if (lineText.startsWith('- ') && !isTaskPrefix(lineText)) {
      removeLen = 2;
    }
    if (removeLen > 0) {
      els.captureInput.value = `${val.slice(0, lineStart)}${val.slice(lineStart + removeLen)}`;
      const nextStart = Math.max(lineStart, start - removeLen);
      const nextEnd = Math.max(lineStart, end - removeLen);
      els.captureInput.setSelectionRange(nextStart, nextEnd);
      onComposerInputChange();
      return true;
    }
    return false;
  }

  function insertNewlineSmart() {
    let val = els.captureInput.value;
    let start = els.captureInput.selectionStart ?? val.length;
    let end = els.captureInput.selectionEnd ?? start;
    const before = val.slice(0, start);
    const lineStart = before.lastIndexOf('\n') + 1;
    const curLine = before.slice(lineStart);
    const indentSpaces = (curLine.match(/^ */) || [''])[0].length;
    const openFence = ((before.match(/```/g) || []).length % 2) === 1;

    const trimmedLine = curLine.trimStart();
    if (
      lineStart === 0 &&
      trimmedLine.length > 0 &&
      !openFence &&
      !/^(?:[-*]\s+|\[ ?\](?:$|\s)|#|\d+\.\s+|```|\/|\?)/.test(trimmedLine)
    ) {
      val = `- ${val}`;
      start += 2;
      end += 2;
    }

    const updatedBefore = val.slice(0, start);
    const updatedAfter = val.slice(end);
    const updatedLineStart = updatedBefore.lastIndexOf('\n') + 1;
    const updatedCurLine = updatedBefore.slice(updatedLineStart);

    let inserted = '\n';
    if (
      updatedCurLine.trim().length > 0 &&
      updatedLineStart === 0 &&
      !openFence &&
      !updatedCurLine.trimStart().startsWith('```')
    ) {
      inserted = '\n  - ';
    } else if (!openFence && updatedCurLine.trimStart().startsWith('- ')) {
      inserted = `\n${' '.repeat(indentSpaces)}- `;
    }

    els.captureInput.value = `${updatedBefore}${inserted}${updatedAfter}`;
    const nextPos = start + inserted.length;
    els.captureInput.setSelectionRange(nextPos, nextPos);
    onComposerInputChange();
  }

  function onComposerInputChange() {
    maybeConvertTrailingTodoOnSpace();
    syncCaptureTextareaHeight();
    updateComposerAutocomplete();
    renderComposerChrome();

    const val = els.captureInput.value;
    const trimmed = val.trim();
    if (
      !trimmed ||
      (trimmed.startsWith('/') && !trimmed.startsWith('//')) ||
      trimmed.startsWith('?') ||
      trimmed.includes('\n') ||
      state.composer.literalDates ||
      Boolean(state.composer.editingEntry)
    ) {
      clearDatePreview();
      renderComposerChrome();
      return;
    }
    window.clearTimeout(previewTimer);
    const seq = ++datePreviewSeq;
    previewTimer = window.setTimeout(async () => {
      try {
        const res = await api('/api/date-preview', {
          method: 'POST',
          body: JSON.stringify({ text: els.captureInput.value }),
        });
        if (
          seq !== datePreviewSeq ||
          state.composer.literalDates ||
          state.composer.editingEntry
        ) {
          return;
        }
        state.composer.detectedRecurrence = res.recurrence || null;
        state.composer.detectedDate = res.recurrence ? null : (res.date || null);
      } catch {
        if (seq === datePreviewSeq) {
          clearDatePreview();
        }
      }
      renderComposerChrome();
    }, 80);
  }

  els.captureInput.addEventListener('scroll', () => {
    els.composerGhostLayer.scrollTop = els.captureInput.scrollTop;
  });

  els.captureInput.addEventListener('input', () => {
    onComposerInputChange();
  });

  els.captureInput.addEventListener('click', () => {
    renderComposerChrome();
  });

  els.captureInput.addEventListener('keydown', (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    const popOpen = !els.composerPopover.hidden && state.composer.popoverItems.length > 0;
    if (popOpen) {
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        state.composer.popoverIdx =
          (state.composer.popoverIdx + 1) % state.composer.popoverItems.length;
        renderComposerPopover();
        return;
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault();
        state.composer.popoverIdx =
          (state.composer.popoverIdx - 1 + state.composer.popoverItems.length) %
          state.composer.popoverItems.length;
        renderComposerPopover();
        return;
      }
      if (e.key === 'Tab' && e.shiftKey) {
        e.preventDefault();
        state.composer.popoverIdx =
          (state.composer.popoverIdx - 1 + state.composer.popoverItems.length) %
          state.composer.popoverItems.length;
        renderComposerPopover();
        return;
      }
      if (e.key === 'Tab' || (e.key === 'Enter' && !e.shiftKey)) {
        e.preventDefault();
        safeRun(applyPopoverSelection(state.composer.popoverIdx, e.key));
        return;
      }
      if (e.key === 'Escape') {
        e.preventDefault();
        hideComposerPopover();
        return;
      }
    }

    // Ctrl+C clears non-empty composer buffer when nothing is selected (^c clear)
    if (e.ctrlKey && !e.metaKey && e.key.toLowerCase() === 'c') {
      const hasSelection =
        (els.captureInput.selectionStart ?? 0) !== (els.captureInput.selectionEnd ?? 0);
      if (!hasSelection && els.captureInput.value.length > 0) {
        e.preventDefault();
        els.captureInput.value = '';
        state.composer.literalDates = false;
        clearDatePreview();
        syncCaptureTextareaHeight();
        hideComposerPopover();
        renderComposerChrome();
        return;
      }
    }

    // Accept ghost slash completion with Tab or ArrowRight at end of input
    const caret = els.captureInput.selectionStart ?? els.captureInput.value.length;
    const ghostSuffix = getGhostSlashSuffix(els.captureInput.value, caret);
    if (ghostSuffix && (e.key === 'Tab' || e.key === 'ArrowRight')) {
      e.preventDefault();
      const cmd = `${els.captureInput.value}${ghostSuffix}`;
      if (cmd === '/todo') {
        els.captureInput.value = '[ ] ';
      } else {
        const spec = SLASH_COMMANDS.find((c) => c.name === cmd);
        els.captureInput.value = spec?.args ? `${cmd} ` : cmd;
      }
      const pos = els.captureInput.value.length;
      els.captureInput.setSelectionRange(pos, pos);
      onComposerInputChange();
      return;
    }

    // Shift+Enter inserts smart nested bullet; Enter submits
    if (e.key === 'Enter') {
      e.preventDefault();
      if (e.shiftKey) {
        insertNewlineSmart();
      } else {
        safeRun(submitComposer());
      }
      return;
    }

    // Esc dismisses natural date first, or clears edit/nest mode
    if (e.key === 'Escape') {
      if (hasDetectedDateOrRecurrence() && !state.composer.literalDates) {
        e.preventDefault();
        state.composer.literalDates = true;
        renderComposerChrome();
        return;
      }
      if (state.composer.editingEntry) {
        e.preventDefault();
        state.composer.editingEntry = null;
        els.captureInput.value = '';
        clearDatePreview();
        syncCaptureTextareaHeight();
        renderComposerChrome();
        return;
      }
      if (state.composer.nestingTarget) {
        e.preventDefault();
        state.composer.nestingTarget = null;
        renderComposerChrome();
        return;
      }
      return;
    }

    // ↑ on empty composer edits the last entry on the current day
    if (e.key === 'ArrowUp' && els.captureInput.value === '' && !state.composer.editingEntry) {
      if (state.view === 'today' && state.dayData && state.dayData.entries?.length > 0) {
        const noteEntries = state.dayData.entries.filter((ent) => !isStandaloneCheckboxEntry(ent.body));
        const lastEntry = noteEntries[noteEntries.length - 1];
        if (lastEntry && state.dayData.file?.raw_content) {
          e.preventDefault();
          const lines = state.dayData.file.raw_content.split(/\r?\n/);
          const rawLine = lines[lastEntry.line_start - 1] || '';
          const m = rawLine.match(/^(\s*[-*]\s+(?:\*\*\d{1,2}:\d{2}\*\*\s+|\d{1,2}:\d{2}\s+)?)(.*)$/);
          const prefix = m ? m[1] : '- ';
          const editable = m ? m[2] : rawLine;
          state.composer.editingEntry = {
            rel_path: lastEntry.rel_path,
            line: lastEntry.line_start,
            prefix,
            expected: rawLine,
          };
          els.captureInput.value = editable;
          onComposerInputChange();
        }
      }
      return;
    }

    // Backspace on an empty indented bullet prefix outdents cleanly
    if (e.key === 'Backspace') {
      const { val, start, end, lineStart } = currentLineBounds();
      if (start === end && lineStart > 0) {
        const prefixBefore = val.slice(lineStart, start);
        if ((prefixBefore.startsWith('  ') && /^\s*- $/.test(prefixBefore)) || prefixBefore === '- ') {
          e.preventDefault();
          outdentCurrentLine();
          return;
        }
      }
    }

    // Tab / Shift+Tab: indent/outdent multiline bullets or nest/unnest under last entry
    if (e.key === 'Tab') {
      const val = els.captureInput.value;
      const isMultilineOrEdit = val.includes('\n') || Boolean(state.composer.editingEntry);
      e.preventDefault();
      if (e.shiftKey) {
        if ((isMultilineOrEdit || val.trimStart().length < val.length) && outdentCurrentLine()) {
          return;
        }
        if (state.composer.nestingTarget) {
          state.composer.nestingTarget = null;
          renderComposerChrome();
        }
        return;
      }

      if (val === '') {
        if (state.view === 'today' && state.dayData && state.dayData.entries?.length > 0) {
          const noteEntries = state.dayData.entries.filter(
            (ent) => !isStandaloneCheckboxEntry(ent.body),
          );
          const target =
            noteEntries[noteEntries.length - 1] ||
            state.dayData.entries[state.dayData.entries.length - 1];
          const { cleanBody } = extractEntryTimeAndCleanBody(target.body);
          const firstLine = (cleanBody || target.body || '').split(/\r?\n/)[0].trim();
          const preview = firstLine.length > 42 ? `${firstLine.slice(0, 41)}…` : firstLine;
          state.composer.nestingTarget = {
            rel_path: target.rel_path,
            line: target.line_start,
            preview,
          };
          renderComposerChrome();
        }
        return;
      }

      if (isMultilineOrEdit) {
        indentCurrentLine();
      }
    }
  });

  els.captureForm.addEventListener('submit', (e) => {
    e.preventDefault();
    safeRun(submitComposer());
  });

  els.authForm.addEventListener('submit', async (e) => {
    e.preventDefault();
    const tok = els.authTokenInput.value.trim();
    if (!tok) return;
    try {
      await api('/api/auth', {
        method: 'POST',
        body: JSON.stringify({ token: tok }),
      });
      els.authTokenInput.value = '';
      await bootstrapSession();
    } catch (err) {
      if (err.message === 'unauthorized') {
        showToast('Invalid session token');
      } else {
        showToast(err.message);
      }
    }
  });

  function isAnyModalOpen() {
    return Boolean(
      els.searchDialog.open ||
        els.newItemDialog.open ||
        !els.authView.hidden ||
        state.drawerOpen,
    );
  }

  // Global keyboard shortcuts and type-to-capture
  document.addEventListener('keydown', (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      if (els.searchDialog.open) els.searchDialog.close();
      else openSearchModal();
      return;
    }
    if ((e.metaKey || e.ctrlKey) && e.key === '\\') {
      e.preventDefault();
      setDrawerOpen(!state.drawerOpen);
      return;
    }
    const active = document.activeElement;
    const tag = active?.tagName;
    const isTyping =
      tag === 'INPUT' ||
      tag === 'TEXTAREA' ||
      tag === 'SELECT' ||
      Boolean(active?.isContentEditable);
    const isTypingElsewhere = isTyping && active !== els.captureInput;

    if (
      (e.metaKey || e.ctrlKey) &&
      e.key.toLowerCase() === 'z' &&
      !e.shiftKey &&
      !isTypingElsewhere &&
      !isAnyModalOpen() &&
      !state.editor.active &&
      !state.composer.editingEntry &&
      els.captureInput.value === ''
    ) {
      e.preventDefault();
      safeRun(executeUndo());
      return;
    }
    if (e.key === 'Escape') {
      if (state.drawerOpen) {
        setDrawerOpen(false);
        return;
      }
      if (state.editor.active && !state.editor.dirty) {
        resetEditor();
        safeRun(refreshCurrentView());
        return;
      }
    }

    if (isTyping || isAnyModalOpen()) {
      return;
    }

    // Type anywhere without clicking: any printable key focuses the capture input
    if (!e.metaKey && !e.ctrlKey && !e.altKey && e.key.length === 1) {
      els.captureInput.focus();
    }
  });

  window.addEventListener('focus', () => {
    pollSync();
  });

  async function bootstrapSession() {
    try {
      await refreshMetaAndSidebar();
      const [st] = await Promise.all([api('/api/state'), refreshTaskBadge()]);
      state.fingerprint = st.fingerprint;
      els.syncPill.textContent = 'Synced';
      els.syncPill.classList.remove('is-stale');
      await openDay(state.meta.today);
      startPolling();
      els.captureInput.focus();
    } catch (err) {
      if (err.message !== 'unauthorized') {
        showToast(err.message);
      }
    }
  }

  async function init() {
    setupDialog(els.searchDialog);
    setupDialog(els.newItemDialog);
    await bootstrapSession();
  }

  init();
})();
