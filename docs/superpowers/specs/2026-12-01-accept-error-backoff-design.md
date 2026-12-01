# Accept-error backoff — design (short)

Status: approved (PO, 2026-12-01: approach 1; design and plan approved).

## Intent
`listener_loop` in `refbox/src/app/update_sender.rs` re-arms a failing `accept()` at once. An
error that persists (realistically `EMFILE`, out of file handles, most plausible on a Pi after
many overlay/sim reconnects) spins a core at 100% and writes the same line thousands of times a
second, rolling the whole 20 MB log (5 MB x 1 + 3 archives) and with it the bind report and
everything else that would explain the failure.

## Goals
- A persistent accept failure no longer pegs a core: pause before re-arming.
- A persistent accept failure no longer floods the log: earlier history survives a day-long fault.
- Recovery is automatic: once accepts succeed again, connections resume with no restart.

## Non-goals
- The error text (already corrected on `fix/refbox/silent-bind-failure`).
- Binding / the bind report, the `tx.send(..).unwrap()` in the success arm, the overlay, the sim.

## Anti-goals
- Never give up on a listener (the overlay could not reconnect until a restart).
- Never drop a waiting connection: during a pause callers wait in the kernel's accept queue.

## Approaches (PO picked 1)
1. **Pause + quiet log** — growing pause; log first failure, then a reminder once a minute,
   then one recovery line. Picked: fixes both the CPU and the log-history harm.
2. Pause only, log every attempt — simpler; at the cap still rolls the log in ~2 days of fault.
3. Drop the listener after N failures — rejected, see anti-goals.

## Design
- **Pause:** 100 ms after the first failure, doubling per consecutive failure, capped at 5 s.
  Any successful accept resets it. So does 60 s with no failure (added after code review): a
  persistent fault fails again within one pause, so failures that far apart are separate
  one-off incidents. The pause is awaited in the error arm, so all four listeners
  (binary/JSON x v4/v6) pause together — *my call*: the realistic cause is process-wide, and
  one shared state is simpler than four.
- **Caller-side errors** (added after code review): `ConnectionAborted`, `ConnectionReset`,
  `ConnectionRefused` belong to one caller that hung up before being let in. They are logged as
  before but neither pause the listeners nor count towards a run.
- **Log:**
  - first failure of a run: `error!` with the listener type and the system's message (as today);
  - later failures in the run: silent, except at most one `error!` per 60 s saying it is still
    failing, how many attempts failed since the last line, and the latest message;
  - first success after a run: one `info!` saying connections are accepted again and how many
    attempts failed in total.
- **Testability:** the rule lives in a small pure state type (consecutive count, current pause,
  time of last log line) whose methods take `now: Instant` as an argument and return the pause
  and what (if anything) to log. Unit tests drive it with constructed instants — no real clock,
  no sockets (this machine cannot fake or step the clock).

## Left to the builder
Names, the exact wording of the three log lines, and how the returned "what to log" is shaped.

## Verification
- Unit tests: pause sequence 100/200/400/... ms capped at 5 s; reset on success; first failure
  logs, next failures within 60 s do not, one at >= 60 s does; recovery line only after a run.
- Nothing appears on screen; the PO walkthrough is "nothing to observe" unless a Claude-driven
  check (refbox under a low `ulimit -n`, connections opened until accept fails) is run — to be
  recommended at the pre-PR disclosure.
