use anyhow::Result;
use clap::Parser;
use crossbeam_channel::unbounded;
use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use std::{
    io,
    time::{Duration, Instant},
};

mod builders;
mod display;
mod monitor;
mod remote;

use display::App;

#[derive(Parser, Debug)]
#[command(name = "nix-top")]
#[command(about = "Tracks what nix is building", long_about = None)]
struct Args {
    /// Only run once (single snapshot)
    #[arg(short = '1', long)]
    once: bool,

    /// Refresh delay in seconds
    #[arg(short, long, default_value = "0.5")]
    delay: f64,
}

fn main() -> Result<()> {
    let args = Args::parse();

    if args.once {
        run_once()
    } else {
        run_interactive(args.delay)
    }
}

fn run_once() -> Result<()> {
    let builds = monitor::get_all_builds()?;

    if builds.is_empty() {
        println!("No active Nix builds detected.");
    } else {
        println!("Active Nix Builds:");
        println!();

        for build in &builds {
            println!("Host: {}", build.host);
            println!("User: {}", build.user);
            println!("Output: {}", build.output_path);
            println!("Processes: {}", build.process_count);
            println!();

            for process in &build.processes {
                println!(
                    "  PID: {} PPID: {} Start: {} CPU: {} Command: {}",
                    process.pid, process.ppid, process.stime, process.time, process.command
                );
            }
            println!();
        }
    }

    Ok(())
}

fn run_interactive(delay_seconds: f64) -> Result<()> {
    // Setup terminal
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    // Create app state
    let mut app = App::new();
    let tick_rate = Duration::from_secs_f64(delay_seconds);
    let mut last_tick = Instant::now();

    // Create channel for status updates
    let (status_tx, status_rx) = unbounded();

    // Initial data fetch with status channel
    let builds = monitor::get_all_builds_with_status(Some(status_tx.clone()))?;
    app.update_builds(builds);

    let res = run_app(&mut terminal, &mut app, tick_rate, &mut last_tick, status_tx, status_rx);

    // Restore terminal
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    if let Err(err) = res {
        eprintln!("Error: {:?}", err);
    }

    Ok(())
}

fn run_app(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    tick_rate: Duration,
    last_tick: &mut Instant,
    status_tx: crossbeam_channel::Sender<(String, String)>,
    status_rx: crossbeam_channel::Receiver<(String, String)>,
) -> Result<()> {
    loop {
        // Process any pending status messages
        while let Ok((host, status)) = status_rx.try_recv() {
            app.add_connection_log(host, status);
        }

        // Clean up old connection logs (older than 30 seconds)
        app.clear_old_logs(30);

        terminal.draw(|f| display::draw(f, app))?;

        let timeout = tick_rate
            .checked_sub(last_tick.elapsed())
            .unwrap_or_else(|| Duration::from_secs(0));

        if event::poll(timeout)? {
            if let Event::Key(key) = event::read()? {
                match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                    KeyCode::Char('r') => {
                        // Force refresh with status channel
                        if let Ok(builds) = monitor::get_all_builds_with_status(Some(status_tx.clone())) {
                            app.update_builds(builds);
                        }
                    }
                    _ => {}
                }
            }
        }

        // Auto-refresh on tick
        if last_tick.elapsed() >= tick_rate {
            if let Ok(builds) = monitor::get_all_builds_with_status(Some(status_tx.clone())) {
                app.update_builds(builds);
            }
            *last_tick = Instant::now();
        }
    }
}
