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
  var EXAMPLE_KEY = "syla-playground-example";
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
    activeExampleId: null,
    virtualFiles: {}
  };

  function el(id) { return document.getElementById(id); }
  function escapeHtml(s) {
    return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/\"/g, "&quot;");
  }
  function clamp(n, lo, hi) { return Math.max(lo, Math.min(hi, n)); }
  function prefersReducedMotion() {
    try { return window.matchMedia("(prefers-reduced-motion: reduce)").matches; } catch (e) { return false; }
  }

  /* Resolve a site-root asset from the app.js script URL so pages work both at
     the domain root and under a repository subpath (GitHub Pages /syla/). */
  function scriptBase() {
    try {
      var scripts = document.querySelectorAll('script[src$="app.js"]');
      for (var i = 0; i < scripts.length; i++) {
        if (scripts[i].src) return new URL("./", scripts[i].src).href;
      }
    } catch (e) { /* ignore */ }
    return new URL("./", window.location.href).href;
  }
  function siteAsset(name) {
    try { return new URL(name, scriptBase()).href; } catch (e) { return name; }
  }

  /* ---------------- theme ---------------- */
  var THEME_SYSTEM_DARK = null;
  function systemDark() {
    try { return window.matchMedia("(prefers-color-scheme: dark)").matches; } catch (e) { return false; }
  }
  function themePref() {
    try { return localStorage.getItem(THEME_KEY) || "auto"; } catch (e) { return "auto"; }
  }
  function applyTheme(pref) {
    pref = pref === "light" || pref === "dark" ? pref : "auto";
    var dark = pref === "dark" || (pref === "auto" && systemDark());
    var root = document.documentElement;
    root.setAttribute("data-theme", dark ? "dark" : "light");
    root.setAttribute("data-theme-pref", pref);
    document.querySelectorAll("select[data-theme-select]").forEach(function (sel) {
      if (sel.value !== pref) sel.value = pref;
    });
    var meta = document.querySelector('meta[name="theme-color"]');
    if (meta) meta.setAttribute("content", dark ? "#101820" : "#f7f8fa");
    var label = el("theme-label");
    if (label) label.textContent = dark ? "Light" : "Dark";
    return dark ? "dark" : "light";
  }
  function initTheme() {
    applyTheme(themePref());
    document.querySelectorAll("select[data-theme-select]").forEach(function (sel) {
      sel.addEventListener("change", function () {
        var pref = sel.value;
        try { localStorage.setItem(THEME_KEY, pref); } catch (e) { /* ignore */ }
        applyTheme(pref);
      });
    });
    try {
      THEME_SYSTEM_DARK = window.matchMedia("(prefers-color-scheme: dark)");
      var onChange = function () { if (themePref() === "auto") applyTheme("auto"); };
      if (THEME_SYSTEM_DARK.addEventListener) THEME_SYSTEM_DARK.addEventListener("change", onChange);
      else if (THEME_SYSTEM_DARK.addListener) THEME_SYSTEM_DARK.addListener(onChange);
    } catch (e) { /* ignore */ }
    // legacy toggle button on older pages
    var btn = el("theme-toggle");
    if (btn) btn.addEventListener("click", function () {
      var cur = document.documentElement.getAttribute("data-theme");
      var next = cur === "dark" ? "light" : "dark";
      try { localStorage.setItem(THEME_KEY, next); } catch (e) { /* ignore */ }
      applyTheme(next);
    });
  }

  /* ---------------- header navigation ---------------- */
  function initNav() {
    var btn = el("nav-toggle");
    var links = el("nav-links");
    if (!btn || !links) return;
    function setOpen(open) {
      links.classList.toggle("open", open);
      btn.setAttribute("aria-expanded", open ? "true" : "false");
      btn.setAttribute("aria-label", open ? "Close navigation menu" : "Open navigation menu");
    }
    btn.addEventListener("click", function () { setOpen(!links.classList.contains("open")); });
    links.addEventListener("click", function (e) {
      if (e.target && e.target.tagName === "A") setOpen(false);
    });
    document.addEventListener("keydown", function (e) {
      if (e.key === "Escape" && links.classList.contains("open")) { setOpen(false); btn.focus(); }
    });
    window.addEventListener("resize", function () { if (window.innerWidth > 920) setOpen(false); });
  }

  /* ---------------- syntax highlighting ---------------- */
  var KEYWORDS = {};
  ("Edition Let Set Calculate Yield Print If Then Else While For Repeat Do End Return Break Continue Define fn Struct Enum Impl Match Case Use Import Module Require Extend Extern Test Assert Mut Const Spawn Await And Or Not as be from to inclusive given returning with trait choice record impl where loop each in is mutably borrow own public private async await true false nothing To given by".split(" ")).forEach(function (w) { KEYWORDS[w] = true; });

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

  function highlightStaticBlocks() {
    document.querySelectorAll("[data-highlight] code, .inline-code code").forEach(function (code) {
      if (code.closest("#highlight-layer")) return;
      var src = code.textContent;
      code.innerHTML = fallbackHighlight(src);
    });
  }

  function addCopyButtons() {
    document.querySelectorAll(".code-block, .code-window, .code-window-output").forEach(function (block) {
      if (block.querySelector(".code-copy")) return;
      var pre = block.querySelector("pre");
      if (!pre) return;
      var target = block.querySelector(".code-block-head") || block.querySelector(".code-window-bar") || block.querySelector(".code-window-output");
      if (!target) return;
      var btn = document.createElement("button");
      btn.type = "button";
      btn.className = "code-copy";
      btn.textContent = "Copy";
      btn.setAttribute("aria-label", "Copy code to clipboard");
      btn.addEventListener("click", function () {
        var text = (pre.querySelector("code") || pre).textContent;
        function done(ok) {
          btn.textContent = ok ? "Copied" : "Copy failed";
          btn.classList.toggle("copied", ok);
          setTimeout(function () { btn.textContent = "Copy"; btn.classList.remove("copied"); }, 1600);
        }
        if (navigator.clipboard && navigator.clipboard.writeText) {
          navigator.clipboard.writeText(text).then(function () { done(true); }, function () { done(false); });
        } else { done(false); }
      });
      target.appendChild(btn);
    });
  }

  /* ---------------- homepage: expression demonstration ---------------- */
  // Every snippet and output below was compiled and executed with the SYLA
  // 1.0.0 toolchain (Edition 2026). Each computes 500 * 4 = 2000.
  var EXPR_DEMOS = [
    {
      key: "english",
      label: "Controlled English",
      source: "Edition 2026.\n\nLet price be 500.\nLet quantity be 4.\nCalculate total as price multiplied by quantity.\nYield total.",
      output: "2000"
    },
    {
      key: "conventional",
      label: "Conventional",
      source: "Edition 2026.\n\nprice = 500.\nquantity = 4.\ntotal = price * quantity.\nYield total.",
      output: "2000"
    },
    {
      key: "math",
      label: "Mathematical",
      source: "Edition 2026.\n\nLet price be 500.\nLet quantity be 4.\nYield price times quantity.",
      output: "2000"
    },
    {
      key: "hybrid",
      label: "Hybrid",
      source: "Edition 2026.\n\nLet price be 500.\nqty = 4.\nYield if price > 0 then price times qty else 0.",
      output: "2000"
    }
  ];
  var exprIndex = 0;
  function renderExprSource(source) {
    var code = el("expr-code");
    if (!code) return;
    var lines = source.split("\n");
    code.innerHTML = lines.map(function (line) {
      return '<span class="line">' + (line ? fallbackHighlight(line) : " ") + "</span>";
    }).join("");
  }
  function showExpr(index, animate) {
    var demo = EXPR_DEMOS[index];
    if (!demo) return;
    exprIndex = index;
    document.querySelectorAll(".expr-tab").forEach(function (b) {
      var on = b.dataset.expr === demo.key;
      b.setAttribute("aria-selected", on ? "true" : "false");
      b.tabIndex = on ? 0 : -1;
    });
    var stage = el("expr-stage");
    if (stage) stage.setAttribute("aria-labelledby", "expr-tab-" + demo.key);
    var panel = el("expr-panel");
    var outVal = el("expr-output-value");
    function commit() {
      renderExprSource(demo.source);
      if (outVal) outVal.textContent = demo.output;
      var accepted = el("expr-input-style");
      if (accepted) accepted.textContent = demo.label;
    }
    if (animate && panel && !prefersReducedMotion()) {
      panel.classList.remove("transforming");
      void panel.offsetWidth;
      if (outVal) outVal.textContent = "…";
      panel.classList.add("transforming");
      setTimeout(function () { commit(); panel.classList.remove("transforming"); }, 420);
    } else {
      commit();
    }
  }
  function initExpressionDemo() {
    var wrap = el("expr-demo");
    if (!wrap) return;
    var tabs = Array.prototype.slice.call(wrap.querySelectorAll(".expr-tab"));
    tabs.forEach(function (btn, idx) {
      btn.addEventListener("click", function () { showExpr(idx, true); });
      btn.addEventListener("keydown", function (e) {
        var next = null;
        if (e.key === "ArrowRight") next = tabs[(idx + 1) % tabs.length];
        else if (e.key === "ArrowLeft") next = tabs[(idx - 1 + tabs.length) % tabs.length];
        else if (e.key === "Home") next = tabs[0];
        else if (e.key === "End") next = tabs[tabs.length - 1];
        if (next) { next.focus(); showExpr(tabs.indexOf(next), true); e.preventDefault(); }
      });
    });
    showExpr(0, false);
    var transformBtn = el("expr-transform");
    if (transformBtn) transformBtn.addEventListener("click", function () {
      showExpr((exprIndex + 1) % EXPR_DEMOS.length, true);
    });
    // One restrained, one-time transformation when the section first becomes
    // visible (never required to read the content).
    if ("IntersectionObserver" in window && !prefersReducedMotion()) {
      var seen = false;
      var io = new IntersectionObserver(function (entries) {
        entries.forEach(function (entry) {
          if (entry.isIntersecting && !seen) {
            seen = true;
            setTimeout(function () { showExpr(1, true); }, 600);
            io.disconnect();
          }
        });
      }, { threshold: 0.35 });
      io.observe(wrap);
    }
  }

  /* ---------------- homepage: compiler pipeline visualisation ---------------- */
  function initPipeline() {
    var strip = el("pipeline");
    if (!strip) return;
    var steps = Array.prototype.slice.call(strip.querySelectorAll(".pipeline-step"));
    if (!steps.length) return;
    function activateAll() { steps.forEach(function (s) { s.classList.add("active"); }); }
    if (prefersReducedMotion() || !("IntersectionObserver" in window)) { activateAll(); return; }
    steps.forEach(function (s) { s.classList.remove("active"); });
    var started = false;
    var io = new IntersectionObserver(function (entries) {
      entries.forEach(function (entry) {
        if (!entry.isIntersecting || started) return;
        started = true;
        io.disconnect();
        steps.forEach(function (step, i) {
          setTimeout(function () { step.classList.add("active"); }, 180 * i);
        });
      });
    }, { threshold: 0.4 });
    io.observe(strip);
  }

  /* ---------------- documentation / learn helpers ---------------- */
  function slugify(text) {
    return String(text).toLowerCase().trim().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");
  }
  function initDocLinks() {
    document.querySelectorAll(".docs-content h2, .docs-content h3").forEach(function (h) {
      if (!h.id) h.id = slugify(h.textContent);
      if (h.querySelector(".heading-anchor")) return;
      var a = document.createElement("a");
      a.className = "heading-anchor";
      a.href = "#" + h.id;
      a.setAttribute("aria-label", "Link to section: " + h.textContent.trim());
      a.textContent = "#";
      h.appendChild(a);
    });
    var sidebarDetails = el("docs-sidebar-details");
    if (sidebarDetails && window.innerWidth <= 860) sidebarDetails.removeAttribute("open");
  }
  function initDocsSearch() {
    var input = el("docs-search");
    if (!input) return;
    var out = el("docs-search-results");
    var sections = Array.prototype.slice.call(document.querySelectorAll("[data-searchable]"));
    if (!sections.length) return;
    input.addEventListener("input", function () {
      var q = input.value.trim().toLowerCase();
      var hits = [];
      sections.forEach(function (s) {
        var hit = !q || s.textContent.toLowerCase().indexOf(q) !== -1;
        s.style.display = hit ? "" : "none";
        if (hit && q) {
          var h = s.querySelector("h2, h3, h1");
          if (h && h.id) hits.push({ id: h.id, label: h.textContent.replace(/#$/, "").trim() });
        }
      });
      if (!out) return;
      out.textContent = "";
      if (!q) return;
      if (!hits.length) { out.textContent = "No matching sections."; return; }
      var ul = document.createElement("ul");
      hits.slice(0, 8).forEach(function (hit) {
        var li = document.createElement("li");
        var a = document.createElement("a");
        a.href = "#" + hit.id;
        a.textContent = hit.label;
        li.appendChild(a);
        ul.appendChild(li);
      });
      out.appendChild(document.createTextNode(hits.length + (hits.length === 1 ? " matching section" : " matching sections")));
      out.appendChild(ul);
    });
  }
  function initLearnNavSelect() {
    var sel = el("learn-nav-select");
    if (!sel) return;
    sel.addEventListener("change", function () {
      var t = document.getElementById(sel.value);
      if (t) { t.scrollIntoView({ behavior: prefersReducedMotion() ? "auto" : "smooth", block: "start" }); }
    });
  }
  function initSectionSpy() {
    var links = Array.prototype.slice.call(document.querySelectorAll(".docs-sidebar nav a[href^='#'], .docs-toc a[href^='#']"));
    if (!links.length || !("IntersectionObserver" in window)) return;
    var map = {};
    links.forEach(function (a) { map[a.getAttribute("href").slice(1)] = a; });
    var targets = Object.keys(map).map(function (id) { return document.getElementById(id); }).filter(Boolean);
    if (!targets.length) return;
    function setActive(id) {
      links.forEach(function (a) {
        var on = a.getAttribute("href") === "#" + id;
        a.classList.toggle("active", on);
        if (on) a.setAttribute("aria-current", "true"); else a.removeAttribute("aria-current");
      });
    }
    var io = new IntersectionObserver(function (entries) {
      var visible = entries.filter(function (e) { return e.isIntersecting; });
      if (visible.length) setActive(visible[0].target.id);
    }, { rootMargin: "-72px 0px -70% 0px", threshold: 0 });
    targets.forEach(function (t) { io.observe(t); });
  }

  /* ---------------- playground: status / alert ---------------- */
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
    ["btn-run", "btn-check", "btn-format", "btn-reset", "btn-copy", "btn-save", "btn-examples"].forEach(function (id) {
      var b = el(id); if (b) b.disabled = busy;
    });
    var ex = el("example-select"); if (ex) ex.disabled = busy;
    var cancel = el("btn-cancel"); if (cancel) cancel.disabled = !busy;
  }

  /* ---------------- playground: editor ---------------- */
  function editorEl() { return el("code-editor"); }
  function updateLineNumbers() {
    var ed = editorEl(); var ln = el("line-numbers");
    if (!ed || !ln) return;
    var count = ed.value.split("\n").length;
    var html = "";
    for (var i = 1; i <= count; i++) html += i + (i < count ? "<br>" : "");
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
    updateActiveLine();
  }
  function updateActiveLine() {
    var ed = editorEl(); var bar = el("editor-active-line");
    if (!ed || !bar) return;
    var upTo = ed.value.slice(0, ed.selectionStart || 0);
    var line = upTo.split("\n").length;
    bar.style.top = (14 + (line - 1) * 22 - ed.scrollTop) + "px";
  }
  function updateCursorMeta() {
    var ed = editorEl(); var meta = el("editor-meta");
    if (!ed || !meta) return;
    var upTo = ed.value.slice(0, ed.selectionStart || 0);
    var parts = upTo.split("\n");
    var line = parts.length;
    var col = parts[parts.length - 1].length + 1;
    var lines = ed.value.split("\n").length;
    meta.textContent = lines + (lines === 1 ? " line" : " lines") + " · Ln " + line + ", Col " + col;
    updateActiveLine();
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
    "function callCompiler(fn, reqObj) {",
    "  const data = new TextEncoder().encode(JSON.stringify(reqObj));",
    "  const cap = compilerCtx.syla_input_capacity();",
    "  if (data.length > cap) throw new Error('request of ' + data.length + ' bytes exceeds compiler limit ' + cap);",
    "  const ptr = compilerCtx.syla_input_ptr();",
    "  if (!ptr) throw new Error('compiler input pointer is null');",
    "  if (ptr < 0 || ptr + data.length > compilerCtx.memory.buffer.byteLength) throw new Error('compiler input out of bounds (ptr=' + ptr + ', mem=' + compilerCtx.memory.buffer.byteLength + ')');",
    "  new Uint8Array(compilerCtx.memory.buffer, ptr, data.length).set(data);",
    "  return fn(data.length);",
    "}",
    "function readOut(ptrFn, lenFn, freeFn) {",
    "  const ptr = ptrFn(); const len = lenFn();",
    "  if (len < 0) { if (freeFn) freeFn(); throw new Error('compiler returned negative length ' + len); }",
    "  if (len > 0 && (!ptr || ptr + len > compilerCtx.memory.buffer.byteLength)) { if (freeFn) freeFn(); throw new Error('compiler output out of bounds (ptr=' + ptr + ', len=' + len + ', mem=' + compilerCtx.memory.buffer.byteLength + ')'); }",
    "  const bytes = new Uint8Array(compilerCtx.memory.buffer, ptr, len).slice();",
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
    "        callCompiler(compilerCtx.syla_compile, { source: msg.payload.source, files: msg.payload.files || {}, opt: true, op: 'compile' });",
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
    // The compiler asset lives at the site root; resolve it relative to the
    // app.js script URL so pages in subpaths (learn/, docs/, playground/)
    // and GitHub Pages repository subpaths all work.
    return siteAsset("syla_web.wasm");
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
    // 0. Static bundle: an exact precompiled example runs without fetching
    //    the 2.6 MB browser compiler (lazy loading preserved).
    if (state.mode === "static") {
      var matched = findStaticExample(source);
      if (matched && matched.wasm_base64) {
        return {
          ok: true,
          diagnostics: matched.diagnostics || [],
          ir: matched.ir || "",
          wasm_base64: matched.wasm_base64,
          c_source: "",
          rust_source: matched.rust_source || "",
          fmt_source: matched.fmt_source || "",
          staticExample: true
        };
      }
    }
    // 1. Browser compiler in a worker (genuine, works in static hosting).
    try {
      var r = await workerCall("compile", { source: source, files: state.virtualFiles || {} }, COMPILE_TIMEOUT_MS);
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
    var matched2 = findStaticExample(source);
    if (matched2) {
      return {
        ok: true,
        diagnostics: matched2.diagnostics || [],
        ir: matched2.ir || "",
        wasm_base64: matched2.wasm_base64 || "",
        c_source: "",
        rust_source: matched2.rust_source || "",
        fmt_source: matched2.fmt_source || "",
        staticExample: true
      };
    }
    var err = new Error(
      "This source could not be compiled in the browser" +
      (state.workerError ? " (worker: " + state.workerError + ")" : "") +
      ". In the hosted static playground only the listed examples and single-file programs supported by the browser compiler asset run; " +
      "Bundled example modules load from a confined in-memory project; other local modules need `syla playground` or the `syla` CLI."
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
        btn.className = "btn btn-ghost btn-sm";
        btn.textContent = "Go to line " + d.line;
        btn.addEventListener("click", function () { goToLine(d.line, d.col || 1); });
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
    ed.scrollTop = Math.max(0, (line - 1) * 22 - 60);
    updateCursorMeta();
    syncScroll();
  }

  function activateTab(name) {
    document.querySelectorAll(".tab").forEach(function (b) {
      var on = b.dataset.tab === name;
      b.classList.toggle("active", on);
      b.setAttribute("aria-selected", on ? "true" : "false");
      b.tabIndex = on ? 0 : -1;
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
        var so0 = el("wasm-stdout"); if (so0) so0.textContent = "";
        var stats0 = el("run-stats");
        if (stats0) stats0.textContent = "Compilation failed — see Diagnostics";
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
        var so1 = el("wasm-stdout"); if (so1) so1.textContent = "No WebAssembly was produced for this program.";
        setStatus("No WASM output", "err");
        activateTab("output");
        return;
      }
      setStatus("Executing…");
      var execRes = await workerCall("execute", { wasmBase64: result.wasm_base64, stdinLines: stdinLinesFromUi() }, EXECUTE_TIMEOUT_MS);
      if (token !== state.runToken) return;
      var stdout = el("wasm-stdout"); if (stdout) stdout.textContent = execRes.lines.join("\n");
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
      var stdoutErr = el("wasm-stdout");
      if (e && e.isCompileAssetError) {
        showAlert(msg);
        setStatus("Browser compiler unavailable", "err");
      } else if (/timed out|restarted/.test(msg)) {
        showAlert(msg + ". The worker was restarted; run again.");
        setStatus("Timed out", "err");
        if (stdoutErr) stdoutErr.textContent = msg;
      } else {
        // Runtime trap or execution error: show it, never hide it.
        if (stdoutErr) stdoutErr.textContent = "Runtime error: " + msg;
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
    var out = el("wasm-stdout"); if (out) out.textContent = "";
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
    if (sel) {
      sel.innerHTML = "";
      state.examples.forEach(function (ex) {
        var opt = document.createElement("option");
        opt.value = ex.id;
        opt.textContent = ex.name || ex.filename || ex.id;
        sel.appendChild(opt);
      });
    }
    var list = el("examples-list");
    if (list) {
      list.innerHTML = "";
      state.examples.forEach(function (ex) {
        var b = document.createElement("button");
        b.type = "button";
        b.className = "example-item";
        b.dataset.example = ex.id;
        b.innerHTML = escapeHtml(ex.name || ex.filename || ex.id) + "<small>" + escapeHtml(ex.filename || "") + "</small>";
        b.addEventListener("click", function () { chooseExample(ex.id); closeDrawer(); });
        list.appendChild(b);
      });
    }
    syncExampleSelection();
  }
  function syncExampleSelection() {
    document.querySelectorAll(".example-item").forEach(function (b) {
      b.classList.toggle("active", b.dataset.example === state.activeExampleId);
    });
    var sel = el("example-select");
    if (sel && state.activeExampleId) sel.value = state.activeExampleId;
  }
  function setEditorSource(src) {
    editorEl().value = src;
    updateLineNumbers(); updateCursorMeta();
    renderHighlight(fallbackHighlight(src));
    scheduleHighlight();
  }
  function chooseExample(id) {
    var ex = state.examples.find(function (x) { return x.id === id; });
    if (!ex) return;
    state.activeExampleId = id;
    state.virtualFiles = ex.files || {};
    try { localStorage.setItem(EXAMPLE_KEY, id); } catch (e) { /* ignore */ }
    syncExampleSelection();
    setEditorSource(ex.source);
    clearAutosave();
    if (ex.browser_unsupported) {
      var out = el("wasm-stdout"); if (out) out.textContent = "";
      var rs = el("run-stats"); if (rs) rs.textContent = "Not executable in the browser playground";
      var diag = [{ severity: "error", code: "E0416", title: "Host operation unavailable in the browser playground", message: "This example uses " + ex.browser_unsupported + ", which the browser WebAssembly profile cannot execute. Use the syla CLI or syla playground server instead.", line: 1, col: 1 }];
      renderDiagnostics(diag);
      showAlert("This example uses " + ex.browser_unsupported + ", which the browser playground cannot execute. Run it with the syla CLI (syla run examples/" + ex.filename + "). You can still edit it to remove the host operation and press Run.");
      setStatus("CLI only: " + ex.browser_unsupported, "err");
      activateTab("diagnostics");
      return;
    }
    runAction("run");
  }
  function openDrawer() {
    var d = el("examples-drawer"), b = el("examples-backdrop"), btn = el("btn-examples");
    if (!d) return;
    d.classList.add("open");
    d.setAttribute("aria-hidden", "false");
    if (b) b.hidden = false;
    if (btn) btn.setAttribute("aria-expanded", "true");
  }
  function closeDrawer() {
    var d = el("examples-drawer"), b = el("examples-backdrop"), btn = el("btn-examples");
    if (!d) return;
    d.classList.remove("open");
    d.setAttribute("aria-hidden", "true");
    if (b) b.hidden = true;
    if (btn) { btn.setAttribute("aria-expanded", "false"); btn.focus(); }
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
      if (window.innerWidth <= 820) return;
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
    rz.addEventListener("pointercancel", function () { dragging = false; });
    rz.addEventListener("keydown", function (e) {
      var cur = parseFloat(edWrap.style.flex) || 50;
      if (e.key === "ArrowLeft") { applyPct(cur - 2); e.preventDefault(); }
      else if (e.key === "ArrowRight") { applyPct(cur + 2); e.preventDefault(); }
      else if (e.key === "Home") { applyPct(25); e.preventDefault(); }
      else if (e.key === "End") { applyPct(75); e.preventDefault(); }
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
        else if (e.key === "Home") next = tabs[0];
        else if (e.key === "End") next = tabs[tabs.length - 1];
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
      var id = state.activeExampleId || (el("example-select") && el("example-select").value);
      var ex = state.examples.find(function (x) { return x.id === id; });
      if (ex) { state.virtualFiles = ex.files || {}; setEditorSource(ex.source); clearAutosave(); setStatus("Reset to example", "ok"); }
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
    if (sel) sel.addEventListener("change", function () { chooseExample(sel.value); });
    var exBtn = el("btn-examples");
    if (exBtn) { exBtn.addEventListener("click", openDrawer); exBtn.setAttribute("aria-expanded", "false"); }
    var exClose = el("examples-close"); if (exClose) exClose.addEventListener("click", closeDrawer);
    var exBackdrop = el("examples-backdrop"); if (exBackdrop) exBackdrop.addEventListener("click", closeDrawer);
    document.addEventListener("keydown", function (e) {
      if (e.key === "Escape") {
        var d = el("examples-drawer");
        if (d && d.classList.contains("open")) closeDrawer();
      }
      if ((e.ctrlKey || e.metaKey) && e.key === "Enter" && editorEl() && document.activeElement !== editorEl()) {
        e.preventDefault(); runAction("run");
      }
    });
  }

  /* ---------------- init playground ---------------- */
  async function initPlayground() {
    if (!editorEl()) return;
    initTabs();
    initEditor();
    initControls();
    initResizer();
    renderDiagnostics([]);

    // Static hosting bundle first (precompiled examples + browser compiler
    // asset). This is the normal path for the hosted site and makes no
    // failing request.
    try {
      var sresp = await fetch(siteAsset("static_bundle.json"));
      if (sresp.ok) {
        var bundle = await sresp.json();
        state.mode = "static";
        state.staticBundle = bundle;
        populateExamples(bundle.examples || []);
        var saved2 = loadAutosave();
        if (saved2) {
          var savedExId = null;
          try { savedExId = localStorage.getItem(EXAMPLE_KEY); } catch (e) { /* ignore */ }
          var savedEx = savedExId && state.examples.find(function (x) { return x.id === savedExId; });
          if (savedEx) {
            state.activeExampleId = savedEx.id;
            state.virtualFiles = savedEx.files || {};
            syncExampleSelection();
          }
          setEditorSource(saved2);
          setStatus("Autosaved source restored");
        } else if (bundle.examples && bundle.examples.length) {
          state.activeExampleId = bundle.examples[0].id;
          state.virtualFiles = bundle.examples[0].files || {};
          try { localStorage.setItem(EXAMPLE_KEY, bundle.examples[0].id); } catch (e) { /* ignore */ }
          syncExampleSelection();
          setEditorSource(bundle.examples[0].source);
          // Precompiled example: run it without loading the 2.6 MB compiler.
          runAction("run");
        }
        return;
      }
    } catch (e) { /* fall through to live server probe */ }

    // Live server mode (local `syla playground`), only when no static
    // bundle is present. This avoids a failed request on the hosted site.
    try {
      var resp = await fetch("/api/examples");
      if (resp.ok) {
        var list = await resp.json();
        state.mode = "live";
        populateExamples(list);
        if (list.length) state.virtualFiles = list[0].files || {};
        var saved = loadAutosave();
        if (saved) {
          var savedLiveId = null;
          try { savedLiveId = localStorage.getItem(EXAMPLE_KEY); } catch (e) { /* ignore */ }
          var savedLive = savedLiveId && state.examples.find(function (x) { return x.id === savedLiveId; });
          if (savedLive) {
            state.activeExampleId = savedLive.id;
            state.virtualFiles = savedLive.files || {};
            syncExampleSelection();
          }
          setEditorSource(saved);
        }
        else if (list.length) {
          state.activeExampleId = list[0].id;
          syncExampleSelection();
          setEditorSource(list[0].source);
        }
        setStatus("Local server compiler ready");
        return;
      }
    } catch (e) { /* fall through */ }

    setStatus("Compiler unavailable", "err");
    showAlert("Could not load the SYLA examples or browser compiler. Serve this folder over HTTP (for example with `syla playground`, or any static file server) and reload.");
  }

  function initSite() {
    initTheme();
    initNav();
    highlightStaticBlocks();
    addCopyButtons();
    initExpressionDemo();
    initPipeline();
    initDocLinks();
    initDocsSearch();
    initLearnNavSelect();
    initSectionSpy();
    // Reveal animation for the wordmark is a one-time class added by markup;
    // nothing else to start.
  }

  function boot() {
    initSite();
    initPlayground();
  }

  if (typeof window !== "undefined" && typeof document !== "undefined") {
    if (document.readyState === "loading") window.addEventListener("DOMContentLoaded", boot);
    else boot();
  }
})();
