use super::{DisplayMode, black, display_mode, gray, white};
use iced::{
    Background, Theme,
    widget::text_input::{self, Status, Style},
};

/// The address box on the SITE URL page. iced's own style is pure white in every display mode,
/// which glares on the Dark page, so Dark uses its palette's softer white instead. The example
/// address is darker there too, or it would fade into that softer white.
pub fn site_url_input(theme: &Theme, status: Status) -> Style {
    let style = text_input::default(theme, status);
    if display_mode() != DisplayMode::Dark {
        return style;
    }
    Style {
        background: Background::Color(white()),
        value: black(),
        placeholder: gray(),
        ..style
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::theme::{DISPLAY_MODE_TEST_LOCK, set_display_mode};

    const STATUSES: [Status; 3] = [Status::Active, Status::Hovered, Status::Focused];

    #[test]
    fn site_url_input_is_soft_white_with_black_text_in_dark() {
        let _guard = DISPLAY_MODE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let theme = Theme::default();
        set_display_mode(DisplayMode::Dark);
        for status in STATUSES {
            let style = site_url_input(&theme, status);
            assert_eq!(style.background, Background::Color(white()));
            assert_eq!(style.value, black());
            assert_eq!(style.placeholder, gray());
            // The outline still shows hovering and typing the way iced draws it.
            assert_eq!(style.border, text_input::default(&theme, status).border);
        }
        set_display_mode(DisplayMode::Light);
    }

    #[test]
    fn site_url_input_is_iced_default_in_light_and_high_contrast() {
        let _guard = DISPLAY_MODE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let theme = Theme::default();
        for mode in [DisplayMode::HighContrast, DisplayMode::Light] {
            set_display_mode(mode);
            for status in STATUSES {
                // `Style` has no equality of its own; its debug text covers every field.
                assert_eq!(
                    format!("{:?}", site_url_input(&theme, status)),
                    format!("{:?}", text_input::default(&theme, status))
                );
            }
        }
    }
}
