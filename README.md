<h1>MARVIN</h1>

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="./docs/assets/brain/brain-still.webp">
  <img src="./docs/assets/brain/brain.webp" alt="MARVIN's brain on a dark panel: thousands of particles on a slowly turning sphere. It goes from idle to thinking, tool and writing, with the state's name under it, and back to idle" width="380" align="right" vspace="8">
</picture>

**A native macOS app for building software with Claude. One role writes the code, others advise, research and watch, and every action passes a gate before it runs.**

Editor, source control, terminal and a map of your code are built in. It is for developers who want several tasks running at once and still decide what happens to their code.

[Get started](#get-started) · [Features](#features) · [How it works](#how-it-works) · [Documentation](#documentation) · [Questions](#questions)

<a href="https://github.com/RobertIlisei/MARVIN-Rust/releases/latest"><img src="https://img.shields.io/github/v/release/RobertIlisei/MARVIN-Rust?label=release&color=blue" alt="The newest release"></a> <img src="https://img.shields.io/badge/macOS-14%2B%20%C2%B7%20Apple%20Silicon-lightgrey" alt="Platform: macOS 14 or later on Apple Silicon"> <a href="./LICENSE"><img src="https://img.shields.io/badge/licence-MIT-blue" alt="Licence: MIT"></a>

> [!IMPORTANT]
> MARVIN is young, and it changes often: behaviour and file formats can change between versions. Apple has not notarized it, so you allow it yourself [the first time](#open-it-the-first-time).

<br clear="both"><br>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/main-window-dark.png">
    <img src="./docs/assets/main-window-light.png" alt="MARVIN's main window: the project's files on the left, a Swift file in the editor, and a chat tab where the assistant has finished a small change and run its tests" width="900">
  </picture>
  <br><sub>The main window, drawn from invented data.</sub>
</p>

## What makes it different

- **Everyone has one job.** In each tab one assistant holds the whole conversation and writes the code. Helpers give a second opinion or do research and cannot change your files. It is a division of work, not a chain of agents that pass a task along.
- **Limits in code, not only in the prompt.** Every tool call passes a gate that allows it, refuses it or asks you. A force push is refused in every setting.
- **Several tasks at once, without collisions.** A new tab works on its own git branch, in its own copy of the files.
- **Your rules.** Use MARVIN's way of working, write your own rules in plain words, or use none. If you let it, MARVIN proposes a rule when the same mistake keeps coming back.
- **It keeps what it learns in your project.** Facts, plans and deferred work are Markdown files next to your code, not hidden state.

## Everyone has one job

| Role | What it does | What it may change |
|---|---|---|
| **Executor** | Talks with you, plans, writes, tests and commits | The tab's own copy of the project |
| **Advisor** | Argues against hard decisions, and the work waits for it | Nothing |
| **Scouts** | Research several questions at once | Nothing |
| **Implementer** | Builds one bounded side task | Only a copy made for it, which is merged afterwards |
| **Supervisor** | Watches the tabs, answers what your brief already answers, brings you the rest | No project file |
| **You** | Decide what matters | Everything |

You choose the model for the executor, the advisor, the scouts and the supervisor. A fast model can write while the strongest one reviews the hard decisions. With MARVIN's rules, an edit to sign-in, credentials, migrations or CI is refused until the advisor has been asked.

[White paper](./docs/whitepaper/WHITEPAPER.md) ([PDF](./docs/whitepaper/MARVIN-white-paper.pdf)) · [Executor and advisor](./docs/concepts/advisor-strategy.md) · [Why not a team of agents](./docs/concepts/single-assistant.md)

## Features

### Chat, plans and permission cards

Choose **Ask** to explore without changes, **Plan** to approve an approach first, or **Agent** to do the work. A plan becomes a list of steps that is saved in your project and ticked off as the work moves on. When a tool call needs you, the chat shows a card with the exact command or diff.

<p align="center">
  <picture>
    <source media="(prefers-reduced-motion: reduce) and (prefers-color-scheme: dark)" srcset="./docs/assets/gate-dark-still.svg">
    <source media="(prefers-reduced-motion: reduce)" srcset="./docs/assets/gate-light-still.svg">
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/gate-dark.svg">
    <img src="./docs/assets/gate-light.svg" alt="Drawing of three tool calls at the permission gate, with permissions set to asks first. Reading a file runs. Editing a file waits until you click Allow. A force push is refused, with the reason" width="760">
  </picture>
</p>

[Workflows](./docs/guides/workflows.md) · [Confirm gate](./docs/concepts/confirm-gate.md)

### Parallel tabs, each in its own worktree

A new tab gets its own git worktree, branch and block of ten ports. The Sessions pane shows which tabs are working, waiting or need you, and tells you before a merge whether it would conflict. **Rewind** takes a tab back to any of your messages: the chat, the files or both.

<p align="center">
  <picture>
    <source media="(prefers-reduced-motion: reduce) and (prefers-color-scheme: dark)" srcset="./docs/assets/tabs-dark-still.svg">
    <source media="(prefers-reduced-motion: reduce)" srcset="./docs/assets/tabs-light-still.svg">
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/tabs-dark.svg">
    <img src="./docs/assets/tabs-light.svg" alt="Drawing of three tabs that commit side by side, each on its own branch. You merge tab A. Tab B now conflicts, syncs in its own folder, and you merge it. You merge tab C last" width="760">
  </picture>
</p>

[Tabs and sessions](./docs/guides/tabs-and-sessions.md) · [Worktrees](./docs/guides/worktrees.md) · [Rewind](./docs/guides/rewind.md)

### Editor and source control

An editor with syntax highlighting, project-wide search and replace, a terminal, a problems panel and a preview pane. Stage, commit, push and pull without leaving the window, and see branches and merges as a graph that follows what other programs do to the repository. A commit takes what the panel showed you, or nothing. Review the assistant's edits side by side, accept or reject them by hunk, or comment on lines and send the comments back as one message.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/review-changes-dark.png">
    <img src="./docs/assets/review-changes-light.png" alt="Review Changes: the file before and after the edit, side by side, with Comment, Reject and Accept for each hunk, each file and all files" width="820">
  </picture>
</p>

[Source control and review](./docs/guides/source-control.md)

### The code graph

With [graphify](https://github.com/Graphify-Labs/graphify) installed, MARVIN asks a graph of your code and documents before it reads files: who calls this function, what breaks if it changes. When you ask who tests a method, the tests that call it come first, then tests that use its class and call the name, then tests that reach it through a helper. For exact answers it also asks the language servers already on your Mac. Building the graph uses no model.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/code-graph-dark.png">
    <img src="./docs/assets/code-graph-light.png" alt="The Graph panel with UsageLedger selected and its neighbours, next to a chat that answers what breaks if UsageLedger changes and names three places with file and line" width="820">
  </picture>
</p>

[Code graph](./docs/concepts/graphify-integration.md) · [Code navigation](./docs/guides/code-navigation.md)

### The supervisor

With several tabs open, somebody has to answer the small questions. The supervisor is an optional session that does this for you: you talk to it, and it talks to the tabs.

- It answers a question that your brief already answers, nudges a tab that stopped in the middle of its plan, and brings you everything else as a card with the exact action on it.
- It works through a list of tasks that you approve once, and merges a finished branch only after your own test command passes.
- It is off until you start it, and at first it only proposes. You switch on one kind of decision at a time.
- Production, the main line, deleting data, money, credentials and its own rights are never its decision. A daily limit caps its cost, and one shortcut stops everything.

[Supervisor](./docs/guides/supervisor.md) · [What is built and what is planned](#the-supervisor-step-by-step)

### Practice rules

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/practice-rules-dark.png">
  <img src="./docs/assets/practice-rules-light.png" alt="The Practice pane with your own rules and MARVIN's, each with what it does: stops, reminds or advises" width="400" align="right">
</picture>

You choose how the assistant works: with MARVIN's rules, with your own, or without any. The permission gate stays on in every choice. Write a rule in plain words, try it on the last 30 days, and decide whether it stops, reminds or only advises. If you turn it on, Practice also looks back at your sessions every night. When the same mistake shows up in three of them, it proposes a rule, and later shows you whether the rule worked. That uses no model, and nothing changes without your click.

[Practice](./docs/guides/practice.md)

### Backlog

When the assistant finds a bug while it works on something else, it files it instead of fixing it on the side. You keep the item or dismiss it, start a plan from it, and the commit that names it closes it. Nothing is pulled from the backlog on its own.

[Backlog](./docs/guides/backlog.md)

### Skills and plugins

Skills are instructions the assistant loads when a task matches. Add your own, install them from a Git URL, or enable Claude Code plugins for one project at a time. Nothing from a repository runs when you install it, and hooks from plugins are never loaded.

[Skills and plugins](./docs/guides/plugins-and-skills.md)

<br clear="both">

### The brain

The brain shows what the tab you are looking at is doing. The pictures here are drawn with the app's own shader and simulation.

<!-- The non-breaking spaces keep the five cards equally wide on a phone. -->
<table>
  <tr>
    <td align="center" valign="top" width="20%">
      <picture>
        <source media="(prefers-reduced-motion: reduce)" srcset="./docs/assets/brain/state-idle-still.webp">
        <img src="./docs/assets/brain/state-idle.webp" alt="The brain in the state idle: the particles drift slowly on the sphere, in a cool white" width="150">
      </picture>
      <br><strong>idle</strong><br><sup>&nbsp;&nbsp;&nbsp;No&nbsp;turn&nbsp;is&nbsp;running.&nbsp;&nbsp;&nbsp;</sup>
    </td>
    <td align="center" valign="top" width="20%">
      <picture>
        <source media="(prefers-reduced-motion: reduce)" srcset="./docs/assets/brain/state-thinking-still.webp">
        <img src="./docs/assets/brain/state-thinking.webp" alt="The brain in the state thinking: a dense sphere that streams quickly" width="150">
      </picture>
      <br><strong>thinking</strong><br><sup>&nbsp;A&nbsp;turn&nbsp;has&nbsp;started,&nbsp;or&nbsp; a&nbsp;tool&nbsp;result&nbsp;is&nbsp;read.</sup>
    </td>
    <td align="center" valign="top" width="20%">
      <picture>
        <source media="(prefers-reduced-motion: reduce)" srcset="./docs/assets/brain/state-tool-still.webp">
        <img src="./docs/assets/brain/state-tool.webp" alt="The brain in the state tool: the particles gather at a few points" width="150">
      </picture>
      <br><strong>tool</strong><br><sup>&nbsp;&nbsp;A&nbsp;tool&nbsp;is&nbsp;being&nbsp;used.&nbsp;&nbsp;</sup>
    </td>
    <td align="center" valign="top" width="20%">
      <picture>
        <source media="(prefers-reduced-motion: reduce)" srcset="./docs/assets/brain/state-writing-still.webp">
        <img src="./docs/assets/brain/state-writing.webp" alt="The brain in the state writing: quick streams that turn with the sphere" width="150">
      </picture>
      <br><strong>writing</strong><br><sup>The&nbsp;reply&nbsp;is&nbsp;coming&nbsp;in.</sup>
    </td>
    <td align="center" valign="top" width="20%">
      <picture>
        <source media="(prefers-reduced-motion: reduce)" srcset="./docs/assets/brain/state-error-still.webp">
        <img src="./docs/assets/brain/state-error.webp" alt="The brain in the state error: the sphere is red" width="150">
      </picture>
      <br><strong>error</strong><br><sup>The&nbsp;turn&nbsp;failed,&nbsp;or &nbsp;&nbsp;&nbsp;the&nbsp;engine&nbsp;is&nbsp;gone.&nbsp;&nbsp;&nbsp;</sup>
    </td>
  </tr>
</table>

<p align="center">
  <img src="./docs/assets/main-window-brain.png" alt="MARVIN's main window while a turn runs: a Swift file in the editor, the brain in the state tool at the top right, and below it the chat with the running command swift test --filter UsageLedgerTests" width="820">
</p>

It sits above the chat and is off at first: **Layout › Brain** in the toolbar shows it. While the supervisor's workspace is open, it describes the supervisor. With Reduce Motion on, it holds still.

### Costs and context

The status bar shows what the tab has cost and how full its context is. The cost popover splits the figure by day and by model, and says whether it is a bill, an estimate or only the API price of work your plan covers.

[Cost tracking](./docs/operations/cost-tracking.md)

<br clear="both">

## How it works

```mermaid
%%{init: {"theme": "base", "themeVariables": {"primaryColor": "#3d5488", "primaryTextColor": "#ffffff", "primaryBorderColor": "#8098c8", "lineColor": "#76808c", "textColor": "#76808c", "clusterBkg": "transparent", "clusterBorder": "#76808c", "titleColor": "#76808c", "edgeLabelBackground": "#56606e"}}}%%
flowchart LR
  subgraph mac["Your Mac"]
    app["MARVIN.app<br/>SwiftUI"]
    engine["marvin-engine<br/>Rust"]
    gate{"Permission gate"}
    claude["claude program<br/>one per running turn"]
    repo[("Your project<br/>files, git, .marvin/")]
    data[("~/.marvin/<br/>sessions, settings, costs")]
  end
  api["Anthropic or<br/>OpenRouter"]

  app <-->|"HTTP on 127.0.0.1:3030"| engine
  engine <-->|"JSON lines"| claude
  claude -->|"every tool call"| gate
  gate -->|"allowed"| repo
  engine --> data
  claude <-->|HTTPS| api
```

The app is the interface. It starts the engine, which runs the `claude` program for each turn, decides about its tool calls and serves files, git and sessions. There is no MARVIN server. [Architecture](./docs/getting-started/architecture.md) follows [one message to the finished turn](./docs/getting-started/architecture.md#one-message-from-the-chat-to-the-finished-turn).

### How a tool call is decided

```mermaid
%%{init: {"theme": "base", "themeVariables": {"primaryColor": "#3d5488", "primaryTextColor": "#ffffff", "primaryBorderColor": "#8098c8", "lineColor": "#76808c", "textColor": "#76808c", "clusterBkg": "transparent", "clusterBorder": "#76808c", "titleColor": "#76808c", "edgeLabelBackground": "#56606e"}, "flowchart": {"rankSpacing": 28, "nodeSpacing": 40, "wrappingWidth": 460}}}%%
flowchart TD
  call(["The assistant wants to run a tool"]) --> never["On the refused list? Force push, publishing, deleting your home folder"]
  never -->|no| mode["Ask or Plan mode, and it would change something?"]
  mode -->|no| reach["Does it reach outside the tab, or spend CI minutes?"]
  reach -->|no| reads["Does it only read?"]
  reads -->|no| posture["What are the tab's permissions?"]
  never -->|yes| deny(["Refused, with the reason"])
  mode -->|yes| deny
  reach -->|yes| ask["A card asks you"]
  posture -->|asks first| ask
  reads -->|yes| run(["Runs"])
  posture -->|"auto-approve or full auto"| logged(["Runs, and is logged"])
  ask -->|allow| run
  ask -->|"deny, or in asks first no answer in 5 minutes"| deny
  classDef yes fill:#1e6e38,stroke:#6bd18f,color:#ffffff
  classDef wait fill:#865000,stroke:#f0a94e,color:#ffffff
  classDef no fill:#b0301e,stroke:#ff8d80,color:#ffffff
  class run,logged yes
  class ask wait
  class deny no
```

| Tool call | asks first | auto-approve (default) | full auto |
|---|---|---|---|
| Read and search files | runs | runs | runs |
| A shell command that provably only reads | runs | runs | runs |
| Edit or create a file | asks | runs, logged | runs, logged |
| Any other shell command, web access | asks | runs, logged | runs, logged |
| A command that reaches the main checkout from a tab with its own worktree | asks | asks | runs, logged |
| A command that spends CI minutes | asks | asks | asks |
| Push from a tab with its own worktree | refused | refused | refused |
| Force push, `git reset --hard`, publishing a package, `rm -rf ~` | refused | refused | refused |

The [tool permission policy](./docs/security/tool-policy.md) has the full list. The gate reads commands; it is not a sandbox. An optional [sandbox](./docs/security/command-sandbox.md) limits what shell commands may write.

### Tabs, worktrees and merging

```mermaid
%%{init: {"theme": "base", "themeVariables": {"primaryColor": "#3d5488", "primaryTextColor": "#ffffff", "primaryBorderColor": "#8098c8", "lineColor": "#76808c", "textColor": "#76808c", "clusterBkg": "transparent", "clusterBorder": "#76808c", "titleColor": "#76808c", "edgeLabelBackground": "#56606e"}}}%%
flowchart LR
  main[("Your checkout<br/>and branch")]
  main -->|"first message"| a["Tab A<br/>own branch and folder"]
  main -->|"first message"| b["Tab B<br/>own branch and folder"]
  a -->|commits| ra["Ready to integrate"]
  b -->|commits| rb["Ready to integrate"]
  ra --> check{"Trial merge"}
  rb --> check
  check -->|clean| merge["You click Merge<br/>local, never a push"]
  check -->|conflict| sync["Sync: the tab resolves it<br/>in its own folder"]
  sync --> check
  merge --> main
```

More: [what a worktree shares and what it does not](./docs/guides/worktrees.md).

### The supervisor, step by step

All of it is in the app and passes its tests. "New" means it has not been used on a real project yet.

| Part | State |
|---|---|
| Watch tabs, answer questions, nudge, narrow permissions, answer ordinary cards | in use |
| A list of briefs you approve once, opened one by one | in use |
| Merging finished tabs into one branch after your test command passes | in use |
| A default for new tabs, more reasons to wake, its own notes | new |
| Emergency stop for everything it runs | new |
| Mandates: it approves for you, per category, with an end date | new |
| One-time permissions, and the list of what was decided for you | new |
| Starting backlog items you marked ready, with limits you set | new |
| Merging into several branches, in groups behind one test, with conflict scripts you approve | new |
| Running the project's own commands that you approve once, by name, time or event | new |
| Limits for memory, swap, disk and load that hold new work | new |
| A tab that investigates a failure, a helper that reads the web, a daily report | new |
| A week of recording beside a person, before it takes over a kind of work | open |

[What it may do alone, under a mandate and never](./docs/guides/supervisor.md#who-decides-what) · [The plan](./docs/plans/supervisor-mandate.md)

## Get started

### Requirements

- A Mac with Apple Silicon and macOS 14 or later.
- `git`.
- [Claude Code](https://code.claude.com/docs/en/setup) 2.1.354 or newer, which runs the turns. You install it yourself, as Anthropic describes; MARVIN finds it.
- Access to Claude: the login of Claude Code on this Mac, or an API key from [Anthropic](https://platform.claude.com/) or [OpenRouter](https://openrouter.ai). Read [what Anthropic says about the login](./docs/security/credentials.md#using-your-claude-code-login) first.

Optional: [graphify](https://github.com/Graphify-Labs/graphify) for the code graph (`uv tool install "graphifyy[mcp]"`) and Playwright's browser for [browser checks](./docs/guides/browser-checks.md) (`npx playwright install chromium`).

### Install

```bash
brew install --cask robertilisei/marvin/marvin-ai
```

Use the full name: another app is called `marvin` in Homebrew's own list. MARVIN goes to the `Applications` folder in your home folder. Without Homebrew, take the zip from the [releases](https://github.com/RobertIlisei/MARVIN-Rust/releases/latest) and move the app there yourself.

To update, quit MARVIN, then run `brew update` and `brew upgrade --cask robertilisei/marvin/marvin-ai`.

### Open it the first time

Apple has not checked (notarized) MARVIN, so macOS refuses to open it at first. If you trust where you got it:

1. Open MARVIN from the `Applications` folder in your home folder. macOS refuses. Click **Done**, not **Move to Bin**.
2. Open **System Settings ▸ Privacy & Security**, scroll to **Security** and choose **Open Anyway**. The button is there for about an hour.

macOS may ask again after an update.

<details>
<summary><strong>Build it from source</strong></summary>

You need Xcode, [XcodeGen](https://github.com/yonaskolb/XcodeGen) and a stable [Rust toolchain](https://rustup.rs).

```bash
git clone https://github.com/RobertIlisei/MARVIN-Rust.git
cd MARVIN-Rust

scripts/build-rust-app.sh --release
```

The result is `macos/build-release/MARVIN.app`. The script installs nothing: move the app to `~/Applications` yourself.

</details>

### First run

1. Open MARVIN. If you are signed in to Claude Code, there is nothing to set up. Otherwise sign in with `claude auth login`, or add a key in **Settings › Authentication**.
2. Press `⌘O` and choose a folder. A git repository works best.
3. Pick how much MARVIN may do without asking. The default is **auto-approve**; choose **asks first** to confirm edits and commands.
4. Ask something in **Ask** mode, then let **Plan** or **Agent** change something.

The [quickstart](./docs/getting-started/quickstart.md) goes further.

<details>
<summary><strong>Configuration</strong></summary>

Most choices are in Settings and belong to the app or to one tab. The engine also reads environment variables, for example:

| Variable | Default | Meaning |
|---|---|---|
| `MARVIN_DATA_DIR` | `~/.marvin/` | Sessions, settings and costs |
| `ANTHROPIC_API_KEY` | none | An API key, if none is set in Settings |
| `MARVIN_MODEL` | newest Opus | The model when a tab names none |
| `MARVIN_CONFIRM_TIMEOUT_MS` | `300000` | How long a permission card waits in **asks first** |
| `MARVIN_WORKTREE_MIN_FREE_GB` | `10` | Free disk space needed for a new tab's worktree |
| `MARVIN_GRAPH_REFRESH_MAX` | `1` | Graph refreshes at the same time |
| `MARVIN_CODE_NAV` | on | `off` stops MARVIN from using language servers |

All of them: [environment variables](./docs/reference/env-vars.md). Files in a project's `.marvin/` folder: [storage layout](./docs/reference/storage.md#project-directory).

</details>

<details>
<summary><strong>Where data is kept</strong></summary>

| Data | Place |
|---|---|
| Transcripts, tab settings, costs, the project list | `~/.marvin/` |
| API key set in Settings | `~/.marvin/auth-config.json`, readable by you only |
| Memory, backlog, plans, worktrees, project settings | `<project>/.marvin/` |
| Code graph | `<project>/graphify-out/` |
| App preferences | macOS preferences, `net.marvin.macos` |
| Logs | `~/Library/Logs/MARVIN/` |

</details>

<details>
<summary><strong>Repository layout</strong></summary>

| Path | Content |
|---|---|
| [`macos/MARVIN/`](./macos/MARVIN) | The app: views and services, in SwiftUI |
| [`macos/MARVINLogic/`](./macos/MARVINLogic) | Decisions that need no window, so that tests can reach them |
| [`macos/MARVINTests/`](./macos/MARVINTests) | The app's tests |
| [`rust/`](./rust) | The engine, a Cargo workspace. [What each crate does](./docs/getting-started/architecture.md#the-engines-crates) |
| [`docs/`](./docs) | Guides, reference, concepts and decision records |
| [`scripts/`](./scripts) | Build and helper scripts |
| [`.claude/`](./.claude) | Commands and skills for coding agents that work on MARVIN |

</details>

## Testing

```bash
cd rust
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cd ../macos
swift build && swift run MARVINTests
```

The tests use a stand-in for Claude, so they need no login and cost nothing. More in [Testing](./docs/development/testing.md).

## Questions

**Does it need an API key?** No. MARVIN runs its turns through the `claude` program, so a Claude Code login on this Mac works, and the usage counts towards your Claude plan. An API key from Anthropic or OpenRouter works as well. Anthropic asks products built on its tools to use API keys, and MARVIN has no special approval; see [Credentials](./docs/security/credentials.md).

**Where is my data?** On your Mac, in `~/.marvin/` and in each project's `.marvin/` folder. Your messages, and the files and command output the assistant reads, go to the model provider you chose. See [Data flow](./docs/security/data-flow.md).

**Does it work without the internet?** The assistant does not: every turn needs the model provider. The editor, search, local git, the terminal and the code graph run on your Mac.

**Which Macs?** Apple Silicon with macOS 14 or later. There is no Linux or Windows version.

**Does it send analytics?** No. MARVIN has no analytics or crash reporting. The app asks GitHub about once a day whether there is a new release.

## Documentation

| Start here | |
|---|---|
| [Overview](./docs/getting-started/overview.md) | What MARVIN is for, and what it is not |
| [Quickstart](./docs/getting-started/quickstart.md) | From the build to a first change |
| [Architecture](./docs/getting-started/architecture.md) | The parts, one message from start to end, the crates |
| [Workflows](./docs/guides/workflows.md) | Ask, Plan and Agent with examples |
| [Troubleshooting](./docs/guides/troubleshooting.md) | Common problems |
| [All documentation](./docs/README.md) | Guides, reference, concepts, security |
| [Decisions](./docs/decisions/README.md) | Why things are the way they are |
| [White paper](./docs/whitepaper/WHITEPAPER.md) ([PDF](./docs/whitepaper/MARVIN-white-paper.pdf)) | The roles, the limits, and one task from start to finish |
| [Roadmap](./docs/roadmap.md) | What is being built and what comes next |

## Contributing

Bug reports, ideas and pull requests are welcome. MARVIN is a personal project with one maintainer, so answers can take a while. Read [CONTRIBUTING.md](./CONTRIBUTING.md) first, and open an issue before you write a large change. The [code of conduct](./CODE_OF_CONDUCT.md) applies.

## Security

MARVIN runs shell commands and edits files as your user. Report a vulnerability privately, as described in [SECURITY.md](./SECURITY.md), not in a public issue.

## Licence

[MIT](./LICENSE) © 2026 Robert Ilisei

The app contains libraries and files from other projects. Their licences are in the app, under About MARVIN ▸ Third-party licenses; [how that list is made](./macos/BUILD.md#licences-of-other-projects).
