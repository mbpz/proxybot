//! Semantic theme tokens and geometry constants for the production shell.

use rune::{Color, TextStyle, oklch, oklch_mapped, tok};

/// Appearance mode for the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
}

impl ThemeMode {
    pub fn toggled(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }

    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "浅色",
            Self::Dark => "深色",
        }
    }
}

/// Resolved semantic tokens used by every component. Only this module owns raw colors.
#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    pub base: tok::Theme,
    pub accent: Color,
    pub accent_text: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    pub danger_soft: Color,
    pub muted_fill: Color,
    pub overlay_scrim: Color,
    pub radius_sm: f32,
    pub radius_md: f32,
    pub radius_lg: f32,
    pub gap_xs: f32,
    pub gap_sm: f32,
    pub gap_md: f32,
    pub gap_lg: f32,
    pub font_title: TextStyle,
    pub font_heading: TextStyle,
    pub font_body: TextStyle,
    pub font_label: TextStyle,
    pub font_caption: TextStyle,
    pub font_mono: TextStyle,
}

impl Tokens {
    pub fn for_mode(mode: ThemeMode) -> Self {
        let dark = mode.is_dark();
        let base = tok::theme(dark);
        let accent = if dark {
            oklch(0.72, 0.14, 250.0)
        } else {
            oklch(0.55, 0.17, 255.0)
        };
        let accent_text = if dark {
            oklch(0.18, 0.02, 255.0)
        } else {
            oklch(0.985, 0.0, 0.0)
        };
        let success = if dark {
            oklch(0.72, 0.14, 150.0)
        } else {
            oklch(0.50, 0.15, 150.0)
        };
        let warning = if dark {
            oklch(0.80, 0.14, 80.0)
        } else {
            oklch(0.58, 0.15, 70.0)
        };
        let danger = if dark {
            oklch(0.72, 0.17, 25.0)
        } else {
            oklch(0.53, 0.20, 25.0)
        };
        let danger_soft = if dark {
            oklch(0.26, 0.07, 25.0)
        } else {
            oklch(0.95, 0.04, 25.0)
        };
        let muted_fill = if dark {
            oklch_mapped(0.28, 0.006, 265.0)
        } else {
            oklch_mapped(0.93, 0.005, 265.0)
        };
        let overlay_scrim = if dark {
            oklch_mapped(0.02, 0.0, 0.0).with_alpha(0.62)
        } else {
            oklch_mapped(0.1, 0.0, 0.0).with_alpha(0.32)
        };
        Self {
            base,
            accent,
            accent_text,
            success,
            warning,
            danger,
            danger_soft,
            muted_fill,
            overlay_scrim,
            radius_sm: 6.0,
            radius_md: 8.0,
            radius_lg: 12.0,
            gap_xs: 4.0,
            gap_sm: 8.0,
            gap_md: 12.0,
            gap_lg: 16.0,
            font_title: TextStyle::new(20.0, 700.0),
            font_heading: TextStyle::new(15.0, 600.0),
            font_body: TextStyle::new(13.0, 400.0),
            font_label: TextStyle::new(12.0, 500.0),
            font_caption: TextStyle::new(11.5, 400.0),
            font_mono: TextStyle::new(11.5, 500.0).mono(),
        }
    }
}

/// Helper extension for alpha compositing without exposing raw color helpers to components.
trait ColorAlpha {
    fn with_alpha(self, alpha: f32) -> Color;
}

impl ColorAlpha for Color {
    fn with_alpha(self, alpha: f32) -> Color {
        self.alpha(alpha)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_and_dark_tokens_are_distinct_and_stable() {
        let light = Tokens::for_mode(ThemeMode::Light);
        let dark = Tokens::for_mode(ThemeMode::Dark);
        assert_eq!(ThemeMode::Light.toggled(), ThemeMode::Dark);
        assert_ne!(light.base.bg.hex(), dark.base.bg.hex());
        assert_ne!(light.accent.hex(), dark.accent.hex());
        assert_eq!(light.radius_md, 8.0);
    }
}
