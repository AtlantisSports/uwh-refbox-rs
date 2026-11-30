//! Live status on the Stream Deck buttons (ADR 026 §4): pushes each court's Hold, rosters, now
//! live and up next into Bitfocus Companion's custom variables, so buttons can show them.
//!
//! The request, confirmed against Companion 5.0.7's own source
//! (<https://github.com/bitfocus/companion/blob/v5.0.7/companion/lib/Service/HttpApi.ts>, route
//! `/custom-variable/:name/value`, mounted under `/api` in
//! <https://github.com/bitfocus/companion/blob/v5.0.7/companion/lib/UI/Express.ts>):
//!
//! ```text
//! POST http://<companion address>/api/custom-variable/<name>/value?value=<text>
//! ```
//!
//! Companion answers `ok` on success, 404 "Not found" if no custom variable has that name (it
//! must be created in Companion first), and 403 while Companion's HTTP API is turned off. The
//! value goes in the query string, not the body, because Companion refuses an empty body and
//! empty values ("") are needed to blank a button.

use crate::BoxError;
use std::{
    collections::HashMap,
    sync::OnceLock,
    time::{Duration, Instant},
};

/// How long to wait for Companion. Short, so a missing Companion is noticed quickly.
const TIMEOUT: Duration = Duration::from_secs(2);
/// Every value is sent again this often, in case Companion restarted and lost them.
const RESEND_ALL_EVERY: Duration = Duration::from_secs(60);

/// Companion's address as URLs are built from it: `http://` or `https://` in front and `/` at
/// the end are dropped, so "http://127.0.0.1:8000/" becomes "127.0.0.1:8000".
pub fn normalise_address(text: &str) -> String {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    let without_scheme = ["http://", "https://"]
        .iter()
        .find(|scheme| lower.starts_with(*scheme))
        .map_or(text, |scheme| &text[scheme.len()..]);
    without_scheme.trim_end_matches('/').to_string()
}

/// The start every one of a court's variable names shares, e.g. "sm_court_1".
pub fn variable_prefix(court_name: &str) -> String {
    let slug = slug(court_name);
    let court = match slug.strip_prefix("court") {
        Some(rest) if rest.is_empty() || rest.starts_with('_') => rest.trim_start_matches('_'),
        _ => slug.as_str(),
    };
    if court.is_empty() {
        "sm_court".to_string()
    } else {
        format!("sm_court_{court}")
    }
}

/// The four custom-variable names for one court.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CourtVariables {
    pub hold: String,
    pub rosters: String,
    pub now: String,
    pub next: String,
}

/// Custom-variable names for one court, e.g. "sm_court_1_hold". Only `[a-z0-9_]` is used: the
/// name is lowercased, every run of other characters becomes one `_` (none at either end), a
/// leading word "court" is dropped, and the rest follows `sm_court_`. So court "1" and
/// "Court 1" both give `sm_court_1_…`, and a court named just "Court" gives `sm_court_…`.
pub fn variable_names(court_name: &str) -> CourtVariables {
    let base = variable_prefix(court_name);
    CourtVariables {
        hold: format!("{base}_hold"),
        rosters: format!("{base}_rosters"),
        now: format!("{base}_now"),
        next: format!("{base}_next"),
    }
}

/// Lowercase letters and digits, with every run of anything else turned into one `_`, and no
/// `_` at either end.
fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_string()
}

/// What one court's buttons show, in the order hold, rosters, now, next.
pub struct CourtState<'a> {
    pub hold: bool,
    /// Seconds until the overlay starts showing rosters, while counting down to them.
    pub secs_until_rosters: Option<u32>,
    /// The overlay is showing rosters now.
    pub in_rosters: bool,
    /// The game whose video is live.
    pub live: Option<&'a str>,
    /// The game whose video goes live next.
    pub next: Option<&'a str>,
}

/// The four values for one court: "ON"/"OFF"; "Rosters in m:ss" / "Rosters on screen" / "";
/// "Now: Game 14" or ""; "Next: Game 15" or "".
pub fn court_values(state: &CourtState) -> [String; 4] {
    let hold = if state.hold { "ON" } else { "OFF" }.to_string();
    let rosters = match (state.secs_until_rosters, state.in_rosters) {
        (Some(secs), _) => format!("Rosters in {}:{:02}", secs / 60, secs % 60),
        (None, true) => "Rosters on screen".to_string(),
        (None, false) => String::new(),
    };
    let now = state
        .live
        .map(|game| format!("Now: Game {game}"))
        .unwrap_or_default();
    let next = state
        .next
        .map(|game| format!("Next: Game {game}"))
        .unwrap_or_default();
    [hold, rosters, now, next]
}

/// Pairs each of a court's variable names with its value.
pub fn court_pairs(court_name: &str, state: &CourtState) -> Vec<(String, String)> {
    let names = variable_names(court_name);
    [names.hold, names.rosters, names.now, names.next]
        .into_iter()
        .zip(court_values(state))
        .collect()
}

/// Remembers what Companion was last sent, so only changed values are sent again.
#[derive(Debug, Default)]
pub struct LastSent {
    address: String,
    sent: HashMap<String, String>,
    /// When everything was last forgotten for the once-a-minute full re-send.
    last_resend_all: Option<Instant>,
}

impl LastSent {
    /// The values in `wanted` that Companion at `address` doesn't have yet. A different address
    /// than last time forgets everything, so all values are sent again.
    pub fn changes(&mut self, address: &str, wanted: &[(String, String)]) -> Vec<(String, String)> {
        if self.address != address {
            self.sent.clear();
            self.address = address.to_string();
        }
        wanted
            .iter()
            .filter(|(name, value)| self.sent.get(name) != Some(value))
            .cloned()
            .collect()
    }

    /// Companion accepted `value` for `name`.
    pub fn record(&mut self, name: &str, value: &str) {
        self.sent.insert(name.to_string(), value.to_string());
    }

    /// Forgets everything, e.g. when the feature is turned off.
    pub fn forget(&mut self) {
        self.sent.clear();
    }

    /// Forgets the values for these names (one court's), so they are all sent again.
    pub fn forget_names(&mut self, wanted: &[(String, String)]) {
        for (name, _) in wanted {
            self.sent.remove(name);
        }
    }

    /// Forgets everything once a minute, so values Companion lost (e.g. it restarted) come back.
    pub fn resend_all_if_due(&mut self, now: Instant) {
        match self.last_resend_all {
            Some(last) if now.saturating_duration_since(last) < RESEND_ALL_EVERY => {}
            Some(_) => {
                self.sent.clear();
                self.last_resend_all = Some(now);
            }
            None => self.last_resend_all = Some(now),
        }
    }
}

/// Sends one court's changed values to Companion at `address`, all at once, and remembers the
/// ones it accepted. Returns the problems, naming each variable that failed. After a failure all
/// of the court's values are forgotten, so they are all sent again next time.
pub async fn send_court(
    last: &mut LastSent,
    address: &str,
    wanted: &[(String, String)],
) -> Option<String> {
    let mut sends = tokio::task::JoinSet::new();
    for (order, (name, value)) in last.changes(address, wanted).into_iter().enumerate() {
        let address = address.to_string();
        sends.spawn(async move {
            let result = set_variable(&address, &name, &value).await;
            (order, name, value, result.map_err(|e| e.to_string()))
        });
    }
    let mut results = sends.join_all().await;
    results.sort_by_key(|(order, ..)| *order);
    // Each problem once, with the variables it applied to, in the order they were sent.
    let mut problems: Vec<(String, Vec<String>)> = Vec::new();
    for (_, name, value, result) in results {
        match result {
            Ok(()) => last.record(&name, &value),
            Err(reason) => match problems.iter_mut().find(|(r, _)| *r == reason) {
                Some((_, names)) => names.push(name),
                None => problems.push((reason, vec![name])),
            },
        }
    }
    if problems.is_empty() {
        return None;
    }
    last.forget_names(wanted);
    let lines: Vec<String> = problems
        .into_iter()
        .map(|(reason, names)| format!("{}: {reason}", names.join(", ")))
        .collect();
    Some(lines.join("; "))
}

/// The one HTTP client for every Companion call, built on first use (it keeps connections open).
fn client() -> Result<&'static reqwest::Client, BoxError> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let client = reqwest::Client::builder().timeout(TIMEOUT).build()?;
    Ok(CLIENT.get_or_init(|| client))
}

/// Sets Companion's custom variable `name` to `value`. `address` is Companion's address, e.g.
/// "127.0.0.1:8000"; empty means the feature is off and callers don't call this. The error
/// doesn't repeat the variable's name, so `send_court` can show one problem once for several
/// variables, naming them.
pub async fn set_variable(address: &str, name: &str, value: &str) -> Result<(), BoxError> {
    let address = normalise_address(address);
    let response = client()?
        .post(format!("http://{address}/api/custom-variable/{name}/value"))
        .query(&[("value", value)])
        .send()
        .await
        .map_err(|e| format!("Couldn't reach Companion at {address}: {}", without_url(e)))?;
    match response.status() {
        status if status.is_success() => Ok(()),
        reqwest::StatusCode::NOT_FOUND => Err(
            "Companion has no custom variable with this name; create it in Companion's Variables tab"
                .into(),
        ),
        reqwest::StatusCode::FORBIDDEN => {
            Err("Companion's HTTP API is turned off; turn it on in Companion's settings".into())
        }
        status => Err(format!("Companion at {address} refused it ({status})").into()),
    }
}

/// A connection error and its causes, without the request's URL (which names the variable).
fn without_url(error: reqwest::Error) -> String {
    let error = error.without_url();
    let mut text = error.to_string();
    let mut source = std::error::Error::source(&error);
    while let Some(cause) = source {
        text.push_str(&format!(": {cause}"));
        source = cause.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    fn state() -> CourtState<'static> {
        CourtState {
            hold: false,
            secs_until_rosters: None,
            in_rosters: false,
            live: None,
            next: None,
        }
    }

    #[test]
    fn court_names_become_lowercase_variable_names() {
        let names = variable_names("Court 1");
        assert_eq!(names.hold, "sm_court_1_hold");
        assert_eq!(names.rosters, "sm_court_1_rosters");
        assert_eq!(names.now, "sm_court_1_now");
        assert_eq!(names.next, "sm_court_1_next");
        assert_eq!(variable_names("1").hold, "sm_court_1_hold");
        assert_eq!(variable_names("Main Pool").now, "sm_court_main_pool_now");
        assert_eq!(variable_names("  A -- B!").next, "sm_court_a_b_next");
        assert_eq!(
            variable_names("Pool #2 (deep)").hold,
            "sm_court_pool_2_deep_hold"
        );
    }

    #[test]
    fn hold_shows_on_or_off() {
        assert_eq!(court_values(&state())[0], "OFF");
        let held = CourtState {
            hold: true,
            ..state()
        };
        assert_eq!(court_values(&held)[0], "ON");
    }

    #[test]
    fn rosters_count_down_then_show_on_screen_then_blank() {
        let counting = CourtState {
            secs_until_rosters: Some(45),
            ..state()
        };
        assert_eq!(court_values(&counting)[1], "Rosters in 0:45");
        let long = CourtState {
            secs_until_rosters: Some(125),
            ..state()
        };
        assert_eq!(court_values(&long)[1], "Rosters in 2:05");
        let showing = CourtState {
            in_rosters: true,
            ..state()
        };
        assert_eq!(court_values(&showing)[1], "Rosters on screen");
        assert_eq!(court_values(&state())[1], "");
    }

    #[test]
    fn now_and_next_name_the_games_or_are_blank() {
        assert_eq!(court_values(&state())[2], "");
        assert_eq!(court_values(&state())[3], "");
        let both = CourtState {
            live: Some("14"),
            next: Some("15"),
            ..state()
        };
        let values = court_values(&both);
        assert_eq!(values[2], "Now: Game 14");
        assert_eq!(values[3], "Next: Game 15");
    }

    #[test]
    fn unchanged_values_are_not_sent_twice() {
        let mut last = LastSent::default();
        let wanted = court_pairs("1", &state());
        let first = last.changes("127.0.0.1:8000", &wanted);
        assert_eq!(first, wanted);
        for (name, value) in &first {
            last.record(name, value);
        }
        assert!(last.changes("127.0.0.1:8000", &wanted).is_empty());

        let held = court_pairs(
            "1",
            &CourtState {
                hold: true,
                ..state()
            },
        );
        assert_eq!(
            last.changes("127.0.0.1:8000", &held),
            vec![("sm_court_1_hold".to_string(), "ON".to_string())]
        );
    }

    #[test]
    fn a_failed_value_is_tried_again() {
        let mut last = LastSent::default();
        let wanted = court_pairs("1", &state());
        assert_eq!(last.changes("127.0.0.1:8000", &wanted).len(), 4);
        // Nothing recorded: none of them reached Companion.
        assert_eq!(last.changes("127.0.0.1:8000", &wanted).len(), 4);
    }

    #[test]
    fn a_new_address_or_forget_sends_everything_again() {
        let mut last = LastSent::default();
        let wanted = court_pairs("1", &state());
        for (name, value) in last.changes("127.0.0.1:8000", &wanted) {
            last.record(&name, &value);
        }
        assert_eq!(last.changes("10.0.0.5:8000", &wanted).len(), 4);
        for (name, value) in last.changes("10.0.0.5:8000", &wanted) {
            last.record(&name, &value);
        }
        last.forget();
        assert_eq!(last.changes("10.0.0.5:8000", &wanted).len(), 4);
    }

    #[test]
    fn addresses_typed_as_links_are_normalised() {
        for typed in [
            "127.0.0.1:8000",
            " 127.0.0.1:8000 ",
            "http://127.0.0.1:8000",
            "HTTP://127.0.0.1:8000/",
            "https://127.0.0.1:8000//",
        ] {
            assert_eq!(normalise_address(typed), "127.0.0.1:8000", "{typed:?}");
        }
        assert_eq!(normalise_address(""), "");
        assert_eq!(normalise_address("http://"), "");
    }

    #[test]
    fn prefix_is_shared_by_all_four_names() {
        assert_eq!(variable_prefix("1"), "sm_court_1");
        assert_eq!(variable_prefix("Court 1"), "sm_court_1");
        assert_eq!(variable_prefix("Courtyard"), "sm_court_courtyard");
        assert_eq!(variable_prefix("Court"), "sm_court");
        assert_eq!(variable_names("Court").hold, "sm_court_hold");
    }

    #[test]
    fn forgetting_one_court_resends_only_that_court() {
        let mut last = LastSent::default();
        let one = court_pairs("1", &state());
        let two = court_pairs("2", &state());
        for (name, value) in last
            .changes("a", &one)
            .into_iter()
            .chain(last.changes("a", &two))
        {
            last.record(&name, &value);
        }
        last.forget_names(&one);
        assert_eq!(last.changes("a", &one), one);
        assert!(last.changes("a", &two).is_empty());
    }

    #[test]
    fn everything_is_resent_once_a_minute() {
        let mut last = LastSent::default();
        let wanted = court_pairs("1", &state());
        let start = Instant::now();
        last.resend_all_if_due(start);
        for (name, value) in last.changes("a", &wanted) {
            last.record(&name, &value);
        }
        last.resend_all_if_due(start + Duration::from_secs(59));
        assert!(last.changes("a", &wanted).is_empty());
        last.resend_all_if_due(start + Duration::from_secs(60));
        assert_eq!(last.changes("a", &wanted).len(), 4);
        for (name, value) in last.changes("a", &wanted) {
            last.record(&name, &value);
        }
        // The minute starts again from the last full re-send.
        last.resend_all_if_due(start + Duration::from_secs(100));
        assert!(last.changes("a", &wanted).is_empty());
        last.resend_all_if_due(start + Duration::from_secs(120));
        assert_eq!(last.changes("a", &wanted).len(), 4);
    }

    /// Review Focus 5: a Companion that isn't there gives up within the client's `TIMEOUT`.
    /// On Windows a refused local connection is retried for about 2 s, so it can take the
    /// whole of it; switches never wait on this (`App::run_companion_sync` runs on its own).
    #[tokio::test]
    async fn closed_port_gives_up_within_the_timeout() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        drop(listener);
        // Built first: loading the system's certificates is not part of the wait being timed.
        client().unwrap();
        let started = Instant::now();
        let result = set_variable(&address, "sm_court_1_hold", "ON").await;
        assert!(result.is_err());
        let limit = TIMEOUT + Duration::from_millis(750);
        assert!(started.elapsed() < limit, "{:?}", started.elapsed());
    }

    /// A Companion that takes the connection and never answers is cut off by `TIMEOUT` too.
    #[tokio::test]
    async fn silent_companion_is_cut_off_at_the_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let _held = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(30)).await;
            drop(socket);
        });
        // Built first: loading the system's certificates is not part of the wait being timed.
        client().unwrap();
        let started = Instant::now();
        let result = set_variable(&address, "sm_court_1_hold", "ON").await;
        assert!(result.is_err());
        let elapsed = started.elapsed();
        assert!(
            elapsed >= TIMEOUT && elapsed < TIMEOUT + Duration::from_millis(750),
            "{elapsed:?}"
        );
    }

    /// Answers one request with `reply` and returns the request line it received.
    async fn fake_companion(reply: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = vec![0; 4096];
            let read = socket.read(&mut buffer).await.unwrap();
            socket.write_all(reply.as_bytes()).await.unwrap();
            let request = String::from_utf8_lossy(&buffer[..read]).to_string();
            request.lines().next().unwrap_or_default().to_string()
        });
        (address, handle)
    }

    #[tokio::test]
    async fn sends_a_post_with_the_value_in_the_query() {
        let (address, request) =
            fake_companion("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await;
        set_variable(&address, "sm_court_1_now", "Now: Game 14")
            .await
            .unwrap();
        assert_eq!(
            request.await.unwrap(),
            "POST /api/custom-variable/sm_court_1_now/value?value=Now%3A+Game+14 HTTP/1.1"
        );
    }

    /// Answers `count` requests, 404 for any whose request line contains `missing`, otherwise ok.
    async fn fake_companion_missing(missing: &'static str, count: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            for _ in 0..count {
                let (mut socket, _) = listener.accept().await.unwrap();
                tokio::spawn(async move {
                    let mut buffer = vec![0; 4096];
                    let read = socket.read(&mut buffer).await.unwrap();
                    let request = String::from_utf8_lossy(&buffer[..read]).to_string();
                    let line = request.lines().next().unwrap_or_default();
                    let reply = if line.contains(missing) {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nNot found"
                    } else {
                        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                    };
                    socket.write_all(reply.as_bytes()).await.unwrap();
                });
            }
        });
        address
    }

    #[tokio::test]
    async fn one_missing_variable_does_not_stop_the_others() {
        let address = fake_companion_missing("sm_court_1_rosters", 4).await;
        let mut last = LastSent::default();
        let wanted = court_pairs("1", &state());
        let error = send_court(&mut last, &address, &wanted).await.unwrap();
        assert!(error.contains("sm_court_1_rosters"), "{error}");
        for other in ["sm_court_1_hold", "sm_court_1_now", "sm_court_1_next"] {
            assert!(!error.contains(other), "{error}");
        }
        // After a failure the court's values are all sent again.
        assert_eq!(last.changes(&address, &wanted).len(), 4);
    }

    #[tokio::test]
    async fn every_failed_variable_is_named() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        drop(listener);
        let mut last = LastSent::default();
        let wanted = court_pairs("1", &state());
        let error = send_court(&mut last, &address, &wanted).await.unwrap();
        for name in [
            "sm_court_1_hold",
            "sm_court_1_rosters",
            "sm_court_1_now",
            "sm_court_1_next",
        ] {
            assert!(error.contains(name), "{error}");
        }
    }

    #[tokio::test]
    async fn the_same_problem_is_shown_once_naming_every_variable() {
        // Every variable is missing, so all four fail with the same 404 reason, whatever the
        // OS's connection timing.
        let address = fake_companion_missing("sm_court_1_", 4).await;
        let mut last = LastSent::default();
        let wanted = court_pairs("1", &state());
        let error = send_court(&mut last, &address, &wanted).await.unwrap();
        assert_eq!(error.matches("no custom variable").count(), 1, "{error}");
        assert!(
            error.starts_with(
                "sm_court_1_hold, sm_court_1_rosters, sm_court_1_now, sm_court_1_next: Companion has no custom variable"
            ),
            "{error}"
        );
    }

    #[tokio::test]
    async fn a_connection_problem_is_shown_once_naming_every_variable() {
        // Companion reads each request, then hangs up without answering: the same connection
        // error on every OS. The four only group if the reason leaves out the request's URL,
        // which names the variable.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            for _ in 0..4 {
                let (mut socket, _) = listener.accept().await.unwrap();
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut buffer = [0; 1024];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        let read = socket.read(&mut buffer).await.unwrap();
                        if read == 0 {
                            break;
                        }
                        request.extend_from_slice(&buffer[..read]);
                    }
                    // The socket is dropped here, closing the connection with no reply.
                });
            }
        });
        let mut last = LastSent::default();
        let wanted = court_pairs("1", &state());
        let error = send_court(&mut last, &address, &wanted).await.unwrap();
        assert_eq!(
            error.matches("Couldn't reach Companion").count(),
            1,
            "{error}"
        );
        assert!(
            error.starts_with(
                "sm_court_1_hold, sm_court_1_rosters, sm_court_1_now, sm_court_1_next: Couldn't reach Companion"
            ),
            "{error}"
        );
    }

    #[tokio::test]
    async fn a_successful_court_has_no_error_and_is_remembered() {
        let address = fake_companion_missing("nothing_missing", 4).await;
        let mut last = LastSent::default();
        let wanted = court_pairs("1", &state());
        assert_eq!(send_court(&mut last, &address, &wanted).await, None);
        assert!(last.changes(&address, &wanted).is_empty());
    }

    #[tokio::test]
    async fn a_link_style_address_still_reaches_companion() {
        let (address, request) =
            fake_companion("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await;
        set_variable(&format!("http://{address}/"), "sm_court_1_hold", "ON")
            .await
            .unwrap();
        assert!(
            request
                .await
                .unwrap()
                .starts_with("POST /api/custom-variable/sm_court_1_hold/")
        );
    }

    #[tokio::test]
    async fn missing_variable_says_to_create_it() {
        let (address, _request) = fake_companion(
            "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nNot found",
        )
        .await;
        let error = set_variable(&address, "sm_court_1_hold", "ON")
            .await
            .unwrap_err()
            .to_string();
        // `send_court` names the variable (see `one_missing_variable_does_not_stop_the_others`).
        assert!(error.contains("no custom variable"), "{error}");
        assert!(error.contains("create"), "{error}");
    }
}
