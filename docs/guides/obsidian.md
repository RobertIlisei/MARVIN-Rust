# Using a project as an Obsidian vault

MARVIN writes memory facts, backlog items and plans as Markdown files under
`<project>/.marvin/`. You can open the project folder as an
[Obsidian](https://obsidian.md) vault and read them there.

Ask MARVIN to set up the vault. It is never done on its own.

## What setup writes

- `.obsidian/app.json` with ignore filters. An existing vault keeps your other
  settings.
- `MARVIN.md`, an index note.
- Links between notes, so the graph view is connected.
- The code graph as one canvas, `graphify-out/obsidian/graph.canvas`, if a graph
  exists. It makes no note for each symbol.

It does not edit notes you wrote. The setup tool asks for a confirm.

Obsidian does not index folders whose name starts with a dot. To see `.marvin/`,
install a community plugin that shows hidden folders (MARVIN suggests "Hidden
Folders Access") and enable it for `.marvin`.

## Related

- [ADR-0065](../decisions/0065-obsidian-vault-project-as-vault.md)
