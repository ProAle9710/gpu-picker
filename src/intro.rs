// SPDX-License-Identifier: GPL-3.0-or-later
//! Opening transition: the two GPUs slam together, flash, and burst open to reveal the app.

use adw::prelude::*;
use gtk::{cairo, glib};
use std::cell::Cell;
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::Duration;

const LENGTH_MS: u32 = 700;
/// Lets the desktop's own window-opening animation finish first.
const DELAY_MS: u64 = 120;
/// Moments (0..1) when the panels collide and when they burst open.
const HIT: f64 = 0.27;
const OPEN: f64 = 0.58;

/// How far apart the panels are: 1 = off-screen, 0 = touching.
fn gap(t: f64) -> f64 {
    if t < HIT {
        1.0 - (t / HIT).powi(3)
    } else if t < OPEN {
        0.0
    } else {
        ((t - OPEN) / (1.0 - OPEN)).powi(3)
    }
}

fn color(vendor: &str) -> (f64, f64, f64) {
    match vendor {
        "Intel" => (0.0, 0.41, 0.85),
        "NVIDIA" => (0.36, 0.60, 0.0),
        "AMD" => (0.85, 0.11, 0.14),
        _ => (0.35, 0.35, 0.42),
    }
}

fn draw(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    t: f64,
    names: &[String; 2],
) -> Result<(), cairo::Error> {
    if t < HIT {
        cr.set_source_rgb(0.05, 0.05, 0.07);
        cr.paint()?;
    }
    // 1 at the collision, fading to 0 when the panels open
    let hit = if t < HIT {
        0.0
    } else {
        (1.0 - (t - HIT) / (OPEN - HIT)).max(0.0)
    };
    let shake = hit * hit * 16.0 * (hit * 5.0 * PI).sin();
    let slant = w * 0.08;
    let away = gap(t) * (w / 2.0 + slant);
    let size = w.min(1200.0) / 11.0 * (1.0 + 0.25 * hit * hit);
    cr.select_font_face("Sans", cairo::FontSlant::Italic, cairo::FontWeight::Bold);
    for (name, side) in names.iter().zip([-1.0, 1.0]) {
        cr.save()?;
        cr.translate(w / 2.0 + side * away + shake, 0.0);
        let (r, g, b) = color(name);
        // Two GPUs of the same vendor: darken the integrated one so the panels stay distinct
        let k = if side < 0.0 && names[0] == names[1] {
            0.5
        } else {
            1.0
        };
        cr.set_source_rgb(r * k, g * k, b * k);
        // Wider than its half, so neither the shake nor the slant uncovers the border
        cr.move_to(slant, 0.0);
        cr.line_to(side * w, 0.0);
        cr.line_to(side * w, h);
        cr.line_to(-slant, h);
        cr.close_path();
        cr.fill()?;
        cr.set_font_size(size);
        let e = cr.text_extents(name)?;
        cr.move_to(
            side * w / 4.0 - e.width() / 2.0 - e.x_bearing(),
            h / 2.0 + size * 0.35,
        );
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.show_text(name)?;
        cr.restore()?;
    }
    if hit > 0.0 {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.85 * hit.powi(3));
        cr.paint()?;
    }
    Ok(())
}

/// Play the intro once on top of `overlay`. Skipped when the system has animations turned off.
pub fn play(overlay: &gtk::Overlay, names: [String; 2]) {
    if !gtk::Settings::default().is_some_and(|s| s.is_gtk_enable_animations()) {
        return;
    }
    let progress = Rc::new(Cell::new(0.0));
    // Not targetable: the app underneath is usable from the first moment
    let area = gtk::DrawingArea::builder().can_target(false).build();
    let p = progress.clone();
    area.set_draw_func(move |_, cr, w, h| {
        let _ = draw(cr, w.into(), h.into(), p.get(), &names);
    });
    overlay.add_overlay(&area);

    let weak = area.downgrade();
    let target = adw::CallbackAnimationTarget::new(move |t| {
        progress.set(t);
        if let Some(a) = weak.upgrade() {
            a.queue_draw();
        }
    });
    let anim = adw::TimedAnimation::new(&area, 0.0, 1.0, LENGTH_MS, target);
    anim.set_easing(adw::Easing::Linear);
    let (o, a) = (overlay.downgrade(), area.downgrade());
    anim.connect_done(move |_| {
        if let (Some(o), Some(a)) = (o.upgrade(), a.upgrade()) {
            o.remove_overlay(&a);
        }
    });
    area.connect_map(move |_| {
        let anim = anim.clone();
        glib::timeout_add_local_once(Duration::from_millis(DELAY_MS), move || anim.play());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_start_away_collide_and_leave() {
        assert_eq!(gap(0.0), 1.0);
        assert_eq!(gap(HIT), 0.0);
        assert_eq!(gap(OPEN), 0.0);
        assert_eq!(gap(1.0), 1.0);
    }
}
