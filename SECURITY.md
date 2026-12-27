# Security policy

MARVIN is an assistant that edits files and runs shell commands on your Mac, as your user. Security reports are taken seriously.

## Supported versions

MARVIN Rust has no release yet. Only the newest state of `main` is looked after.

## Report a vulnerability

Please do not open a public issue, pull request or discussion for a vulnerability. If the repository's **Security** tab offers **Report a vulnerability**, use it. Otherwise contact the [maintainer](https://github.com/RobertIlisei) privately.

Include what you can:

- the commit you built and your macOS version;
- what an attacker needs (a repository you open, a web page you visit, another local user or process);
- steps to reproduce, or a proof of concept;
- what it lets the attacker do.

Remove API keys, tokens and private project content from logs before you send them.

There is one maintainer, no guaranteed response time and no bug bounty.

## Scope

Useful reports include, for example:

- a repository, file or web page that makes the engine run code without the permission the current posture requires;
- a way past the commands that are refused in every posture, or past the read-only limit on subagents;
- another local process or a web page driving the engine on `localhost`;
- the Rust engine allowing something the original refuses;
- API keys or tokens ending up in logs, transcripts or requests to the wrong place;
- the engine writing to the original MARVIN's data in `~/.marvin`.

The default posture, **auto-approve**, runs tool calls without asking. That the assistant can run commands in that mode is documented behaviour, not a vulnerability. See the [tool policy](./docs/security/tool-policy.md).

Vulnerabilities in the model provider's service or in a third-party plugin or skill belong with their authors.
