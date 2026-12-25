//! The Longwire screen: a line from the carrier to your devices, and everything hanging off it.

mod app;
mod canvas;
mod draw;
mod field;
mod history;
mod input;
mod text;
mod theme;
mod ussd;

#[cfg(test)]
mod tests;

use std::{
    io,
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant},
};

use ratatui::{
    DefaultTerminal,
    crossterm::event::{self, Event as Input},
};

pub use app::{App, Options};
pub use theme::Theme;

use crate::contract::Event;

const FRAME: Duration = Duration::from_millis(83);
/// How often backend events are looked for when nothing moves.
const IDLE: Duration = Duration::from_millis(200);
/// Clocks and countdowns need this much even when nothing else happens.
const REDRAW: Duration = Duration::from_millis(500);

/// Runs until the person quits.
pub fn run(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    events: &Receiver<Event>,
) -> io::Result<()> {
    let mut is_backend_alive = true;
    let mut needs_drawing = true;
    let mut drawn_at = Instant::now();
    let mut next_frame = Instant::now();
    loop {
        app.tick(Instant::now());
        while is_backend_alive {
            match events.try_recv() {
                Ok(event) => app.on_event(event),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    is_backend_alive = false;
                    app.backend_stopped();
                }
            }
            needs_drawing = true;
        }
        if app.quit {
            return Ok(());
        }

        let is_animating = app.is_animating();
        if is_animating && app.now >= next_frame {
            app.frame += 1;
            next_frame = app.now + FRAME;
            needs_drawing = true;
        }
        if needs_drawing || app.now.duration_since(drawn_at) >= REDRAW {
            terminal.draw(|frame| app.draw(frame))?;
            drawn_at = app.now;
            needs_drawing = false;
        }

        let wait = if is_animating {
            next_frame.saturating_duration_since(Instant::now())
        } else {
            IDLE
        };
        // Handle everything that is already there before drawing again, so that fast typing and
        // wheel scrolling never lag behind.
        let mut wait = Some(wait);
        while event::poll(wait.take().unwrap_or(Duration::ZERO))? {
            app.tick(Instant::now());
            match event::read()? {
                Input::Key(key) => app.on_key(key),
                Input::Mouse(mouse) => app.on_mouse(mouse),
                Input::Paste(text) => app.on_paste(&text),
                Input::Resize(..) | Input::FocusGained | Input::FocusLost => {}
            }
            needs_drawing = true;
            if app.quit {
                return Ok(());
            }
        }
    }
}
