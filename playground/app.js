/* SYLA website & browser playground.
   Zero external dependencies. The browser compiler (syla_web.wasm) is the real
   SYLA pipeline compiled to WebAssembly; it runs in a Web Worker. User source
   is never sent to a server in static mode. In local server mode the optional
   `syla playground` server API is used only when the Worker asset is absent. */
(function () {
  "use strict";

  var MAX_SOURCE_BYTES = 256 * 1024;
  var MAX_WASM_BYTES = 16 * 1024 * 1024;
  var MAX_OUTPUT_CHARS = 1000000;
  var COMPILE_TIMEOUT_MS = 20000;
  var EXECUTE_TIMEOUT_MS = 10000;
  var AUTOSAVE_KEY = "syla-playground-source";
  var THEME_KEY = "syla-theme";

  var state = {
    mode: "unknown", // "live" | "static" | "unknown"
    examples: [],
    staticBundle: null,
    worker: null,
    workerSeq: 0,
    pending: {}, // id -> {resolve, reject, timer, kind}
    runToken: 0,
    busy: false,
    lastResult: null,
    lastC: "",
    highlightSeq: 0,
    stdinLines: []
  };

  function el(id) { return document.getElementById(id); }
  function escapeHtml(s) {
    return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  }
  function clamp(n, lo, hi) { return Math.max(lo, Math.min(hi, n)); }

  /* ---------------- theme ---------------- */
  function applyTheme(pref) {
    var root = document.documentElement;
    var dark = pref === "dark" ||
      (pref !== "light" && window.matchMedia("(prefers-color-scheme: dark)").matches);
    if (pref === "light" || pref === "dark") root.setAttribute("data-theme", pref);
    else root.removeAttribute("data-theme");
    var label = el("theme-label");
    if (label) label.textContent = dark ? "Light" : "Dark";
    return dark ? "dark" : "light";
  }
  function initTheme() {
    var saved = null;
    try { saved = localStorage.getItem(THEME_KEY); } catch (e) { /* ignore */ }
    applyTheme(saved || "auto");
    var btn = el("theme-toggle");
    if (btn) btn.addEventListener("click", function () {
      var cur = document.documentElement.getAttribute("data-theme");
      var isDark = cur === "dark" ||
        (!cur && window.matchMedia("(prefers-color-scheme: dark)").matches);
      var next = isDark ? "light" : "dark";
      try { localStorage.setItem(THEME_KEY, next); } catch (e) { /* ignore */ }
      applyTheme(next);
    });
  }

  /* ---------------- status / alert ---------------- */
  function setStatus(text, kind) {
    var s = el("play-status");
    if (!s) return;
    s.textContent = text;
    s.className = "status-text" + (kind ? " " + kind : "");
  }
  function showAlert(msg) {
    var a = el("playground-alert");
    if (!a) return;
    if (!msg) { a.hidden = true; a.textContent = ""; return; }
    a.hidden = false;
    a.textContent = msg;
  }
  function setBusy(busy) {
    state.busy = busy;
    ["btn-run", "btn-check", "btn-format", "btn-reset", "btn-copy", "btn-save"].forEach(function (id) {
      var b = el(id); if (b) b.disabled = busy;
    });
    var ex = el("example-select"); if (ex) ex.disabled = busy;
    var cancel = el("btn-cancel"); if (cancel) cancel.disabled = !busy;
  }

  /* ---------------- editor: lines, highlight, cursor ---------------- */
  function editorEl() { return el("code-editor"); }
  function updateLineNumbers() {
    var ed = editorEl(); var ln = el("line-numbers");
    if (!ed || !ln) return;
    var count = ed.value.split("\n").length;
    var html = "";
    for (var i = 1; i <= count; i++) html += i + "<br>";
    ln.innerHTML = html;
    syncScroll();
  }
  function syncScroll() {
    var ed = editorEl();
    if (!ed) return;
    var hl = el("highlight-layer");
    var ln = el("line-numbers");
    if (hl) { hl.scrollTop = ed.scrollTop; hl.scrollLeft = ed.scrollLeft; }
    if (ln) ln.scrollTop = ed.scrollTop;
  }
  function updateCursorMeta() {
    var ed = editorEl(); var meta = el("editor-meta");
    if (!ed || !meta) return;
    var upTo = ed.value.slice(0, ed.selectionStart || 0);
    var line = upTo.split("\n").length;
    var lines = ed.value.split("\n").length;
    meta.textContent = lines + (lines === 1 ? " line" : " lines") + " · line " + line;
  }

  var KEYWORDS = {};
  ("Edition Let Set Calculate Yield Print If Then Else While For Repeat Do End Return Break Continue Define fn Struct Enum Impl Match Case Use Import Module Require Extend Extern Test Assert Mut Const Spawn Await And Or Not as be from to inclusive given returning with trait choice record impl where loop each in is mutably borrow own public private async await true false nothing").split(" ").forEach(function (w) { KEYWORDS[w] = true; });

  // Display-only fallback highlighter (worker token spans are preferred).
  // This never affects compilation semantics.
  function fallbackHighlight(source) {
    var re = /(\/\/[^\n]*)|(#[^\n]*)|("(?:\\.|[^"\\])*")|('(?:\\.|[^'\\])')|\b(\d+(?:\.\d+)?)\b|([A-Za-z_][A-Za-z0-9_]*)|(\s+)|(.)/g;
    var out = "", m;
    while ((m = re.exec(source)) !== null) {
      if (m[1] || m[2]) out += '<span class="tok-com">' + escapeHtml(m[0]) + "</span>";
      else if (m[3] || m[4]) out += '<span class="tok-str">' + escapeHtml(m[0]) + "</span>";
      else if (m[5]) out += '<span class="tok-num">' + escapeHtml(m[0]) + "</span>";
      else if (m[6]) {
        if (KEYWORDS[m[0]]) out += '<span class="tok-kw">' + escapeHtml(m[0]) + "</span>";
        else if (/^[A-Z]/.test(m[0])) out += '<span class="tok-type">' + escapeHtml(m[0]) + "</span>";
        else out += escapeHtml(m[0]);
      } else out += escapeHtml(m[0]);
    }
    return out;
  }

  function byteToIndexMap(source) {
    // Map UTF-8 byte offsets (from the Rust lexer) to JS string indices.
    var map = { 0: 0 };
    var bytes = 0;
    for (var i = 0; i < source.length; i++) {
      var cp = source.codePointAt(i);
      var len = cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4;
      bytes += len;
      var units = cp > 0xffff ? 2 : 1;
      map[bytes] = i + units;
      if (units === 2) i++;
    }
    map[bytes] = source.length;
    return map;
  }

  function renderHighlightWithSpans(source, spans) {
    // spans: [{start,end,kind}] byte offsets; kind 1 lit, 2 ident, 3 kw, 4 punct, 5 comment
    var map = byteToIndexMap(source);
    var cls = { 1: "tok-num", 2: "", 3: "tok-kw", 4: "", 5: "tok-com" };
    var out = "", pos = 0, i, s, e, js, je;
    spans.sort(function (a, b) { return a.start - b.start; });
    for (i = 0; i < spans.length; i++) {
      s = spans[i].start; e = spans[i].end;
      js = map[s]; je = map[e];
      if (js === undefined || je === undefined || js < pos) continue;
      out += escapeHtml(source.slice(pos, js));
      var text = escapeHtml(source.slice(js, je));
      out += cls[spans[i].kind] ? '<span class="' + cls[spans[i].kind] + '">' + text + "</span>" : text;
      pos = je;
    }
    out += escapeHtml(source.slice(pos));
    return out;
  }

  function renderHighlight(html) {
    var code = el("highlight-code");
    if (code) code.innerHTML = html + "\n";
    syncScroll();
  }

  var highlightTimer = null;
  function scheduleHighlight() {
    if (highlightTimer) clearTimeout(highlightTimer);
    highlightTimer = setTimeout(function () {
      var ed = editorEl();
      if (!ed) return;
      var source = ed.value;
      var seq = ++state.highlightSeq;
      // Optimistic fallback first so typing always gets colour immediately.
      renderHighlight(fallbackHighlight(source));
      requestTokens(source).then(function (spans) {
        if (seq !== state.highlightSeq) return;
        if (spans && spans.length) renderHighlight(renderHighlightWithSpans(source, spans));
      }).catch(function () { /* fallback already shown */ });
    }, 180);
  }

  /* ---------------- worker ---------------- */
  var WORKER_SOURCE = [
    "let compilerCtx = null;",
    "let loadPromise = null;",
    "async function loadCompiler(url) {",
    "  if (compilerCtx) return compilerCtx;",
    "  if (!loadPromise) {",
    "    loadPromise = (async function () {",
    "      const resp = await fetch(url);",
    "      if (!resp.ok) throw new Error('compiler asset HTTP ' + resp.status);",
    "      const bytes = await resp.arrayBuffer();",
    "      if (bytes.byteLength < 8) throw new Error('compiler asset too small');",
    "      const { instance } = await WebAssembly.instantiate(bytes, {});",
    "      compilerCtx = instance.exports;",
    "      return compilerCtx;",
    "    })();",
    "  }",
    "  return loadPromise;",
    "}",
    "function freshView(ptr, len) { return new Uint8Array(compilerCtx.memory.buffer, ptr, len); }",
    "function callCompiler(fn, reqObj) {",
    "  const data = new TextEncoder().encode(JSON.stringify(reqObj));",
    "  const cap = compilerCtx.syla_input_capacity();",
    "  if (data.length > cap) throw new Error('request of ' + data.length + ' bytes exceeds compiler limit ' + cap);",
    "  const ptr = compilerCtx.syla_input_ptr();",
    "  freshView(ptr, 0).set(data);",
    "  return fn(data.length);",
    "}",
    "function readOut(ptrFn, lenFn, freeFn) {",
    "  const ptr = ptrFn(); const len = lenFn();",
    "  const bytes = new Uint8Array(compilerCtx.memory.buffer, ptr, Math.max(len, 0)).slice();",
    "  if (freeFn) freeFn();",
    "  return bytes;",
    "}",
    "function formatFloat(v) { return Number.isInteger(v) && Number.isFinite(v) ? v.toFixed(1) : String(v); }",
    "async function executeWasm(wasmB64, stdinLines) {",
    "  const bin = Uint8Array.from(atob(wasmB64), c => c.charCodeAt(0));",
    "  if (bin.length > 16777216) throw new Error('WASM of ' + bin.length + ' bytes exceeds limit');",
    "  const queue = (stdinLines || []).slice();",
    "  const lines = []; let total = 0;",
    "  let mem = null;",
    "  function push(s) { total += s.length + 1; if (total > 1000000) throw new Error('output limit exceeded (1,000,000 chars)'); lines.push(s); }",
    "  const imports = { env: {",
    "    syla_yield_i64: v => push(v.toString()),",
    "    syla_yield_f64: v => push(formatFloat(v)),",
    "    syla_yield_bool: v => push(v !== 0 ? 'true' : 'false'),",
    "    syla_yield_str: (p, l) => push(new TextDecoder().decode(new Uint8Array(mem.buffer, p, l))),",
    "    syla_read_line: (pp, pl, op, oc) => {",
    "      const ans = queue.length ? String(queue.shift()) : '';",
    "      const enc = new TextEncoder().encode(ans);",
    "      const n = Math.min(enc.length, oc);",
    "      new Uint8Array(mem.buffer, op, oc).set(enc.subarray(0, n));",
    "      return n;",
    "    }",
    "  } };",
    "  const t0 = Date.now();",
    "  const { instance } = await WebAssembly.instantiate(bin.buffer, imports);",
    "  mem = instance.exports.memory;",
    "  if (typeof instance.exports._start === 'function') instance.exports._start();",
    "  return { lines, elapsedMs: Date.now() - t0, sizeBytes: bin.length };",
    "}",
    "onmessage = async function (ev) {",
    "  const msg = ev.data || {};",
    "  const id = msg.id;",
    "  try {",
    "    let result;",
    "    if (msg.op === 'execute') {",
    "      result = await executeWasm(msg.payload.wasmBase64, msg.payload.stdinLines);",
    "    } else {",
    "      await loadCompiler(msg.compilerUrl);",
    "      if (msg.op === 'compile') {",
    "        callCompiler(compilerCtx.syla_compile, { source: msg.payload.source, opt: true, op: 'compile' });",
    "        const bytes = readOut(compilerCtx.syla_output_ptr, compilerCtx.syla_output_len, compilerCtx.syla_free_output);",
    "        result = JSON.parse(new TextDecoder().decode(bytes));",
    "      } else if (msg.op === 'format') {",
    "        callCompiler(compilerCtx.syla_compile, { source: msg.payload.source, opt: true, op: 'format' });",
    "        const bytes = readOut(compilerCtx.syla_output_ptr, compilerCtx.syla_output_len, compilerCtx.syla_free_output);",
    "        result = JSON.parse(new TextDecoder().decode(bytes));",
    "      } else if (msg.op === 'tokens') {",
    "        callCompiler(compilerCtx.syla_tokens, { source: msg.payload.source, op: 'tokens' });",
    "        const bytes = readOut(compilerCtx.syla_token_ptr, compilerCtx.syla_token_len, compilerCtx.syla_free_tokens);",
    "        const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);",
    "        const spans = [];",
    "        for (let off = 0; off + 12 <= bytes.length; off += 12) spans.push({ start: view.getUint32(off, true), end: view.getUint32(off + 4, true), kind: view.getUint32(off + 8, true) });",
    "        result = spans;",
    "      } else { throw new Error('unknown worker op: ' + msg.op); }",
    "    }",
    "    postMessage({ id: id, ok: true, result: result });",
    "  } catch (err) {",
    "    postMessage({ id: id, ok: false, error: String((err && err.message) || err) });",
    "  }",
    "};"
  ].join("\n");

  function compilerUrl() {
    // The compiler asset lives at the site root. Pages under learn/, docs/,
    // downloads/ and status/ load app.js from the root via an absolute path
    // fallback, so resolve relative to the app.js script URL when present;
    // on the home page this is simply ./syla_web.wasm. This works both at
    // the domain root and under a repository subpath (GitHub Pages).
    try {
      var scripts = document.querySelectorAll('script[src$="app.js"]');
      for (var i = 0; i < scripts.length; i++) {
        var src = scripts[i].src;
        if (src) return new URL("syla_web.wasm", src).href;
      }
    } catch (e) { /* fall through */ }
    try { return new URL("syla_web.wasm", window.location.href).href; }
    catch (e) { return "syla_web.wasm"; }
  }

  function ensureWorker() {
    if (state.worker) return state.worker;
    var blob = new Blob([WORKER_SOURCE], { type: "text/javascript" });
    var url = URL.createObjectURL(blob);
    var w = new Worker(url);
    w.onmessage = function (ev) {
      var msg = ev.data || {};
      var p = state.pending[msg.id];
      if (!p) return;
      delete state.pending[msg.id];
      clearTimeout(p.timer);
      if (msg.ok) p.resolve(msg.result);
      else p.reject(new Error(msg.error || "worker error"));
    };
    w.onerror = function (e) {
      rejectAllPending(new Error("worker error: " + (e.message || "unknown")));
    };
    state.worker = w;
    state.workerUrl = url;
    return w;
  }

  function rejectAllPending(err) {
    Object.keys(state.pending).forEach(function (id) {
      var p = state.pending[id];
      clearTimeout(p.timer);
      delete state.pending[id];
      p.reject(err);
    });
  }

  function terminateWorker() {
    if (state.worker) {
      try { state.worker.terminate(); } catch (e) { /* ignore */ }
      state.worker = null;
    }
    if (state.workerUrl) { try { URL.revokeObjectURL(state.workerUrl); } catch (e) { /* ignore */ } state.workerUrl = null; }
  }

  function workerCall(op, payload, timeoutMs) {
    return new Promise(function (resolve, reject) {
      var w;
      try { w = ensureWorker(); }
      catch (e) { reject(e); return; }
      var id = ++state.workerSeq;
      var timer = setTimeout(function () {
        delete state.pending[id];
        // A stuck worker (e.g. infinite execution) cannot be interrupted
        // any other way; terminate and recreate it on the next request.
        terminateWorker();
        reject(new Error(op === "execute" ? "execution timed out after 10 s; the worker was restarted" : "compiler timed out; the worker was restarted"));
      }, timeoutMs || COMPILE_TIMEOUT_MS);
      state.pending[id] = { resolve: resolve, reject: reject, timer: timer, kind: op };
      try {
        w.postMessage({ id: id, op: op, payload: payload, compilerUrl: compilerUrl() });
      } catch (e) {
        clearTimeout(timer);
        delete state.pending[id];
        reject(e);
      }
    });
  }

  function requestTokens(source) {
    if (source.length > MAX_SOURCE_BYTES) return Promise.reject(new Error("source too large"));
    return workerCall("tokens", { source: source }, COMPILE_TIMEOUT_MS);
  }

  function stdinLinesFromUi() {
    var inp = el("stdin-input");
    var text = inp ? inp.value : "";
    return text ? text.split(/\r?\n/) : [];
  }

  /* ---------------- main-thread fallback execution (static examples only if worker unavailable) ---------------- */
  function decodeB64(b64) {
    var bin = atob(b64); var bytes = new Uint8Array(bin.length);
    for (var i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    return bytes;
  }
  function formatFloat(v) { return Number.isInteger(v) && Number.isFinite(v) ? v.toFixed(1) : String(v); }
  async function executeMainThread(wasmB64, stdinLines) {
    var bytes = decodeB64(wasmB64);
    if (bytes.length > MAX_WASM_BYTES) throw new Error("WASM of " + bytes.length + " bytes exceeds limit");
    var mem = null, lines = [], total = 0;
    var queue = (stdinLines || []).slice();
    function push(s) { total += s.length + 1; if (total > MAX_OUTPUT_CHARS) throw new Error("output limit exceeded"); lines.push(s); }
    var imports = { env: {
      syla_yield_i64: function (v) { push(v.toString()); },
      syla_yield_f64: function (v) { push(formatFloat(v)); },
      syla_yield_bool: function (v) { push(v !== 0 ? "true" : "false"); },
      syla_yield_str: function (p, l) { push(new TextDecoder().decode(new Uint8Array(mem.buffer, p, l))); },
      syla_read_line: function (pp, pl, op, oc) {
        var ans = queue.length ? String(queue.shift()) : "";
        var enc = new TextEncoder().encode(ans);
        var n = Math.min(enc.length, oc);
        new Uint8Array(mem.buffer, op, oc).set(enc.subarray(0, n));
        return n;
      }
    } };
    var t0 = performance.now();
    var res = await WebAssembly.instantiate(bytes.buffer, imports);
    mem = res.instance.exports.memory;
    if (typeof res.instance.exports._start === "function") res.instance.exports._start();
    return { lines: lines, elapsedMs: Math.round(performance.now() - t0), sizeBytes: bytes.length };
  }

  /* ---------------- compile paths ---------------- */
  function findStaticExample(source) {
    if (!state.staticBundle || !state.staticBundle.examples) return null;
    for (var i = 0; i < state.staticBundle.examples.length; i++) {
      if (state.staticBundle.examples[i].source === source) return state.staticBundle.examples[i];
    }
    return null;
  }

  async function compileViaServer(source) {
    var resp = await fetch("/api/compile", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ source: source, style: "preserve", opt: true })
    });
    if (!resp.ok) throw new Error("server compile HTTP " + resp.status);
    return resp.json();
  }

  // Returns a normalised result: {ok, diagnostics, ir, wasm_base64, c_source, rust_source, fmt_source}
  async function compileSource(source, token) {
    showAlert("");
    // 1. Browser compiler in a worker (genuine, works in static hosting).
    try {
      var r = await workerCall("compile", { source: source }, COMPILE_TIMEOUT_MS);
      if (token !== state.runToken) throw { cancelled: true };
      return r;
    } catch (e) {
      if (e && e.cancelled) throw e;
      if (token !== state.runToken) throw { cancelled: true };
      // fall through to other genuine paths, remembering the failure
      state.workerError = String((e && e.message) || e);
    }
    // 2. Local `syla playground` server (genuine compiler, loopback only).
    if (state.mode === "live") {
      var r2 = await compileViaServer(source);
      if (token !== state.runToken) throw { cancelled: true };
      return r2;
    }
    // 3. Static bundle: only exact precompiled examples are runnable.
    var matched = findStaticExample(source);
    if (matched) {
      return {
        ok: true,
        diagnostics: matched.diagnostics || [],
        ir: matched.ir || "",
        wasm_base64: matched.wasm_base64 || "",
        c_source: "",
        rust_source: matched.rust_source || "",
        fmt_source: matched.fmt_source || "",
        staticExample: true
      };
    }
    var err = new Error(
      "This source could not be compiled in the browser" +
      (state.workerError ? " (worker: " + state.workerError + ")" : "") +
      ". In the hosted static playground only the listed examples and single-file programs supported by the browser compiler asset run; " +
      "for full local compilation use `syla playground` or the `syla` CLI."
    );
    err.isCompileAssetError = true;
    throw err;
  }

  async function formatSource(source, token) {
    try {
      var r = await workerCall("format", { source: source }, COMPILE_TIMEOUT_MS);
      if (token !== state.runToken) throw { cancelled: true };
      return r;
    } catch (e) {
      if (e && e.cancelled) throw e;
      state.workerError = String((e && e.message) || e);
    }
    if (state.mode === "live") {
      var r2 = await compileViaServer(source);
      if (token !== state.runToken) throw { cancelled: true };
      return { ok: !!r2.fmt_source, fmt_source: r2.fmt_source || "", diagnostics: r2.diagnostics || [] };
    }
    var matched = findStaticExample(source);
    if (matched && matched.fmt_source !== undefined) {
      return { ok: true, fmt_source: matched.fmt_source || "", diagnostics: matched.diagnostics || [] };
    }
    throw new Error("Format unavailable: the browser compiler asset could not be loaded" + (state.workerError ? " (" + state.workerError + ")" : "") + ". Use `syla fmt` locally.");
  }

  /* ---------------- diagnostics rendering ---------------- */
  function renderDiagnostics(diags) {
    var view = el("diag-view");
    var badge = el("diag-count");
    if (!view) return;
    view.textContent = "";
    if (!diags || diags.length === 0) {
      view.textContent = "No diagnostics (0 errors, 0 warnings).";
      if (badge) badge.hidden = true;
      return;
    }
    diags.forEach(function (d) {
      var row = document.createElement("span");
      row.className = "diag-line diag-" + (d.severity || "error");
      var loc = d.line ? ("line " + d.line + ":" + (d.col || 1)) : "no location";
      var head = document.createElement("span");
      head.className = "diag-code";
      head.textContent = "[" + (d.code || "?") + "] " + (d.severity || "error") + " — " + (d.title || "") + " (" + loc + ") ";
      row.appendChild(head);
      row.appendChild(document.createTextNode(d.message || ""));
      if (d.help) {
        var h = document.createElement("span");
        h.className = "diag-note";
        h.textContent = "  help: " + d.help;
        row.appendChild(h);
      }
      if (d.line) {
        var btn = document.createElement("button");
        btn.type = "button";
        btn.className = "btn btn-ghost";
        btn.style.padding = "0 6px";
        btn.style.minHeight = "auto";
        btn.textContent = "Go to line " + d.line;
        btn.addEventListener("click", function () { goToLine(d.line, d.col || 1); });
        row.appendChild(document.createTextNode(" "));
        row.appendChild(btn);
      }
      view.appendChild(row);
      view.appendChild(document.createTextNode("\n"));
    });
    var errors = diags.filter(function (d) { return d.severity === "error"; }).length;
    if (badge) {
      badge.hidden = errors === 0;
      badge.textContent = String(errors);
    }
  }

  function goToLine(line, col) {
    var ed = editorEl();
    if (!ed) return;
    var lines = ed.value.split("\n");
    var idx = 0;
    for (var i = 0; i < line - 1 && i < lines.length; i++) idx += lines[i].length + 1;
    idx += Math.max(0, (col || 1) - 1);
    ed.focus();
    try { ed.setSelectionRange(idx, idx); } catch (e) { /* ignore */ }
    var lineHeight = 20;
    ed.scrollTop = Math.max(0, (line - 1) * lineHeight - 40);
    updateCursorMeta();
  }

  function activateTab(name) {
    document.querySelectorAll(".tab").forEach(function (b) {
      var on = b.dataset.tab === name;
      b.classList.toggle("active", on);
      b.setAttribute("aria-selected", on ? "true" : "false");
    });
    document.querySelectorAll(".panel").forEach(function (p) {
      p.classList.toggle("active", p.id === "panel-" + name);
    });
  }

  function renderResultBasics(result) {
    var ir = el("ir-view"); if (ir) ir.textContent = result.ir || "";
    var c = el("c-view");
    if (c) {
      c.textContent = result.c_source || (result.ok ? "(C source is produced by the browser compiler; run again if empty)" : "");
    }
    state.lastC = result.c_source || "";
    var rust = el("rust-view");
    if (rust && result.rust_source) rust.textContent = result.rust_source;
    renderDiagnostics(result.diagnostics || []);
  }

  /* ---------------- run / check / format ---------------- */
  async function runAction(action) {
    var ed = editorEl();
    if (!ed) return;
    var source = ed.value;
    if (new TextEncoder().encode(source).length > MAX_SOURCE_BYTES) {
      showAlert("Source exceeds the 256 KiB browser limit. Shorten the program or use the syla CLI.");
      setStatus("Source too large", "err");
      return;
    }
    var token = ++state.runToken;
    setBusy(true);
    showAlert("");
    setStatus(action === "format" ? "Formatting…" : action === "check" ? "Checking…" : "Compiling…");

    try {
      if (action === "format") {
        var fr = await formatSource(source, token);
        if (token !== state.runToken) return;
        renderDiagnostics(fr.diagnostics || []);
        if (fr.ok && fr.fmt_source) {
          ed.value = fr.fmt_source;
          updateLineNumbers(); updateCursorMeta(); scheduleHighlight(); scheduleAutosave();
          setStatus("Formatted (canonical style)", "ok");
        } else {
          setStatus("Format unavailable due to parse errors", "err");
          activateTab("diagnostics");
        }
        return;
      }

      var result = await compileSource(source, token);
      if (token !== state.runToken) return;
      state.lastResult = result;
      renderResultBasics(result);

      var diags = result.diagnostics || [];
      var errors = diags.filter(function (d) { return d.severity === "error"; }).length;
      var warnings = diags.filter(function (d) { return d.severity === "warning"; }).length;

      if (!result.ok) {
        el("wasm-stdout").textContent = "";
        var stats = el("run-stats");
        if (stats) stats.textContent = "Compilation failed — see Diagnostics";
        setStatus(errors ? ("Compile error (" + errors + (errors === 1 ? " error" : " errors") + ")") : "Compile error", "err");
        activateTab("diagnostics");
        return;
      }

      if (action === "check") {
        setStatus("Check passed" + (warnings ? " with " + warnings + " warning" + (warnings === 1 ? "" : "s") : ""), "ok");
        var st = el("run-stats");
        if (st) st.textContent = "Checked OK — press Run to execute";
        activateTab("diagnostics");
        return;
      }

      // Run
      if (!result.wasm_base64) {
        el("wasm-stdout").textContent = "No WebAssembly was produced for this program.";
        setStatus("No WASM output", "err");
        activateTab("output");
        return;
      }
      setStatus("Executing…");
      var execRes;
      try {
        execRes = await workerCall("execute", { wasmBase64: result.wasm_base64, stdinLines: stdinLinesFromUi() }, EXECUTE_TIMEOUT_MS);
      } catch (e) {
        if (token !== state.runToken) return;
        // Worker unavailable (e.g. no Worker support): fall back to main thread.
        execRes = await executeMainThread(result.wasm_base64, stdinLinesFromUi());
      }
      if (token !== state.runToken) return;
      el("wasm-stdout").textContent = execRes.lines.join("\n");
      var rs = el("run-stats");
      if (rs) rs.textContent = "WASM " + execRes.sizeBytes + " bytes · output " + execRes.lines.length + (execRes.lines.length === 1 ? " line" : " lines");
      var elap = el("elapsed");
      if (elap) elap.textContent = "executed in " + execRes.elapsedMs + " ms";
      setStatus("Executed OK" + (warnings ? " (" + warnings + " warning" + (warnings === 1 ? "" : "s") + ")" : ""), "ok");
      activateTab("output");
    } catch (e) {
      if (token !== state.runToken) return;
      if (e && e.cancelled) { setStatus("Cancelled"); return; }
      var msg = String((e && e.message) || e);
      if (e && e.isCompileAssetError) {
        showAlert(msg);
        setStatus("Browser compiler unavailable", "err");
      } else if (/timed out|restarted/.test(msg)) {
        showAlert(msg + ". The worker was restarted; run again.");
        setStatus("Timed out", "err");
        el("wasm-stdout").textContent = msg;
      } else {
        // Runtime trap or execution error: show it, never hide it.
        el("wasm-stdout").textContent = "Runtime error: " + msg;
        var rs2 = el("run-stats");
        if (rs2) rs2.textContent = "WASM execution failed";
        setStatus("Runtime error", "err");
        activateTab("output");
      }
    } finally {
      if (token === state.runToken) setBusy(false);
    }
  }

  function cancelRun() {
    state.runToken++;
    rejectAllPending(new Error("cancelled"));
    terminateWorker();
    setBusy(false);
    setStatus("Cancelled — worker restarted");
    el("wasm-stdout").textContent = "";
    var rs = el("run-stats"); if (rs) rs.textContent = "Cancelled";
  }

  /* ---------------- autosave ---------------- */
  var autosaveTimer = null;
  function scheduleAutosave() {
    if (autosaveTimer) clearTimeout(autosaveTimer);
    autosaveTimer = setTimeout(function () {
      try { localStorage.setItem(AUTOSAVE_KEY, editorEl().value); } catch (e) { /* ignore */ }
    }, 400);
  }
  function loadAutosave() {
    try { return localStorage.getItem(AUTOSAVE_KEY); } catch (e) { return null; }
  }
  function clearAutosave() { try { localStorage.removeItem(AUTOSAVE_KEY); } catch (e) { /* ignore */ } }

  /* ---------------- file helpers ---------------- */
  function downloadText(filename, text, mime) {
    var blob = new Blob([text], { type: mime || "text/plain;charset=utf-8" });
    var url = URL.createObjectURL(blob);
    var a = document.createElement("a");
    a.href = url; a.download = filename;
    document.body.appendChild(a); a.click(); a.remove();
    setTimeout(function () { URL.revokeObjectURL(url); }, 1000);
  }

  async function copySource() {
    var text = editorEl().value;
    try {
      await navigator.clipboard.writeText(text);
      setStatus("Source copied", "ok");
    } catch (e) {
      editorEl().focus(); editorEl().select();
      try { document.execCommand("copy"); setStatus("Source copied", "ok"); }
      catch (e2) { setStatus("Copy failed — select the text manually", "err"); }
    }
  }

  function importFile(file) {
    if (!file) return;
    if (file.size > MAX_SOURCE_BYTES) {
      showAlert("File is " + file.size + " bytes; the browser limit is " + MAX_SOURCE_BYTES + " bytes.");
      return;
    }
    var reader = new FileReader();
    reader.onload = function () {
      editorEl().value = String(reader.result || "");
      clearAutosave();
      updateLineNumbers(); updateCursorMeta(); scheduleHighlight();
      setStatus("Imported " + file.name, "ok");
    };
    reader.onerror = function () { showAlert("Could not read the selected file."); };
    reader.readAsText(file);
  }

  /* ---------------- examples ---------------- */
  function populateExamples(examples) {
    state.examples = examples || [];
    var sel = el("example-select");
    if (!sel) return;
    sel.innerHTML = "";
    state.examples.forEach(function (ex) {
      var opt = document.createElement("option");
      opt.value = ex.id;
      opt.textContent = ex.name || ex.filename || ex.id;
      sel.appendChild(opt);
    });
  }

  function setEditorSource(src) {
    editorEl().value = src;
    updateLineNumbers(); updateCursorMeta();
    renderHighlight(fallbackHighlight(src));
    scheduleHighlight();
  }

  /* ---------------- resizer ---------------- */
  function initResizer() {
    var rz = el("resizer"); var wb = el("workbench");
    var edWrap = document.querySelector(".editor-wrap");
    if (!rz || !wb || !edWrap) return;
    function applyPct(pct) {
      pct = clamp(pct, 25, 75);
      edWrap.style.flex = "0 0 " + pct + "%";
      rz.setAttribute("aria-valuenow", String(Math.round(pct)));
      rz.setAttribute("aria-valuetext", "Editor width " + Math.round(pct) + " percent");
    }
    rz.setAttribute("aria-valuemin", "25"); rz.setAttribute("aria-valuemax", "75"); rz.setAttribute("aria-valuenow", "50");
    var dragging = false;
    rz.addEventListener("pointerdown", function (e) {
      dragging = true;
      rz.setPointerCapture(e.pointerId);
      e.preventDefault();
    });
    rz.addEventListener("pointermove", function (e) {
      if (!dragging) return;
      var r = wb.getBoundingClientRect();
      applyPct(((e.clientX - r.left) / r.width) * 100);
    });
    rz.addEventListener("pointerup", function () { dragging = false; });
    rz.addEventListener("keydown", function (e) {
      var cur = parseFloat(edWrap.style.flexBasis) || 50;
      if (e.key === "ArrowLeft") { applyPct(cur - 2); e.preventDefault(); }
      else if (e.key === "ArrowRight") { applyPct(cur + 2); e.preventDefault(); }
    });
  }

  /* ---------------- static page highlighting ---------------- */
  function highlightStaticBlocks() {
    document.querySelectorAll("[data-highlight] code, .inline-code code").forEach(function (code) {
      var src = code.textContent;
      code.innerHTML = fallbackHighlight(src);
    });
  }

  /* ---------------- tabs keyboard ---------------- */
  function initTabs() {
    var tabs = Array.prototype.slice.call(document.querySelectorAll(".tab"));
    tabs.forEach(function (btn, idx) {
      btn.addEventListener("click", function () { activateTab(btn.dataset.tab); });
      btn.addEventListener("keydown", function (e) {
        var next = null;
        if (e.key === "ArrowRight") next = tabs[(idx + 1) % tabs.length];
        else if (e.key === "ArrowLeft") next = tabs[(idx - 1 + tabs.length) % tabs.length];
        if (next) { next.focus(); activateTab(next.dataset.tab); e.preventDefault(); }
      });
    });
  }

  /* ---------------- editor events ---------------- */
  function initEditor() {
    var ed = editorEl();
    if (!ed) return;
    ed.addEventListener("input", function () {
      updateLineNumbers(); updateCursorMeta(); scheduleHighlight(); scheduleAutosave();
      if (!state.busy) setStatus("Edited — press Run");
    });
    ed.addEventListener("scroll", syncScroll);
    ed.addEventListener("click", updateCursorMeta);
    ed.addEventListener("keyup", updateCursorMeta);
    ed.addEventListener("keydown", function (e) {
      if (e.key === "Tab") {
        e.preventDefault();
        var start = ed.selectionStart, end = ed.selectionEnd;
        ed.setRangeText("    ", start, end, "end");
        ed.dispatchEvent(new Event("input", { bubbles: true }));
      } else if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
        e.preventDefault(); runAction("run");
      } else if ((e.ctrlKey || e.metaKey) && (e.key === "s" || e.key === "S")) {
        e.preventDefault();
        downloadText("main.syla", ed.value, "text/x-syla;charset=utf-8");
        setStatus("Downloaded main.syla", "ok");
      }
    });
    updateLineNumbers(); updateCursorMeta();
  }

  /* ---------------- controls ---------------- */
  function initControls() {
    var run = el("btn-run"); if (run) run.addEventListener("click", function () { runAction("run"); });
    var check = el("btn-check"); if (check) check.addEventListener("click", function () { runAction("check"); });
    var fmt = el("btn-format"); if (fmt) fmt.addEventListener("click", function () { runAction("format"); });
    var cancel = el("btn-cancel"); if (cancel) cancel.addEventListener("click", cancelRun);
    var reset = el("btn-reset");
    if (reset) reset.addEventListener("click", function () {
      if (!window.confirm("Reset the editor to the selected example? Your autosaved source will be cleared.")) return;
      var id = el("example-select").value;
      var ex = state.examples.find(function (x) { return x.id === id; });
      if (ex) { setEditorSource(ex.source); clearAutosave(); setStatus("Reset to example", "ok"); }
    });
    var copy = el("btn-copy"); if (copy) copy.addEventListener("click", copySource);
    var save = el("btn-save");
    if (save) save.addEventListener("click", function () {
      downloadText("main.syla", editorEl().value, "text/x-syla;charset=utf-8");
      setStatus("Downloaded main.syla", "ok");
    });
    var dc = el("btn-download-c");
    if (dc) dc.addEventListener("click", function () {
      if (state.lastC) downloadText("main.c", state.lastC, "text/x-c;charset=utf-8");
      else setStatus("No C source yet — press Run first", "err");
    });
    var imp = el("file-import");
    if (imp) imp.addEventListener("change", function () {
      importFile(imp.files && imp.files[0]);
      imp.value = "";
    });
    var sel = el("example-select");
    if (sel) sel.addEventListener("change", function () {
      var ex = state.examples.find(function (x) { return x.id === sel.value; });
      if (ex) {
        setEditorSource(ex.source);
        clearAutosave();
        runAction("run");
      }
    });
  }

  /* ---------------- init ---------------- */
  async function init() {
    initTheme();
    initTabs();
    initEditor();
    initControls();
    initResizer();
    highlightStaticBlocks();
    renderDiagnostics([]);

    // Live server mode (local `syla playground`).
    try {
      var resp = await fetch("/api/examples");
      if (resp.ok) {
        var list = await resp.json();
        state.mode = "live";
        populateExamples(list);
        var saved = loadAutosave();
        if (saved) setEditorSource(saved);
        else if (list.length) setEditorSource(list[0].source);
        setStatus("Local server compiler ready");
        return;
      }
    } catch (e) { /* fall back to static */ }

    // Static hosting bundle (precompiled examples + browser compiler asset).
    try {
      var sresp = await fetch("./static_bundle.json");
      if (sresp.ok) {
        var bundle = await sresp.json();
        state.mode = "static";
        state.staticBundle = bundle;
        populateExamples(bundle.examples || []);
        var saved2 = loadAutosave();
        if (saved2) {
          setEditorSource(saved2);
          setStatus("Autosaved source restored");
        } else if (bundle.examples && bundle.examples.length) {
          setEditorSource(bundle.examples[0].source);
          // Precompiled example: run it without loading the 2.6 MB compiler.
          runAction("run");
        }
        return;
      }
    } catch (e) { /* fall through */ }

    setStatus("Compiler unavailable", "err");
    showAlert("Could not load the SYLA examples or browser compiler. Serve this folder over HTTP (for example with `syla playground`, or any static file server) and reload.");
  }

  if (typeof window !== "undefined" && typeof document !== "undefined") {
    if (document.readyState === "loading") window.addEventListener("DOMContentLoaded", init);
    else init();
  }
})();
