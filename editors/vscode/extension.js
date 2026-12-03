// Zero-dependency VS Code stdio client for `syle lsp` (JSON-RPC 2.0 with Content-Length framing).
const cp = require('child_process');
const vscode = require('vscode');

class SyleLspClient {
  constructor(command, workspaceFolders) {
    this.command = command;
    this.workspaceFolders = workspaceFolders || [];
    this.nextId = 1;
    this.pending = new Map();
    this.buffer = Buffer.alloc(0);
    this.diagnostics = vscode.languages.createDiagnosticCollection('syle');
    this.proc = cp.spawn(this.command, ['lsp'], { stdio: ['pipe', 'pipe', 'pipe'] });

    this.proc.stdout.on('data', (chunk) => this._onData(chunk));
    this.proc.stderr.on('data', (chunk) => {
      console.error('[syle-lsp]', chunk.toString('utf8'));
    });
  }

  _onData(chunk) {
    this.buffer = Buffer.concat([this.buffer, chunk]);
    while (true) {
      const sep = this.buffer.indexOf('\r\n\r\n');
      if (sep === -1) break;
      const header = this.buffer.slice(0, sep).toString('ascii');
      const m = /Content-Length:\s*(\d+)/i.exec(header);
      if (!m) {
        this.buffer = this.buffer.slice(sep + 4);
        continue;
      }
      const len = parseInt(m[1], 10);
      const total = sep + 4 + len;
      if (this.buffer.length < total) break;
      const body = this.buffer.slice(sep + 4, total).toString('utf8');
      this.buffer = this.buffer.slice(total);
      try {
        this._handleMessage(JSON.parse(body));
      } catch (e) {
        console.error('[syle-lsp] invalid JSON:', e);
      }
    }
  }

  _handleMessage(msg) {
    if (msg.id !== undefined && this.pending.has(msg.id)) {
      const { resolve, reject } = this.pending.get(msg.id);
      this.pending.delete(msg.id);
      if (msg.error) reject(new Error(msg.error.message || 'LSP error'));
      else resolve(msg.result);
      return;
    }
    if (msg.method === 'textDocument/publishDiagnostics' && msg.params) {
      const uri = vscode.Uri.parse(msg.params.uri);
      const list = (msg.params.diagnostics || []).map((d) => {
        const range = new vscode.Range(
          d.range.start.line,
          d.range.start.character,
          d.range.end.line,
          d.range.end.character
        );
        const sev = d.severity === 2
          ? vscode.DiagnosticSeverity.Warning
          : vscode.DiagnosticSeverity.Error;
        const diag = new vscode.Diagnostic(range, d.message, sev);
        diag.code = d.code;
        diag.source = 'syle';
        return diag;
      });
      this.diagnostics.set(uri, list);
    }
  }

  _write(obj) {
    const json = JSON.stringify(obj);
    const byteLen = Buffer.byteLength(json, 'utf8');
    const frame = `Content-Length: ${byteLen}\r\n\r\n${json}`;
    if (this.proc && !this.proc.killed) {
      this.proc.stdin.write(frame, 'utf8');
    }
  }

  request(method, params) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this._write({ jsonrpc: '2.0', id, method, params });
    });
  }

  notify(method, params) {
    this._write({ jsonrpc: '2.0', method, params });
  }

  async start() {
    await this.request('initialize', {
      processId: process.pid,
      workspaceFolders: this.workspaceFolders.map((f) => ({
        uri: f.uri.toString(),
        name: f.name,
      })),
      capabilities: {},
    });
    this.notify('initialized', {});
  }

  async stop() {
    try {
      await this.request('shutdown', null);
      this.notify('exit', {});
    } catch (_) {
      // Ignore errors during teardown
    }
    this.diagnostics.dispose();
    if (this.proc && !this.proc.killed) {
      this.proc.kill();
    }
  }
}

let client;

function toLspPos(pos) {
  return { line: pos.line, character: pos.character };
}

function toVsRange(r) {
  return new vscode.Range(r.start.line, r.start.character, r.end.line, r.end.character);
}

function toWorkspaceEdit(we) {
  const edit = new vscode.WorkspaceEdit();
  if (we && we.changes) {
    for (const [uriStr, edits] of Object.entries(we.changes)) {
      const uri = vscode.Uri.parse(uriStr);
      for (const te of edits) {
        edit.replace(uri, toVsRange(te.range), te.newText);
      }
    }
  }
  return edit;
}

async function activate(context) {
  const cfg = vscode.workspace.getConfiguration('syle');
  const serverPath = cfg.get('server.path', 'syle');
  client = new SyleLspClient(serverPath, vscode.workspace.workspaceFolders);
  await client.start();

  for (const doc of vscode.workspace.textDocuments) {
    if (doc.languageId === 'syle') {
      client.notify('textDocument/didOpen', {
        textDocument: {
          uri: doc.uri.toString(),
          languageId: 'syle',
          version: doc.version,
          text: doc.getText(),
        },
      });
    }
  }

  const selector = { language: 'syle', scheme: 'file' };
  context.subscriptions.push(
    vscode.workspace.onDidOpenTextDocument((doc) => {
      if (doc.languageId === 'syle') {
        client.notify('textDocument/didOpen', {
          textDocument: { uri: doc.uri.toString(), languageId: 'syle', version: doc.version, text: doc.getText() },
        });
      }
    }),
    vscode.workspace.onDidChangeTextDocument((e) => {
      if (e.document.languageId === 'syle') {
        client.notify('textDocument/didChange', {
          textDocument: { uri: e.document.uri.toString(), version: e.document.version },
          contentChanges: [{ text: e.document.getText() }],
        });
      }
    }),
    vscode.workspace.onDidCloseTextDocument((doc) => {
      if (doc.languageId === 'syle') {
        client.notify('textDocument/didClose', {
          textDocument: { uri: doc.uri.toString() },
        });
      }
    }),
    vscode.languages.registerHoverProvider(selector, {
      async provideHover(doc, pos) {
        const res = await client.request('textDocument/hover', {
          textDocument: { uri: doc.uri.toString() },
          position: toLspPos(pos),
        });
        if (!res || !res.contents) return null;
        return new vscode.Hover(new vscode.MarkdownString(res.contents.value));
      },
    }),
    vscode.languages.registerDefinitionProvider(selector, {
      async provideDefinition(doc, pos) {
        const res = await client.request('textDocument/definition', {
          textDocument: { uri: doc.uri.toString() },
          position: toLspPos(pos),
        });
        if (!res || !res.uri) return null;
        return new vscode.Location(vscode.Uri.parse(res.uri), toVsRange(res.range));
      },
    }),
    vscode.languages.registerCompletionItemProvider(
      selector,
      {
        async provideCompletionItems(doc, pos) {
          const items = await client.request('textDocument/completion', {
            textDocument: { uri: doc.uri.toString() },
            position: toLspPos(pos),
          });
          if (!Array.isArray(items)) return [];
          return items.map((it) => {
            const ci = new vscode.CompletionItem(it.label);
            ci.detail = it.detail;
            if (it.insertText) {
              ci.insertText = it.insertTextFormat === 2
                ? new vscode.SnippetString(it.insertText)
                : it.insertText;
            }
            return ci;
          });
        },
      },
      '.',
      ':'
    ),
    vscode.languages.registerCodeActionsProvider(selector, {
      async provideCodeActions(doc, range) {
        const actions = await client.request('textDocument/codeAction', {
          textDocument: { uri: doc.uri.toString() },
          range: { start: toLspPos(range.start), end: toLspPos(range.end) },
        });
        if (!Array.isArray(actions)) return [];
        return actions.map((a) => {
          const ca = new vscode.CodeAction(a.title, vscode.CodeActionKind.QuickFix);
          if (a.edit) ca.edit = toWorkspaceEdit(a.edit);
          return ca;
        });
      },
    }),
    vscode.languages.registerRenameProvider(selector, {
      async provideRenameEdits(doc, pos, newName) {
        const we = await client.request('textDocument/rename', {
          textDocument: { uri: doc.uri.toString() },
          position: toLspPos(pos),
          newName,
        });
        return toWorkspaceEdit(we);
      },
    }),
    vscode.languages.registerDocumentFormattingEditProvider(selector, {
      async provideDocumentFormattingEdits(doc, options) {
        const edits = await client.request('textDocument/formatting', {
          textDocument: { uri: doc.uri.toString() },
          options: { tabSize: options.tabSize, insertSpaces: options.insertSpaces },
        });
        if (!Array.isArray(edits)) return [];
        return edits.map((te) => vscode.TextEdit.replace(toVsRange(te.range), te.newText));
      },
    })
  );
}

async function deactivate() {
  if (client) {
    await client.stop();
  }
}

module.exports = { activate, deactivate };
