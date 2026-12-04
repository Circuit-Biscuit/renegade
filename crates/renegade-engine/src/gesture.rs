//! Mouse gestures (D174, docs/specs/experience.md): a stroke drawn with the right button held,
//! read as moves up, down, left and right. The engine watches the real mouse; this is the part
//! with no engine in it, the reading of the stroke and what the engine is told.

/// The most moves a gesture has; a longer stroke keeps its first ones.
pub const MAX_MOVES: usize = 8;

/// What the engine needs to watch for gestures (Settings › Gestures).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GestureSetup {
    pub on: bool,
    /// A faint line follows the stroke.
    pub trail: bool,
    /// Alt + the left button draws as well.
    pub alt_left: bool,
    /// Hold right and click left: Back; hold left and click right: Forward.
    pub rocker: bool,
    /// The wheel turned with the right button held switches tabs.
    pub wheel: bool,
    /// How far (DIP) the pointer goes in one direction before that counts as a move.
    pub distance: u32,
    /// Each gesture's moves ("UD") and the name of its action, shown near the pointer.
    pub names: Vec<(String, String)>,
}

/// What the user did, as the engine reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gesture {
    /// A stroke of `moves` ("U", "D", "L", "R"), begun at `at` (CSS pixels in the page).
    Stroke {
        moves: String,
        at: (i32, i32),
    },
    RockerBack,
    RockerForward,
    /// The wheel with the right button held: towards the user (`down`) or away.
    Wheel {
        down: bool,
    },
}

/// A stroke as it is drawn: each point the pointer reaches is added, in pixels.
#[derive(Clone, Debug)]
pub struct Stroke {
    anchor: (i32, i32),
    moves: String,
}

impl Stroke {
    pub fn new(at: (i32, i32)) -> Self {
        Self {
            anchor: at,
            moves: String::new(),
        }
    }

    pub fn moves(&self) -> &str {
        &self.moves
    }

    /// The pointer is at `at`. Once it is `distance` from where the last move ended, mostly
    /// along one axis, that is a move (the same direction twice is one move). A diagonal is
    /// no move: the stroke starts again from there. True when a move was added.
    pub fn add(&mut self, at: (i32, i32), distance: i32) -> bool {
        let (dx, dy) = (at.0 - self.anchor.0, at.1 - self.anchor.1);
        let (major, minor) = (dx.abs().max(dy.abs()), dx.abs().min(dy.abs()));
        if major < distance.max(1) {
            return false;
        }
        self.anchor = at;
        // Within about 37° of an axis, so a shaky hand still counts; nearer 45° says nothing.
        if minor * 4 > major * 3 {
            return false;
        }
        let direction = match (dx.abs() >= dy.abs(), dx > 0, dy > 0) {
            (true, true, _) => 'R',
            (true, false, _) => 'L',
            (false, _, true) => 'D',
            (false, _, false) => 'U',
        };
        if self.moves.ends_with(direction) || self.moves.len() >= MAX_MOVES {
            return false;
        }
        self.moves.push(direction);
        true
    }
}

/// The moves of a stroke through `points`.
pub fn recognise(points: &[(i32, i32)], distance: i32) -> String {
    let Some(&first) = points.first() else {
        return String::new();
    };
    let mut stroke = Stroke::new(first);
    for &point in points {
        stroke.add(point, distance);
    }
    stroke.moves
}

/// Moves a gesture can be: 1 to [`MAX_MOVES`] of U, D, L, R, never the same twice in a row.
pub fn valid(moves: &str) -> bool {
    let bytes = moves.as_bytes();
    (1..=MAX_MOVES).contains(&bytes.len())
        && bytes.iter().all(|b| b"UDLR".contains(b))
        && bytes.windows(2).all(|w| w[0] != w[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Points every 3 pixels from `from` to `to`, a hand's pace.
    fn line(from: (i32, i32), to: (i32, i32)) -> Vec<(i32, i32)> {
        let steps = ((to.0 - from.0).abs().max((to.1 - from.1).abs()) / 3).max(1);
        (0..=steps)
            .map(|i| {
                (
                    from.0 + (to.0 - from.0) * i / steps,
                    from.1 + (to.1 - from.1) * i / steps,
                )
            })
            .collect()
    }

    fn path(corners: &[(i32, i32)]) -> Vec<(i32, i32)> {
        corners.windows(2).flat_map(|w| line(w[0], w[1])).collect()
    }

    #[test]
    fn straight_strokes_and_corners_read_as_their_moves() {
        assert_eq!(recognise(&path(&[(100, 100), (20, 100)]), 30), "L");
        assert_eq!(recognise(&path(&[(100, 100), (200, 100)]), 30), "R");
        assert_eq!(recognise(&path(&[(100, 100), (100, 10)]), 30), "U");
        assert_eq!(
            recognise(&path(&[(100, 100), (100, 10), (100, 120)]), 30),
            "UD"
        );
        assert_eq!(
            recognise(&path(&[(100, 100), (100, 200), (200, 200)]), 30),
            "DR"
        );
        assert_eq!(
            recognise(&path(&[(100, 100), (10, 100), (10, 0), (100, 0)]), 30),
            "LUR"
        );
    }

    #[test]
    fn short_strokes_and_diagonals_are_no_moves() {
        // A right-click that moved a little: nothing, so the menu opens.
        assert_eq!(recognise(&path(&[(100, 100), (120, 104)]), 30), "");
        assert_eq!(recognise(&[], 30), "");
        assert_eq!(recognise(&path(&[(0, 0), (200, 200)]), 30), "");
        // The same line counts at a shorter distance (a higher sensitivity).
        assert_eq!(recognise(&path(&[(100, 100), (120, 104)]), 16), "R");
    }

    #[test]
    fn a_shaky_hand_still_draws_one_move() {
        // Right, wobbling up and down by 8 pixels.
        let shaky: Vec<(i32, i32)> = (0..80)
            .map(|i| (i * 3, 100 + if i % 4 < 2 { 8 } else { -8 }))
            .collect();
        assert_eq!(recognise(&shaky, 30), "R");
        // A slow drift sideways over a long stroke stays one move.
        let drift: Vec<(i32, i32)> = (0..100).map(|i| (100 + i / 4, 300 - i * 3)).collect();
        assert_eq!(recognise(&drift, 30), "U");
    }

    #[test]
    fn a_long_zigzag_keeps_its_first_moves() {
        let corners: Vec<(i32, i32)> = (0..12).map(|i| (i % 2 * 100, 0)).collect();
        assert_eq!(recognise(&path(&corners), 30), "RLRLRLRL");
    }

    #[test]
    fn moves_are_checked() {
        assert!(valid("L"));
        assert!(valid("UDLR"));
        assert!(!valid(""));
        assert!(!valid("UU"));
        assert!(!valid("UX"));
        assert!(!valid("u"));
        assert!(!valid("UDUDUDUDU"));
    }
}
