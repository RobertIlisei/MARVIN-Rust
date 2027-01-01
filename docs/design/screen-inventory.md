# MARVIN screen inventory

Every user-visible surface of the macOS app, grouped by area. The standard they
follow is [ADR-0149](../decisions/0149-ui-standard.md)
and [`DESIGN.md`](../../DESIGN.md).

- **A — chat and assistant**
- **B — workspace**
- **C — everything else**

A new `View` / `NSView` type must be added here: `MARVINTests` fails when a type
under `macos/MARVIN/` is not named in this file (`ScreenInventory` in
`MARVINLogic`).

## How to look at a surface

```bash
scripts/app-for-checks.sh -j 3 && cd macos
HOME=/tmp/demo/home CFFIXED_USER_HOME=/tmp/demo/home MARVIN_PORT=39467 \
  MARVIN_SNAPSHOT_VIEW=<id|all|list> MARVIN_SNAPSHOT_OUT=/tmp/surfaces .build/debug/MARVIN
```

The port must be free and must not be 3030. The redirected home keeps the real
preferences, `~/.marvin` and logs out of the run. A sheet or popover is
rendered as its content view: the frame AppKit draws around it is not in the
picture. `all` takes 15 to 30 minutes on a loaded machine.

## What cannot be rendered offscreen

| Code | Why |
| --- | --- |
| X1 | `NSAlert`, `.alert`, `.confirmationDialog`: AppKit builds them in their own window at present time. |
| X2 | Menus (menu bar, context menus, `Menu`, the status item's menu): they exist only while tracking. |
| X3 | System UI: `NSOpenPanel`, `NSSavePanel`, Quick Look, user notifications, Dock badge. |
| X4 | Needs a titled window on screen (window toolbar, title bar, hover tooltip panel). |
| X5 | Metal or a live process whose pixels the offscreen cache does not capture. |

## Area A — chat and assistant

| Surface | Views | File | Reached | States | Snapshot |
| --- | --- | --- | --- | --- | --- |
| Chat pane (tabs, header, transcript, tray, composer) | ChatPreviewView, HeaderRow, ChatStateIndicator, PulsingDot, Dot | ChatPreviewView.swift | right column | empty, streaming, loaded, long, short window | chat-pane, chat-pane-empty, chat-pane-short |
| Error banner | ChatPreviewView | ChatPreviewView.swift | a turn fails | error, resume, another account | chat-pane-error, chat-pane-account, chat-pane-error-runtime, chat-pane-account-supervisor |
| Notice banner | ChatPreviewView | ChatPreviewView.swift | result of an action; the program summarises the conversation | success, failure, running | chat-pane-notice, chat-pane-compacting |
| Tray: confirm waiting | ChatPreviewView, ConfirmCard | ChatPreviewView.swift, ConfirmSheet.swift | gated tool call | one, several | chat-pane-confirm, chat-confirm-card |
| Tray: the session on screen is closed | ClosedSessionStrip | ChatPreviewView.swift | closed by another client | closed | chat-closed-session |
| Tray: the tab stopped at the limit of automatic turns | PausedTabCard | PausedTabCard.swift | the engine refused or gave up a follow-up, or the last automatic turn left plan steps open | paused, Continue refused | chat-pane-paused, chat-pane-paused-refused |
| Tray: status strips (scope met, plan, job, backlog, files, reset, queued) | ChatPreviewView | ChatPreviewView.swift | above the composer | each strip | chat-pane, chat-backlog-live-261, chat-backlog-live-262 |
| Confirm sheet (tool, plan) | ConfirmSheet, ConsentButton, AllowButton | ConfirmSheet.swift, ConsentButton.swift | tray card ▸ open | tool, plan, asked by a subagent | confirm-sheet-tool, confirm-sheet-plan |
| Question sheet | AskQuestionSheet | AskQuestionSheet.swift | `AskUserQuestion` | single, multi select | chat-ask-question |
| Message rows | ChatMessageRow, TextBlockView, ToolCallBlockView, ToolInputView, ToolOutputView | ChatMessageRow.swift | transcript | user, assistant, system, streaming, tool error, expanded | chat-transcript, chat-scope-met-handoff |
| Message row variants | MachineMessageRow, SentAttachmentImage, OrphanToolResultBlockView, ThinkingBlockView, UnknownBlockView | ChatMessageRow.swift | wakeup, attachment, unknown block | each | chat-rows-variants |
| Markdown | MarkdownView, CodeBlockView, MarkdownTableView, RichText, LinkTextView, LinkedText | MarkdownView.swift, RichText.swift, LinkOpener.swift | assistant text | code, table, list, links | chat-rows-variants, chat-links, sup-chat-reply-markdown |
| Composer | ChatInputBar, ChatTextEditor, ChatNSTextView, ComposerResizeHandle | ChatInputView.swift | bottom of chat | idle, draft, sending, queued, disabled, max height | chat-input, chat-pane |
| Attachment chips | ChatAttachmentsBar, IconBarButton | ChatAttachments.swift | paste, drop, `@` | file, image, snippet, long names | chat-attachments |
| Attach a project file | FileMentionPicker | ChatAttachments.swift | composer button | loading, empty, populated | file-mention |
| Slash command popup | SlashCommandPopup | SlashCommandPopup.swift | type `/` | matches, no match | popover-slash, popover-slash-empty |
| Mode toolbar | ChatModeToolbar | ChatModeToolbar.swift | composer | each mode | chat-mode-toolbar |
| Agents footer (model, effort, permissions) | ChatAgentsFooter | ChatAgentsFooter.swift | under composer | gated, auto | chat-agents-footer |
| Footer popover and full-auto dialog | ChatAgentsFooter | ChatAgentsFooter.swift | footer chips | menus | X1 |
| Plan checklist strip | TodoListStrip | TodoListView.swift | active plan | open, collapsed, 12 steps | plan-strip, plan-strip-12 |
| Plan card | PlanCardView, PlanCardStep | PlanCardView.swift, PlanCardSteps.swift | plan approval in chat | long steps | plan-card |
| Plan step rows and meter | PlanStepsView, PlanProgressMeter, PlanStateGlyph | PlanStepRows.swift | strip, card, panel | all step states | plan-strip-12 |
| Plan banner | PlanPauseBannerView | PlanPauseBannerView.swift | paused or waiting plan | waiting, paused | plan-banner-waiting, plan-banner-paused |
| Plans window | PlansPanel, PlanRowCard | PlansPanel.swift, PanelWindow.swift | header ▸ Plans | populated, search, empty | plans-panel, plans-panel-search, plans-panel-empty |
| Session audit report | ChatPreviewView | ChatPreviewView.swift | header ▸ audit | findings, none | audit-report |
| Chat dialogs: stop session, which file, audit failed, held item, tab close | ChatPreviewView | ChatPreviewView.swift, ChatTabCloseDialog.swift | actions | alerts | X1 |
| Export transcript panel | ChatPreviewView | ChatPreviewView.swift | menu | save panel | X3 |
| Message and tab context menus | ChatMessageRow | ChatMessageRow.swift | right-click | menu | X2 |
| Session mode chip and popover | SessionModeChip, SessionModePopover | SessionModeChip.swift | chat header | worktree, shared, draft | X2 (popover needs a live session entry) |
| Lane sheet | LaneSheet | LaneSheet.swift | mode popover | empty, filled | lane-sheet |
| Rewind to here sheet | RewindSheet | RewindSheet.swift | message row, "Rewind to here" | loading, three choices, file list, error | rewind-sheet |
| Brain pane (orb) | BrainPaneView, BrainMetalView | BrainMetalView.swift | above chat | idle, thinking, error, Reduce Motion | brain-pane (X5: orb not captured) |
| Sessions pane | SessionsPane, WorkingFact | SessionsPane.swift | left rail | empty, populated, fleet, folded, a waiting merge, a folded act, paused tabs, Continue refused | pane-sessions, pane-sessions-paused, pane-sessions-paused-refused, pane-sessions-integrate, pane-sessions-empty, pane-sessions-waits-merge, pane-sessions-waits-folded, pane-sessions-fleet, pane-sessions-fleet-collapsed, pane-sessions-fleet-show-all, pane-sessions-fleet-reviewed |
| Sessions: discard branch dialog, row menus | SessionsPane | SessionsPane.swift | row actions | dialog | X1, X2 |
| Project notices | ProjectNoticesSection, ProjectNoticeSheet | ProjectNoticesSection.swift | Sessions pane | none, listed, composing | notice-sheet, pane-sessions |
| Chat marks from the supervisor | SupervisorBubble, SupervisorAnsweredChip, SupervisorTouchedDivider, ExternalAnswerNoteRow | ChatMessageRow.swift, SupervisorViews.swift | supervisor acted in a tab | each | chat-supervisor-marking, chat-external-answer-note |
| Supervisor workspace | SupervisorWorkspaceCentre, SupervisorWorkspaceHeader, SupervisorInspector, SupervisorPageRow, SupervisorPageRows, SupervisorPageHead, SupervisorTabsList, SupervisorBrainCaption, SupervisorBrainLine, SupervisorPaneLineView | SupervisorWorkspaceView.swift, SupervisorPages.swift | left rail ▸ Supervisor | off, empty, shadow, waking, autonomous, paused, killed, over budget, failed, stale, disconnected, no token, burst | sup-ws-off, sup-ws-empty, sup-ws-shadow, sup-ws-waking, sup-ws-autonomous, sup-ws-paused, sup-ws-killed, sup-ws-over-budget, sup-ws-near-budget, sup-ws-failed, sup-ws-stale, sup-ws-disconnected, sup-ws-token, sup-ws-burst, sup-ws-brain-hidden, sup-work, sup-log-page |
| Supervisor stop | SupervisorStopButton, SupervisorStopPanel | SupervisorStopViews.swift | workspace header, Sessions pane line, ⌃⌥⌘. | running, stopped, stopped while off, still ending | sup-stopped-shadow, sup-stopped-off, sup-stopped-pane |
| Supervisor: decided for you | SupervisorDecidedView, SupervisorDecisionRow, SupervisorFindingLine | SupervisorDecidedView.swift | workspace ▸ Today | loading, empty, refused, old engine, open, undone, failed, external, checked | sup-today, sup-today-checked, sup-today-empty, sup-today-refused, sup-today-old-engine |
| Supervisor: rights | SupervisorRightsView | SupervisorRightsView.swift | workspace ▸ Rights | loading, silent, none yet, on, in shadow, proven, no longer counts, allowed once, another program | sup-rights, sup-rights-first, sup-rights-loading, sup-rights-silent |
| Supervisor: mandate and allow-once sheets | SupervisorMandateSheet, SupervisorGrantSheet | SupervisorMandateSheet.swift, SupervisorGrantSheet.swift | Rights | new, narrower, for a program, card raised, no tab | sup-mandate-sheet, sup-mandate-sheet-narrow, sup-mandate-sheet-program, sup-mandate-sheet-sent, sup-grant-sheet |
| Supervisor: shared parts | SupervisorAnswerView, SupervisorRefusal, SupervisorNote, SupervisorStaysYours, SupervisorRightRow, SupervisorRawAct, SupervisorLimitField, SupervisorScheduleRow | SupervisorParts.swift | the supervisor's pages | with each page | sup-rights, sup-today |
| Exact act (every card with a consent button) | ExactAct, ExactText, ExactNote, ExactUnread | ExactAct.swift | supervisor cards, permission card, question sheet, Practice | short, cut, open, hidden characters, unknown fields, a text that was not sent, raw data folded and open | exact-confirm-long, exact-confirm-long-open, exact-confirm-hidden, exact-confirm-lookalike, exact-confirm-edit, exact-confirm-foreign, exact-question, exact-merge, exact-merge-open, exact-merge-untold, exact-queue, exact-rule-merge, exact-rule-merge-open, exact-rule-unknown, exact-act-merge, exact-act-merge-raw, exact-act-untold, exact-answer-words |
| Card with a part that cannot be read | SupervisorBrokenCard | SupervisorRightCards.swift | Sessions / workspace | with a no and a tab, without | exact-broken, exact-broken-new-tab |
| Supervisor settings and pickers | SupervisorSettingsBlock, SupervisorModelList, SupervisorEffortList, SupervisorModelOption, SupervisorSetUpForm, SupervisorOffLine, BudgetMeter | SupervisorViews.swift | workspace ▸ Settings | list open, picked, fallback | sup-ws-model-picker, sup-ws-model-picked, sup-ws-effort-picker, sup-ws-effort-fallback, sup-off |
| Supervisor conversation | SupervisorChatView | SupervisorChatView.swift | workspace centre | empty, sending, working, cards, follows, report, budget, failure, a message from another program | sup-chat-empty, sup-chat-sending, sup-chat-working, sup-chat-card-one-click, sup-chat-card-outward-collapsed, sup-chat-card-outward-expanded, sup-chat-card-observe-send, sup-chat-card-settled, sup-chat-card-settled-elsewhere, sup-chat-follow-open, sup-chat-report-refs, sup-chat-budget-inline, sup-chat-cap-mid-conversation, sup-chat-couldnt-answer, sup-chat-from-program, sup-chat-composer-image |
| Supervisor inbox cards | SupervisorEscalationCard, SupervisorInboxRow, SupervisorItemCard, SupervisorGuardrailStrip, SupervisorNewTabCard, SupervisorUnknownNote, SupervisorProposalLine, SupervisorDelegationChip, ProvenanceBadge, SupervisorGroundsList, SupervisorLogSection | SupervisorInboxViews.swift, SupervisorViews.swift | Sessions / workspace | each pane state | sup-shadow-idle, sup-waking, sup-autonomous, sup-paused-user, sup-killed, sup-over-budget, sup-near-budget, sup-paused-breaker, sup-paused-refusals, sup-paused-repeated-failures, sup-burst, sup-stale, sup-failed, sup-disconnected, sup-token-unavailable, sup-outward-collapsed, sup-outward-expanded, sup-question-merge, sup-new-tab, exact-tab-not-compared, proposal-revealed |
| Supervisor cards that ask for a right | SupervisorRightCard, SupervisorCardHead, SupervisorFactList, SupervisorGroundsDisclosure, SupervisorConsentChips, SupervisorItemRefusal, SupervisorDismissChip | SupervisorRightCards.swift | Sessions / workspace | mandate, allowed once, command, plan, new tab, no longer counts, program too big, unknown kind; long act closed and open | sup-card-mandate, sup-card-mandate-changed, sup-card-mandate-refused, sup-card-grant, sup-card-grant-long, sup-card-grant-long-open, sup-card-command, sup-card-command-long, sup-card-command-long-open, sup-card-command-ended, sup-card-command-missed, sup-card-merge-ended, sup-card-guard-ended, sup-card-program, sup-card-program-ended, sup-card-plan, sup-card-plan-long, sup-card-tab, sup-card-tab-pulled, sup-card-investigate, sup-card-unknown, sup-card-refused-click, sup-card-changed-click, sup-card-reconnecting, sup-cards-pane |
| Supervisor: report | SupervisorReportView, SupervisorReportSections, SupervisorReportTime | SupervisorReportPage.swift | workspace ▸ Today ▸ Report | full, quiet, refused, old engine, a kept report open | sup-report, sup-report-empty, sup-report-refused, sup-report-old-engine, sup-report-open |
| Supervisor: machine limits | SupervisorMachineView, SupervisorMachineForm, SupervisorSaveBar | SupervisorMachinePage.swift | workspace ▸ Settings | set, none, refused, old engine, at the limit, programs not readable, typed | sup-machine, sup-machine-empty, sup-machine-refused, sup-machine-old-engine, sup-machine-held, sup-machine-programs, sup-machine-typed |
| Supervisor: reminders | SupervisorRemindersView, SupervisorRemindersForm | SupervisorRemindersPage.swift | workspace ▸ Settings | quiet hours, never, refused, old engine | sup-reminders, sup-reminders-empty, sup-reminders-refused, sup-reminders-old-engine |
| Supervisor: web sites | SupervisorWebView, SupervisorWebForm | SupervisorWebPage.swift | workspace ▸ Settings | listed, none, refused, old engine, a new site | sup-web, sup-web-empty, sup-web-refused, sup-web-old-engine, sup-web-typed |
| Supervisor: its notes | SupervisorNotesView, SupervisorNoteSheet | SupervisorNotesPage.swift | workspace ▸ Work | listed, none, refused, old engine, sheets | sup-notes, sup-notes-empty, sup-notes-refused, sup-notes-old-engine, sup-notes-sheet, sup-notes-sheet-problem |
| Supervisor: first messages | SupervisorTextsView, SupervisorTextSheet | SupervisorTextsPage.swift | workspace ▸ Work | listed, none, refused, old engine, sheets | sup-texts, sup-texts-empty, sup-texts-refused, sup-texts-old-engine, sup-texts-sheet, sup-texts-sheet-first, sup-texts-sheet-refused |
| Supervisor: confirmations and row menus | SupervisorMachineForm, SupervisorWebForm, SupervisorNotesView, SupervisorTextsView | the pages above | Save, ⋯ | dialogs, menus | X1, X2 |
| Supervisor edit sheets | SupervisorNewTabEditSheet, SupervisorSendEditSheet | SupervisorInboxViews.swift | card ▸ Edit… | narrow, typical, long | sup-new-tab-edit-sheet-narrow, sup-new-tab-edit-sheet-typical, sup-chat-send-edit-sheet |
| Supervisor cap, guard, merge, charter sheets | SupervisorRaiseCapSheet, SupervisorGuardSheet, SupervisorMergeSheet, SupervisorCharterSheet | SupervisorInboxViews.swift, SupervisorQueueViews.swift, SupervisorMergeViews.swift, SupervisorViews.swift | workspace actions | each | sup-raise-cap-sheet, sup-guard-sheet, sup-merge-sheet, sup-charter-sheet |
| Supervisor merge and queue sections | SupervisorMergeCardView, SupervisorMergeStrip, SupervisorMergeSection, SupervisorQueueCardView, SupervisorQueueSection | SupervisorMergeViews.swift, SupervisorQueueViews.swift | inbox, workspace ▸ Work ▸ Queue, Merge | with policy, queue | sup-queue, sup-queue-empty, sup-queue-refused, sup-queue-old-engine, sup-queue-silent, sup-queue-no-route, sup-queue-kind, sup-merge-page, sup-merge-one, sup-merge-unapproved, sup-merge-empty, sup-merge-silent, sup-merge-no-route, sup-merge-refused, sup-merge-card; the queue card has no fixture |
| Supervisor merge targets and branches | SupervisorMergeBlock, SupervisorMergeBranches, SupervisorMergeBranchRow | SupervisorMergeViews.swift | workspace ▸ Work ▸ Merge | target on, expired, fails its own test; branch waiting, held, failed, first, merged | sup-merge-page, sup-merge-one, sup-merge-change, sup-merge-sent |
| Supervisor: backlog pull | SupervisorBacklogView, SupervisorPolicyText, SupervisorPullSheet, SupervisorReadySheet | SupervisorBacklogPage.swift | workspace ▸ Work ▸ Backlog | off, in shadow, on, policy changed, refused, old engine, first policy, mark ready | sup-backlog, sup-backlog-off, sup-backlog-changed, sup-backlog-held, sup-backlog-refused, sup-backlog-old-engine, sup-backlog-policy-first, sup-backlog-policy-on, sup-backlog-ready |
| Supervisor: commands | SupervisorCommandsView, SupervisorCommandRow, SupervisorCommandRunRow, SupervisorCommandSheet, SupervisorEveryRow | SupervisorCommandsPage.swift, SupervisorCommandSheet.swift | workspace ▸ Work ▸ Commands | none, approved, changed, running, failed, waiting, missed, refused, old engine, card raised | sup-commands, sup-commands-empty, sup-commands-refused, sup-commands-old-engine, sup-commands-open, sup-commands-sheet, sup-commands-sheet-full, sup-commands-sheet-sent |
| Supervisor: parts of the Work pages | SupervisorFold, SupervisorLimitMenu, SupervisorCardRaised | SupervisorQueueViews.swift | Queue, Backlog, Commands, Merge | open, closed; card raised | sup-queue, sup-queue-guard-refused, sup-queue-guard-sent |
| Supervisor disable dialogs | SupervisorWorkspaceHeader | SupervisorWorkspaceView.swift | header menu | dialog | X1 |

## Area B — workspace

| Surface | Views | File | Reached | States | Snapshot |
| --- | --- | --- | --- | --- | --- |
| File tree | FileTreeView, FileTreeRow | FileTreeView.swift | left rail ▸ Files | no project, loading, populated, git marks, long names | pane-files, pane-files-empty |
| New file / folder sheet | NewEntrySheet | FileTreeView.swift | context menu | file, folder | file-new-entry |
| Rename sheet | RenameSheet | FileTreeView.swift | context menu | — | file-rename |
| Move to Trash alert, tree context menu | FileTreeView | FileTreeView.swift | right-click | — | X1, X2 |
| Outline / Timeline / Tasks | ProjectToolsPanel | ProjectToolsPanel.swift | under the tree | folded, open, empty | project-tools |
| Editor (tabs, header, gutter, find bar) | FileViewerView, FileViewerNSView | FileViewerView.swift | open a file | no file, loaded, modified, diff, preview | file-viewer, file-viewer-empty, work-empty |
| Image preview | ImageFilePreview | FileViewerView.swift | open an image | loaded, unreadable | file-viewer (text only; no image fixture) |
| Markdown preview | MarkdownFilePreview | MarkdownFilePreview.swift | editor ▸ Preview | — | chat-rows-variants (same renderer) |
| File history popover | FileHistoryPopover | FileHistoryPopover.swift | editor header | loading, empty, populated | popover-file-history, popover-file-history-empty |
| Editor alerts: changed on disk, revert, unsaved | FileViewerView | FileViewerView.swift | save, close | — | X1 |
| Search in files | FindInFilesView | FindInFilesView.swift | left rail ▸ Search | empty, results, replace | pane-search, pane-search-empty |
| Replace All dialog | FindInFilesView | FindInFilesView.swift | Replace All… | — | X1 |
| Source Control pane | SourceControlView, SourceControlChangesView, SourceControlChangeRow, SourceControlProjectView, SourceControlWorktreeRow, SourceControlPreviewView | SourceControlView.swift and SourceControl*.swift | left rail | clean, changes, 100 files, filtered, conflicts, open merge, old numbers, worktrees | pane-source-control, pane-source-control-empty, sc-tab-12, sc-tab-12-tall, sc-tab-12-graph-folded, sc-project-100, sc-project-100-tall, sc-project-filtered, sc-project-preview, sc-pinned, sc-clean, sc-clean-tall, sc-clean-tall-stashes, sc-clean-tall-publish, sc-conflicts, sc-worktrees-14 |
| Source Control menus and dialogs | SourceControlTreeMenu, SourceControlIntegrateMenu | SourceControlMenus.swift | ⋯, right-click | menus, confirmations | X1, X2 |
| Prepare merge request | PrepareMRSheet | PrepareMRSheet.swift | worktree section | ready branches, none | prepare-mr |
| Branch and ref picker | GitRefPickerSheet | GitRefPicker.swift | branch pill, status bar | loading, listed, filter | git-ref-picker |
| Git confirm sheet | GitConfirmSheet | GitConfirmSheet.swift | guarded git action | warn, danger, a long list closed and open | git-confirm-warn, git-confirm-danger, git-confirm-many, git-confirm-many-open |
| Commit graph | GitGraphView, GitGraphRowView | GitGraphView.swift | Source Control ▸ Branches and Merges | loading, commits, merges, stash, more commits | sc-clean-tall-stashes |
| Diff sheet and rows | DiffSheet, DiffLineRow, DiffHunkBar, DiffGutterBar, DiffOverviewRuler | DiffSheet.swift, DiffRows.swift, DiffGutterBar.swift, DiffOverviewRuler.swift | a changed file | split, inline, empty | diff-sheet |
| Changed-files strip | AgentChangesStrip | ReviewChangesView.swift (strip in the chat) | after edits | files, unsent comments | chat-changes-strip |
| Review Changes window | ReviewChangesWindow, ReviewChangesScreen | ReviewChangesView.swift | menu, chat strip | empty, files, comments | review-changes, review-changes-empty |
| Line comments | CommentableCell, LineCommentCard, LineChangedBadge, LineCommentComposer, LineCommentSendSheet | ReviewComments.swift | gutter in a diff | split, inline, composing, send | review-comments-split, review-comments-inline, review-comments-composer, review-comments-send |
| Reject dialog, file menu | ReviewChangesScreen | ReviewChangesView.swift | reject, right-click | — | X1, X2 |
| Bottom panel tabs | BottomPanelTabStrip | BottomPanelTabStrip.swift | ⌘J | each tab, counts | bottom-tab-strip |
| Problems | DiagnosticsPanelView | DiagnosticsPanelView.swift | bottom tab | never run, running, none, listed | problems-pane, problems-pane-empty |
| Terminal | TerminalPaneView, PTYTerminalView, FocusingContainer | TerminalPaneView.swift, PTYTerminalView.swift | bottom tab | shells | terminal (X5 in dark: text not captured) |
| Preview browser | PreviewPaneView, PreviewWebView | PreviewPaneView.swift | Layout ▸ Preview | no page, loaded, error | preview-pane-empty |
| Graph | GraphPaneView, GraphWebView | GraphPaneView.swift | bottom tab | no project, building, graph | graph-pane, graph-pane-empty |

## Area C — everything else

| Surface | Views | File | Reached | States | Snapshot |
| --- | --- | --- | --- | --- | --- |
| Main window shell (splits, dividers) | ContentView | ContentView.swift | launch | connecting, offline, onboarding, welcome, project | work-empty; the splits need a window (`MARVIN_SNAPSHOT_VIEW=window-work-area`) |
| Window toolbar (Layout, Quick Open) and title | ContentView | ContentView.swift | title bar | — | X4 (topbar-toolbar) |
| Connecting, offline, no file | StartupConnectingView, StartupOfflineView, WorkPaneEmptyHint, CodeBlock | StartupViews.swift | engine not answering | short wait, long wait, dev, installed | startup-connecting, startup-offline-dev, startup-offline-app, work-empty |
| Onboarding | OnboardingView | OnboardingView.swift | first launch, Help | welcome step, the claude program (only in the build without it), key found, only a login, no key | onboarding, onboarding-program, onboarding-key, onboarding-key-missing |
| The claude program | ClaudeProgramDetails, ClaudeProgramSheet | ClaudeProgramViews.swift | onboarding; a launch without the program; app menu (only in the build without it) | asks, downloads, checks, failed, in place | claude-program-asks, claude-program-downloads, claude-program-failed, claude-program-ready |
| Welcome / project picker | WelcomeView | WelcomeView.swift | no active project | no projects, listed, the list cannot be read | welcome, welcome-empty, welcome-problem |
| About | AboutView | AboutView.swift | app menu | — | about |
| Update available | UpdatePromptView | UpdatePromptView.swift | newer release | — | update-prompt |
| Settings | SettingsView, AuthSettingsSection | SettingsView.swift, AuthSettingsSection.swift | ⌘, | General, Authentication, Permissions, Advanced | settings, settings-empty, settings-authentication, settings-authentication-empty, settings-permissions, settings-advanced |
| Shared settings note (development app only) | SharedSettingsNote | RustAppViews.swift | top of Skills and Plugins | — | — |
| Shell sandbox rows | CommandSandboxSettingsRows | CommandSandboxSettingsRows.swift | Settings ▸ Permissions | off, on, save failed, ignored folder | settings-permissions |
| Remove credentials dialog | AuthSettingsSection | AuthSettingsSection.swift | Settings | — | X1 |
| Layout popover, models dialog | LayoutPopoverContent, ModelsDialog | TopBarPopovers.swift | toolbar, footer | defaults, live models | topbar-layout-popover, topbar-layout-popover-empty, topbar-models-dialog, topbar-models-dialog-empty |
| Activity rail and left pane | LeftPane, ActivityBarButton | LeftPane.swift | always | selected, badge, collapsed | left-pane, rail-supervisor-off, rail-supervisor-on, rail-supervisor-badge |
| Status bar | AppStatusBar, StatusTip, TipView | AppStatusBar.swift | window bottom | offline, idle, busy, narrow | status-bar, status-bar-empty |
| Activity popover | ActivityPopover | ActivityPopover.swift | status bar | empty, wakeups, jobs | popover-activity |
| Notifications popover | NotificationLogPopover | AppStatusBar.swift | bell | empty, listed | popover-notifications, popover-notifications-empty |
| Subagents popover | SubagentStatsPopover | AppStatusBar.swift | status bar | — | popover-subagents |
| Context popover | ContextDetailPopover | ContextDetailPopover.swift | context meter | loading, estimate | popover-context |
| Cost popover | CostHistoryPopover, ClaudeWindowRow | CostHistoryPopover.swift | cost segment | subscription, API key, gateway, OpenRouter, stale | cost-popover-ultra-with-5h, cost-popover-ultra-verified, cost-popover-api-key, cost-popover-gateway, cost-popover-openrouter, cost-popover-stale-windows |
| Command palette, go to line | CommandPaletteSheet, GoToLineSheet | CommandPaletteSheet.swift | ⇧⌘P, ⌃G | query, no match | command-palette, goto-line |
| Quick Open | QuickOpenSheet | QuickOpenSheet.swift | ⌘P | loading, results, none | quick-open |
| Symbol search | SymbolSearchSheet | SymbolSearchSheet.swift | ⌘T | loading, results, none | symbol-search |
| Run task palette | BuildTaskSheet | BuildTaskSheet.swift | ⇧⌘B | tasks, none | build-task |
| Keyboard shortcuts | ShortcutsHelpSheet | ShortcutsHelpSheet.swift | Help | — | shortcuts-sheet |
| Skills pane | SkillsPane, on PaneLibrary | SkillsPane.swift, PaneLibrary.swift | left rail | no project, loading, error, stale, empty, one, 200, Installed, Updates, Suggested, detail, filtered | pane-skills, pane-skills-empty, panekit-skills, panekit-skills-selected, panekit-skills-problem, panekit-skills-own-problem, panekit-skills-failed, panekit-skills-updates, panekit-skills-updates-failed, panekit-skills-updates-idle, panekit-skills-suggested, panekit-skills-suggested-selected, panekit-skills-filtered, panekit-skills-nomatch, panekit-skills-one, panekit-skills-many, panekit-skills-empty, panekit-skills-error, panekit-skills-stale, panekit-skills-back, panekit-skills-stale, panekit-skills-loading |
| Skills sheets (add, view, suggestion) | SkillsPane | SkillsPane.swift | row actions | — | skills-add-sheet, skills-view-sheet, skills-suggestion-sheet |
| Review new versions (Skills and Plugins) | LibraryReviewSheet, LibraryChanges | LibraryReviewSheet.swift, LibraryUpdatesUI.swift | the Updates tab's button, when something needs a look | asking, groups, difference open, changed here, updating, left out, nothing waits | library-review, library-review-open |
| What's New, Set Source, Compare (Skills and Plugins) | LibraryWhatsNewSheet, LibraryTextDifference, LibraryAddressSheet | LibraryUpdatesUI.swift | row actions, the pane's menu | loading, failed, shown, moved, changed here | library-whats-new, skills-source-sheet |
| Look for updates (Settings, General) | LibraryUpdatesSettingsRow | LibraryUpdatesUI.swift | Settings ▸ General | on, off, not saved | settings |
| Plugins pane | PluginsPane, on PaneLibrary | PluginsPane.swift, PaneLibrary.swift | left rail | no project, loading, error, empty, 200, Installed, Updates, Browse, detail, filtered | pane-plugins, pane-plugins-empty, panekit-plugins, panekit-plugins-selected, panekit-plugins-hooks, panekit-plugins-left-out, panekit-plugins-refused, panekit-plugins-updates, panekit-plugins-updates-idle, panekit-plugins-browse, panekit-plugins-browse-selected, panekit-plugins-browse-filtered, panekit-plugins-filtered, panekit-plugins-many, panekit-plugins-empty, panekit-plugins-error |
| Plugin install sheet | PluginsPane | PluginsPane.swift | Add… | URL, pick list | plugins-install-sheet |
| Practice pane | PracticePane | PracticePane.swift | left rail | findings, working, rules, runs, empty, error, damaged rules file, a rule text that was not sent | pane-practice, pane-practice-empty, pane-practice-working, pane-practice-rules, panekit-practice, panekit-practice-default, panekit-practice-selected, panekit-practice-untold, panekit-practice-firmer, panekit-practice-rules, panekit-practice-rules-selected, panekit-practice-rules-mine, panekit-practice-rules-template, panekit-practice-rules-blank, panekit-practice-damaged, panekit-practice-runs, panekit-practice-empty, panekit-practice-error |
| Practice sheets and reset dialog | PracticePane | PracticePane.swift | row actions | solved, dismiss, rule, fit, draft | practice-fixed-sheet, practice-dismiss-sheet, practice-rule-sheet, practice-working-sheet, practice-fit-sheet, practice-draft-sheet, practice-draft-approve-sheet; reset dialog X1 |
| New rule, project line, try sheets | PracticeOwnRuleSheet, PracticeLineSheet, PracticeTryView | PracticeRuleSheets.swift | Practice menu, row actions | form, change shown, nothing to write, stale file, result, error | practice-own-rule-sheet, practice-own-rule-filled, practice-own-rule-gives-way, practice-own-rule-advice, practice-line-sheet, practice-line-new-file, practice-line-remove, practice-line-nothing, practice-try-result |
| Working rules sheet, first question | PracticeSetSheet, PracticeSetPicker, WorkingRulesQuestion | PracticeRuleSheets.swift | Rules tab, first project | change, first question, review ends | practice-set-sheet, practice-set-ends-review, practice-set-first |
| Backlog window | BacklogPanel, BacklogRowView, BacklogDetailView, ToolbarLabel | BacklogPanel.swift, BacklogRowView.swift, BacklogDetailView.swift, PanelWindow.swift | chat header, strip | one column, two columns, no project, groups, selected, review, filtered, empty, no results | backlog-window, backlog-window-selected, backlog-window-review, backlog-window-filtered, backlog-window-status-groups, backlog-window-empty, backlog-window-no-results, backlog-detail |
| Backlog bulk dialog, row menu | BacklogPanel | BacklogPanel.swift | bulk actions | — | X1, X2 |
| Menu bar (app, File, Edit, Selection, View, Go, Run, Window, Help) | OpenAboutButton, ShowMainWindowButton, OpenRecentMenuContent, RegistryMenuItem | MARVINApp.swift, CommandRegistry.swift | macOS menu bar | enabled, disabled | X2 |
| Quit while working alert | — | MARVINApp.swift | ⌘Q during a turn | — | X1 |
| Open project panel | — | MARVINApp.swift | ⌘O | — | X3 |
| Menu bar status item and its menu | — | StatusBarController.swift | system menu bar | idle, busy | X2 |
| Notifications, Dock badge | — | NotificationManager.swift, ContentView.swift | turn ends, confirm waits | — | X3 |
| Hover tooltip | — | HoverTooltip.swift | hover the rail | — | X4 |

## The shared kit

Every area uses it. A change here shows in all of them.

| Part | Views | File | Snapshot |
| --- | --- | --- | --- |
| Theme, divider | MarvinDivider | MarvinTheme.swift | every surface |
| Sheet header and footer, section label, badge, popover and floating panel | MarvinSheetHeader, MarvinSheetFooter, MarvinSectionLabel, MarvinBadge, PaletteSearchBar, PaletteFooter, PaletteMessage, IdleScrollerHider, Behind (no empty scroll track in a text box), FloatingScrollBar, Anchor (the chat's scroll bar takes no room) | SheetKit.swift | lane-sheet, file-new-entry, file-rename, notice-sheet, bottom-tab-strip |
| Pane header, section header, disclosure, group | PaneHeader, PaneSectionHeader, PaneDisclosureHeader, PaneGroup, PaneNote | Pane*.swift | panekit-gallery |
| Rows and lists | PaneListRow, PaneActionMenu, PaneScrollList, PaneOverflowMenu | Pane*.swift | panekit-gallery |
| Window of its own (Backlog, Plans) | PanelWindowBody, FlooredWindow, BacklogWindowContent, PlansWindowContent, PlansOfTheTab, NoProject | PanelWindow.swift | the real windows: `scripts/panel-window-check.sh` |
| Library (Skills, Plugins) | PaneLibrary, PaneLibraryRow, PaneLibraryDetail, PaneAnthropicMark | PaneLibrary.swift | panekit-skills, panekit-plugins and their states |
| Controls | PaneEnableToggle, PaneActionButton, InlineChipStyle | PaneControls.swift, InlineActionChip.swift | panekit-gallery |
| Fields and filters | PaneSearchField, PaneFilterField, PaneFilterChips | Pane*.swift | panekit-gallery |
| Notices and states | PaneNoticeStrip, PaneEmptyView, PaneLoadingView, SkeletonRows | PaneNoticeStrip.swift, PaneStateViews.swift, SkeletonRows.swift | panekit-gallery and each pane's empty state |

## Helpers that draw nothing

PaneSlot (pane bookkeeping); CheckWindow (the windows of the checks and
pictures, which stay off every display);
SplitViewAutosave, SplitAnchor, WindowAccessor (window and divider persistence);
TooltipHitLayer, HitView (rail hover).
