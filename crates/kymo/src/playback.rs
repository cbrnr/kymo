//! Playback: the window moving through the recording by itself, evenly and by whole pixels.

/// The most seconds a single frame counts for, so that a stall or a hidden window doesn't
/// make the traces rush.
pub const LONGEST_FRAME: f64 = 0.1;

/// The share of the time not played yet that each frame plays. Frames start a little early
/// or late, and now and then one waits for another refresh of the display; moving by the
/// time since the last frame would make the traces jump then.
const SHARE: f64 = 0.1;

/// Where in a pixel the window starts while playing, in pixels: not at an edge or a middle,
/// where the times that lines are often drawn at would round now up, now down.
const PHASE: f64 = 0.0137;

/// How fast the recording plays, in seconds of recording per second, as Go → Playback Speed
/// offers it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Speed {
    #[default]
    X1,
    X2,
    X5,
    X10,
    X20,
    X50,
}

impl Speed {
    pub const ALL: [Speed; 6] = [
        Speed::X1,
        Speed::X2,
        Speed::X5,
        Speed::X10,
        Speed::X20,
        Speed::X50,
    ];

    /// Seconds of recording per second.
    pub fn factor(self) -> u32 {
        match self {
            Speed::X1 => 1,
            Speed::X2 => 2,
            Speed::X5 => 5,
            Speed::X10 => 10,
            Speed::X20 => 20,
            Speed::X50 => 50,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Speed::X1 => "1×",
            Speed::X2 => "2×",
            Speed::X5 => "5×",
            Speed::X10 => "10×",
            Speed::X20 => "20×",
            Speed::X50 => "50×",
        }
    }

    /// The speed offered with the [`factor`](Self::factor) in `text`.
    pub fn parse(text: &str) -> Option<Speed> {
        let factor: u32 = text.trim().parse().ok()?;
        Speed::ALL.into_iter().find(|s| s.factor() == factor)
    }
}

/// Whether the recording plays, and what it has yet to play.
#[derive(Clone, Copy, Debug, Default)]
pub struct Playback {
    playing: bool,
    /// When the last frame was; none while held.
    last: Option<f64>,
    /// Seconds passed that haven't been played yet.
    owed: f64,
    /// Seconds of recording played that don't make a whole pixel yet.
    rest: f64,
}

impl Playback {
    pub fn playing(&self) -> bool {
        self.playing
    }

    pub fn play(&mut self) {
        self.playing = true;
    }

    pub fn pause(&mut self) {
        *self = Playback::default();
    }

    /// Where the window starts in the frame at time `now`, if it moves on from `start`, at
    /// `pixel` seconds of recording per pixel and `speed` per second. It stays while paused
    /// or `held`, and at the first frame after.
    ///
    /// The window moves by whole pixels, so that each frame shows the same picture, moved:
    /// between pixels, thin lines would change color from frame to frame, and what is drawn
    /// on whole pixels would jitter against the traces.
    pub fn advance(
        &mut self,
        now: f64,
        speed: f64,
        held: bool,
        start: f64,
        pixel: f64,
    ) -> Option<f64> {
        if !self.playing || held {
            self.last = None;
            self.owed = 0.0;
            return None;
        }
        let last = self.last.replace(now)?;
        self.owed += (now - last).clamp(0.0, LONGEST_FRAME);
        let played = self.owed * SHARE;
        self.owed -= played;
        let exact = start + self.rest + played * speed;
        let next = ((exact / pixel - PHASE).floor() + PHASE) * pixel;
        let moves = next > start;
        self.rest = exact - if moves { next } else { start };
        moves.then_some(next)
    }
}
