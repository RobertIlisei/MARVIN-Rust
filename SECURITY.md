# Security policy

MARVIN is an assistant that edits files and runs shell commands on your Mac, as your user. Security reports are taken seriously.

## Supported versions

| Version | Supported |
|---|---|
| [Latest release](https://github.com/RobertIlisei/MARVIN/releases/latest) | Yes |
| Anything older | No |

Fixes ship in a new release. Older releases are not patched.

## Report a vulnerability

Use GitHub's private vulnerability reporting: **[Report a vulnerability](https://github.com/RobertIlisei/MARVIN/security/advisories/new)** (also under the repository's **Security** tab).

Please do not open a public issue, pull request or discussion for a vulnerability.

Include what you can:

- the MARVIN and macOS versions;
- what an attacker needs (a repository you open, a web page you visit, another local user or process);
- steps to reproduce, or a proof of concept;
- what it lets the attacker do.

Remove API keys, tokens and private project content from logs before you send them.

## What to expect

This project has one maintainer. There is no guaranteed response time and no bug bounty. The aim is to acknowledge a report within two weeks, agree on whether it is a vulnerability, and publish a fix and an advisory once a release is ready. You will be credited unless you prefer not to be.

## Scope

Useful reports include, for example:

- a repository, file or web page that makes MARVIN run code without the permission the current posture requires;
- a way past the commands that are refused in every posture, or past the read-only limit on subagents;
- another local process or a web page driving the sidecar on `localhost`;
- API keys or tokens ending up in logs, transcripts or requests to the wrong place;
- a problem in how releases are built, signed or installed.

The default posture, **auto-approve**, runs tool calls without asking. That the assistant can run commands in that mode is documented behaviour, not a vulnerability. See the [tool policy](./docs/security/tool-policy.md) and [data flow](./docs/security/data-flow.md).

Vulnerabilities in the model provider's service or in a third-party plugin or skill belong with their authors.

## Verifying releases

Release zips are signed with minisign and carry a GitHub build-provenance attestation (`gh attestation verify <zip> --repo RobertIlisei/MARVIN`). Each release also lists what is inside as an SPDX file. See [release signing](./docs/guides/release-signing.md).
