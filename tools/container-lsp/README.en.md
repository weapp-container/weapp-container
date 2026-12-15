# `@weapp-container/lsp`

**English** · [简体中文](README.md)

Read-only language service for mini-program source. Inside a project directory it answers definition, references, diagnostics, and compile or runtime error lookup. It does not edit source and does not connect to a device.

Requires Node.js 24.22.2. tsdown builds the package, and the npm tarball ships only `dist`. After installation, `weapp-container-lsp` serves the language protocol on stdin/stdout, and `weapp-container-source` prints one JSON object per query.

## Language server

```bash
weapp-container-lsp
```

The process always uses stdin/stdout. Initialization requires a project root URI. It supports incremental text documents, go to definition, find references, pull diagnostics, and the experimental `weapp/sourceQuery` request.

## Source queries

```bash
weapp-container-source definition --project . --file pages/index/index.wxml --line 0 --character 10
weapp-container-source references --project . --file pages/index/index.js --line 4 --character 2
weapp-container-source diagnostics --project . --file pages/index/index.wxml
weapp-container-source trace --project . --kind compile --error 'pages/index/index.wxml:1:1'
weapp-container-source mcp --project .
```

`--file` is a project-relative path. `--line` and `--character` are zero-based, and the column is a UTF-16 offset. `--kind` is `compile` or `runtime`. `--error` accepts compiler diagnostic JSON, a `file:line:column` location, a device report, or a runtime stack. `--pack` points at a portable pack directory that contains `manifest.json` and `blobs/sha256`. `mcp` accepts only `--project`.

On failure the process exits with status 1 and writes one `{ "error": "..." }` line to stderr.
