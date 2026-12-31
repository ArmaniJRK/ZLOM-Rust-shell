//! Mysz i dotyk terminala: raporty SGR 1006 (`ESC[<b;x;yM/m`).
//!
//! Terminale (też Termux na Androidzie) zamieniają dotyk na zdarzenia
//! myszy, gdy aplikacja włączy tryby 1000 (klik), 1002 (przeciąganie)
//! i 1006 (kodowanie SGR, współrzędne bez limitu 223). Stuknięcie =
//! klik lewym przyciskiem, przeciągnięcie palcem = ruch z przyciskiem
//! (button 32), szybkie przesunięcie = swipe rozpoznawany z sekwencji
//! press/drag/release. Pinch-zoom i gesty wielopalcowe obsługuje sam
//! terminal (Termux: pinch zmienia rozmiar czcionki) i nie wysyła ich
//! do aplikacji — tu ich nie udajemy; Ctrl+kółko zgłaszamy jako zoom
//! dla aplikacji, które chcą reagować same.
//!
//! Czysta logika (parsowanie, gesty) bez IO, testowana jednostkowo.

/// Włączenie raportów myszy: klik + przeciąganie + SGR.
pub const MOUSE_ENABLE: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1006h";
/// Wyłączenie raportów myszy (przywraca zaznaczanie terminala).
pub const MOUSE_DISABLE: &str = "\x1b[?1000l\x1b[?1002l\x1b[?1006l";

/// Czy mysz włączona: domyślnie tak, `ZLOM_MOUSE=0|no|off` albo
/// `ZLOM_NO_MOUSE=1` wyłącza (wtedy działa zaznaczanie terminala,
/// w Termuxie też długie przytrzymanie).
pub fn mouse_enabled(zlom_mouse: Option<&str>, zlom_no_mouse: Option<&str>) -> bool {
    if zlom_no_mouse == Some("1") {
        return false;
    }
    !matches!(zlom_mouse, Some("0" | "no" | "off" | "false"))
}

/// Zdarzenie myszy/dotyku. `x`/`y` 1-based jak w protokole.
/// Bity `button`: 0 lewy, 1 środkowy, 2 prawy, +4 Shift, +8 Alt,
/// +16 Ctrl, +32 ruch z przyciskiem (drag), +64 kółko
/// (64 góra, 65 dół, 66 lewo, 67 prawo).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseEvent {
    pub button: u16,
    pub x: usize,
    pub y: usize,
    pub pressed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseKind {
    Left,
    Middle,
    Right,
    Drag,
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
    Other,
}

impl MouseEvent {
    pub fn kind(&self) -> MouseKind {
        if self.button & 64 != 0 {
            return match self.button & 0b11 {
                0 => MouseKind::WheelUp,
                1 => MouseKind::WheelDown,
                2 => MouseKind::WheelLeft,
                _ => MouseKind::WheelRight,
            };
        }
        if self.button & 32 != 0 {
            return MouseKind::Drag;
        }
        match self.button & 0b11 {
            0 => MouseKind::Left,
            1 => MouseKind::Middle,
            2 => MouseKind::Right,
            _ => MouseKind::Other,
        }
    }
    pub fn shift(&self) -> bool {
        self.button & 4 != 0
    }
    #[allow(dead_code)] // API dla przyszłych gestów z Alt
    pub fn alt(&self) -> bool {
        self.button & 8 != 0
    }
    pub fn ctrl(&self) -> bool {
        self.button & 16 != 0
    }
    #[allow(dead_code)] // API pomocnicze
    pub fn is_wheel(&self) -> bool {
        self.button & 64 != 0
    }
}

/// Parsuje raport SGR po ESC: `[<b;x;yM` (press/drag/kółko) albo
/// `[<b;x;ym` (release). Zwraca zdarzenie i zużyte bajty;
/// None = za mało danych albo to nie raport myszy.
pub fn parse_sgr(bytes: &[u8]) -> Option<(MouseEvent, usize)> {
    if !bytes.starts_with(b"[<") {
        return None;
    }
    let mut i = 2;
    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b';') {
        i += 1;
    }
    if i >= bytes.len() {
        return None; // niekompletny, czekaj na resztę
    }
    if bytes[i] != b'M' && bytes[i] != b'm' {
        return None;
    }
    let params = std::str::from_utf8(&bytes[2..i]).ok()?;
    let mut fields = params.split(';');
    let button: u16 = fields.next()?.parse().ok()?;
    let x: usize = fields.next()?.parse().ok()?;
    let y: usize = fields.next()?.parse().ok()?;
    if fields.next().is_some() || x == 0 || y == 0 {
        return None;
    }
    Some((
        MouseEvent {
            button,
            x,
            y,
            pressed: bytes[i] == b'M',
        },
        i + 1,
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwipeDir {
    Up,
    Down,
    Left,
    Right,
}

/// Gest rozpoznany z sekwencji press/drag/release (dotyk w Termuxie
/// przychodzi jako mysz). `Tap.double` = drugie stuknięcie w to samo
/// miejsce w ciągu 400 ms (podwójny klik / double-tap).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    Tap { x: usize, y: usize, double: bool },
    LongPress { x: usize, y: usize },
    Swipe { dir: SwipeDir, dx: isize, dy: isize },
}

/// Rozpoznaje gesty z surowych zdarzeń. Czas podaje wołający
/// (milisekundy monotoniczne), więc logika jest testowalna.
/// Próg swipe: co najmniej 4 komórki w dominującej osi.
#[derive(Debug, Default)]
pub struct GestureTracker {
    start: Option<(usize, usize, u64)>,
    last_tap: Option<(usize, usize, u64)>,
}

impl GestureTracker {
    pub fn new() -> GestureTracker {
        GestureTracker::default()
    }

    /// Karmi tracker zdarzeniem; zwraca gest na release lewego
    /// przycisku (tap/long/swipe), inaczej None. Drag i kółko
    /// obsługuje wołający sam (zaznaczanie, scroll).
    pub fn feed(&mut self, event: MouseEvent, now_ms: u64) -> Option<Gesture> {
        match event.kind() {
            MouseKind::Left if event.pressed => {
                self.start = Some((event.x, event.y, now_ms));
                None
            }
            MouseKind::Left if !event.pressed => {
                let (sx, sy, started) = self.start.take()?;
                let dx = event.x as isize - sx as isize;
                let dy = event.y as isize - sy as isize;
                if dx.abs() >= 4 || dy.abs() >= 4 {
                    let dir = if dx.abs() >= dy.abs() {
                        if dx > 0 {
                            SwipeDir::Right
                        } else {
                            SwipeDir::Left
                        }
                    } else if dy > 0 {
                        SwipeDir::Down
                    } else {
                        SwipeDir::Up
                    };
                    self.last_tap = None;
                    return Some(Gesture::Swipe { dir, dx, dy });
                }
                if now_ms.saturating_sub(started) >= 500 {
                    self.last_tap = None;
                    return Some(Gesture::LongPress { x: sx, y: sy });
                }
                let double = matches!(
                    self.last_tap,
                    Some((lx, ly, lt))
                        if lx.abs_diff(sx) <= 2 && ly == sy && now_ms.saturating_sub(lt) <= 400
                );
                self.last_tap = if double { None } else { Some((sx, sy, now_ms)) };
                Some(Gesture::Tap {
                    x: sx,
                    y: sy,
                    double,
                })
            }
            _ => None,
        }
    }
}

/// Sekwencja OSC 52 kopiująca tekst do schowka terminala
/// (Termux obsługuje; zaznaczenie myszą/dotykiem trafia do schowka
/// Androida). Własny base64, zero zależności.
pub fn osc52_copy(text: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = text.as_bytes();
    let mut out = String::from("\x1b]52;c;");
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0] as u32,
            *chunk.get(1).unwrap_or(&0) as u32,
            *chunk.get(2).unwrap_or(&0) as u32,
        ];
        let n = (b[0] << 16) | (b[1] << 8) | b[2];
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out.push('\x07');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(button: u16, x: usize, y: usize, pressed: bool) -> MouseEvent {
        MouseEvent {
            button,
            x,
            y,
            pressed,
        }
    }

    #[test]
    fn parse_sgr_reports() {
        assert_eq!(parse_sgr(b"[<0;10;5M"), Some((ev(0, 10, 5, true), 9)));
        assert_eq!(parse_sgr(b"[<0;10;5m"), Some((ev(0, 10, 5, false), 9)));
        assert_eq!(
            parse_sgr(b"[<64;1;1M").unwrap().0.kind(),
            MouseKind::WheelUp
        );
        assert_eq!(
            parse_sgr(b"[<65;1;1M").unwrap().0.kind(),
            MouseKind::WheelDown
        );
        assert_eq!(parse_sgr(b"[<32;3;2M").unwrap().0.kind(), MouseKind::Drag);
        assert_eq!(parse_sgr(b"[<2;3;2M").unwrap().0.kind(), MouseKind::Right);
        assert!(parse_sgr(b"[<16;3;2M").unwrap().0.ctrl());
        assert!(parse_sgr(b"[<4;3;2M").unwrap().0.shift());
        // Niekompletne i obce sekwencje.
        assert_eq!(parse_sgr(b"[<0;10"), None);
        assert_eq!(parse_sgr(b"[A"), None);
        assert_eq!(parse_sgr(b"[<0;0;5M"), None);
        assert_eq!(parse_sgr(b"[<0;1;2;3M"), None);
    }

    #[test]
    fn gestures_tap_double_swipe_long() {
        let mut g = GestureTracker::new();
        assert_eq!(g.feed(ev(0, 5, 2, true), 0), None);
        assert_eq!(
            g.feed(ev(0, 5, 2, false), 80),
            Some(Gesture::Tap {
                x: 5,
                y: 2,
                double: false
            })
        );
        g.feed(ev(0, 6, 2, true), 200);
        assert_eq!(
            g.feed(ev(0, 6, 2, false), 260),
            Some(Gesture::Tap {
                x: 6,
                y: 2,
                double: true
            })
        );
        // Swipe w górę (palec w górę = dy ujemne).
        g.feed(ev(0, 10, 20, true), 1000);
        g.feed(ev(32, 10, 15, true), 1050);
        assert_eq!(
            g.feed(ev(0, 10, 12, false), 1100),
            Some(Gesture::Swipe {
                dir: SwipeDir::Up,
                dx: 0,
                dy: -8
            })
        );
        // Długie przytrzymanie bez ruchu.
        g.feed(ev(0, 3, 3, true), 2000);
        assert_eq!(
            g.feed(ev(0, 3, 3, false), 2700),
            Some(Gesture::LongPress { x: 3, y: 3 })
        );
        // Kółko i prawy przycisk nie są gestami.
        assert_eq!(g.feed(ev(64, 1, 1, true), 3000), None);
        assert_eq!(g.feed(ev(2, 1, 1, true), 3000), None);
    }

    #[test]
    fn osc52_and_enabled() {
        assert_eq!(osc52_copy("witaj"), "\x1b]52;c;d2l0YWo=\x07");
        assert!(mouse_enabled(None, None));
        assert!(!mouse_enabled(Some("0"), None));
        assert!(!mouse_enabled(None, Some("1")));
        assert!(mouse_enabled(Some("1"), None));
    }
}
