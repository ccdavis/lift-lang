#!/usr/bin/env bash
# Smoke-test the lift-lsp server over stdio without a real editor.
#
# Sends initialize -> initialized -> didOpen (a doc with a type error) ->
# shutdown -> exit, with small gaps so each message lands in its own read()
# (batching every frame into a single read makes tower-lsp's framed reader
# stall after the first message). Asserts a publishDiagnostics notification
# comes back.
#
# Usage: cargo build --features lsp --bin lift-lsp && scripts/lsp_smoke.sh
set -euo pipefail
cd "$(dirname "$0")/.."

BIN=target/debug/lift-lsp
[ -x "$BIN" ] || { echo "build first: cargo build --features lsp --bin lift-lsp"; exit 1; }

# Write each JSON-RPC message as a Content-Length framed file.
python3 - <<'PY'
import json
def w(name, o):
    b = json.dumps(o).encode()
    open(f"/tmp/lift_lsp_{name}.bin", "wb").write(
        b"Content-Length: %d\r\n\r\n%s" % (len(b), b))
doc = "let z: Int = true;\noutput(z)"
w("init",   {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{},"processId":None,"rootUri":None}})
w("inited", {"jsonrpc":"2.0","method":"initialized","params":{}})
w("open",   {"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///tmp/smoke.lt","languageId":"lift","version":1,"text":doc}}})
w("shut",   {"jsonrpc":"2.0","id":2,"method":"shutdown"})
w("exit",   {"jsonrpc":"2.0","method":"exit"})
PY

OUT=$(mktemp)
{ cat /tmp/lift_lsp_init.bin;   sleep 0.4
  cat /tmp/lift_lsp_inited.bin; sleep 0.4
  cat /tmp/lift_lsp_open.bin;   sleep 1.5
  cat /tmp/lift_lsp_shut.bin
  cat /tmp/lift_lsp_exit.bin
} | timeout 15 "$BIN" > "$OUT" 2>/dev/null

if tr -d '\r' < "$OUT" | grep -q '"method":"textDocument/publishDiagnostics"'; then
    echo "PASS: publishDiagnostics received"
    tr -d '\r' < "$OUT" | grep -ao '"message":"[^"]*"' | head
    exit 0
else
    echo "FAIL: no publishDiagnostics in server output" >&2
    exit 1
fi
