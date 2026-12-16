use crate::{
    app::Action,
    geometry::Rect,
    model::{SidebarMode, SidebarSpeed},
};
use std::time::{Duration, Instant};

pub const COLLAPSED: f32 = 98.0;
pub const EXPANDED: f32 = 340.0;
impl SidebarSpeed {
    fn hover(self) -> Duration {
        Duration::from_millis(match self {
            Self::Instant => 0,
            Self::Fast => 30,
            Self::Normal => 75,
        })
    }
    fn leave(self) -> Duration {
        Duration::from_millis(match self {
            Self::Instant => 0,
            Self::Fast => 150,
            Self::Normal => 210,
        })
    }
    fn animation(self, expand: bool) -> f32 {
        match (self, expand) {
            (Self::Normal, true) => 0.190,
            (Self::Normal, false) => 0.165,
            (_, true) => 0.100,
            (_, false) => 0.090,
        }
    }
}

pub struct Sidebar {
    pub remote: bool,
    pub hovered: Option<Action>,
    hover_start: Option<Instant>,
    hover_until: Option<Instant>,
    pointer_inside: bool,
    position: f32,
    last: Instant,
    target: bool,
}

impl Sidebar {
    pub fn new(now: Instant) -> Self {
        Self {
            remote: false,
            hovered: None,
            hover_start: None,
            hover_until: None,
            pointer_inside: false,
            position: 0.0,
            last: now,
            target: false,
        }
    }

    pub fn area(&self) -> Rect {
        Rect::new(
            14.0,
            20.0,
            COLLAPSED + (EXPANDED - COLLAPSED) * self.reveal(),
            1040.0,
        )
    }

    pub fn reveal(&self) -> f32 {
        1.0 - (1.0 - self.position) * (1.0 - self.position)
    }

    pub fn content_left(mode: SidebarMode) -> f32 {
        if mode == SidebarMode::Expanded {
            381.0
        } else {
            139.0
        }
    }

    pub fn pointer(&mut self, x: f32, y: f32, now: Instant, speed: SidebarSpeed) -> bool {
        let panel = self.area();
        let inside = panel.contains(x, y);
        let near = self.pointer_inside && panel.inset(-6.0).contains(x, y);
        if inside || near {
            if !self.pointer_inside {
                self.hover_start = Some(now);
            }
            self.hover_until = None;
            self.pointer_inside = true;
        } else if self.pointer_inside {
            self.pointer_inside = false;
            self.hovered = None;
            self.hover_start = None;
            self.hover_until = Some(now + speed.leave());
        }
        inside
    }

    pub fn dismiss(&mut self) {
        self.remote = false;
        self.hovered = None;
        self.hover_start = None;
        self.hover_until = None;
    }

    pub fn tune(
        &mut self,
        mode: SidebarMode,
        visible: bool,
        reduced: bool,
        now: Instant,
        speed: SidebarSpeed,
    ) -> bool {
        let before = self.position;
        let elapsed = now.saturating_duration_since(self.last).as_secs_f32();
        self.last = now;
        if !visible {
            self.dismiss();
            self.pointer_inside = false;
        }
        let pointer = self
            .hover_start
            .is_some_and(|start| now.saturating_duration_since(start) >= speed.hover())
            || self.hover_until.is_some_and(|until| now < until) && self.target;
        let was_target = self.target;
        self.target = match mode {
            SidebarMode::Auto => visible && (self.remote || pointer),
            SidebarMode::Expanded => true,
            SidebarMode::Compact => false,
        };
        let goal = if self.target { 1.0 } else { 0.0 };
        let transition = if self.target != was_target && !self.remote {
            if self.target {
                self.hover_start.map(|start| start + speed.hover())
            } else {
                self.hover_until
            }
        } else {
            None
        };
        let elapsed = transition.map_or(elapsed, |start| {
            elapsed.min(now.saturating_duration_since(start).as_secs_f32())
        });
        if self.hover_until.is_some_and(|until| now >= until) {
            self.hover_until = None;
        }
        self.position =
            if reduced || !visible || mode != SidebarMode::Auto || speed == SidebarSpeed::Instant {
                goal
            } else if self.target {
                (self.position + elapsed / speed.animation(true)).min(1.0)
            } else {
                (self.position - elapsed / speed.animation(false)).max(0.0)
            };
        (before - self.position).abs() > f32::EPSILON
    }

    pub fn moving(&self) -> bool {
        self.position > 0.0 && self.position < 1.0
            || !self.target && self.hover_start.is_some()
            || self.hover_until.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_delays_and_reversal_preserve_width() {
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        let mut sidebar = Sidebar::new(now);
        assert_eq!(sidebar.area().w, COLLAPSED);
        let fast = SidebarSpeed::Fast;
        assert!(sidebar.pointer(68.0, 100.0, now, fast));
        assert!(!sidebar.tune(SidebarMode::Auto, true, false, at(29), fast));
        assert!(sidebar.tune(SidebarMode::Auto, true, false, at(55), fast));
        sidebar.tune(SidebarMode::Auto, true, false, at(131), fast);
        assert!(sidebar.pointer(175.0, 100.0, at(220), fast));
        sidebar.tune(SidebarMode::Auto, true, false, at(350), fast);
        assert_eq!(sidebar.area().w, EXPANDED);
        assert!(!sidebar.pointer(400.0, 100.0, at(350), fast));
        assert!(!sidebar.tune(SidebarMode::Auto, true, false, at(499), fast));
        assert!(sidebar.tune(SidebarMode::Auto, true, false, at(520), fast));
        let partially_collapsed = sidebar.area().w;
        sidebar.remote = true;
        sidebar.tune(SidebarMode::Auto, true, false, at(530), fast);
        assert!(sidebar.area().w > partially_collapsed && sidebar.area().w < EXPANDED);
        sidebar.tune(SidebarMode::Compact, true, false, at(531), fast);
        assert_eq!(sidebar.area().w, COLLAPSED);
        sidebar.tune(SidebarMode::Expanded, true, false, at(532), fast);
        assert_eq!(sidebar.area().w, EXPANDED);
        sidebar.tune(SidebarMode::Auto, false, false, at(533), fast);
        assert_eq!(sidebar.area().w, COLLAPSED);
    }
}
#[test]
fn immediate_and_normal_pointer_behavior_keep_a_stable_hit_area() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut side = Sidebar::new(start);
    let instant = SidebarSpeed::Instant;
    assert!(side.pointer(75.0, 100.0, start, instant));
    assert!(side.tune(SidebarMode::Auto, true, false, start, instant));
    assert_eq!(side.area().w, EXPANDED);
    // Brief movement just outside the rendered edge stays in the hysteresis band.
    assert!(!side.pointer(EXPANDED + 16.0, 100.0, at(20), instant));
    assert!(!side.tune(SidebarMode::Auto, true, false, at(20), instant));
    assert_eq!(side.area().w, EXPANDED);
    side.pointer(400.0, 100.0, at(21), instant);
    side.tune(SidebarMode::Auto, true, false, at(21), instant);
    assert_eq!(side.area().w, COLLAPSED);
    let normal = SidebarSpeed::Normal;
    side.pointer(75.0, 100.0, at(30), normal);
    assert!(!side.tune(SidebarMode::Auto, true, false, at(104), normal));
    assert!(side.tune(SidebarMode::Auto, true, false, at(120), normal));
    assert!(side.area().w > COLLAPSED && side.area().w < EXPANDED);
}
