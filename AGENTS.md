# Bagua

Read the canonical [PerishLab delivery governance](https://github.com/PerishLab/.github/blob/main/GOVERNANCE.md)
at work start and again before delivery or Issue closure.

Bagua is a persistent terminal workspace. It absorbs tmux's mature models and
operational lessons, with explicit ownership of sessions, processes, terminal
state and client views. Its implementation forms an independent product.

Use Plectron's approach to capability selection, executable contracts and
substantial capability batches. Mature models can establish responsibility and
dependency boundaries early; experiments challenge the remaining choices.
Preserve declared consumer behavior rather than translating upstream files.
Keep supported subsets, deliberate exclusions and unverified behavior distinct.

Share mechanisms through their existing domain owners; terminal semantics and
workspace policy belong to Bagua. Linux x86_64 and Windows x86_64
(`x86_64-pc-windows-msvc`) have persistent local hosts, machine-control CLIs
and interactive clients, and both are declared release targets in `plumb.toml`;
complete distribution, Windtun qualification and installed verification remain
separate evidence per release. Executable capability output distinguishes models
from available behavior; neither a compiling interface nor an
unavailable-operation refusal proves terminal execution. Issue #6 establishes the
Linux source boundary, Issue #5 tracks the first Linux product closure, Issue
#14 establishes the native Windows x86_64 source boundary, and Issue #86 tracks
the first declared Windows x86_64 release and installation.

## Ownership

The dependency direction runs from CLI and composition toward protocols,
models and engines. Direct consumers name the owning contract. Internal crates
are not independently published SDKs.

- `terminal` owns VT interpretation, screen state, modes, history, input
  encoding and snapshots. It has no workspace, client or OS process owner.
- `pty` owns native pseudoterminals, process association, bytes, resize, exit
  observation and reclamation. It does not interpret VT or own sessions.
- `workspace` owns session/window/pane identities, unique ownership, layout
  and state transitions. It performs no native IO or drawing.
- `protocol` owns requests, results, events, subscriptions and synchronization.
  It neither executes commands nor holds native resources.
- `client` owns local input, terminal capabilities, viewport, selection,
  copying and presentation. It does not own hosted processes.
- `lib` (`bagua`) composes the persistent host and its bounded execution.
- `cli` owns command grammar, startup and result presentation. Interactive and
  machine clients consume the same command semantics.

Session geometry and terminal screen extents are distinct owner types, mapped
at composition. Revisions belong to a target within a connection; a client
reconnecting to another host starts a fresh synchronization cursor. Missing
incremental history requires a complete snapshot. Stale or foreign-target
updates cannot replace installed state. These contracts do not freeze a wire
encoding before actual transport qualification.

World owns the authoritative object tree and ID allocation. Snapshots expose
read-only copies, not another writable authority. Window/pane ownership is
unique; IDs are not reused within one world. Closing a last pane removes its
window; removing its last window removes the session. Trusted native outcomes
use World observation, not a client command. The host automatically retires a
successfully started pane after exit, PTY EOF, input completion and native
reaping. Exit codes and signals do not retain ordinary panes. Startup failures
and native faults remain diagnosable. Session retirement ends attached clients
without stopping the host or other applications. A retired ID cannot be
recreated by a late outcome. Model retirement returns exact cleanup intents;
the host retains resource custody until actual native completion.

Joining never acquires control. Viewport reports from observers update only
their connection state. Acquisition and transfer validate the recipient's
viewport before changing automatic geometry. An explicit fixed acquisition
can recover control from a viewport too small for the existing layout. Layout
uses one separator cell, two minimum columns and one minimum row per pane;
ratios, limits and failure atomicity belong to the workspace model.

Operation and terminal input contracts are consumed through one protocol
request envelope. The pure evaluator reports applied model state or accepted
native intents. Neither is evidence for a completed native effect. Completion,
process and presentation events remain separate. Replica validation binds
target, baseline and the payload's internal revision before committing either
state or cursor. Latest is a single pending presentation slot; reliable events
and PTY bytes must never be given that droppable channel.
Subscriptions bind to the host's connection, require target-session membership
and retain at most 64 distinct exact targets. Cancellation remains meaningful
after target retirement. Resume revisions do not establish retained history;
the host must provide a full snapshot when a baseline is unavailable and
qualify actual subscription, transport and byte-budget enforcement.

## First product

A client disconnect or crash does not close the persistent host or its
application processes. Host exit, process exit, pane closure and session
destruction remain separate transitions. Preserving arbitrary processes and
recovering terminal state after host restart is outside the first contract.

Each session has one control client. Other connections observe without
implicitly acquiring control. Explicit takeover compares the expected current
owner and validates the joined recipient and viewport before atomically changing
control and removing the displaced membership. Failure before model application
preserves the old controller. Displaced interactive clients leave and restore
TTY state; no host or application retirement follows. Unknown applied outcomes
retain their existing no-replay rule. Normal occupied entry offers Take, Observe
or Cancel; --take is explicit and --observe never requests control. Transfer is explicit; owner disconnect releases
control. Automatic geometry comes from the control client; observers have
independent viewports. Fixed geometry is explicit.

The host owns authoritative terminal state and the client draws it. PTY bytes
cannot be discarded to accommodate a slow client. View updates may coalesce
under explicit revisions; reliable control, process outcomes and presentation
remain different facts. Clipping and bounded work cannot depend on unchecked
unsigned subtraction or on a peer draining output promptly.

Linux is the first actual product endpoint. Windows x86_64 (Windows 10
1809+/11) enters the same platform contracts at source level via ConPTY,
same-user Named Pipe local IPC and a Windows Console VT client; macOS still
needs its own native qualification. ConPTY is not assumed to reproduce Unix signals or process-group semantics:
Windows `Process::context()` performs read-only same-user Toolhelp32 and 64-bit
PEB inspection (active non-consolehost descendant or direct child command,
start lifetime and PEB current directory with PID/start-time recheck), while
`workspace.cwd` still defaults to `"launch"` because PowerShell `Set-Location`
does not update the Win32 PEB current directory.
Codex is an ordinary consumer, with no agent loop or special core behavior.

## Selection

Bagua uses UTF-8 and a declared modern terminal profile. Actual shell and TUI
behavior determines necessary escape sequences, Unicode widths, modes, mouse,
paste and history; an old sequence is not obsolete merely because it is old.

The following compatibility obligations are excluded: tmux command syntax,
abbreviations and target expressions; scriptable `.tmux.conf`; tmux format
expressions and shell-evaluated status; plugin and hook compatibility;
non-UTF-8 and ancient terminal specialization; broad historical Unix
portability; the complete implicit options inheritance system; and
server-side client-specific rendering.

The initial product also excludes shared windows across sessions, session
groups, simultaneous writers, a plugin VM and built-in remote network service.
Configuration describes data. Program, argv, working directory and environment
are explicit; invoking a shell is explicit when shell interpretation is needed.
These exclusions do not change how applications use their own shells.

The anchor library owns the configuration schema through the published Radicula
configuration capability. The CLI owns `bagua.toml` discovery and startup composition. Only `main` captures process environment.
Configuration chooses client preferences and explicit launch data; it grants no
host authority. Client prefix, Escape delay and typed binding tables can reload after complete
validation. Startup socket, program and history sections require a new invocation;
reload never restarts a host or changes existing programs. Unknown fields and
future capability sections refuse instead of implying implemented behavior.
The optional `[locus]` section is an opaque observation input in the core schema;
CLI composition validates its complete snapshot through formal Plumb Settings.
Observation type/unknown-field, parent, state and setup failures are diagnostics,
with business output and exit preserved. Other unknown business sections still refuse.
Only main captures the explicit endpoint, parent and persistent-state inputs.
The observer uses shared Run/Hook/reporter/spool. A bounded immutable invocation
Context adds verified bound release identity; absent identity stays unknown.
Client request IDs belong to the actual connection Context carried into the TUI.
Host native IDs remain under its own run; attaching an existing host invents no
cross-process identity or cause. Self-start passes only its actual parent control;
user programs keep their explicit launch environment, with the host injecting each
spawned pane's authoritative `BAGUA_SOCKET` (when bound), `BAGUA_SESSION`,
`BAGUA_WINDOW` and `BAGUA_PANE` variables.
Events admit enum codes and numeric facts only; user text, argv/environment/cwd,
terminal input/output/clipboard and raw error messages never enter them.
Source tracing stays at function declarations, outside per-key/frame/poll paths.
TTY Hook diagnostics retain bounded counts until confirmed restoration; an unknown
restoration suppresses them. Orphan stderr is not a persistent diagnostic channel.
Persistent private observation state is independent of socket/session cleanup.
The `[locus]` section requires a new invocation; reload preserves the active Hook.
Formal combined qualification, release/install and human acceptance remain separate.

Public configuration diagnostics name fields and sources without printing
program argument or environment values. User directories and explicit config
paths are inputs; a working-directory file is never implicitly discovered.

## Verification

Declared release targets are Linux x86_64 GNU (`x86_64-unknown-linux-gnu`) and
Windows x86_64 MSVC (`x86_64-pc-windows-msvc`) in `plumb.toml`, delivering one
`bagua` executable (`bagua.exe` on Windows). Wharf owns archives, managers,
identity binding and complete distribution under `releases.bagua.perish.uk`;
internal crates remain unpublished. Source builds keep version 0.0.0. Product
source carries no generated installer or release workflow. The required Windtun
case names in `plumb.toml` are the consumer contract for Seatrial #66, #83 and
#111. Declaration validity does not prove those scenes are published, executed
or qualified, or that a release is distributed or installed.

Use focused tests while developing and the complete applicable Guard at
coherent delivery boundaries. Keep models and self-contained behavior here,
with thin executable smoke checks. Formally distributed-artifact multi-process
qualification belongs to the independent Seatrial scene, using only public
interfaces and isolated resources. Runtime source carries no testing mode.

The CLI exposes `capabilities`, explicit local machine control and structured
refusals. The terminal crate
implements the selected in-memory VT profile, snapshots and input encoding;
`PROFILE`, `EXCLUDED`, resource constants and executable tests own its exact
scope. Its dependency disables the growing OSC buffer. Do not enable that
feature transitively without requalifying the resource contract. The isolated
callback adapter preserves only upstream trait signatures; event and query
policy remains Bagua source outside that Ectropy boundary.

Full grapheme shaping, history reflow, DECAWM switching and keyboard enhancements
beyond the declared flag-1 subset are outside the current profile. Actual application needs may
challenge that selection before the first Linux closure. Preserve explicit
unsupported reports and refusals rather than reporting full VT coverage.
The terminal and PTY components are hosted on Linux x86_64 (Unix PTY) and
Windows x86_64 (ConPTY over overlapped pipes), with explicit launch data,
bounded nonblocking IO and direct-child retirement/reaping. EOF, exit and
closure are independent facts. Retirement closes the PTY handle and signals or
terminates the owned direct child; it does not promise arbitrary descendant
reclamation. The host must drive observation after retirement and retain
unwritten bytes across backpressure.
The host previews model mutations against its live and retiring resource budget.
Accepted input retains its unwritten suffix after disconnect. Completion follows
actual byte writes or native reclamation; model application is a separate fact.
Connections have increasing request IDs and explicit output admission. Only
presentation coalesces, with bounded rotating serialization. Reconnect starts a
fresh actor/cursor and does not authorize replay. Inspect returns a complete screen and process facts before finishing (`inspect --text`
renders a readable plain-text summary and visible screen lines, conflicting with `--json`). Source runtime history has independent line/per-pane/aggregate byte budgets,
primary-only physical rows and context-bound paged reads; v0.1.0 has zero
scrollback, and newer runtime history needs a qualified containing release. History does
not reflow or restore rows into the application grid. Clients retain one frozen
page; live frames never include the entire history. Host context is freshly
created at the native service boundary; pure model callers provide their own
explicit contexts. Geometry/reset epochs invalidate old read cursors.
The socket lives in an explicitly supplied canonical private user directory;
peer identity comes from the OS (kernel peer UID on Linux; creation-time
owner-only DACL, `FILE_FLAG_FIRST_PIPE_INSTANCE`, `PIPE_REJECT_REMOTE_CLIENTS`
and client/server process Token SID verification on Windows Named Pipes with an
exclusive `CREATE_NEW | FILE_FLAG_DELETE_ON_CLOSE` marker file). Never replace
an unknown existing endpoint.
The interactive client consumes typed full snapshots over the same local protocol.
Its replica validates target, dimensions, cells and revision before installing.
Pane retirement never resurrects a display. Selection freezes a local copy;
it never writes host state. The local copy buffer is not an OS clipboard claim.
Client output is generated from typed cells/styles and clips with checked bounds.
Raw PTY data and host escape strings never pass through to the outer terminal.
Keep input, pending requests and output bounded independently; only presentation
coalesces; adjacent unsent text may batch without changing byte order. Normal/error cleanup restores
terminal modes; a client death cannot retire hosted processes. Ordinary modern
UTF-8 VT/SGR-mouse behavior is the selected outer-terminal profile. It does not
qualify every emulator, extended key protocol or unsupported shaping behavior.
Other native platforms require their own evidence.
Keep source composition/smoke evidence distinct from formal distributed-artifact
host/client scenes and installed product qualification.

Named entry is a source contract distinct from the v0.1.0 contract. Names are
validated metadata; World retains sole identity allocation and atomic entry.
Display indices are derived from current window order and never replace IDs.
Normal entry alone may capture invocation shell/cwd/environment as an explicit
complete Program (stripping outer `BAGUA_*` pane variables); the background service
receives a minimal startup environment, and the host injects `BAGUA_SOCKET` (when
bound), `BAGUA_SESSION`, `BAGUA_WINDOW` and `BAGUA_PANE` into every spawned pane
environment (preserving other user launch variables and updating across splits and
windows). Default endpoint discovery belongs to CLI (`--socket` > `host.socket` from explicit
`--config` > `BAGUA_SOCKET` > `host.socket` from discovered config > default platform
`host.sock` for host and remote commands, while `capabilities` stays local unless
`--socket` is supplied), with no unknown endpoint replacement.
Self-start uses the running executable (`/proc/self/exe` on Linux;
`current_exe()` with detached console creation flags on Windows) and checks
native file identity (`dev`/`ino` on Linux; `GetFileInformationByHandle`
volume/file index on Windows) before workspace commands. A native PTY foreground context is an observation, not workspace authority or
permission to inspect arbitrary processes; Windows `Process::context()` verifies
same-user Token SID, reads the active non-consolehost descendant (or direct
child) image name, start lifetime and 64-bit PEB current directory with
PID/start-time recheck, and still defaults `workspace.cwd` to `"launch"`
because PowerShell `Set-Location` does not mutate the Win32 PEB current
directory. Cwd lookup
retains queue order and refuses before layout mutation on missing native facts.
A subsequent launch race remains an observable failed pane. Wire identity and
context are protocol data; native PathBuf/process access stays in the PTY adapter.

Keyboard bindings are bounded client preferences, never program execution or
control authority. Prefix literal transmission, releases, paste and malformed
input have distinct state transitions. Terminal owns per-pane keyboard mode,
independent bounded primary/alternate stacks and fresh encoding of typed keys.
Push/set requests adopt only the supported flag-1 mask, including combinations;
query reports actual flags, and requests containing unknown bits still count
as unsupported. Valid replace/set/clear semantics apply to that mask; malformed
forms leave state unchanged. Flag-1 support never claims other enhancement flags
or unchecked raw transport.
Inner application negotiation produces replies only for its owned PTY. The
interactive client independently pushes/pops its outer terminal mode; hosted
escape strings never cross that boundary. Automatic focus updates preserve
unrelated client feedback when no paused history or selection needs clearing.

Layout/focus intentions bind subsequent input only after reliable completion,
the applied revision in a validated catalog, and any created pane's start result.
Deferred client gestures are bounded FIFO data, not a second World or replay
log. Retire carries an applied model change before native cleanup completes.
Known refusals discard the affected deferred intent chain and incomplete input
framing, then accept fresh intentions without an Escape acknowledgement. Invalid
local navigation and no-op focus changes create no layout dependency. Unknown
outcomes block routing until a fresh explicit catalog read completes after
outstanding native work; recovery has a bounded client-only exit. Escape never
confirms an unknown result. Already admitted commands keep their exact targets
and byte custody. Viewport reports preserve
focus. Pointer coordinates never overtake earlier keyboard intentions or get
silently rebound to a changed layout.

Outer mouse reporting follows client handling needs: button-held motion is the
default; full motion requires a visible live application that can receive it.
Disabled handling disables reporting. The sole presentation writer sequences
mode transitions against committed frame baselines, even without cell changes.
Local capture, frozen panes, hidden windows, observers and recovery do not
independently request idle motion. Incoming application events remain ordered
input, never a coalescing presentation stream.

Mouse captures bind a pane rectangle or an exact model divider, and cancel on
invalidated geometry, retirement or local admission refusal. Local drag selection
does not grant control. Divider adjustment validates its prior split and geometry
atomically in World; release commits one command. Application tracking and local
selection have distinct routing, with Shift selecting locally.

Live Escape belongs to the application. Prefix Escape cancels only the prefix;
Copy Escape returns to Live. Successful explicit copy and copy-on-release also
return to Live; unsuccessful copy preserves its selection and prior buffer.
Explicit history browsing stays frozen until exit, independent of new output.
Mode, observation role and connection recovery remain visible separately from
transient notices. Notices expire after two seconds without consuming input;
narrow viewports give mode and actionable feedback priority over decorations.

Client copy limits are independent of the host paste budget. Overflow preserves
the previous buffer. Only explicit user selection can enqueue an outer OSC52
effect, under client configuration. Application OSC strings never pass through.
Copy effects retain bounded FIFO custody separately from coalescing frames; one
TTY writer finishes the active frame before starting an effect. Reload governs
future effects and does not cancel admitted ones. Cleanup drains active output
and reliable effects within its bound, reports incomplete output as unknown,
and attempts terminal restoration. Sending OSC52 never proves the OS clipboard.

World owns the header inset as session layout state. Placements distinguish the
outer frame from the application content rectangle; host PTYs, terminal grids,
layout admission and client replicas consume the same authoritative canvas.
Header preferences alone grant no authority. A controller adopts them through
an explicit operation; observers follow the actual session inset. A refused
reservation never draws a header over application cells.

Display metadata uses bounded visible-pane reads through the existing native
context contract, with observation age and unavailable/expired states. It never
feeds launch cwd or grants process authority. Metadata jobs have their own small
share of client jobs, follow input priority and do not erase user feedback on
background refusal. Prefix waiting is a separate presentation fact.

Paints contain complete typed rows and cursor state. Diff output compares only
with the last completely written paint; an offered or coalesced paint is never
the baseline. Copy effects stay between complete frames and preserve that
baseline. Geometry changes refresh the full display. While a pane awaits a new
screen, its last admitted screen may paint inside the current content rectangle.
The client updates its viewport on each terminal size change and coalesces reports
to the host while the terminal dimensions settle.
On Windows the first height-only viewport change after settling may paint
immediately. Later changes and ordinary updates keep the normal frame cadence.
For a controller resizing a single-pane view vertically, the provisional frame
uses the future pane bounds. Shorter panes crop retained screen rows relative to
the old application cursor, following the terminal engine's shrink rule.
The projected cursor follows the displayed rows. Only a change in actual
visibility sends a cursor show or hide command. Mouse events and history reads
continue to require authoritative coordinates.
Unchanged pictures emit no bytes, and time/metadata refresh follows the declared
bounded interval.


Presentation has two layers: bounded bar placement and pure compiled templates.
World owns pane-header edges and application rectangles; atomic Decorate validates
all windows before changing either reservation or edge. Client status lines may
precede or follow its body viewport; drawing, cursor and mouse coordinates share
the same reserved-row count. Observer preferences grant no geometry authority.
The template engine belongs to client, consumes installed immutable state, and
performs no IO, environment lookup, shell execution or dynamic data reparsing.
It admits named fields, bounded conditions/window lists and typed style roles;
unknown syntax and exhausted source budgets refuse complete configuration.
Explicit legacy components retain their formatter; mixing them with new templates
refuses. Product defaults compile to templates; the bare App fallback remains
minimal until preferences are installed. Reload compiles and validates the whole
replacement before applying it. Native layout adoption remains independently
fallible and cannot draw a desired header over actual application content.
The first status line is the system feedback region while mode, observation role,
prefix or notices need it, even if user templates are empty. Other lines retain
navigation. Template output has independent byte and display-column budgets;
window iteration keeps the selected item in its visible range. Display metadata
uses bounded visible-pane sampling plus bounded low-frequency sampling of
automatic-title windows' focused panes when status templates request metadata,
with missing/expired values empty and no render-time IO. Automatic window titles
use available focused-program metadata; explicitly renamed windows retain their
names. Unknown or expired metadata falls back to actual window names rather than
inventing a current process. Source wire11 carries explicit header edges, the
automatic-name flag, a per-run host `instance` nonce, a `CompatibilityWitness`
(`schema`, `min`, `release`), per-platform `Upgrade` capabilities, reliable
`Message::Lifecycle` notices, `Command::Status`, and `Command::Drain`. Default
`enter` attachment permits cross-binary attach when OS peer authentication and
`CompatibilityWitness` match, surfacing `[host-drift]` (while `--strict-image`
enforces exact executable identity and missing/mismatched witnesses fail closed).
`bagua upgrade` (and `bagua upgrade --restart`) orchestrates lossless live host
upgrade via decoupled per-pane keepers (`bagua keeper`, speaking versioned
`keeper/v1` over owner-private local IPC): each live pane's OS PTY / Windows
ConPTY (`HPCON`) and child process live in its thin keeper process with a
bounded raw-byte reconnect ring buffer, never inside `bagua host`. During
`Command::Drain { manifest: Some(Policy::Retain) }`, the host detaches from live
keepers without terminating them, persists a secrets-free, owner-private,
TTL-bound `SessionManifest` (deleted on consume; no pane environment persisted)
carrying each pane's keeper endpoint and instance nonce, releases its endpoint
before exit, and the CLI rebinds a fresh host instance that re-attaches live
keepers directly in `State::Running` (falling back to `State::Pending` only if a
keeper is gone). A keeper replays its bounded raw output through consecutive
output frames, followed by subsequent PTY output. Explicit `bagua shutdown` and
pane `close` still send `keeper/v1` `Terminate` to reclaim the keeper and child
process tree. Interactive
clients enter a distinct `Reconnecting` state on host restart, discard pending
intents without replay, reset cursors/catalog on new host `instance`, and rejoin
a compatible host strictly as Observer with an explicit `Acquire` prompt. The
Wire 11 upgrade command alone accepts a witnessed Wire 10 host with a known
instance and keeper handoff and manifest support. Its only Wire 10 request is
the retained drain. All traffic to the replacement uses Wire 11. Formal
qualification and installed consumption belong to the release parent and
independent Seatrial Scene.

Linux read-only mounts belong to a running pane on one host instance.
The session controller atomically selects an explicit origin and configured
providers with an expected generation. Root confirmations, errors and page reads
belong to individual providers within that selection. Joined readers consume bounded provider pages. Root
confirmation belongs to the host, while page stacks and selection belong to
each client. Clear, rebind, retirement and host replacement invalidate old
reads. Only fixed host configuration supplies executable paths and arguments.

A Linux controller may follow the dedicated local Codex frontend offered by
the pane foreground process. Its connection and grant generation scope
status line samples. A changed or expired thread invalidates every domain
page together. Last-seen time belongs to the frontend sample and confirmation
time belongs to each provider. Shared app-servers use manual selection.
