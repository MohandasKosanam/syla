/* Syle Interactive Browser WASM Playground Client (zero external dependencies) */
(function () {
  "use strict";

  const state = {
    examples: [],
    staticMode: false,
    staticBundle: null,
  };

  function el(id) {
    return document.getElementById(id);
  }

  function decodeBase64ToBytes(b64) {
    const binStr = atob(b64);
    const bytes = new Uint8Array(binStr.length);
    for (let i = 0; i < binStr.length; i++) {
      bytes[i] = binStr.charCodeAt(i);
    }
    return bytes;
  }

  function formatFloat(v) {
    if (Number.isInteger(v) && Number.isFinite(v)) {
      return v.toFixed(1);
    }
    return String(v);
  }

  async function executeWasmBase64(wasmBase64) {
    const bytes = decodeBase64ToBytes(wasmBase64);
    let mem = null;
    const decoder = new TextDecoder("utf-8");
    const encoder = new TextEncoder();
    const lines = [];
    const rawStdin = el("stdin-input") ? el("stdin-input").value : "";
    const stdinQueue = rawStdin ? rawStdin.split(/\r?\n/) : [];
    const imports = {
      env: {
        syle_yield_i64: (v) => lines.push(v.toString()),
        syle_yield_f64: (v) => lines.push(formatFloat(v)),
        syle_yield_bool: (v) => lines.push(v !== 0 ? "true" : "false"),
        syle_yield_str: (ptr, len) => {
          const slice = new Uint8Array(mem.buffer, ptr, len);
          lines.push(decoder.decode(slice));
        },
        syle_read_line: (promptPtr, promptLen, outPtr, outCap) => {
          const promptText =
            promptLen > 0
              ? decoder.decode(new Uint8Array(mem.buffer, promptPtr, promptLen))
              : "Input:";
          const answer =
            stdinQueue.length > 0
              ? stdinQueue.shift()
              : (window.prompt(promptText) ?? "");
          const encoded = encoder.encode(answer);
          const n = Math.min(encoded.length, outCap);
          new Uint8Array(mem.buffer, outPtr, outCap).set(encoded.subarray(0, n));
          return n;
        },
      },
    };

    const t0 = performance.now();
    const { instance } = await WebAssembly.instantiate(bytes.buffer, imports);
    mem = instance.exports.memory;
    if (typeof instance.exports._start === "function") {
      instance.exports._start();
    }
    const elapsedMs = (performance.now() - t0).toFixed(2);
    return { lines, elapsedMs, sizeBytes: bytes.length };
  }

  function renderGraphSvg(mermaidText) {
    const container = el("graph-svg");
    if (!container) return;
    if (!mermaidText) {
      container.innerHTML = "";
      return;
    }
    const lines = mermaidText.split(/\r?\n/);
    const edges = [];
    for (const raw of lines) {
      const line = raw.trim();
      if (!line || line.startsWith("flowchart")) continue;
      if (line.includes("==>") || line.includes("-->") || line.includes("-.->")) {
        edges.push(line);
      }
    }
    const pills = edges.length
      ? edges
          .map(
            (e) =>
              `<div style="margin:4px 0;padding:6px 10px;border:1px solid #2a3542;border-radius:6px;background:#161d24;font-family:var(--mono);font-size:12px;">${escapeHtml(e)}</div>`
          )
          .join("")
      : '<div style="color:#8b949e;font-size:12px;">No external module or capability edges declared.</div>';
    container.innerHTML = `<div style="font-size:12px;color:#93c5fd;margin-bottom:6px;font-weight:600;">Capability &amp; Module Edges</div>${pills}`;
  }

  function escapeHtml(s) {
    return String(s)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;");
  }

  function setStatus(text, kind) {
    const s = el("status-line");
    if (!s) return;
    s.textContent = text;
    s.className = "status-text" + (kind ? " " + kind : "");
  }

  function activateTab(tabName) {
    document.querySelectorAll(".tab").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.tab === tabName);
    });
    document.querySelectorAll(".panel").forEach((p) => {
      p.classList.toggle("active", p.id === "panel-" + tabName);
    });
  }

  function formatDiagnostics(diags) {
    if (!diags || diags.length === 0) {
      return "No diagnostics (0 errors, 0 warnings).";
    }
    return diags
      .map((d) => {
        const loc = d.line ? `Line ${d.line}:${d.col || 1}` : "Global";
        const help = d.help ? `\n  help: ${d.help}` : "";
        return `[${d.code}] ${d.title} (${loc})\n  ${d.message}${help}`;
      })
      .join("\n\n");
  }

  async function compileAndRun(onlyFormat) {
    const source = el("code-editor").value;
    const style = el("style-select").value;
    setStatus("Compiling...", "");

    let result = null;
    if (state.staticMode && state.staticBundle) {
      const selectedId = el("example-select").value;
      const matched = (state.staticBundle.examples || []).find(
        (ex) => ex.id === selectedId && ex.source === source
      );
      if (matched) {
        result = matched;
      } else {
        setStatus("Static mode: select a pre-compiled example or run `syle playground` locally for live editing", "err");
        return;
      }
    } else {
      const resp = await fetch("/api/compile", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ source, style, opt: true }),
      });
      result = await resp.json();
    }

    el("ir-view").textContent = result.ir || "";
    el("rust-view").textContent = result.rust_source || "";
    el("graph-mermaid").textContent = result.graph || "";
    renderGraphSvg(result.graph || "");
    el("diag-view").textContent = formatDiagnostics(result.diagnostics || []);

    if (onlyFormat) {
      if (result.fmt_source) {
        el("code-editor").value = result.fmt_source;
        setStatus(`Formatted (${style})`, "ok");
      } else {
        setStatus("Format unavailable due to parse errors", "err");
        activateTab("diagnostics");
      }
      return;
    }

    if (!result.ok) {
      el("wasm-stdout").textContent = "";
      el("wasm-stats").textContent = "Compilation failed";
      setStatus("Compile error", "err");
      activateTab("diagnostics");
      return;
    }

    if (result.wasm_base64) {
      try {
        const execRes = await executeWasmBase64(result.wasm_base64);
        el("wasm-stdout").textContent = execRes.lines.join("\n");
        el("wasm-stats").textContent = `WASM ${execRes.sizeBytes} bytes executed in ${execRes.elapsedMs} ms`;
        setStatus("Executed OK", "ok");
        activateTab("output");
      } catch (err) {
        el("wasm-stdout").textContent = String(err);
        el("wasm-stats").textContent = "WASM runtime trap";
        setStatus("WASM execution error", "err");
        activateTab("output");
      }
    }
  }

  function populateExamples(examples) {
    state.examples = examples || [];
    const sel = el("example-select");
    sel.innerHTML = "";
    state.examples.forEach((ex) => {
      const opt = document.createElement("option");
      opt.value = ex.id;
      opt.textContent = ex.name || ex.filename || ex.id;
      sel.appendChild(opt);
    });
    if (state.examples.length > 0) {
      el("code-editor").value = state.examples[0].source;
    }
  }

  async function init() {
    document.querySelectorAll(".tab").forEach((btn) => {
      btn.addEventListener("click", () => activateTab(btn.dataset.tab));
    });

    el("btn-run").addEventListener("click", () => compileAndRun(false));
    el("btn-format").addEventListener("click", () => compileAndRun(true));
    el("btn-clear").addEventListener("click", () => {
      el("wasm-stdout").textContent = "";
      el("wasm-stats").textContent = "Cleared";
    });
    el("example-select").addEventListener("change", () => {
      const id = el("example-select").value;
      const ex = state.examples.find((x) => x.id === id);
      if (ex) {
        el("code-editor").value = ex.source;
        compileAndRun(false);
      }
    });

    try {
      const resp = await fetch("/api/examples");
      if (resp.ok) {
        const list = await resp.json();
        populateExamples(list);
        return;
      }
    } catch (_) {
      // Fallback to static bundle when hosted without `syle playground` server
    }

    try {
      const staticResp = await fetch("./static_bundle.json");
      if (staticResp.ok) {
        const bundle = await staticResp.json();
        state.staticMode = true;
        state.staticBundle = bundle;
        el("mode-badge").textContent = "Static WASM Bundle";
        populateExamples(bundle.examples || []);
        await compileAndRun(false);
      }
    } catch (_) {
      setStatus("Could not load examples", "err");
    }
  }

  if (typeof window !== "undefined" && typeof document !== "undefined") {
    window.addEventListener("DOMContentLoaded", init);
  }
})();
