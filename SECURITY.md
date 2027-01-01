# Security policy

MARVIN is an assistant that edits files and runs shell commands on your Mac, as your user. Security reports are taken seriously.

## Supported versions

There is no release yet. Only the newest state of `main` is looked after.

## Report a vulnerability

Please do not open a public issue, pull request or discussion for a vulnerability. If the repository's **Security** tab offers **[Report a vulnerability](https://github.com/RobertIlisei/MARVIN-Rust/security/advisories/new)**, use it. Otherwise contact the [maintainer](https://github.com/RobertIlisei) privately.

Include what you can:

- the commit you built and your macOS version;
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
