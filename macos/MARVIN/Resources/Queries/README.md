# Tree-sitter highlight queries

Copies of `highlights.scm`, one per language. `SyntaxHighlighter.swift` reads them from
the app's `Queries/` folder. They are copied here because the bundle of a language package
can only be reached from inside that package.

| Files | Source |
|---|---|
| `swift.scm`, `typescript.scm`, `go.scm`, `rust.scm`, `json.scm`, `html.scm`, `c.scm`, `cpp.scm`, `bash.scm` | `queries/highlights.scm` of the package `tree-sitter-<language>` that `macos/Package.swift` and `macos/project.yml` pin |
| `yaml.scm`, `markdown.scm`, `python.scm` | the grammars in [`macos/Vendored/`](../../../Vendored) |

To renew one, change the pin in both files, run `swift package update` in `macos/`, and copy
the file from `.build/checkouts/<package>/queries/`. The vendored ones have a `SOURCE.md`
that says how.

To add a language, add its package to both files, its query here, and a case to
`SyntaxHighlighter.HighlightLanguage`.
