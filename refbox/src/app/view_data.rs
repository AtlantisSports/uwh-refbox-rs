use super::Mode;
use super::view_builders::shared_elements::GameClockFlags;
use crate::config::GameSource;
use crate::portal_manager::PortalIndicatorState;
use uwh_common::{
    color::Color as GameColor,
    game_snapshot::{GameSnapshot, InfractionSnapshot},
    uwhportal::schedule::TeamList,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ViewData<'a, 'b> {
    pub(super) snapshot: &'a GameSnapshot,
    pub(super) mode: Mode,
    /// Which game source is selected. The access-token page needs it to choose
    /// between the UWH Portal's menu directions and the generic wording a
    /// third-party site needs — refbox cannot know a custom site's admin
    /// screens, so the two cannot be merged into one string.
    pub(super) source: GameSource,
    /// Whether the clock runs, and whether the engine's sudden death has a maximum
    /// and so counts down. Both read from the engine; `sd_counts_down` from its live
    /// config, never `self.config.game`, which lags a Portal game's timing until
    /// settings are applied. `sd_counts_down` drives the last-10-seconds flash.
    pub(super) clock: GameClockFlags,
    pub(super) teams: Option<&'b TeamList>,
    /// `Some` when a portal event is currently linked — the health tile
    /// renders on every banner-bearing page and the state is live. `None`
    /// when no event is linked (fresh install, or the operator has
    /// unlinked); the feature is dormant, the tile is not rendered, and
    /// the time banner falls back to the pre-feature layout.
    pub(super) portal_indicator: Option<PortalIndicatorState>,
    /// `true` when the refbox was launched with `--serial-port` (real LED
    /// panel connected). Used to gray out controls that only make sense
    /// without a real panel — currently just "Open New Display".
    pub(super) has_led_panel: bool,
    /// The custom site address as committed, which is the one the refbox
    /// actually talks to. The SITE row shows this rather than whatever is
    /// currently typed into the editor, so an address that has not been
    /// applied — or whose APPLY was refused — can never be mistaken for the
    /// address in use.
    pub(super) committed_site_url: &'a str,
    /// Every foul in the engine's entry order, oldest first, with the team it
    /// was called on (`None` for Equal). Read under the same lock as the clock
    /// flags. Used only by the FOULS AND WARNINGS summary page, and empty on
    /// every other page.
    pub(super) fouls_in_order: Vec<(Option<GameColor>, InfractionSnapshot)>,
    /// Every warning of both teams, oldest first, read and used in the same way
    /// as `fouls_in_order`. The team is always `Some`: a warning has no Equal.
    pub(super) warnings_in_order: Vec<(Option<GameColor>, InfractionSnapshot)>,
}
