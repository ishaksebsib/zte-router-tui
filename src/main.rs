mod contract;
mod demo;
mod router;
mod ui;

use std::{
    env, io,
    process::{Command as Process, ExitCode},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use ratatui::crossterm::{
    event::{DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture},
    execute,
};

use contract::Command;
use ui::{App, Options, Theme};

/// How long the backend may take to close an open session after quitting.
const GOODBYE: Duration = Duration::from_secs(3);

struct Args {
    demo: Option<String>,
    host: String,
    theme: Option<Theme>,
    motion: bool,
}

enum Request {
    Run(Args),
    Help,
    Version,
}

fn main() -> ExitCode {
    let args = match parse_args(env::args().skip(1)) {
        Ok(Request::Run(args)) => args,
        Ok(Request::Help) => {
            print_help();
            return ExitCode::SUCCESS;
        }
        Ok(Request::Version) => {
            println!("longwire {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Err(problem) => {
            eprintln!("{problem}\nTry longwire --help");
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Longwire could not use this terminal: {error}");
            ExitCode::FAILURE
        }
    }
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Request, String> {
    let mut parsed = Args {
        demo: None,
        host: router::DEFAULT_HOST.to_owned(),
        theme: None,
        motion: true,
    };
    let mut args = args;
    while let Some(arg) = args.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (arg.as_str(), None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| args.next())
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match name {
            "-h" | "--help" => return Ok(Request::Help),
            "-V" | "--version" => return Ok(Request::Version),
            "--host" => parsed.host = with_scheme(&value()?),
            "--theme" => {
                let theme = value()?;
                let known = Theme::parse(&theme);
                parsed.theme = Some(known.ok_or(format!("There is no theme called {theme}"))?);
            }
            "--no-motion" if inline.is_none() => parsed.motion = false,
            "--demo" => {
                let scene = inline.unwrap_or_default();
                if !scene.is_empty() && !demo::SCENES.iter().any(|(name, _)| *name == scene) {
                    return Err(format!("There is no demo called {scene}"));
                }
                parsed.demo = Some(scene);
            }
            _ => return Err(format!("Longwire does not know {arg}")),
        }
    }
    Ok(Request::Run(parsed))
}

fn with_scheme(host: &str) -> String {
    let host = host.trim_end_matches('/');
    if host.contains("://") {
        host.to_owned()
    } else {
        format!("http://{host}")
    }
}

fn print_help() {
    println!(
        "Longwire, a control panel for the ZTE U30 Pro router

Usage: longwire [options]

  --host <url>             router address, {} if left out
  --theme dark|light|16    colours, 16 uses the terminal's own palette
  --no-motion              no beams or spinners
  --demo[=name]            a pretend router with made-up data
  -h, --help               this text
  -V, --version            the version

NO_COLOR is respected unless --theme is given. Press ? inside for the keys.

Demos:",
        router::DEFAULT_HOST
    );
    for (name, shows) in demo::SCENES {
        println!("  {name:<13} {shows}");
    }
    println!(
        "
In a demo any password works except \"wrong\". Codes to try:
*100# menu, *101# balance, *102# long reply, *108# no reply, *109# rejected"
    );
}

/// Seconds between local time and UTC. The standard library cannot tell, but `date` can.
fn utc_offset() -> i64 {
    let output = Process::new("date").arg("+%z").output();
    output
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|text| parse_offset(text.trim()))
        .unwrap_or(0)
}

fn parse_offset(text: &str) -> Option<i64> {
    let (sign, digits) = match text.split_at_checked(1)? {
        ("+", digits) => (1, digits),
        ("-", digits) => (-1, digits),
        _ => return None,
    };
    let number: i64 = digits.parse().ok()?;
    Some(sign * (number / 100 * 3600 + number % 100 * 60))
}

fn run(args: Args) -> io::Result<()> {
    let no_color = env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
    let default_theme = if no_color { Theme::Mono } else { Theme::Dark };
    let options = Options {
        theme: args.theme.unwrap_or(default_theme),
        motion: args.motion,
        host: args.host.clone(),
        utc_offset: utc_offset(),
    };

    // This also restores the terminal when something panics.
    let mut terminal = ratatui::try_init()?;
    let restore = std::panic::take_hook();
    let screen_thread = std::thread::current().id();
    std::panic::set_hook(Box::new(move |info| {
        // When only the backend panics the screen keeps running and says so. Giving the terminal
        // back underneath it would garble both.
        if std::thread::current().id() == screen_thread {
            release_input();
            restore(info);
        }
    }));
    let grabbed = execute!(io::stdout(), EnableMouseCapture, EnableBracketedPaste);

    let (backend, thread) = match &args.demo {
        Some(scene) => demo::start(scene),
        None => router::start(&args.host),
    };
    let mut app = App::new(backend.commands.clone(), options, Instant::now());
    let result = grabbed.and_then(|()| ui::run(&mut terminal, &mut app, &backend.events));

    release_input();
    ratatui::restore();
    // The backend may already be gone, and then there is nothing left to close.
    let _ = backend.commands.send(Command::Quit);
    wait_for(thread);
    result
}

fn release_input() {
    // Nothing useful can be done when the terminal is already gone.
    let _ = execute!(io::stdout(), DisableBracketedPaste, DisableMouseCapture);
}

fn wait_for(thread: JoinHandle<()>) {
    let deadline = Instant::now() + GOODBYE;
    while !thread.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    if thread.is_finished() {
        // The screen has already said so if the backend panicked.
        let _ = thread.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Request, String> {
        parse_args(args.iter().map(|arg| (*arg).to_owned()))
    }

    #[test]
    fn options_are_understood() {
        let Ok(Request::Run(args)) = parse(&[
            "--host",
            "10.0.0.1/",
            "--theme=16",
            "--no-motion",
            "--demo=lost",
        ]) else {
            panic!("these are all valid");
        };
        assert_eq!(args.host, "http://10.0.0.1");
        assert_eq!(args.theme, Some(Theme::Sixteen));
        assert!(!args.motion);
        assert_eq!(args.demo.as_deref(), Some("lost"));
        assert!(matches!(parse(&["--help"]), Ok(Request::Help)));
        assert!(matches!(parse(&["-V"]), Ok(Request::Version)));
    }

    #[test]
    fn mistakes_are_reported() {
        for wrong in [
            &["--theme", "pink"][..],
            &["--host"],
            &["--demo=nope"],
            &["x"],
        ] {
            assert!(parse(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn time_zones_are_read() {
        assert_eq!(parse_offset("+0300"), Some(10_800));
        assert_eq!(parse_offset("-0930"), Some(-34_200));
        assert_eq!(parse_offset("UTC"), None);
    }
}
