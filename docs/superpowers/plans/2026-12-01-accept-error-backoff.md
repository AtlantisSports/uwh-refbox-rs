# Accept-Error Backoff Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A persistently failing `accept()` in refbox's `listener_loop` pauses (100 ms doubling to 5 s) instead of spinning, and logs first failure / once-a-minute reminder / recovery instead of every attempt.

**Architecture:** The rule lives in a pure state type `AcceptBackoff` in `refbox/src/app/update_sender.rs`, whose methods take `now: Instant` and return the pause and what to log; unit tests drive it with constructed instants. `listener_loop` owns one `AcceptBackoff` shared by all four listeners and acts on what it returns.

**Tech Stack:** Rust 2024, tokio (`tokio::time::{Duration, Instant, sleep}` already imported), `log` macros.

**Spec:** `docs/superpowers/specs/2026-12-01-accept-error-backoff-design.md`

## Global Constraints

- MSRV 1.85: no let-chains (`if let .. && ..`) — they pass every local gate but break MSRV.
- `clippy -D warnings`; no `#[allow]`; no new `unwrap()`/`expect()` in production code.
- Pause: initial 100 ms, doubling per consecutive failure, cap 5 s; reset on any successful accept.
- Reminder interval: 60 s; a failure at exactly 60 s after the last line DOES log.
- Never give up on a listener; never drop a connection.
- Out of scope: bind code, `bind_report`, the `tx.send(..).unwrap()` in the success arm, overlay, sim.
- Run `just check` before committing.

## Review Focus

1. A success with no failures before it must return `None` — otherwise every overlay connect logs a bogus "recovered" line. (Task 1: `success_without_failures_reports_nothing`.)
2. Hundreds of consecutive failures: pause never exceeds 5 s. (Task 1: `pause_doubles_and_caps_at_five_seconds`, 100 iterations.)
3. Failure at exactly 60 s after the last line logs; at 59.999 s it does not. (Task 1: `reminder_at_sixty_seconds_counts_quiet_failures`.)
4. After recovery, the next failure is a fresh run: logs as first, pause back to 100 ms. (Task 1: `new_run_after_recovery_starts_over`.)
5. The pause runs only on the failure path; a successful accept is handed on with no delay. (Task 2: reviewer reads the diff; no unit test can observe it.)

---

### Task 1: `AcceptBackoff` rule + tests

**Files:**
- Modify: `refbox/src/app/update_sender.rs` — new consts + type placed just above `listener_loop`; tests in the existing `#[cfg(test)] mod test` at the file's foot.

**Interfaces:**
- Produces:
  ```rust
  const ACCEPT_RETRY_INITIAL: Duration = Duration::from_millis(100);
  const ACCEPT_RETRY_MAX: Duration = Duration::from_secs(5);
  const ACCEPT_FAILURE_LOG_INTERVAL: Duration = Duration::from_secs(60);

  #[derive(Debug, PartialEq, Eq)]
  enum AcceptFailureLog {
      /// First failure of a run: log it in full.
      First,
      /// >= ACCEPT_FAILURE_LOG_INTERVAL since the last line. Count = failures since
      /// the last logged line, INCLUDING this one.
      StillFailing { failed_since_last_line: u32 },
      /// Say nothing.
      Quiet,
  }

  struct AcceptBackoff { /* consecutive failures, unlogged count, current pause, Option<Instant> of last line */ }
  impl AcceptBackoff {
      fn new() -> Self;
      /// Record a failure at `now`; returns how long to pause and what to log.
      fn on_failure(&mut self, now: Instant) -> (Duration, AcceptFailureLog);
      /// Record a success; `Some(total failures in the run)` if this ends a run, else `None`. Resets.
      fn on_success(&mut self) -> Option<u32>;
  }
  ```
  First failure of a run returns `ACCEPT_RETRY_INITIAL`; each later one doubles the previous pause, `.min(ACCEPT_RETRY_MAX)`. Use saturating arithmetic on the counters.

- [x] **Step 1: Write the failing tests** (in `mod test`; `let t0 = Instant::now();` then `t0 + Duration::…` — no sleeping, no clock stepping)
  - `pause_doubles_and_caps_at_five_seconds`: pauses from successive `on_failure(t0)` are 100, 200, 400, 800, 1600, 3200 ms, then 5000 ms; then 100 more calls each return exactly 5 s.
  - `first_failure_logs_then_quiet`: first → `First`; calls at t0+1s … t0+59s → `Quiet`.
  - `reminder_at_sixty_seconds_counts_quiet_failures`: first at t0; 3 failures at t0+10s/20s/30s → `Quiet`; one at `t0 + 60s - 1ms` → `Quiet`; one at t0+60s → `StillFailing { failed_since_last_line: 5 }`; next at t0+61s → `Quiet`; one at t0+120s → `StillFailing { failed_since_last_line: 2 }`.
  - `success_without_failures_reports_nothing`: `AcceptBackoff::new().on_success() == None`, twice.
  - `success_ends_run_with_total`: 4 failures then `on_success() == Some(4)`, then `on_success() == None`.
  - `new_run_after_recovery_starts_over`: 3 failures, success, then `on_failure(t0 + 5s) == (ACCEPT_RETRY_INITIAL, AcceptFailureLog::First)`.

- [x] **Step 2: Run, expect compile failure** (after the GO): `cargo test -p refbox --lib accept` → error: cannot find `AcceptBackoff`.
- [x] **Step 3: Implement the consts, enum and type** per the Interfaces block; doc comment on the type says why it exists (EMFILE spin + log roll, one line).
- [x] **Step 4: Run** `cargo test -p refbox --lib accept` → the 6 tests PASS.
- [x] **Step 5:** leave uncommitted; the lead reviews and commits.

### Task 2: Wire `AcceptBackoff` into `listener_loop`

**Files:**
- Modify: `refbox/src/app/update_sender.rs` — `listener_loop` (the `loop { … select! … }` block).

**Interfaces:**
- Consumes: Task 1's `AcceptBackoff`, `AcceptFailureLog`.

- [x] **Step 1:** create `let mut backoff = AcceptBackoff::new();` before the `loop`.
- [x] **Step 2:** on `Ok`: if `backoff.on_success()` is `Some(n)` → `info!("Accepting connections again after {n} failed attempt(s)")`; then the existing log + send, unchanged.
- [x] **Step 3:** on `Err(e)`: `let (pause, log) = backoff.on_failure(Instant::now());` — `First` → the existing per-type line unchanged (`Failed to accept a binary/JSON connection: {e}`); `StillFailing { failed_since_last_line: n }` → `error!("Still failing to accept connections: {n} failed attempt(s) since the last report; latest ({kind}): {e}")`; `Quiet` → nothing. Then `sleep(pause).await`.
- [x] **Step 4:** `touch` the file; `just check` → green.
- [x] **Step 5:** commit Task 1+2 with the spec and this plan: `fix(refbox): pause and quiet the log when accepting a connection keeps failing`.

## Deviations

- Whole-branch code review (2026-12-01) found two real gaps; both fixed in a follow-up commit:
  - A run now also ends after `ACCEPT_FAILURE_LOG_INTERVAL` (60 s) with no failure, so one-off
    errors hours apart each log in full with a 100 ms pause, instead of escalating an old run and
    later reporting a recovery from an outage that never happened.
    Test: `a_failure_long_after_the_last_starts_a_new_run`.
  - Errors that belong to one caller (`ConnectionAborted`, `ConnectionReset`, `ConnectionRefused`:
    it hung up before being let in) are logged as before but neither pause the listeners nor count
    towards a run. Test: `only_caller_side_accept_errors_skip_the_backoff`.
- Scoped re-review of the fix commit (2026-12-01): both fixes confirmed correct. Declined: rate-
  limiting caller-side errors (logged one per occurrence, exactly as on master; reaching one needs
  a caller to hang up in the instant before accept, and each successful connect is already logged
  once); reporting quiet failures dropped when a 60 s gap starts a new run (at most < 60 s of them).
  Fixed: comment wording, the EMFILE test line gated to Unix, and two doc slips.
- Task 2 was done by the lead, not a helper (two small edits).
- Not covered by a unit test: that `listener_loop` actually sleeps on failure (no test seam;
  verified by reading the diff, optionally by a low-`ulimit -n` run).
