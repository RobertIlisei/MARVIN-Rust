# Skills and plugins

## Skills

A skill is a folder with a `SKILL.md` that MARVIN loads when a task matches it.

| Source | Location |
|---|---|
| Your skills | `~/.claude/skills/` |
| Project skills | `<project>/.marvin/skills/` |
| MARVIN's own (`marvin:…`) | Built into the app |
| Plugin skills | From plugins enabled for the project |

The **Skills** pane lists them, chooses which are active for the project, installs
from a Git URL, and updates installed skills. An install clones and copies the
skill folders. It runs nothing from the repository. Skills can carry scripts, so
only add sources you trust.

`scripts/install-skills.sh` installs a starter set once. It never updates a
skill that is already there. To update, use the Skills pane; a skill with no
recorded source needs **Set source…** once.

### Active skills per project

`<project>/.marvin/skills.json` records the choice. By default every installed
skill is still listed to the model, and the active set is named to it. With
`"allowlist": true` the unchosen ones are removed from the model's list. You can
still type `/name`.

### Skills named in a brief

A first message with a `Skills:` line records those names on the session. A
scope-met close is refused while a named skill has not run, unless the final
message says `Skill not used: <name> — <reason>`. A project can also list
`first`, `after_last_edit`, `strict`, `optional`, `close` and `profiles` in
`skills.json`. MARVIN ships no skill names and no path patterns. See
[ADR-0138](../decisions/0138-skills-a-brief-names-are-recorded-and-checked-at-the-close.md).

## Plugins

MARVIN can use Claude Code plugins. A plugin loads into a turn only when it is
enabled for the project in `<project>/.marvin/plugins.json`. The default is
none, even if the plugin is enabled in Claude Code.

The **Plugins** pane enables plugins, installs them from a marketplace or plugin
repository URL into `~/.claude/plugins/`, and updates the ones MARVIN installed.
Nothing from the repository runs at install.

What an enabled plugin can contribute:

| Part | In MARVIN |
|---|---|
| Skills and slash commands | Loaded |
| MCP servers | Loaded; their tools go through the confirm gate |
| Agents | Loaded, read-only. Dispatch asks for a confirm. |
| Hooks | Never loaded |

## Related

- [ADR-0053](../decisions/0053-plugins-as-local-plugin-loader.md), [ADR-0054](../decisions/0054-plugin-agents-read-only-hooks-stay-stripped.md), [ADR-0071](../decisions/0071-install-provenance-and-update-path.md)
- [Tool permission policy](../security/tool-policy.md)
