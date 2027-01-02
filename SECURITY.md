# Security policy

MARVIN is an assistant that edits files and runs shell commands on your Mac, as your user. Security reports are taken seriously.

## Supported versions

The newest release and the newest state of `main` are looked after. Older releases get no fixes: update instead.

## Open only projects you trust

Git can start programs that a project's own `.git` folder names, such as hooks, filters and signing programs. MARVIN uses git to show a project, and to commit, merge and open tabs, and it does not ask before such a program starts. `git clone` does not bring these settings along, but a project folder that you receive as an archive or from a shared drive can hold them. Look at its `.git/config` and `.git/hooks` before you open it, or clone it afresh. A question before such programs run is being built.

## Report a vulnerability

Please do not write about a vulnerability in a public issue, pull request or discussion. Use the private form: **[Report a vulnerability](https://github.com/RobertIlisei/MARVIN-Rust/security/advisories/new)**. Only the maintainer sees it.

Include what you can:

- the version or commit, from About MARVIN, and your macOS version;
- what an attacker needs (a repository you open, a web page you visit, another local user or process);
- steps to reproduce, or a proof of concept;
- what it lets the attacker do.

Remove API keys, tokens and private project content from logs before you send them.

There is one maintainer, no guaranteed response time and no bug bounty. You will be credited unless you prefer not to be.

## Scope

Useful reports include, for example:

- a repository, file or web page that makes MARVIN run code without the permission the tab's posture requires;
- a way past the commands that are refused in every posture, or past the read-only limit on subagents;
- another local process or a web page driving the engine on `localhost`;
- the supervisor doing something that is reserved for the user, or widening its own rights;
- API keys or tokens ending up in logs, transcripts or requests to the wrong place;
- a problem in how the app is built or signed.

The default posture, **auto-approve**, runs tool calls without asking. That the assistant can run commands in that mode is documented behaviour, not a vulnerability. So is what a program running as your user can do: localhost is not authentication. See the [tool policy](./docs/security/tool-policy.md), [data flow](./docs/security/data-flow.md) and [what the supervisor's token does not protect against](./docs/guides/supervisor.md#the-token-and-what-it-does-not-protect-against).

Vulnerabilities in the model provider's service or in a third-party plugin or skill belong with their authors.
