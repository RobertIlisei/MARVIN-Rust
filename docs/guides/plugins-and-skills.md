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
from a Git URL, and shows [updates](#updates). An install clones and copies the
skill folders. It runs nothing from the repository. A skill that is already there
is never replaced: update it, or delete its folder first. Skills can carry scripts, so
only add sources you trust.

`scripts/install-skills.sh` installs a starter set once. It never updates a
skill that is already there. To update, use the Skills pane.

### Active skills per project

`<project>/.marvin/skills.json` records the choice. By default every installed
skill is still listed to the model, and the active set is named to it. With
`"allowlist": true` the unchosen ones are removed from the model's list. You can
still type `/name`.

### Skills named in a brief

A first message with a `Skills:` line records those names on the session. Put
them in backticks: a name without them counts only when a skill of exactly that
name is installed, and MARVIN says once what it could not read. A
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
repository URL into `~/.claude/plugins/`, and shows [updates](#updates), also for
plugins that Claude Code installed. Nothing from the repository runs at install.

What an enabled plugin can contribute:

| Part | In MARVIN |
|---|---|
| Skills and slash commands | Loaded |
| MCP servers | Loaded; their tools go through the confirm gate. One that uses a name of MARVIN's own is refused. |
| Agents | Loaded, read-only. Dispatch asks for a confirm. |
| Hooks | Never loaded |

## Updates

MARVIN looks for new versions once a day, in the background. It asks the address
each skill or plugin was installed from, sends nothing about you or your project,
and installs nothing. The count on the pane's icon and the **Updates** tab show
what it found. To turn this off: **Settings → General → Look for updates of
skills and plugins**. **Check for Updates** in the pane's menu looks at once, and
is the only thing that looks at the skills of a project.

### Where something comes from

An update needs a recorded source. For what has none, MARVIN looks at files on
your Mac: the marketplace of a plugin, a skills lock file, the Git remote of a
skill's folder, an identical copy in a plugin. What it finds is a proposal:
"Looks like it comes from …". You confirm it, one by one or all at once. With
**Compare with a Repository…** you name a repository yourself. **Set Source…**
records an address you type. A skill you wrote shows "Yours, no source" and is
left alone.

### Look, then install

**What's New** shows the version, commit and date, the changed files and the
differences in the text. Read it: a skill is text the assistant follows. What
deserves a look stands apart: new or changed scripts, MCP servers, hooks,
commands, agents, more tools, new addresses. **Install This Version** installs
exactly what was shown. If something changed in between, MARVIN shows it again.

A new version counts at the latest from a tab's next message. A turn that is
running keeps the text it has already read.

- **You changed the installed copy.** MARVIN says so and asks: keep yours, or take
  the new version. The replaced copy is kept.
- **Go Back** returns to one of the last two versions.
- **Update All** updates each one on its own. It is there when nothing in the list
  needs a look.
- **Review…** takes its place when something does. One sheet lists everything that
  waits, with what is new in each and its difference behind a fold. Text and links
  are ticked already; scripts, hooks, MCP servers and the like wait for your tick,
  and for a copy you changed you decide one by one. **Update** installs what is
  ticked, exactly as it was shown.
- **An item that its source no longer has** keeps working. **Stop Asking** leaves it
  in peace; **Remove…** asks first, then moves a skill to the Trash or takes a
  plugin out of the list that MARVIN and Claude Code share.
- **Update by Itself** is off for every item. When it is on, MARVIN still asks
  when something deserves a look or when you changed the copy, and the row says
  when it updated.
- **Skip This Version** and **Stay on This Version** keep an item where it is.

Only you can do this, in the app. A tab, the supervisor or another program can
read the list and change nothing.

## Related

- [ADR-0053](../decisions/0053-plugins-as-local-plugin-loader.md), [ADR-0054](../decisions/0054-plugin-agents-read-only-hooks-stay-stripped.md), [ADR-0071](../decisions/0071-install-provenance-and-update-path.md), [ADR-0154](../decisions/0154-library-updates-are-found-shown-and-swapped-in-one-step.md)
- [Tool permission policy](../security/tool-policy.md)
