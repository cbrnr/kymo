//! Rubber banding at the recording's edges, as macOS scrolls: scrolling with the fingers on
//! a trackpad past the start or end of the recording, or the first or last row, draws the
//! traces beyond it, ever harder to pull further, and they spring back once the fingers
//! lift; scrolling that coasts on after them (momentum) bounces off the edge. A mouse wheel
//! stops at the edges.
//!
//! An [`Elastic`] follows one direction (time or rows). Its offset is a fraction of the
//! trace area's width or height, positive beyond the start or the first row (see
//! [`ViewState::overscroll`](crate::view::ViewState::overscroll)); the view itself stays
//! within the recording.

/// How hard a pull gets: pulling by `x` (a fraction of the area) draws
/// `LIMIT · (1 − 1 / (x · RESISTANCE / LIMIT + 1))` of it beyond the edge, as on macOS
/// but never farther than [`LIMIT`].
pub const RESISTANCE: f64 = 0.45;

/// The farthest a pull draws the traces beyond the edge, as a fraction of the area, which
/// it approaches but never reaches.
pub const LIMIT: f64 = 0.12;

/// How fast the traces spring back and bounce, per second: they are back to a hundredth
/// after about 6.6 / `RATE` seconds, without overshooting the edge.
pub const RATE: f64 = 20.0;

/// The farthest a bounce goes beyond the edge, as a fraction of the area.
pub const MAX_BOUNCE: f64 = 0.04;

/// The offset below which a spring has come to rest.
const REST: f64 = 1e-4;

/// Where a pull, `x` beyond the edge, is drawn.
pub fn resisted(x: f64) -> f64 {
    let a = x.abs();
    x.signum() * LIMIT * (1.0 - 1.0 / (a * RESISTANCE / LIMIT + 1.0))
}

/// The pull that is drawn at `offset` beyond the edge (the inverse of [`resisted`]).
pub fn unresisted(offset: f64) -> f64 {
    let a = (offset.abs() / LIMIT).min(1.0 - 1e-9);
    offset.signum() * (1.0 / (1.0 - a) - 1.0) * LIMIT / RESISTANCE
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    /// At the edge or within the recording.
    Rest,
    /// Pulled beyond the edge by the fingers.
    Held,
    /// Moving back to the edge, from `from` at `since` with `velocity` (fractions per
    /// second), critically damped.
    Spring {
        from: f64,
        velocity: f64,
        since: f64,
    },
}

/// Rubber banding in one direction: how far beyond the edge the traces are drawn.
#[derive(Clone, Copy, Debug)]
pub struct Elastic {
    /// How far the fingers pulled beyond the edge while [`State::Held`].
    pull: f64,
    offset: f64,
    state: State,
    /// Whether scrolling that coasts on is let through: not after a bounce or a pull
    /// let go of, until the fingers scroll again.
    coasting: bool,
}

impl Default for Elastic {
    fn default() -> Elastic {
        Elastic::new()
    }
}

impl Elastic {
    pub fn new() -> Elastic {
        Elastic {
            pull: 0.0,
            offset: 0.0,
            state: State::Rest,
            coasting: true,
        }
    }

    /// How far beyond the edge the traces are drawn, as a fraction of the area; 0 at rest.
    pub fn offset(&self) -> f64 {
        self.offset
    }

    /// Whether the traces are at the edge or within the recording, not pulled or moving.
    pub fn at_rest(&self) -> bool {
        self.state == State::Rest
    }

    /// A move of the fingers by `delta` (a fraction of the area, positive towards the
    /// start) at time `now` (seconds). A pull beyond the edge takes it, or what of it
    /// doesn't bring the traces back to the edge; returns the rest, for the view to move
    /// by. Grabs traces that are springing back where they are.
    pub fn drag(&mut self, delta: f64, now: f64) -> f64 {
        self.coasting = true;
        if let State::Spring { .. } = self.state {
            self.advance(now);
            if self.state != State::Rest {
                self.pull = unresisted(self.offset);
                self.state = State::Held;
            }
        }
        if self.state != State::Held {
            return delta;
        }
        let pull = self.pull + delta;
        if pull == 0.0 || pull.signum() != self.pull.signum() {
            self.stop();
            return pull;
        }
        self.pull = pull;
        self.offset = resisted(pull);
        0.0
    }

    /// What the recording's edge stopped of a move by the fingers, `excess` (a fraction of
    /// the area, positive beyond the start): pulled beyond the edge by it.
    pub fn stopped(&mut self, excess: f64) {
        if excess == 0.0 {
            return;
        }
        if self.state != State::Held {
            self.pull = 0.0;
        }
        self.pull += excess;
        self.offset = resisted(self.pull);
        self.state = State::Held;
    }

    /// The fingers lifted at `now`: a pull springs back to the edge, and what coasts on
    /// after it is dropped.
    pub fn release(&mut self, now: f64) {
        if self.state == State::Held {
            self.state = State::Spring {
                from: self.offset,
                velocity: 0.0,
                since: now,
            };
            self.pull = 0.0;
            self.coasting = false;
        }
    }

    /// Whether scrolling that coasts on after the fingers lifted moves the view: not while
    /// pulled or springing back, nor after a bounce until the fingers scroll again.
    pub fn coasts(&self) -> bool {
        self.coasting && self.state == State::Rest
    }

    /// Scrolling coasting on at `velocity` (fractions of the area per second, positive
    /// towards the start) reached the edge at `now`: it bounces off, going beyond the edge
    /// the farther the faster it was, up to [`MAX_BOUNCE`].
    pub fn bounce(&mut self, velocity: f64, now: f64) {
        if self.state != State::Rest || velocity == 0.0 {
            return;
        }
        // A spring from the edge at velocity v peaks at v / (RATE · e).
        let fastest = MAX_BOUNCE * RATE * std::f64::consts::E;
        self.state = State::Spring {
            from: 0.0,
            velocity: velocity.clamp(-fastest, fastest),
            since: now,
        };
        self.coasting = false;
    }

    /// Moves a spring on to `now`. Returns whether it is still moving.
    pub fn advance(&mut self, now: f64) -> bool {
        let State::Spring {
            from,
            velocity,
            since,
        } = self.state
        else {
            return false;
        };
        let t = (now - since).max(0.0);
        let x = (from + (velocity + RATE * from) * t) * (-RATE * t).exp();
        // At rest once past its peak and close enough to the edge.
        let past_peak = from != 0.0 || t * RATE >= 1.0;
        if past_peak && x.abs() < REST {
            self.stop();
            return false;
        }
        self.offset = x;
        true
    }

    /// Back at the edge at once.
    fn stop(&mut self) {
        self.pull = 0.0;
        self.offset = 0.0;
        self.state = State::Rest;
    }
}
