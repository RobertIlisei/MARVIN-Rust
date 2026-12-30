# ADR-0075 — The engine serves an API and no pages

**Status:** Accepted · **Date:** 2026-08-29

## Context

A second interface in the browser would need every feature twice, and would be the one that nobody looks at when something changes.

## Decision

1. **`MARVIN.app` is the only client.** The engine answers under `/api/` with JSON, event streams and file contents. It has no page of its own.
2. **One answer is HTML:** `/api/graph/html`, the graph that graphify wrote for a project, in a sandbox that allows scripts and nothing else. The app shows it in the graph pane ([ADR-0021](./0021-no-web-view.md)).

## Consequences

- Opening the engine's address in a browser shows nothing useful.
- A script can use the API. For acts that belong to the user that is not enough ([ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md)).

## Where it is enforced

- `rust/app/src/routes.rs`, `rust/graph/src/routes.rs`.
