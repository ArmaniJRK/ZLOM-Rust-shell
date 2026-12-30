//! Motywy kolorów terminala, w tym Atom One Dark.
//!
//! `ZLOM_THEME=atom` (albo `theme = "atom"` w config.rdza) włącza
//! paletę Atom One Dark w prompcie, podświetlaniu składni, duchu
//! podpowiedzi, pasku statusu mux i zakładkach TUI.
//!
//! Głębia koloru: truecolor, gdy `COLORTERM=truecolor|24bit`;
//! w przeciwnym razie przybliżenie do palety 256 kolorów (xterm),
//! gdy `TERM` zawiera `256color`/`xterm`/`screen`/`tmux`/`linux`.
//! `NO_COLOR` albo `ZLOM_NO_COLOR` (sama obecność) wyłącza kolory
//! całkowicie, także dla motywu atom.

/// Głębia koloru obsługiwana przez terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    None,
    Ansi256,
    TrueColor,
}

/// Wykrywa głębię koloru ze zmiennych środowiska powłoki.
/// `no_color`/`zlom_no_color`: obecność zmiennej wyłącza kolory.
pub fn color_mode(
    colorterm: Option<&str>,
    term: Option<&str>,
    no_color: Option<&str>,
    zlom_no_color: Option<&str>,
) -> ColorMode {
    if no_color.is_some() || zlom_no_color.is_some() {
        return ColorMode::None;
    }
    match colorterm.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("truecolor") | Some("24bit") => return ColorMode::TrueColor,
        _ => {}
    }
    match term {
        Some(term) => {
            let term = term.to_ascii_lowercase();
            if term == "dumb" || term.is_empty() {
                ColorMode::None
            } else {
                // 256 kolorów to bezpieczny fallback dla xterm/screen/
                // tmux/linux i terminali Termuxa; starsze dostaną
                // najbliższe przybliżenie z palety xterm.
                ColorMode::Ansi256
            }
        }
        None => ColorMode::Ansi256,
    }
}

/// Głębia koloru z bieżącego środowiska procesu (mux/TUI).
pub fn env_color_mode() -> ColorMode {
    color_mode(
        std::env::var("COLORTERM").ok().as_deref(),
        std::env::var("TERM").ok().as_deref(),
        std::env::var("NO_COLOR").ok().as_deref(),
        std::env::var("ZLOM_NO_COLOR").ok().as_deref(),
    )
}

/// Czy motyw atom jest włączony w środowisku procesu.
pub fn env_atom() -> bool {
    matches!(
        std::env::var("ZLOM_THEME")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "atom" | "one-dark" | "onedark"
    ) && env_color_mode() != ColorMode::None
}

/// Paleta Atom One Dark (RGB).
#[allow(dead_code)]
pub mod atom {
    pub const BG: (u8, u8, u8) = (0x28, 0x2c, 0x34);
    pub const BG_LIGHT: (u8, u8, u8) = (0x2c, 0x31, 0x3a);
    pub const FG: (u8, u8, u8) = (0xab, 0xb2, 0xbf);
    pub const COMMENT: (u8, u8, u8) = (0x5c, 0x63, 0x70);
    pub const RED: (u8, u8, u8) = (0xe0, 0x6c, 0x75);
    pub const GREEN: (u8, u8, u8) = (0x98, 0xc3, 0x79);
    pub const YELLOW: (u8, u8, u8) = (0xe5, 0xc0, 0x7b);
    pub const ORANGE: (u8, u8, u8) = (0xd1, 0x9a, 0x66);
    pub const BLUE: (u8, u8, u8) = (0x61, 0xaf, 0xef);
    pub const PURPLE: (u8, u8, u8) = (0xc6, 0x78, 0xdd);
    pub const CYAN: (u8, u8, u8) = (0x56, 0xb6, 0xc2);
    pub const SELECTION: (u8, u8, u8) = (0x3e, 0x44, 0x51);
}

pub const RESET: &str = "\x1b[0m";

/// Przybliża RGB do indeksu palety 256 kolorów xterm (kostka 6x6x6
/// albo skala szarości, wybieramy bliższą w przestrzeni RGB).
pub fn rgb_to_256(r: u8, g: u8, u8_b: u8) -> u8 {
    fn cube_component(v: u8) -> (u8, i32) {
        // Poziomy kostki xterm: 0, 95, 135, 175, 215, 255.
        const LEVELS: [i32; 6] = [0, 95, 135, 175, 215, 255];
        let mut best = 0u8;
        let mut best_err = i32::MAX;
        for (i, level) in LEVELS.iter().enumerate() {
            let err = (v as i32 - level).abs();
            if err < best_err {
                best_err = err;
                best = i as u8;
            }
        }
        (best, LEVELS[best as usize])
    }
    let (ri, rv) = cube_component(r);
    let (gi, gv) = cube_component(g);
    let (bi, bv) = cube_component(u8_b);
    let cube = 16 + 36 * ri + 6 * gi + bi;
    let cube_err = (r as i32 - rv).pow(2) + (g as i32 - gv).pow(2) + (u8_b as i32 - bv).pow(2);
    // Skala szarości 232..=255: 8 + 10*i.
    let gray_avg = (r as i32 + g as i32 + u8_b as i32) / 3;
    let gray_i = ((gray_avg - 8).max(0) / 10).min(23);
    let gray_v = 8 + 10 * gray_i;
    let gray_err =
        (r as i32 - gray_v).pow(2) + (g as i32 - gray_v).pow(2) + (u8_b as i32 - gray_v).pow(2);
    if gray_err < cube_err {
        232 + gray_i as u8
    } else {
        cube
    }
}

/// Sekwencja SGR koloru pierwszego planu dla trybu; pusty string
/// przy ColorMode::None. `extra` dokleja atrybuty, np. "1" bold,
/// "3" italic, "4" underline (łączone średnikiem).
pub fn fg(mode: ColorMode, rgb: (u8, u8, u8), extra: &str) -> String {
    let color = match mode {
        ColorMode::None => return String::new(),
        ColorMode::TrueColor => format!("38;2;{};{};{}", rgb.0, rgb.1, rgb.2),
        ColorMode::Ansi256 => format!("38;5;{}", rgb_to_256(rgb.0, rgb.1, rgb.2)),
    };
    if extra.is_empty() {
        format!("\x1b[{color}m")
    } else {
        format!("\x1b[{extra};{color}m")
    }
}

/// Sekwencja SGR koloru tła.
pub fn bg(mode: ColorMode, rgb: (u8, u8, u8)) -> String {
    match mode {
        ColorMode::None => String::new(),
        ColorMode::TrueColor => format!("\x1b[48;2;{};{};{}m", rgb.0, rgb.1, rgb.2),
        ColorMode::Ansi256 => format!("\x1b[48;5;{}m", rgb_to_256(rgb.0, rgb.1, rgb.2)),
    }
}

/// Owija tekst kolorem atom (fg + opcjonalne atrybuty), z resetem.
pub fn paint(mode: ColorMode, rgb: (u8, u8, u8), extra: &str, text: &str) -> String {
    if mode == ColorMode::None {
        return text.to_string();
    }
    format!("{}{text}{RESET}", fg(mode, rgb, extra))
}

/// Styl paska statusu mux w motywie atom: jasny tekst na tle
/// One Dark; bez atomu odwrócone wideo jak dotąd.
pub fn mux_status_style(atom_theme: bool, mode: ColorMode) -> (String, String) {
    if atom_theme && mode != ColorMode::None {
        (
            format!("{}{}", bg(mode, atom::BG_LIGHT), fg(mode, atom::FG, "")),
            RESET.to_string(),
        )
    } else {
        ("\x1b[7m".to_string(), RESET.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_mode_detection() {
        assert_eq!(
            color_mode(Some("truecolor"), Some("xterm"), None, None),
            ColorMode::TrueColor
        );
        assert_eq!(
            color_mode(Some("24bit"), None, None, None),
            ColorMode::TrueColor
        );
        assert_eq!(
            color_mode(None, Some("xterm-256color"), None, None),
            ColorMode::Ansi256
        );
        assert_eq!(
            color_mode(None, Some("screen"), None, None),
            ColorMode::Ansi256
        );
        assert_eq!(color_mode(None, Some("dumb"), None, None), ColorMode::None);
        // NO_COLOR wygrywa nawet z truecolor.
        assert_eq!(
            color_mode(Some("truecolor"), Some("xterm"), Some(""), None),
            ColorMode::None
        );
        assert_eq!(
            color_mode(Some("truecolor"), Some("xterm"), None, Some("1")),
            ColorMode::None
        );
    }

    #[test]
    fn rgb_to_256_known_colors() {
        assert_eq!(rgb_to_256(0, 0, 0), 16);
        assert_eq!(rgb_to_256(255, 255, 255), 231);
        assert_eq!(rgb_to_256(255, 0, 0), 196);
        assert_eq!(rgb_to_256(0, 255, 0), 46);
        assert_eq!(rgb_to_256(0, 0, 255), 21);
        // One Dark tło ląduje w ciemnej szarości/kostce, nie jasnej.
        assert!(rgb_to_256(atom::BG.0, atom::BG.1, atom::BG.2) >= 232);
        let green = rgb_to_256(atom::GREEN.0, atom::GREEN.1, atom::GREEN.2);
        assert!((16..=231).contains(&green));
    }

    #[test]
    fn fg_bg_sequences() {
        assert_eq!(fg(ColorMode::None, atom::RED, "1"), "");
        assert_eq!(
            fg(ColorMode::TrueColor, atom::RED, ""),
            "\x1b[38;2;224;108;117m"
        );
        assert_eq!(
            fg(ColorMode::TrueColor, atom::PURPLE, "1"),
            "\x1b[1;38;2;198;120;221m"
        );
        assert!(fg(ColorMode::Ansi256, atom::BLUE, "").starts_with("\x1b[38;5;"));
        assert_eq!(bg(ColorMode::TrueColor, atom::BG), "\x1b[48;2;40;44;52m");
        assert_eq!(paint(ColorMode::None, atom::RED, "", "x"), "x");
        assert_eq!(
            paint(ColorMode::TrueColor, atom::GREEN, "", "ok"),
            "\x1b[38;2;152;195;121mok\x1b[0m"
        );
    }

    #[test]
    fn mux_status_atom_vs_plain() {
        let (open, close) = mux_status_style(true, ColorMode::TrueColor);
        assert!(open.contains("48;2;44;49;58"), "{open:?}");
        assert!(open.contains("38;2;171;178;191"), "{open:?}");
        assert_eq!(close, RESET);
        let (open, _) = mux_status_style(false, ColorMode::TrueColor);
        assert_eq!(open, "\x1b[7m");
        let (open, _) = mux_status_style(true, ColorMode::None);
        assert_eq!(open, "\x1b[7m");
    }
}
