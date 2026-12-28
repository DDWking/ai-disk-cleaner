//! Sovereign Floating AI Entity ("大扫货悬浮灵核") physics, absorption & mood engine (v14).
//! The Floating AI Spirit Orb is BOTH your autonomous living companion AND your living
//! pending-cleanup vault: every approved card + ring sector is physically sucked into the orb,
//! swelling its core with elastic gulp bounce and adding glowing motes to its orbiting accretion ring.
use std::collections::VecDeque;
use std::time::Instant as Clock;

const TRAIL_LEN: usize = 20;
pub const ABSORB_ANIM_SECS: f32 = 0.50;
pub const SPIT_ANIM_SECS: f32 = 0.42;
pub const THINK_ANIM_SECS: f32 = 0.44;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiMood {
    /// Default vivid brand-orange living intelligence.
    BrandOrange,
    /// Emerald shield aura when intercepting/protecting personal data or acknowledging Keep.
    ShieldEmerald,
    /// Molten-gold energy surge while swallowing an approved file card & sector.
    AbsorbingGold,
    /// Calm curious amber pulse when freely roaming or waiting on user exploration.
    CuriousAmber,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AiBehavior {
    /// Scene 1 startup patrol: autonomously visits AppData -> Downloads -> docks beside MFT Ring.
    MftPatrol { step: usize, started: Clock },
    /// User chose "先自己逛逛": drifts gently near hovered/selected MFT card or figure-8 cruise.
    MftFreeRoam { focused_dir: Option<usize> },
    /// Scene 2 live guarding: physically flies to the SafetyException sector, shields & auto-parks it!
    GuardIntercept {
        slot: usize,
        sector_x: f32,
        sector_y: f32,
        arrived_at: Option<Clock>,
    },
    /// Physical Absorption Gulp: orb swallows the collapsing decision card & sector right into its core!
    AbsorbGulp {
        started: Clock,
        source_rect: (f32, f32, f32, f32), // (x, y, w, h) in window coords
        sector_origin: (f32, f32),
        item_count: usize,
    },
    /// Scene 2 docked bloom beside the 3 o'clock protruding blade (or empty-ring summary).
    DockOnDial,
    /// Scene 3 List View companion: glides smoothly beside hovered/selected file row!
    ListCompanion { row_idx: Option<usize> },
}

pub struct FloatingAi {
    pub pos: (f32, f32),
    pub vel: (f32, f32),
    pub target: (f32, f32),
    pub tether_anchor: Option<(f32, f32)>,
    pub trail: VecDeque<(f32, f32)>,
    /// 0.0 = compact living spirit orb, 1.0 = fully blossomed frosted-glass action capsule!
    pub bloom: f32,
    pub target_bloom: f32,
    pub mood: AiMood,
    pub behavior: AiBehavior,
    pub last_step_at: Clock,
    pub born_at: Clock,
    /// Brief radar pulse emitted when scanning a directory, shielding, or swallowing!
    pub scan_pulse_at: Option<Clock>,
    /// Live Spit-Back reverse ejection: `(started, target_x, target_y)` shooting a chip from Orb back to dial!
    pub spit_fx: Option<(Clock, f32, f32)>,
    /// Live Thinking Pulse when answering a user's in-card「问问灵核」question!
    pub thinking_at: Option<Clock>,
    /// Live absorbed vault totals (controls orb growth + orbiting accretion motes).
    pub absorbed_count: usize,
    pub absorbed_mb: u32,
}

impl FloatingAi {
    pub fn new(start_pos: (f32, f32), initial_ai_stage: bool) -> Self {
        let now = Clock::now();
        let mut trail = VecDeque::with_capacity(TRAIL_LEN);
        trail.push_back(start_pos);
        Self {
            pos: start_pos,
            vel: (0., 0.),
            target: start_pos,
            tether_anchor: None,
            trail,
            bloom: if initial_ai_stage { 1.0 } else { 0.0 },
            target_bloom: if initial_ai_stage { 1.0 } else { 0.0 },
            mood: AiMood::BrandOrange,
            behavior: if initial_ai_stage {
                AiBehavior::DockOnDial
            } else {
                AiBehavior::MftPatrol {
                    step: 0,
                    started: now,
                }
            },
            last_step_at: now,
            born_at: now,
            scan_pulse_at: None,
            spit_fx: None,
            thinking_at: None,
            absorbed_count: 0,
            absorbed_mb: 0,
        }
    }

    pub fn sync_absorbed(&mut self, count: usize, mb: u32) {
        self.absorbed_count = count;
        self.absorbed_mb = mb;
    }

    pub fn set_target(&mut self, x: f32, y: f32, tether: Option<(f32, f32)>) {
        self.target = (x, y);
        self.tether_anchor = tether;
    }

    pub fn distance_to_target(&self) -> f32 {
        let dx = self.target.0 - self.pos.0;
        let dy = self.target.1 - self.pos.1;
        (dx * dx + dy * dy).sqrt()
    }

    pub fn speed(&self) -> f32 {
        (self.vel.0 * self.vel.0 + self.vel.1 * self.vel.1).sqrt()
    }

    /// Zero-gravity organic vertical float offset.
    pub fn bob_offset_y(&self) -> f32 {
        let t = self.born_at.elapsed().as_secs_f32();
        (t * 2.15).sin() * if self.bloom > 0.6 { 3.0 } else { 4.8 }
    }

    /// Current live radius of the Spirit Orb (grows plumper & richer as it absorbs more GB!).
    pub fn visual_radius(&self) -> f32 {
        let growth = (self.absorbed_mb as f32 / 14_000.0).clamp(0., 1.) * 8.5;
        15.5 + growth
    }

    /// Trigger the signature v14 Absorption Gulp: the decision card & orange sector collapse
    /// directly INTO the Spirit Orb's center, making it swell with elastic energy & accretion motes!
    pub fn begin_absorb(
        &mut self,
        source_rect: (f32, f32, f32, f32),
        sector_origin: (f32, f32),
        item_count: usize,
    ) {
        let now = Clock::now();
        self.behavior = AiBehavior::AbsorbGulp {
            started: now,
            source_rect,
            sector_origin,
            item_count: item_count.max(1),
        };
        self.tether_anchor = None;
        self.target_bloom = 0.0;
        self.bloom = 0.0; // Card immediately hands off into the collapsing absorption ghost!
        self.mood = AiMood::AbsorbingGold;
        self.scan_pulse_at = Some(now);
        // Subtle tactile recoil kick toward the incoming payload so the gulp feels physical!
        self.vel.0 += 65.0;
        self.vel.1 -= 35.0;
    }

    /// Returns `(progress 0..1, source_rect, sector_origin, item_count)` while actively swallowing!
    pub fn absorb_state(&self) -> Option<(f32, (f32, f32, f32, f32), (f32, f32), usize)> {
        if let AiBehavior::AbsorbGulp {
            started,
            source_rect,
            sector_origin,
            item_count,
        } = self.behavior
        {
            let p = (started.elapsed().as_secs_f32() / ABSORB_ANIM_SECS).clamp(0., 1.);
            Some((p, source_rect, sector_origin, item_count))
        } else {
            None
        }
    }

    /// Trigger Spit-Back reverse ejection: shoots an item chip straight out of the Orb back to the dial!
    pub fn begin_spit_back(&mut self, target_pos: (f32, f32)) {
        let now = Clock::now();
        self.spit_fx = Some((now, target_pos.0, target_pos.1));
        self.scan_pulse_at = Some(now);
        // Subtle recoil away from ejected target
        self.vel.0 += 48.0;
    }

    pub fn spit_progress(&self) -> Option<(f32, f32, f32)> {
        let (t0, tx, ty) = self.spit_fx?;
        let p = t0.elapsed().as_secs_f32() / SPIT_ANIM_SECS;
        (p < 1.0).then_some((p.clamp(0., 1.), tx, ty))
    }

    pub fn begin_thinking(&mut self) {
        let now = Clock::now();
        self.thinking_at = Some(now);
        self.scan_pulse_at = Some(now);
    }

    pub fn thinking_progress(&self) -> Option<f32> {
        let t0 = self.thinking_at?;
        let p = t0.elapsed().as_secs_f32() / THINK_ANIM_SECS;
        (p < 1.0).then_some(p.clamp(0., 1.))
    }

    /// Launch Live Guard Intercept: orb turns emerald and zips straight to the protected sector!
    pub fn begin_guard_intercept(&mut self, slot: usize, sector_pos: (f32, f32)) {
        self.behavior = AiBehavior::GuardIntercept {
            slot,
            sector_x: sector_pos.0,
            sector_y: sector_pos.1,
            arrived_at: None,
        };
        self.target = sector_pos;
        self.tether_anchor = Some(sector_pos);
        self.target_bloom = 0.0;
        self.mood = AiMood::ShieldEmerald;
        self.scan_pulse_at = Some(Clock::now());
    }

    /// Return smoothly to DockOnDial (blooms capsule as soon as it nears anchor).
    pub fn dock_on_dial(&mut self, mood: AiMood) {
        self.behavior = AiBehavior::DockOnDial;
        self.mood = mood;
        self.target_bloom = 1.0;
    }

    /// Advance spring-damped 2D fluid kinematics, comet trail, and bloom morphing.
    pub fn step(&mut self, dt_override: Option<f32>) {
        let now = Clock::now();
        let dt = dt_override.unwrap_or_else(|| {
            now.duration_since(self.last_step_at)
                .as_secs_f32()
                .clamp(0.001, 0.045)
        });
        self.last_step_at = now;

        let (stiffness, damping) = match self.behavior {
            AiBehavior::AbsorbGulp { .. } => (180.0_f32, 20.0_f32),
            AiBehavior::GuardIntercept { .. } => (150.0, 21.5),
            AiBehavior::MftPatrol { .. } => (95.0, 17.5),
            AiBehavior::MftFreeRoam { .. } => (72.0, 15.5),
            AiBehavior::DockOnDial | AiBehavior::ListCompanion { .. } => (125.0, 20.5),
        };

        let ax = (self.target.0 - self.pos.0) * stiffness - self.vel.0 * damping;
        let ay = (self.target.1 - self.pos.1) * stiffness - self.vel.1 * damping;
        self.vel.0 += ax * dt;
        self.vel.1 += ay * dt;
        self.pos.0 += self.vel.0 * dt;
        self.pos.1 += self.vel.1 * dt;

        // Record smooth fluid comet trail
        let should_push = self
            .trail
            .back()
            .map(|&(lx, ly)| {
                let dx = self.pos.0 - lx;
                let dy = self.pos.1 - ly;
                dx * dx + dy * dy > 9.0
            })
            .unwrap_or(true);
        if should_push {
            if self.trail.len() >= TRAIL_LEN {
                self.trail.pop_front();
            }
            self.trail.push_back(self.pos);
        } else if self.speed() < 18.0 && self.trail.len() > 2 {
            self.trail.pop_front();
        }

        // Bloom morph: only bloom open once close to destination & not actively swallowing!
        let near = self.distance_to_target() < 56.0;
        let desired_bloom = if near { self.target_bloom } else { 0.0 };
        let bloom_rate = if desired_bloom > self.bloom { 9.5 } else { 18.0 };
        self.bloom += (desired_bloom - self.bloom) * (bloom_rate * dt).min(1.0);
        if (desired_bloom - self.bloom).abs() < 0.004 {
            self.bloom = desired_bloom;
        }
    }

    pub fn scan_pulse_progress(&self) -> Option<f32> {
        let t0 = self.scan_pulse_at?;
        let p = t0.elapsed().as_secs_f32() / 0.65;
        (p < 1.0).then_some(p.clamp(0., 1.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floating_ai_absorbs_cards_and_grows_accretion_vault() {
        let mut ai = FloatingAi::new((520., 360.), true);
        let base_r = ai.visual_radius();
        assert_eq!(ai.bloom, 1.0);

        // Triggering absorption immediately folds bloom into ghost suck-in and enters AbsorbingGold
        ai.begin_absorb((560., 180., 400., 380.), (460., 360.), 1);
        assert_eq!(ai.mood, AiMood::AbsorbingGold);
        assert_eq!(ai.bloom, 0.0);
        assert!(ai.absorb_state().is_some());

        // Syncing absorbed vault totals physically grows the orb radius
        ai.sync_absorbed(3, 11_100);
        assert!(ai.visual_radius() > base_r + 5.0);

        // Docking back on dial re-blooms smoothly
        ai.dock_on_dial(AiMood::BrandOrange);
        ai.set_target(540., 360., Some((490., 360.)));
        for _ in 0..80 {
            ai.step(Some(0.016));
        }
        assert!(ai.distance_to_target() < 6.0);
        assert!(ai.bloom > 0.95);
    }
}
